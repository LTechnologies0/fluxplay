//! Export / import a full IPTV profile as a `.fluxplay` ZIP archive.
//! Contents: manifest.json (MediaSource) + catalog.sqlite3 + images/.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
#[cfg(not(target_os = "android"))]
use std::path::PathBuf;

use fluxplay_core::models::{FavoriteId, MediaSource};
use serde::{Deserialize, Serialize};
use tracing::info;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileManifest {
    pub format: u32,
    pub exported_at: String,
    pub source: MediaSource,
}

/// Pack `profiles/{id}/` into a `.fluxplay` zip at `dest`.
pub fn export_profile(source: &MediaSource, dest: &Path) -> Result<(), String> {
    let dir = crate::storage::profile_dir(source.id);
    let catalog = crate::storage::profile_catalog_path(source.id);
    if !catalog.is_file() {
        return Err("Catalogue local introuvable — synchronisez d’abord la source".into());
    }
    // Flush WAL into the main DB file so the zip is complete on all platforms.
    if let Ok(conn) = rusqlite::Connection::open(&catalog) {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    crate::storage::write_profile_source_json(source);

    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let file = File::create(dest).map_err(|e| format!("création archive: {e}"))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let manifest = ProfileManifest {
        format: FORMAT_VERSION,
        exported_at: chrono::Utc::now().to_rfc3339(),
        source: source.clone(),
    };
    let manifest_raw =
        serde_json::to_vec_pretty(&manifest).map_err(|e| format!("manifest: {e}"))?;
    zip.start_file("manifest.json", opts)
        .map_err(|e| format!("zip: {e}"))?;
    zip.write_all(&manifest_raw)
        .map_err(|e| format!("zip write: {e}"))?;

    zip.start_file("catalog.sqlite3", opts)
        .map_err(|e| format!("zip: {e}"))?;
    let mut cat = File::open(&catalog).map_err(|e| format!("lecture catalog: {e}"))?;
    std::io::copy(&mut cat, &mut zip).map_err(|e| format!("copie catalog: {e}"))?;

    // Include this profile's favorites: scoped entries naming this source
    // are exported as-is (even when another panel shares the channel id),
    // legacy bare ids only when present in *this* source's catalog —
    // exporting the whole list would leak other panels' ids into this
    // profile (and re-import them as matches here).
    {
        let state = crate::storage::load();
        let favs = favorites_for_source(&catalog, source.id, &state.settings.favorites);
        if !favs.is_empty() {
            let raw = serde_json::to_vec_pretty(&favs).unwrap_or_default();
            zip.start_file("favorites.json", opts)
                .map_err(|e| format!("zip: {e}"))?;
            zip.write_all(&raw).map_err(|e| format!("zip write: {e}"))?;
        }
    }

    let images = crate::storage::profile_images_dir(source.id);
    if images.is_dir() {
        for ent in fs::read_dir(&images).map_err(|e| format!("images: {e}"))? {
            let ent = ent.map_err(|e| format!("images: {e}"))?;
            let path = ent.path();
            if !path.is_file() {
                continue;
            }
            let name = ent.file_name();
            let name = name.to_string_lossy();
            zip.start_file(format!("images/{name}"), opts)
                .map_err(|e| format!("zip: {e}"))?;
            let mut f = File::open(&path).map_err(|e| format!("image: {e}"))?;
            std::io::copy(&mut f, &mut zip).map_err(|e| format!("image copy: {e}"))?;
        }
    }

    // Optional source.json mirror
    let sj = dir.join("source.json");
    if sj.is_file() {
        zip.start_file("source.json", opts)
            .map_err(|e| format!("zip: {e}"))?;
        let mut f = File::open(&sj).map_err(|e| e.to_string())?;
        std::io::copy(&mut f, &mut zip).map_err(|e| e.to_string())?;
    }

    zip.finish().map_err(|e| format!("zip finish: {e}"))?;
    info!(path = %dest.display(), %source.id, "profile exported");
    Ok(())
}

/// Unpack a `.fluxplay` archive into a **new** profile UUID. Returns the imported source.
pub fn import_profile(archive: &Path) -> Result<MediaSource, String> {
    let file = File::open(archive).map_err(|e| format!("ouverture: {e}"))?;
    let mut zip = ZipArchive::new(file).map_err(|e| format!("zip invalide: {e}"))?;

    let mut manifest = {
        let mut mf = zip
            .by_name("manifest.json")
            .map_err(|_| "manifest.json manquant".to_string())?;
        let mut raw = String::new();
        mf.read_to_string(&mut raw)
            .map_err(|e| format!("manifest read: {e}"))?;
        serde_json::from_str::<ProfileManifest>(&raw).map_err(|e| format!("manifest JSON: {e}"))?
    };
    if manifest.format > FORMAT_VERSION {
        return Err(format!(
            "Format {} non supporté (max {FORMAT_VERSION})",
            manifest.format
        ));
    }

    let new_id = Uuid::new_v4();
    let old_id = manifest.source.id;
    manifest.source.id = new_id;

    let dest_dir = crate::storage::profile_dir(new_id);
    let _ = fs::create_dir_all(&dest_dir);
    let _ = fs::create_dir_all(crate::storage::profile_images_dir(new_id));

    // Re-open archive for full extract (by_name consumed borrow awkwardly on some zip versions)
    drop(zip);
    let file = File::open(archive).map_err(|e| format!("réouverture: {e}"))?;
    let mut zip = ZipArchive::new(file).map_err(|e| format!("zip: {e}"))?;

    // A crafted archive must neither write outside the profile nor fill the disk.
    const MAX_UNPACKED: u64 = 4 << 30;
    let mut unpacked = 0u64;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        let name = entry.name().to_string();
        if name == "manifest.json" || name == "source.json" {
            continue;
        }
        let out_path = if name == "catalog.sqlite3" {
            crate::storage::profile_catalog_path(new_id)
        } else if name == "favorites.json" {
            dest_dir.join("favorites.json")
        } else if let Some(rest) = name.strip_prefix("images/") {
            let rel = std::path::Path::new(rest);
            let plain = rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
            if rest.is_empty() || !plain {
                continue;
            }
            crate::storage::profile_images_dir(new_id).join(rel)
        } else {
            continue;
        };
        if let Some(parent) = out_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut out = File::create(&out_path).map_err(|e| format!("write {name}: {e}"))?;
        let budget = MAX_UNPACKED - unpacked;
        let n = std::io::copy(&mut (&mut entry).take(budget + 1), &mut out)
            .map_err(|e| format!("copy {name}: {e}"))?;
        if n > budget {
            drop(out);
            let _ = fs::remove_dir_all(&dest_dir);
            return Err("archive trop volumineuse (> 4 Gio décompressés)".into());
        }
        unpacked += n;
    }

    // Scoped favorites name the *old* profile id: point them at the new
    // one. Legacy bare ids (archives exported before scoping) and scoped
    // entries for other profiles are left untouched. A favorites file that
    // does not parse is left as extracted rather than failing the import.
    {
        let fav_path = dest_dir.join("favorites.json");
        if let Ok(raw) = fs::read_to_string(&fav_path) {
            if let Ok(mut favs) = serde_json::from_str::<Vec<FavoriteId>>(&raw) {
                let mut changed = false;
                for f in &mut favs {
                    let before = f.source_id();
                    f.remap_source(old_id, new_id);
                    changed |= before == Some(old_id);
                }
                if changed {
                    if let Ok(out) = serde_json::to_vec_pretty(&favs) {
                        let _ = fs::write(&fav_path, out);
                    }
                }
            }
        }
    }

    // Rewrite source_id inside SQLite payloads is heavy; rows already tagged with old_id.
    // Remap source_id columns to new_id.
    remap_catalog_source_id(
        &crate::storage::profile_catalog_path(new_id),
        old_id,
        new_id,
    )?;

    crate::storage::write_profile_source_json(&manifest.source);
    info!(%new_id, from = %old_id, "profile imported");
    Ok(manifest.source)
}

/// Favorites belonging to `source_id` for export:
///
/// - scoped to this source → kept (it *is* this profile's favorite, even
///   if another panel shares the channel id — no catalog check needed);
/// - scoped to another source → dropped (never leak across profiles);
/// - legacy bare id / profile-less scoped → kept only when the channel id
///   exists in this catalog (the pre-scoping rule), or when the catalog
///   cannot be read / is empty — never silently drop on a read failure,
///   but another profile's scoped entries are still excluded.
fn favorites_for_source(
    catalog: &Path,
    source_id: Uuid,
    favorites: &[FavoriteId],
) -> Vec<FavoriteId> {
    if favorites.is_empty() {
        return Vec::new();
    }
    let other_scoped = |f: &FavoriteId| match f {
        FavoriteId::Scoped(r) => r.source_id.is_some_and(|s| s != source_id),
        FavoriteId::Legacy(_) => false,
    };
    let keep_unverifiable: Vec<FavoriteId> = favorites
        .iter()
        .filter(|f| !other_scoped(f))
        .cloned()
        .collect();
    let Ok(conn) = rusqlite::Connection::open(catalog) else {
        return keep_unverifiable;
    };
    let Ok(mut stmt) = conn.prepare("SELECT id FROM channels") else {
        return keep_unverifiable;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return keep_unverifiable;
    };
    let mut present: std::collections::HashSet<String> = std::collections::HashSet::new();
    for id in rows.flatten() {
        present.insert(id);
    }
    if present.is_empty() {
        return keep_unverifiable;
    }
    favorites
        .iter()
        .filter(|f| match f {
            FavoriteId::Scoped(r) if r.source_id == Some(source_id) => true,
            FavoriteId::Scoped(r) if r.source_id.is_some() => false,
            _ => present.contains(f.id()),
        })
        .cloned()
        .collect()
}

fn remap_catalog_source_id(path: &Path, old: Uuid, new: Uuid) -> Result<(), String> {
    let mut db = rusqlite::Connection::open(path).map_err(|e| format!("sqlite: {e}"))?;
    // One transaction: a commit per row makes big VOD catalogs take minutes.
    let conn = db.transaction().map_err(|e| format!("sqlite: {e}"))?;
    let old_s = old.to_string();
    let new_s = new.to_string();
    for table in ["categories", "channels", "vod", "series"] {
        let sql = format!("UPDATE {table} SET source_id = ?1 WHERE source_id = ?2");
        conn.execute(&sql, rusqlite::params![new_s, old_s])
            .map_err(|e| format!("remap {table} source_id: {e}"))?;
    }
    // Patch JSON payloads structurally: only the top-level `source_id`
    // field is rewritten (a blind substring replace could hit plot text
    // or a stream URL that merely contains the old UUID).
    for table in ["channels", "vod", "series"] {
        let sql = format!("SELECT id, payload FROM {table}");
        let updates = {
            let mut stmt = conn
                .prepare(&sql)
                .map_err(|e| format!("remap {table} read: {e}"))?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| format!("remap {table} read: {e}"))?;
            let mut updates = Vec::new();
            for row in rows {
                let (id, payload) = row.map_err(|e| format!("remap {table} row: {e}"))?;
                if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&payload) {
                    let hit = value
                        .get("source_id")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| s == old_s);
                    if hit {
                        value["source_id"] = serde_json::Value::String(new_s.clone());
                        if let Ok(patched) = serde_json::to_string(&value) {
                            updates.push((id, patched));
                        }
                    }
                }
            }
            updates
        };
        let upd = format!("UPDATE {table} SET payload = ?1 WHERE source_id = ?3 AND id = ?2");
        for (id, payload) in updates {
            conn.execute(&upd, rusqlite::params![payload, id, new_s])
                .map_err(|e| format!("remap {table} payload: {e}"))?;
        }
    }
    conn.commit().map_err(|e| format!("sqlite: {e}"))
}

/// Default export filename suggestion.
pub fn suggested_export_name(source: &MediaSource) -> String {
    let safe: String = source
        .name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("{safe}.fluxplay")
}

// Desktop rfd save dialog starting dir; Android export goes through SAF.
#[cfg(not(target_os = "android"))]
pub fn default_export_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}
