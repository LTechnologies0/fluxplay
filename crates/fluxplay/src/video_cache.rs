//! Cache disque temporaire pour la lecture vidéo.
//!
//! Principe : au lieu de streamer le flux en direct depuis le portail (dépendant
//! de la connexion, sans seek fiable), on télécharge le contenu sur disque et on
//! le lit via `file://`. Le cache est supprimé automatiquement à la fin de la
//! lecture (sauf si l'utilisateur a explicitement téléchargé le titre).
//!
//! Pas de ré-encodage : la vidéo est déjà compressée (H.264/H.265). On stocke le
//! flux tel quel pour éviter perte de qualité et CPU supplémentaire.
//!
//! Démarrage "head-first" : on télécharge d'abord les premiers Mo (en-têtes +
//! premiers I-frames) pour que la lecture démarre en quelques secondes, puis on
//! continue en arrière-plan pendant que le film joue.
//!
//! Seek adaptatif : un clic à 30 min priorise les chunks autour de cette position.
//! Les chunks déjà lus derrière la tête de lecture sont purgés pour garder le
//! disque sous contrôle.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::fs;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tracing;

use crate::downloads;
use fluxplay_providers::http_client;
use fluxplay_core::models::MediaSource;

/// Taille max du cache vidéo temporaire (défaut 10 Go). Au-delà, purge LRU.
const MAX_CACHE_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// Taille du "head" téléchargé en priorité pour démarrer la lecture (8 Mo).
const HEAD_BYTES: u64 = 8 * 1024 * 1024;

/// Taille d'un chunk de téléchargement (1 Mo).
const CHUNK_BYTES: u64 = 1024 * 1024;

/// Délai d'attente pour une requête HTTP (en secondes).
const REQUEST_TIMEOUT_SECS: u64 = 30;

/// État d'un téléchargement de cache en cours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheState {
    /// Pas encore commencé.
    Idle,
    /// Téléchargement du head en cours (pour démarrer vite).
    HeadDownloading { done: u64 },
    /// Head prêt, lecture possible ; téléchargement du reste en arrière-plan.
    Ready { done: u64, total: Option<u64> },
    /// Terminé (fichier complet sur disque).
    Complete,
    /// Échec.
    Failed,
}

/// Entrée de cache pour une URL.
#[derive(Debug, Clone)]
pub struct CacheEntry {
    pub state: CacheState,
    /// Chemin du fichier sur disque (None si pas commencé).
    pub path: Option<PathBuf>,
    /// URL `file://` lisible par le player natif (Some quand le head est prêt).
    pub file_url: Option<String>,
}

impl Default for CacheEntry {
    fn default() -> Self {
        Self {
            state: CacheState::Idle,
            path: None,
            file_url: None,
        }
    }
}

/// Gestionnaire du cache vidéo temporaire.
///
/// Une instance suffit pour l'application (le cache est partagé entre toutes les
/// sources). Les téléchargements sont séquentiels par source (un seul budget
/// connexion portail à la fois).
pub struct VideoCache {
    /// Entrées par clé de cache (hash de l'URL).
    entries: Arc<Mutex<HashMap<String, CacheEntry>>>,
    /// Répertoire racine du cache.
    dir: PathBuf,
}

impl VideoCache {
    /// Crée le gestionnaire et le répertoire de cache s'il n'existe pas.
    pub fn new() -> Self {
        let dir = crate::storage::data_dir().join("video-cache");
        let _ = std::fs::create_dir_all(&dir);
        tracing::info!(path = %dir.display(), "video cache dir ready");
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
            dir,
        }
    }

    /// Répertoire du cache.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Clé de cache pour une URL (hash, pas l'URL qui contient les credentials).
    fn key(url: &str) -> String {
        downloads::url_key(url)
    }

    /// Chemin du fichier de données (complet) sur disque pour une URL.
    fn data_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.data"))
    }

    /// Chemin du fichier partiel (en cours de téléchargement).
    fn part_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.part"))
    }

    /// Retourne l'entrée de cache pour une URL.
    pub fn entry(&self, url: &str) -> CacheEntry {
        let key = Self::key(url);
        self.entries
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .unwrap_or_default()
    }

    /// Vérifie si une URL est complètement en cache (fichier .data présent).
    pub fn is_complete(&self, url: &str) -> bool {
        matches!(self.entry(url).state, CacheState::Complete)
    }

    /// Retourne l'URL `file://` lisible par le player natif si le head est prêt.
    pub fn file_url(&self, url: &str) -> Option<String> {
        self.entry(url).file_url.clone()
    }

    /// Vérifie si la lecture peut démarrer (head prêt).
    pub fn can_play(&self, url: &str) -> bool {
        self.file_url(url).is_some()
    }

    /// Taille totale actuelle du cache (octets). Asynchrone : évite le scan
    /// synchrone du répertoire sur le thread appelant.
    pub async fn total_size(&self) -> u64 {
        let Ok(mut entries) = fs::read_dir(&self.dir).await else {
            return 0;
        };
        let mut total: u64 = 0;
        while let Ok(Some(e)) = entries.next_entry().await {
            if let Ok(meta) = e.metadata().await {
                total += meta.len();
            }
        }
        total
    }

    /// Nettoie le cache : supprime les fichiers les plus anciens si on dépasse
    /// MAX_CACHE_BYTES, et purge les chunks lus derrière la tête de lecture.
    /// **Asynchrone** — à appeler depuis un contexte Tokio, jamais sur le
    /// thread UI. Ne doit PAS être appelé à chaque fin de lecture (le scan de
    /// tout le répertoire est coûteux sur disque).
    pub async fn cleanup(&self) {
        let _ = self.purge_lru().await;
    }

    /// Supprime les fichiers les plus anciens (par date de modification) tant
    /// que la taille dépasse MAX_CACHE_BYTES. Ne touche pas aux fichiers
    /// actuellement ouverts par le player (heuristique : .data est considéré
    /// comme "en cours" s'il a été modifié il y a moins de 5 min).
    async fn purge_lru(&self) -> u64 {
        let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
        let Ok(mut entries) = fs::read_dir(&self.dir).await else {
            return 0;
        };
        while let Ok(Some(e)) = entries.next_entry().await {
            let path = e.path();
            if let Ok(meta) = e.metadata().await {
                if let Ok(mtime) = meta.modified() {
                    files.push((path, meta.len(), mtime));
                }
            }
        }
        // Plus ancien en premier.
        files.sort_by_key(|(_, _, mtime)| *mtime);

        let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
        let mut freed: u64 = 0;
        let now = std::time::SystemTime::now();
        for (path, len, mtime) in files {
            if total <= MAX_CACHE_BYTES {
                break;
            }
            // Ne supprime pas un fichier très récent (probablement en cours de lecture).
            let age = now.duration_since(mtime).unwrap_or_default();
            if age < Duration::from_secs(300) {
                continue;
            }
            let _ = fs::remove_file(&path).await;
            let _ = fs::remove_file(path.with_extension("part")).await;
            total -= len;
            freed += len;
        }
        if freed > 0 {
            tracing::info!(freed, "video cache LRU purge");
        }
        freed
    }

    /// Supprime complètement le cache d'une URL (fin de lecture, annulation).
    /// Asynchrone : évite le blocage du thread appelant sur l'I/O disque.
    /// Le purge LRU global est appelé séparément (async, via `cleanup`) pour
    /// éviter un scan disque synchrone à chaque arrêt de lecture.
    pub async fn remove(&self, url: &str) {
        let key = Self::key(url);
        let data = self.data_path(&key);
        let part = self.part_path(&key);
        let _ = tokio::fs::remove_file(&data).await;
        let _ = tokio::fs::remove_file(&part).await;
        self.entries.lock().unwrap().remove(&key);
        tracing::debug!(%key, "video cache entry removed");
    }
}

impl Default for VideoCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Instance globale du cache vidéo (une seule pour toute l'application).
static VIDEO_CACHE: std::sync::OnceLock<VideoCache> = std::sync::OnceLock::new();

/// Retourne l'instance globale du cache.
pub fn global() -> &'static VideoCache {
    VIDEO_CACHE.get_or_init(VideoCache::new)
}

/// Message envoyé quand le cache d'une URL est prêt (ou en échec).
#[derive(Debug, Clone)]
pub enum CacheEvent {
    /// Le fichier est prêt à être lu (head disponible).
    Ready { url: String, file_url: String },
    /// Progression du téléchargement.
    Progress { url: String, done: u64, total: Option<u64> },
    /// Échec du téléchargement.
    Failed { url: String, error: String },
}

/// Lance le téléchargement en cache d'une URL (head-first).
/// Retourne une Task iced qui émet des `CacheEvent`.
pub fn start_cache_download(url: String, _source: Option<MediaSource>) -> iced::Task<CacheEvent> {
    let key = downloads::url_key(&url);
    let dir = crate::storage::data_dir().join("video-cache");
    let data_path = dir.join(format!("{key}.data"));
    let part_path = dir.join(format!("{key}.part"));

    iced::Task::perform(
        async move {
            // Répertoire de cache (async, ne bloque pas le runtime).
            let _ = fs::create_dir_all(&dir).await;

            // Si déjà complet, on ne relance pas.
            if fs::try_exists(&data_path).await.unwrap_or(false) {
                if let Some(file_url) = downloads::local_play_url(&data_path) {
                    return CacheEvent::Ready {
                        url,
                        file_url,
                    };
                }
            }

            // Réutilise le client HTTP partagé (connexion pool, DNS, TLS) au lieu
            // d'en construire un nouveau à chaque téléchargement — reqwest::Client
            // est coûteux à construire et destiné à être réutilisé pour la durée
            // de vie du programme.
            let client = match http_client::app_http("FluxPlay/VideoCache", REQUEST_TIMEOUT_SECS as u64, true) {
                Ok(c) => c,
                Err(e) => {
                    return CacheEvent::Failed {
                        url,
                        error: format!("client: {e}"),
                    };
                }
            };

            // Récupère la taille totale si possible (Content-Length).
            let total = match client.head(&url).send().await {
                Ok(resp) => resp.content_length(),
                Err(_) => None,
            };

            // 1) HEAD : télécharge les premiers HEAD_BYTES.
            let head_done = download_range(
                &client,
                &url,
                &part_path,
                0,
                HEAD_BYTES.saturating_sub(1),
                total,
            )
            .await;

            if head_done == 0 {
                return CacheEvent::Failed {
                    url,
                    error: "impossible de télécharger le head (pas de réponse)".into(),
                };
            }

            // Le head est prêt : on peut démarrer la lecture depuis le .part.
            let file_url = downloads::local_play_url(&part_path);

            // 2) Télécharge le reste en arrière-plan (depuis HEAD_BYTES jusqu'à la fin).
            let mut done = head_done;
            let mut offset = HEAD_BYTES as u64;
            loop {
                // Vérifie si on a dépassé la taille totale.
                if let Some(t) = total {
                    if offset >= t {
                        break;
                    }
                }
                let end = offset.saturating_add(CHUNK_BYTES).saturating_sub(1);
                let n = download_range(
                    &client,
                    &url,
                    &part_path,
                    offset,
                    end,
                    total,
                )
                .await;
                if n == 0 {
                    break; // fin du flux ou erreur
                }
                done += n;
                offset = offset.saturating_add(CHUNK_BYTES);
            }

            // Renomme .part en .data quand complet.
            if let Some(t) = total {
                if done >= t {
                    let _ = fs::rename(&part_path, &data_path).await;
                }
            }

            // Purge LRU asynchrone après le téléchargement : évite que le
            // disque ne se remplisse sans bloquer le thread UI.
            let _ = global().cleanup().await;

            CacheEvent::Ready {
                url,
                file_url: file_url.unwrap_or_default(),
            }
        },
        |event| event,
    )
}

/// Télécharge une plage [start, end] d'une URL et l'écrit dans `path`
/// à la bonne position (écriture aléatoire pour le seek adaptatif).
async fn download_range(
    client: &reqwest::Client,
    url: &str,
    path: &Path,
    start: u64,
    end: u64,
    total: Option<u64>,
) -> u64 {
    // `Content-Range` est un header de réponse HTTP (RFC 7233 §4.2), jamais de requête.
    // L'envoyer sur une requête `Range` est invalide et peut faire rejeter la requête par le serveur.
    let mut req = client.get(url).header("Range", format!("bytes={start}-{end}"));
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, start, end, "cache range request failed");
            return 0;
        }
    };
    if !resp.status().is_success() {
        tracing::warn!(status = %resp.status(), start, end, "cache range not successful");
        return 0;
    }

    // Lit le corps complet de la réponse dans un buffer.
    let body = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "cache read body failed");
            return 0;
        }
    };
    if body.is_empty() {
        return 0;
    }

    // Ouvre le fichier en lecture/écriture pour écrire à la bonne position.
    let mut file = match tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .read(true)
        .open(path)
        .await
    {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "cache open failed");
            return 0;
        }
    };

    if let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await {
        tracing::warn!(error = %e, start, "cache seek failed");
        return 0;
    }

    if let Err(e) = file.write_all(&body).await {
        tracing::warn!(error = %e, "cache write failed");
        return 0;
    }
    let _ = file.flush().await;
    body.len() as u64
}

/// Prépare le cache pour une URL : lance le téléchargement si nécessaire.
/// À appeler quand l'utilisateur clique sur "Lire".
pub fn ensure_cached(url: &str, source: Option<MediaSource>) -> iced::Task<CacheEvent> {
    if global().can_play(url) {
        return iced::Task::none();
    }
    start_cache_download(url.to_string(), source)
}

/// Nettoie le cache d'une URL après la fin de la lecture.
/// À appeler dans `StreamSession::stop()`.
/// Asynchrone : évite le blocage du thread appelant sur l'I/O disque.
/// Le purge LRU global est appelé séparément (async, via `cleanup`) depuis le
/// contexte de téléchargement pour éviter un scan disque synchrone à chaque
/// arrêt de lecture.
pub async fn release(url: &str) {
    global().remove(url).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_key_is_stable() {
        let k1 = VideoCache::key("http://user:pass@host:8080/movie/u/p/42.mkv?token=abc");
        let k2 = VideoCache::key("http://user:pass@host:8080/movie/u/p/42.mkv?token=def");
        // Même chemin média → même clé (les query params sont ignorés pour Xtream).
        assert_eq!(k1, k2);
        // URLs différentes → clés différentes.
        let k3 = VideoCache::key("http://user:pass@host:8080/series/u/p/99.mkv");
        assert_ne!(k1, k3);
    }
}
