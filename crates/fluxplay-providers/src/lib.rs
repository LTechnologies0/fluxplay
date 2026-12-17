//! IPTV access providers: M3U fetch, Xtream Codes, Stalker Portal, XMLTV.

pub mod api_cache;
pub mod health;
pub mod http_client;
pub mod m3u_source;
pub mod servers;
pub mod stalker;
pub mod user_agents;
pub mod xtream;
mod xtream_epg;
pub mod xtream_url;

use fluxplay_core::models::{MediaSource, PlaylistBundle, SeriesCreditsRow, SourceKind};
use fluxplay_core::xmltv;
use fluxplay_core::Stopwatch;
use thiserror::Error;
use tracing::{debug, info, warn};

pub use health::{check_xtream_portal, format_health, PortalHealth};
pub use http_client::{
    app_http, apply_network_settings, bootstrap_lookup_ip, current_network_settings, probe_dns,
    required_proxy, set_socks_proxy, shared_http, socks_proxy,
};
pub use m3u_source::load_m3u_source;
pub use stalker::StalkerClient;
pub use xtream::XtreamClient;
pub use xtream_url::parse_xtream_get_php;

/// Largest XMLTV/EPG body loaded whole into memory (full `xmltv.php` dumps
/// on big panels run 50-70 MB; short EPG is the sanctioned path).
pub(crate) const MAX_EPG_BYTES: u64 = 8_000_000;

/// Load VOD items for several Xtream categories concurrently.
pub async fn load_xtream_vod_categories(
    source: &MediaSource,
    category_ids: &[String],
    parallel: usize,
) -> Vec<fluxplay_core::models::VodItem> {
    let _prof = Stopwatch::start("load_xtream_vod_categories");
    debug!(
        source_id = %source.id,
        cats = category_ids.len(),
        parallel,
        "load_xtream_vod_categories"
    );
    let Some(mut client) = xtream_client_for(source) else {
        warn!(source_id = %source.id, "no Xtream client for VOD categories");
        return Vec::new();
    };
    if let Err(e) = client.ensure_stream_base().await {
        warn!(source_id = %source.id, error = %e, "Xtream auth before category load failed");
        return Vec::new();
    }
    client
        .load_vod_categories_parallel(category_ids, parallel)
        .await
}

/// Load series lists for several Xtream categories concurrently.
pub async fn load_xtream_series_categories(
    source: &MediaSource,
    category_ids: &[String],
    parallel: usize,
) -> Vec<fluxplay_core::models::SeriesItem> {
    let _prof = Stopwatch::start("load_xtream_series_categories");
    debug!(
        source_id = %source.id,
        cats = category_ids.len(),
        parallel,
        "load_xtream_series_categories"
    );
    let Some(mut client) = xtream_client_for(source) else {
        warn!(source_id = %source.id, "no Xtream client for series categories");
        return Vec::new();
    };
    if let Err(e) = client.ensure_stream_base().await {
        warn!(source_id = %source.id, error = %e, "Xtream auth before category load failed");
        return Vec::new();
    }
    client
        .load_series_categories_parallel(category_ids, parallel)
        .await
}

/// Load VOD items for one Xtream category into a partial bundle.
pub async fn load_xtream_vod_category(
    source: &MediaSource,
    category_id: &str,
) -> Result<Vec<fluxplay_core::models::VodItem>> {
    debug!(source_id = %source.id, %category_id, "load_xtream_vod_category");
    let mut client = xtream_client_for(source).ok_or_else(|| {
        ProviderError::Message("source Xtream requise pour charger le VOD".into())
    })?;
    // Without `server_info` the URLs point at the API portal instead of the media CDN.
    client.ensure_stream_base().await?;
    client.load_vod_category(category_id).await
}

/// Load series list for one Xtream category.
pub async fn load_xtream_series_category(
    source: &MediaSource,
    category_id: &str,
) -> Result<Vec<fluxplay_core::models::SeriesItem>> {
    debug!(source_id = %source.id, %category_id, "load_xtream_series_category");
    let mut client = xtream_client_for(source).ok_or_else(|| {
        ProviderError::Message("source Xtream requise pour charger les séries".into())
    })?;
    // Without `server_info` the URLs point at the API portal instead of the media CDN.
    client.ensure_stream_base().await?;
    client.load_series_category(category_id).await
}

/// Expand seasons/episodes for one series.
pub async fn load_xtream_series_info(
    source: &MediaSource,
    series_id: &str,
) -> Result<fluxplay_core::models::SeriesItem> {
    debug!(source_id = %source.id, %series_id, "load_xtream_series_info");
    let mut client = xtream_client_for(source).ok_or_else(|| {
        ProviderError::Message("source Xtream requise pour les détails série".into())
    })?;
    client.ensure_stream_base().await?;
    client.series_info(series_id).await
}

/// Full VOD metadata (plot / cast / director) for one movie.
pub async fn load_xtream_vod_info(
    source: &MediaSource,
    vod_id: &str,
) -> Result<fluxplay_core::models::VodItem> {
    debug!(source_id = %source.id, %vod_id, "load_xtream_vod_info");
    let mut client = xtream_client_for(source).ok_or_else(|| {
        ProviderError::Message("source Xtream requise pour les détails VOD".into())
    })?;
    client.ensure_stream_base().await?;
    client.vod_info(vod_id).await
}

/// Film fiche for the title the viewer just opened. Waits out a portal 429.
pub async fn load_xtream_vod_info_now(
    source: &MediaSource,
    vod_id: &str,
) -> Result<fluxplay_core::models::VodItem> {
    debug!(source_id = %source.id, %vod_id, "load_xtream_vod_info_now");
    let mut client = xtream_client_for(source).ok_or_else(|| {
        ProviderError::Message("source Xtream requise pour les détails VOD".into())
    })?;
    client.ensure_stream_base().await?;
    client.vod_info_now(vod_id).await
}

/// Cast, director and runtime already stored with the series list. Empty when
/// that list is not in the local API cache.
pub fn cached_series_credits(source: &MediaSource) -> Vec<SeriesCreditsRow> {
    let Some(client) = xtream_client_for(source) else {
        return Vec::new();
    };
    client
        .cached_series_list()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|s| {
            let actors = s.actors.filter(|a| !a.trim().is_empty())?;
            Some((s.id, Some(actors), s.director, s.runtime))
        })
        .collect()
}

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("http: {}", crate::redact_error(.0))]
    Http(#[from] reqwest::Error),
    #[error("core: {0}")]
    Core(#[from] fluxplay_core::Error),
    #[error("auth: {0}")]
    Auth(String),
    #[error("unsupported source kind: {0:?}")]
    Unsupported(SourceKind),
    #[error("{0}")]
    Message(String),
}

pub type Result<T> = std::result::Result<T, ProviderError>;

/// Error text without the request URL (Xtream URLs carry the credentials).
pub fn redact_error(e: &reqwest::Error) -> String {
    redact_urls(&e.to_string())
}

/// Replace every `http(s)://…` token in `text` with `<url>`.
pub fn redact_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let next = ["http://", "https://"]
            .iter()
            .filter_map(|p| rest.find(p))
            .min();
        let Some(start) = next else {
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..start]);
        out.push_str("<url>");
        let tail = &rest[start..];
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '"' | '\'' | '>'))
            .unwrap_or(tail.len());
        rest = &tail[end..];
    }
}

pub(crate) fn http_client() -> Result<reqwest::Client> {
    api_cache::shared_http()
}

/// Clear on-disk Xtream API cache (call on manual full reload).
pub fn clear_xtream_cache() {
    info!("clear_xtream_cache");
    // `clear_all` est async (tokio::fs) : on l'exécute sur le blocant de Tokio
    // depuis ce contexte sync sans bloquer le runtime.
    tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(api_cache::clear_all())
    });
}

/// Load a [`MediaSource`] into a unified [`PlaylistBundle`]. With mirrors,
/// the servers are ranked first and tried fastest first until one answers.
pub async fn load_source(source: &MediaSource) -> Result<PlaylistBundle> {
    if !servers::has_mirrors(source) {
        return load_single(source).await;
    }
    let order = servers::rank_if_stale(source).await.endpoint_order();
    let mut first_err = None;
    for ep in order {
        let one = servers::source_for_endpoint(source, &ep);
        match load_single(&one).await {
            Ok(bundle) => return Ok(bundle),
            Err(e) => {
                warn!(source_id = %source.id, error = %e, "server failed — trying the next one");
                first_err.get_or_insert(e);
            }
        }
    }
    Err(first_err.unwrap_or_else(|| ProviderError::Message("aucun serveur configuré".into())))
}

async fn load_single(source: &MediaSource) -> Result<PlaylistBundle> {
    let _prof = Stopwatch::start("load_source");
    info!(source_id = %source.id, kind = ?source.kind, "load_source start");
    match source.kind {
        SourceKind::M3u | SourceKind::M3uPlus | SourceKind::DirectUrl => {
            // IPTV Smarters Pro/Expert: if the link is XC get.php, they parse
            // user/pass and use player_api — they do NOT download the M3U file.
            // Hammering get.php (HTTP 885) also burns the single connection slot.
            if let Some(creds) = parse_xtream_get_php(&source.endpoint) {
                info!(
                    host = %creds.base,
                    "Smarters-mode: get.php → Xtream player_api (skip M3U dump)"
                );
                let mut client = XtreamClient::from_credentials(
                    source.id,
                    &creds.base,
                    creds.username,
                    creds.password,
                )?;
                return client.load_bundle().await;
            }
            load_m3u_source(source).await
        }
        SourceKind::Xtream => {
            let mut client = XtreamClient::from_source(source)?;
            client.load_bundle().await
        }
        SourceKind::Stalker => {
            let mut client = StalkerClient::from_source(source)?;
            client.load_bundle().await
        }
        SourceKind::Xmltv => {
            let client = http_client()?;
            let resp = match client.get(&source.endpoint).send().await {
                Ok(r) => r,
                Err(e) => {
                    warn!(error = %e, "XMLTV fetch failed — empty EPG");
                    return Ok(PlaylistBundle::default());
                }
            };
            if !resp.status().is_success() {
                warn!(status = %resp.status(), "XMLTV HTTP error — empty EPG");
                return Ok(PlaylistBundle::default());
            }
            if let Some(len) = resp.content_length() {
                if len > MAX_EPG_BYTES {
                    warn!(
                        len,
                        "XMLTV trop volumineux — skip (utiliser get_short_epg Xtream)"
                    );
                    return Ok(PlaylistBundle::default());
                }
            }
            let bytes = match resp.bytes().await {
                Ok(b) => b,
                Err(e) => {
                    warn!(error = %e, "XMLTV body failed");
                    return Ok(PlaylistBundle::default());
                }
            };
            if bytes.len() as u64 > MAX_EPG_BYTES {
                warn!(len = bytes.len(), "XMLTV body too large — skip");
                return Ok(PlaylistBundle::default());
            }
            let text = String::from_utf8_lossy(&bytes).into_owned();
            match tokio::task::spawn_blocking(move || xmltv::parse_xmltv(&text)).await {
                Ok(Ok(epg)) => {
                    info!(programmes = epg.len(), "XMLTV source parsed");
                    Ok(PlaylistBundle {
                        epg,
                        ..Default::default()
                    })
                }
                Ok(Err(e)) => {
                    warn!(error = %e, "XMLTV parse failed — empty EPG");
                    Ok(PlaylistBundle::default())
                }
                Err(e) => {
                    warn!(error = %e, "XMLTV parse join failed — empty EPG");
                    Ok(PlaylistBundle::default())
                }
            }
        }
    }
}

/// Optionally merge XMLTV from `source.epg_url` into an existing bundle.
/// Never fails hard: oversized / xmltv.php / network errors → leave bundle unchanged.
pub async fn attach_epg(
    source: &MediaSource,
    mut bundle: PlaylistBundle,
) -> Result<PlaylistBundle> {
    let _prof = Stopwatch::start("attach_epg");
    let Some(epg_url) = source.epg_url.as_deref() else {
        debug!(source_id = %source.id, "no epg_url to attach");
        return Ok(bundle);
    };
    if epg_url.trim().is_empty() {
        return Ok(bundle);
    }
    // Full xmltv.php on big panels is often 50–70MB — refuse rather than OOM.
    if epg_url.contains("xmltv.php") {
        warn!(source_id = %source.id, "skipping full xmltv.php attach (use Xtream short EPG)");
        return Ok(bundle);
    }
    debug!(source_id = %source.id, "attach_epg fetch");
    let client = http_client()?;
    let mut resp = match client.get(epg_url).send().await {
        Ok(r) => r,
        Err(e) => {
            warn!(error = %redact_error(&e), "EPG attach fetch failed");
            return Ok(bundle);
        }
    };
    if let Some(len) = resp.content_length() {
        if len > MAX_EPG_BYTES {
            warn!(len, "EPG too large — skipped");
            return Ok(bundle);
        }
    }
    // Stream under the cap: a chunked (length-less) or lying server must not
    // make us buffer an unbounded body before the size check can fire.
    let mut bytes = Vec::new();
    let mut too_large = false;
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len() + chunk.len() > MAX_EPG_BYTES as usize {
                    too_large = true;
                    break;
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(e) => {
                warn!(error = %redact_error(&e), "EPG body failed");
                return Ok(bundle);
            }
        }
    }
    if too_large {
        warn!(cap = MAX_EPG_BYTES, "EPG too large — skipped");
        return Ok(bundle);
    }
    // `epg.xml.gz` served as a file (`application/gzip`, no Content-Encoding) is not
    // decoded by reqwest.
    let bytes: std::borrow::Cow<'_, [u8]> = if bytes.starts_with(&[0x1f, 0x8b]) {
        use std::io::Read;
        const MAX_XML: u64 = 64_000_000;
        let mut out = Vec::new();
        let read = flate2::read::MultiGzDecoder::new(&bytes[..])
            .take(MAX_XML + 1)
            .read_to_end(&mut out);
        match read {
            Ok(n) if n as u64 <= MAX_XML => std::borrow::Cow::Owned(out),
            Ok(_) => {
                warn!("EPG gzip expands past 64 MB — skipped");
                return Ok(bundle);
            }
            Err(e) => {
                warn!(error = %e, "EPG gzip decode failed");
                return Ok(bundle);
            }
        }
    } else {
        std::borrow::Cow::Borrowed(&bytes[..])
    };
    let text = String::from_utf8_lossy(&bytes);
    if let Ok(epg) = xmltv::parse_xmltv(&text) {
        let n = epg.len();
        merge_epg(&mut bundle.epg, epg);
        info!(programmes = n, total = bundle.epg.len(), "EPG attached");
    } else {
        warn!("EPG attach parse failed");
    }
    Ok(bundle)
}

/// Deduping merge of EPG programmes.
pub fn merge_epg(
    into: &mut Vec<fluxplay_core::models::EpgProgramme>,
    fresh: Vec<fluxplay_core::models::EpgProgramme>,
) {
    let before = into.len();
    let mut seen: std::collections::HashSet<String> = into
        .iter()
        .map(|p| format!("{}|{}|{}", p.channel_id, p.start, p.title))
        .collect();
    for p in fresh {
        let key = format!("{}|{}|{}", p.channel_id, p.start, p.title);
        if seen.insert(key) {
            into.push(p);
        }
    }
    debug!(
        before,
        after = into.len(),
        added = into.len() - before,
        "merge_epg"
    );
}

/// Load source + soft EPG (XMLTV attach and/or Xtream short EPG prefetch).
pub async fn load_source_with_epg(source: &MediaSource) -> Result<PlaylistBundle> {
    let _prof = Stopwatch::start("load_source_with_epg");
    info!(source_id = %source.id, kind = ?source.kind, "load_source_with_epg start");
    let mut bundle = load_source(source).await?;
    bundle = attach_epg(source, bundle).await?;

    if let Some(client) = xtream_client_for(source) {
        let ids: Vec<String> = bundle
            .channels
            .iter()
            .filter(|c| c.epg_channel_id.is_some() || c.tvg_id.is_some())
            .take(12)
            .map(|c| c.id.clone())
            .collect();
        if !ids.is_empty() {
            let epg = client.fetch_short_epg_batch(&ids, 4, 2).await;
            info!(
                programmes = epg.len(),
                streams = ids.len(),
                "short EPG prefetched"
            );
            merge_epg(&mut bundle.epg, epg);
        }
    }

    info!(
        source_id = %source.id,
        channels = bundle.channels.len(),
        epg = bundle.epg.len(),
        "load_source_with_epg done"
    );
    Ok(bundle)
}

/// Fetch short EPG for arbitrary stream ids (UI group / channel focus).
pub async fn fetch_short_epg(
    source: &MediaSource,
    stream_ids: &[String],
) -> Vec<fluxplay_core::models::EpgProgramme> {
    let _prof = Stopwatch::start("fetch_short_epg");
    let Some(client) = xtream_client_for(source) else {
        debug!(source_id = %source.id, "fetch_short_epg: no Xtream client");
        return Vec::new();
    };
    if stream_ids.is_empty() {
        return Vec::new();
    }
    // Cap batch size — UI may pass many visible channels.
    let capped: Vec<String> = stream_ids.iter().take(16).cloned().collect();
    debug!(
        source_id = %source.id,
        requested = stream_ids.len(),
        capped = capped.len(),
        "fetch_short_epg"
    );
    client.fetch_short_epg_batch(&capped, 4, 1).await
}

fn xtream_client_for(source: &MediaSource) -> Option<XtreamClient> {
    if servers::has_mirrors(source) {
        return servers::xtream_client(source, &servers::best_endpoint(source));
    }
    if let Some(creds) = parse_xtream_get_php(&source.endpoint) {
        return XtreamClient::from_credentials(
            source.id,
            &creds.base,
            creds.username,
            creds.password,
        )
        .ok();
    }
    if source.kind == SourceKind::Xtream {
        return XtreamClient::from_source(source).ok();
    }
    None
}
