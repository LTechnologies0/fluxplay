use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::{debug, trace};
use uuid::Uuid;

use crate::protocol::StreamScheme;

/// How the user authenticates / discovers content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    M3u,
    M3uPlus,
    Xtream,
    Stalker,
    Xmltv,
    DirectUrl,
}

impl SourceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::M3u => "M3U",
            Self::M3uPlus => "M3U Plus",
            Self::Xtream => "Xtream Codes",
            Self::Stalker => "Stalker Portal",
            Self::Xmltv => "XMLTV / EPG",
            Self::DirectUrl => "URL directe",
        }
    }
}

/// Persisted IPTV source (playlist / portal / EPG).
#[derive(Clone, Serialize, Deserialize)]
pub struct MediaSource {
    pub id: Uuid,
    pub name: String,
    pub kind: SourceKind,
    pub endpoint: String,
    /// Other servers of the same subscription (same credentials, same stream
    /// ids). Used for failover and to spread downloads; `endpoint` stays first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mirrors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Never log this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// Stalker MAC address (AA:BB:CC:DD:EE:FF).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epg_url: Option<String>,
    /// Per-playlist User-Agent (IPTVnator-style).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_referer: Option<String>,
    #[serde(default = "default_source_enabled")]
    pub auto_refresh: bool,
    pub created_at: DateTime<Utc>,
    #[serde(default = "default_source_enabled")]
    pub enabled: bool,
}

fn default_source_enabled() -> bool {
    true
}

/// Endpoints (`get.php?username=&password=`), password and MAC are secrets: `{:?}` omits them.
impl std::fmt::Debug for MediaSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaSource")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("mirrors", &self.mirrors.len())
            .field("username", &self.username)
            .field("has_password", &self.password.is_some())
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

impl MediaSource {
    pub fn new(name: impl Into<String>, kind: SourceKind, endpoint: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            kind,
            endpoint: endpoint.into(),
            mirrors: Vec::new(),
            username: None,
            password: None,
            mac: None,
            epg_url: None,
            user_agent: None,
            http_referer: None,
            auto_refresh: true,
            created_at: Utc::now(),
            enabled: true,
        }
    }

    /// `endpoint` then the mirrors: trimmed, non-empty, without duplicates
    /// (compared case-insensitively, ignoring a trailing `/`).
    pub fn endpoints(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::with_capacity(1 + self.mirrors.len());
        for e in std::iter::once(&self.endpoint).chain(&self.mirrors) {
            let e = e.trim();
            let norm = |s: &str| s.trim_end_matches('/').to_ascii_lowercase();
            if !e.is_empty() && !out.iter().any(|o| norm(o) == norm(e)) {
                out.push(e);
            }
        }
        out
    }

    /// Parse a user-typed server list (commas, spaces, `;` or new lines).
    pub fn parse_mirror_list(text: &str) -> Vec<String> {
        text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub stream_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tvg_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tvg_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tvg_logo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epg_channel_id: Option<String>,
    #[serde(default)]
    pub scheme: Option<StreamScheme>,
    #[serde(default)]
    pub source_id: Option<Uuid>,
    #[serde(default)]
    pub kind: ContentKind,
    /// Catch-up / archive (M3U Plus / IPTVnator).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catchup: Option<CatchupInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatchupInfo {
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentKind {
    #[default]
    Live,
    Vod,
    Series,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub content: ContentKind,
    /// Profile this category row belongs to. Category ids (and live group
    /// names) collide across panels, so identity is `(source_id, id)`.
    /// `None` only for legacy/unscoped rows (old payloads without the field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<Uuid>,
}

impl Category {
    /// Key the browse filter matches items against: the group *name* for
    /// Live (channels carry the name, not the panel category id), the
    /// category *id* for VOD / series.
    pub fn browse_key(&self) -> &str {
        if self.content == ContentKind::Live {
            &self.name
        } else {
            &self.id
        }
    }

    pub fn selection(&self) -> CategorySelection {
        CategorySelection {
            source_id: self.source_id,
            id: self.browse_key().to_string(),
        }
    }
}

/// A category selection scoped to its profile: `id` is the browse key
/// (group name for Live, category id for VOD/series) and `source_id` the
/// profile it came from. `source_id: None` is the legacy unscoped form and
/// matches the key on every profile; `None` *selection* means « Toutes ».
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CategorySelection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<Uuid>,
    pub id: String,
}

impl CategorySelection {
    pub fn new(source_id: Option<Uuid>, id: impl Into<String>) -> Self {
        Self {
            source_id,
            id: id.into(),
        }
    }

    /// True when an item of profile `source` under key `key` falls in this
    /// selection. A scoped selection never leaks to another profile sharing
    /// the same key; an unscoped (legacy) one matches any profile.
    pub fn matches(&self, source: Option<Uuid>, key: Option<&str>) -> bool {
        key == Some(self.id.as_str()) && (self.source_id.is_none() || self.source_id == source)
    }
}

/// Credits already carried by the series list: `(id, cast, director, runtime)`.
pub type SeriesCreditsRow = (String, Option<String>, Option<String>, Option<String>);

/// Credits patch without the id: `(cast, director, runtime)`.
pub type SeriesCreditPatch = (Option<String>, Option<String>, Option<String>);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VodItem {
    pub id: String,
    pub name: String,
    pub stream_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imdb_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actors: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub director: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rated: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awards: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_id: Option<String>,
    /// Unix time the portal added this title. Missing on rows saved before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
    pub source_id: Option<Uuid>,
    /// Backdrop / fanart URL (TMDB, OMDb has none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<String>,
    /// YouTube trailer key (TMDB) or full URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailer: Option<String>,
    /// TMDB keywords, comma-joined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keywords: Option<String>,
    /// Production companies, comma-joined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub production_companies: Option<String>,
    /// Collection / franchise name (TMDB belongs_to_collection).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection: Option<String>,
    /// IMDb vote count (e.g. "123456").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imdb_votes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesItem {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imdb_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actors: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub director: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rated: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awards: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(default)]
    pub seasons: Vec<SeriesSeason>,
    pub source_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_id: Option<String>,
    /// Unix time the portal added this series.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
    /// Backdrop / fanart URL (TMDB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<String>,
    /// YouTube trailer key (TMDB) or full URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailer: Option<String>,
    /// TMDB keywords, comma-joined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keywords: Option<String>,
    /// Production companies, comma-joined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub production_companies: Option<String>,
    /// Collection / franchise name (TMDB belongs_to_collection).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection: Option<String>,
    /// IMDb vote count (e.g. "123456").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imdb_votes: Option<String>,
    /// Number of seasons (TMDB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seasons_count: Option<u32>,
    /// Number of episodes (TMDB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub episodes_count: Option<u32>,
    /// Series status: "Ended", "Returning Series", etc. (TMDB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesSeason {
    pub season_number: u32,
    pub episodes: Vec<SeriesEpisode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesEpisode {
    pub id: String,
    pub title: String,
    pub stream_url: String,
    pub episode_num: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub airdate: Option<String>,
    /// Recommended age for this episode (`16`, `TV-14`…). Empty when the portal has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rated: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpgProgramme {
    pub channel_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub start: DateTime<Utc>,
    pub stop: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaylistBundle {
    pub channels: Vec<Channel>,
    pub categories: Vec<Category>,
    pub vod: Vec<VodItem>,
    pub series: Vec<SeriesItem>,
    pub epg: Vec<EpgProgramme>,
}

impl PlaylistBundle {
    pub fn group_names(&self) -> Vec<String> {
        let mut groups: Vec<String> = self
            .channels
            .iter()
            .filter_map(|c| c.group.clone())
            .collect();
        groups.sort();
        groups.dedup();
        groups
    }

    /// Distinct `(profile, group name)` pairs — the scoped live categories.
    /// Two panels may both have a « Sport » group; they stay two entries.
    pub fn group_selections(&self) -> Vec<CategorySelection> {
        let mut out: Vec<CategorySelection> = Vec::new();
        for c in &self.channels {
            if c.kind != ContentKind::Live {
                continue;
            }
            let Some(g) = &c.group else { continue };
            let sel = CategorySelection::new(c.source_id, g.clone());
            if !out.contains(&sel) {
                out.push(sel);
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.source_id.cmp(&b.source_id)));
        out
    }

    pub fn live_in_group<'a>(&'a self, group: Option<&CategorySelection>) -> Vec<&'a Channel> {
        self.channels
            .iter()
            .filter(|c| c.kind == ContentKind::Live)
            .filter(|c| match group {
                None => true,
                Some(sel) => sel.matches(c.source_id, c.group.as_deref()),
            })
            .collect()
    }

    /// Current + next programme for a channel (tvg-id / epg id / stream id match).
    /// Single pass — no per-call Vec alloc/sort (hot path: live list paint).
    pub fn now_next(
        &self,
        channel: &Channel,
        at: DateTime<Utc>,
    ) -> (Option<&EpgProgramme>, Option<&EpgProgramme>) {
        let k0 = channel.epg_channel_id.as_deref();
        let k1 = channel.tvg_id.as_deref();
        let k2 = channel.id.as_str();
        let matches = |cid: &str| k0 == Some(cid) || k1 == Some(cid) || cid == k2;

        let mut now: Option<&EpgProgramme> = None;
        let mut next: Option<&EpgProgramme> = None;
        for p in &self.epg {
            if !matches(&p.channel_id) {
                continue;
            }
            if p.start <= at && at < p.stop {
                // Prefer the tightest window if duplicates exist.
                now = Some(match now {
                    Some(n) if n.start >= p.start => n,
                    _ => p,
                });
            } else if p.start >= at {
                next = Some(match next {
                    Some(n) if n.start <= p.start => n,
                    _ => p,
                });
            }
        }
        if let Some(n) = now {
            // Next must start at/after current programme end.
            next = self
                .epg
                .iter()
                .filter(|p| matches(&p.channel_id) && p.start >= n.stop)
                .min_by_key(|p| p.start);
        }
        (now, next)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Day,
    Night,
    System,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "Jour",
            Self::Night => "Nuit",
            Self::System => "Système",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Day => Self::Night,
            Self::Night => Self::System,
            Self::System => Self::Day,
        }
    }
}

/// Accent / brand color family for the GUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AccentPreset {
    #[default]
    Teal,
    Ocean,
    Ember,
    Violet,
    Forest,
    Rose,
    Slate,
    // Extended mosaic palette
    Cyan,
    Sky,
    Azure,
    Indigo,
    Grape,
    Magenta,
    HotPink,
    Coral,
    Scarlet,
    Crimson,
    Wine,
    Peach,
    Amber,
    Gold,
    Lime,
    Mint,
    Jade,
    Olive,
    Sand,
    Chocolate,
    Charcoal,
    Ice,
    Neon,
}

impl AccentPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Teal => "Teal",
            Self::Ocean => "Océan",
            Self::Ember => "Ember",
            Self::Violet => "Violet",
            Self::Forest => "Forêt",
            Self::Rose => "Rose",
            Self::Slate => "Ardoise",
            Self::Cyan => "Cyan",
            Self::Sky => "Ciel",
            Self::Azure => "Azur",
            Self::Indigo => "Indigo",
            Self::Grape => "Raisin",
            Self::Magenta => "Magenta",
            Self::HotPink => "Rose vif",
            Self::Coral => "Corail",
            Self::Scarlet => "Écarlate",
            Self::Crimson => "Cramoisi",
            Self::Wine => "Vin",
            Self::Peach => "Pêche",
            Self::Amber => "Ambre",
            Self::Gold => "Or",
            Self::Lime => "Citron vert",
            Self::Mint => "Menthe",
            Self::Jade => "Jade",
            Self::Olive => "Olive",
            Self::Sand => "Sable",
            Self::Chocolate => "Chocolat",
            Self::Charcoal => "Charbon",
            Self::Ice => "Glace",
            Self::Neon => "Néon",
        }
    }

    pub fn all() -> &'static [AccentPreset] {
        &[
            Self::Teal,
            Self::Cyan,
            Self::Mint,
            Self::Jade,
            Self::Forest,
            Self::Lime,
            Self::Olive,
            Self::Ocean,
            Self::Sky,
            Self::Azure,
            Self::Indigo,
            Self::Violet,
            Self::Grape,
            Self::Magenta,
            Self::HotPink,
            Self::Rose,
            Self::Coral,
            Self::Scarlet,
            Self::Crimson,
            Self::Wine,
            Self::Ember,
            Self::Peach,
            Self::Amber,
            Self::Gold,
            Self::Sand,
            Self::Chocolate,
            Self::Slate,
            Self::Charcoal,
            Self::Ice,
            Self::Neon,
        ]
    }

    pub fn cycle(self) -> Self {
        let all = Self::all();
        let i = all.iter().position(|a| *a == self).unwrap_or(0);
        all[(i + 1) % all.len()]
    }
}

/// How FluxPlay resolves hostnames for catalog / metadata / art HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsMode {
    /// OS resolver (default).
    #[default]
    System,
    /// Classic DNS (UDP/TCP) to the listed servers.
    Custom,
    /// DNS over HTTPS (RFC 8484).
    Doh,
    /// DNS over TLS (RFC 7858).
    Dot,
}

impl DnsMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Système",
            Self::Custom => "DNS classique",
            Self::Doh => "DNS over HTTPS",
            Self::Dot => "DNS over TLS",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::System => Self::Custom,
            Self::Custom => Self::Doh,
            Self::Doh => Self::Dot,
            Self::Dot => Self::System,
        }
    }
}

/// App-scoped network prefs (HTTP DNS + optional WireGuard profile).
/// Missing fields take the values of `Default` (an old file keeps working).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    pub dns_mode: DnsMode,
    /// Comma/space separated hosts, e.g. `1.1.1.1, 9.9.9.9` or `1.1.1.1:53`.
    pub dns_servers: String,
    /// DoH endpoint, e.g. `https://cloudflare-dns.com/dns-query`.
    #[serde(default = "default_doh_url")]
    pub doh_url: String,
    /// DoT host or `host:853`, e.g. `1.1.1.1` / `dns.google`.
    #[serde(default = "default_dot_server")]
    pub dot_server: String,
    /// Use the imported WireGuard profile for this app (app-scoped SOCKS tunnel).
    #[serde(default)]
    pub wireguard_enabled: bool,
    /// Absolute path to the active `.conf` (copied under the FluxPlay config dir).
    #[serde(default)]
    pub wireguard_profile_path: String,
    /// Display name from the last imported profile.
    #[serde(default)]
    pub wireguard_profile_name: String,
    /// `DNS=` from the WG profile — used only to resolve the peer Endpoint before the tunnel is up.
    /// Never used as the app's day-to-day resolver (that is `dns_mode` / `dns_servers` / DoH / DoT).
    #[serde(default)]
    pub wireguard_bootstrap_dns: String,
}

fn default_doh_url() -> String {
    "https://cloudflare-dns.com/dns-query".into()
}

fn default_dot_server() -> String {
    "1.1.1.1".into()
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            dns_mode: DnsMode::System,
            dns_servers: "1.1.1.1, 9.9.9.9".into(),
            doh_url: default_doh_url(),
            dot_server: default_dot_server(),
            wireguard_enabled: false,
            wireguard_profile_path: String::new(),
            wireguard_profile_name: String::new(),
            wireguard_bootstrap_dns: String::new(),
        }
    }
}

/// Preferred native decode engine (desktop).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerBackendPref {
    #[default]
    Auto,
    Mpv,
    Ffmpeg,
    External,
}

impl PlayerBackendPref {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (libmpv → FFmpeg)",
            Self::Mpv => "libmpv",
            Self::Ffmpeg => "FFmpeg / ffplay",
            Self::External => "Système",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Mpv,
            Self::Mpv => Self::Ffmpeg,
            Self::Ffmpeg => Self::External,
            Self::External => Self::Auto,
        }
    }
}

/// Soft / present resolution ceiling (360p → 4K). Auto = SoC SoftBudget / Surface full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoQualityPref {
    #[default]
    Auto,
    P360,
    P480,
    P720,
    P1080,
    P1440,
    P2160,
}

impl VideoQualityPref {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (SoC)",
            Self::P360 => "360p",
            Self::P480 => "480p",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
            Self::P1440 => "1440p",
            Self::P2160 => "4K / UHD",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::P360 => "360p",
            Self::P480 => "480p",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
            Self::P1440 => "1440p",
            Self::P2160 => "4K",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Auto,
            Self::P360,
            Self::P480,
            Self::P720,
            Self::P1080,
            Self::P1440,
            Self::P2160,
        ]
    }

    /// Max soft-present size when forced (even dims).
    pub fn max_wh(self) -> Option<(u32, u32)> {
        match self {
            Self::Auto => None,
            Self::P360 => Some((640, 360)),
            Self::P480 => Some((854, 480)),
            Self::P720 => Some((1280, 720)),
            Self::P1080 => Some((1920, 1080)),
            Self::P1440 => Some((2560, 1440)),
            Self::P2160 => Some((3840, 2160)),
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::P360,
            Self::P360 => Self::P480,
            Self::P480 => Self::P720,
            Self::P720 => Self::P1080,
            Self::P1080 => Self::P1440,
            Self::P1440 => Self::P2160,
            Self::P2160 => Self::Auto,
        }
    }
}

/// Panel tone profile — LED/LCD vivid vs AMOLED true-black.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayPanelPref {
    #[default]
    Auto,
    LedLcd,
    Amoled,
}

impl DisplayPanelPref {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (détecté)",
            Self::LedLcd => "LED / LCD (vif)",
            Self::Amoled => "AMOLED (noirs profonds)",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::LedLcd,
            Self::LedLcd => Self::Amoled,
            Self::Amoled => Self::Auto,
        }
    }

    /// lavfi `eq=` fragment when a tone curve should run (soft path only).
    pub fn eq_filter(self, oled_hint: bool) -> Option<&'static str> {
        let kind = match self {
            Self::Auto => {
                if oled_hint {
                    Self::Amoled
                } else {
                    return None; // neutral — no forced LED pop
                }
            }
            other => other,
        };
        match kind {
            Self::Auto => None,
            Self::LedLcd => Some("eq=saturation=1.10:contrast=1.06:gamma=1.0"),
            Self::Amoled => Some("eq=gamma=0.92:contrast=1.10:saturation=1.02:brightness=-0.02"),
        }
    }

    /// mpv color properties (−100…100). Safe on MediaCodec Surface (no vf).
    pub fn color_adjust(self, oled_hint: bool, night: bool) -> (i32, i32, i32, i32) {
        let kind = match self {
            Self::Auto if oled_hint => Self::Amoled,
            Self::Auto => Self::LedLcd,
            other => other,
        };
        let (mut b, mut c, mut s, mut g) = match (self, kind) {
            (Self::Auto, Self::LedLcd) => (0, 0, 0, 0),
            (_, Self::LedLcd) => (0, 6, 10, 0),
            (_, Self::Amoled) => (-2, 10, 2, -8),
            _ => (0, 0, 0, 0),
        };
        if night {
            b -= 12;
            s -= 15;
            g -= 12;
            c += 5;
        }
        (
            b.clamp(-100, 100),
            c.clamp(-100, 100),
            s.clamp(-100, 100),
            g.clamp(-100, 100),
        )
    }
}

/// mpv HDR / gamut options applied on desktop and Android.
#[derive(Debug, Clone, Copy)]
pub struct HdrMpvHints {
    pub target_colorspace_hint: bool,
    pub tone_mapping: Option<&'static str>,
    pub target_prim: Option<&'static str>,
    pub target_trc: Option<&'static str>,
    pub hdr_compute_peak: bool,
}

/// Window / Surface color mode preference (Android COLOR_MODE_* + tonemap).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdrPref {
    #[default]
    Auto,
    Off,
    WideGamut,
    Hdr,
    HdrPlus,
}

impl HdrPref {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "HDR Auto",
            Self::Off => "SDR forcé",
            Self::WideGamut => "Wide color (P3)",
            Self::Hdr => "HDR10 / HLG",
            Self::HdrPlus => "HDR10+ / Dolby Vision",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Off,
            Self::Off => Self::WideGamut,
            Self::WideGamut => Self::Hdr,
            Self::Hdr => Self::HdrPlus,
            Self::HdrPlus => Self::Auto,
        }
    }

    /// mpv color-management hints (desktop VO + Android fallback).
    pub fn mpv_color_hints(self, tonemap_hdr: bool) -> HdrMpvHints {
        match self {
            Self::Off => HdrMpvHints {
                target_colorspace_hint: false,
                tone_mapping: Some(if tonemap_hdr { "hable" } else { "clip" }),
                target_prim: Some("bt.709"),
                target_trc: Some("bt.1886"),
                hdr_compute_peak: false,
            },
            Self::WideGamut => HdrMpvHints {
                target_colorspace_hint: true,
                tone_mapping: None,
                target_prim: Some("display-p3"),
                target_trc: None,
                hdr_compute_peak: true,
            },
            Self::Hdr | Self::HdrPlus => HdrMpvHints {
                // Soft/iced canvas is SDR — keep PQ in the bitstream, map to display.
                target_colorspace_hint: true,
                tone_mapping: Some(if tonemap_hdr { "hable" } else { "clip" }),
                target_prim: Some("bt.2020"),
                target_trc: Some("bt.1886"),
                hdr_compute_peak: true,
            },
            Self::Auto => HdrMpvHints {
                target_colorspace_hint: true,
                tone_mapping: if tonemap_hdr { Some("hable") } else { None },
                target_prim: None,
                target_trc: None,
                hdr_compute_peak: true,
            },
        }
    }

    /// JNI mode string for [`setDisplayColorMode`].
    pub fn android_color_mode(self, panel_hdr: bool, has_hdr_plus: bool) -> &'static str {
        match self {
            Self::Off => "default",
            Self::WideGamut => "wide",
            Self::Hdr => "hdr",
            Self::HdrPlus => {
                if has_hdr_plus || panel_hdr {
                    "hdr"
                } else {
                    "wide"
                }
            }
            Self::Auto => {
                if panel_hdr {
                    "hdr"
                } else {
                    "wide"
                }
            }
        }
    }
}

/// Android present path preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AndroidPresentPref {
    #[default]
    Auto,
    Surface,
    Soft,
    GpuEgl,
}

impl AndroidPresentPref {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Présent Auto",
            Self::Surface => "Surface MediaCodec",
            Self::Soft => "Soft RGBA",
            Self::GpuEgl => "GPU / EGL",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Surface,
            Self::Surface => Self::Soft,
            Self::Soft => Self::GpuEgl,
            Self::GpuEgl => Self::Auto,
        }
    }

    pub fn env_override(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Surface => Some("surface"),
            Self::Soft => Some("soft"),
            Self::GpuEgl => Some("gpu"),
        }
    }
}

/// Default image prefs applied at each play (also editable live in the player).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AspectPref {
    #[default]
    Auto,
    R16x9,
    R4x3,
    R235,
}

impl AspectPref {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Format auto",
            Self::R16x9 => "16:9",
            Self::R4x3 => "4:3",
            Self::R235 => "2.35:1",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::R16x9,
            Self::R16x9 => Self::R4x3,
            Self::R4x3 => Self::R235,
            Self::R235 => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeinterlacePref {
    #[default]
    Off,
    On,
    Auto,
}

impl DeinterlacePref {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Désentrelacement off",
            Self::On => "Désentrelacement ON",
            Self::Auto => "Désentrelacement auto",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::On,
            Self::On => Self::Auto,
            Self::Auto => Self::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpscalePref {
    #[default]
    Auto,
    Bilinear,
    Lanczos,
    EwaLanczos,
    Nearest,
}

impl UpscalePref {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Upscale auto",
            Self::Bilinear => "Bilinéaire",
            Self::Lanczos => "Lanczos",
            Self::EwaLanczos => "EWA Lanczos (HQ)",
            Self::Nearest => "Nearest",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Bilinear,
            Self::Bilinear => Self::Lanczos,
            Self::Lanczos => Self::EwaLanczos,
            Self::EwaLanczos => Self::Nearest,
            Self::Nearest => Self::Auto,
        }
    }
}

/// User FPS ceiling for GUI timers / soft video present.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FpsCapPref {
    /// Derive from monitor Hz + GPU tier (+ content FPS for video).
    #[default]
    Auto,
    Hz30,
    Hz60,
    Hz90,
    Hz120,
    Hz144,
    Hz165,
    Hz240,
}

impl FpsCapPref {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Hz30 => "30",
            Self::Hz60 => "60",
            Self::Hz90 => "90",
            Self::Hz120 => "120",
            Self::Hz144 => "144",
            Self::Hz165 => "165",
            Self::Hz240 => "240",
        }
    }

    pub fn fixed_hz(self) -> Option<u32> {
        match self {
            Self::Auto => None,
            Self::Hz30 => Some(30),
            Self::Hz60 => Some(60),
            Self::Hz90 => Some(90),
            Self::Hz120 => Some(120),
            Self::Hz144 => Some(144),
            Self::Hz165 => Some(165),
            Self::Hz240 => Some(240),
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Hz30,
            Self::Hz30 => Self::Hz60,
            Self::Hz60 => Self::Hz90,
            Self::Hz90 => Self::Hz120,
            Self::Hz120 => Self::Hz144,
            Self::Hz144 => Self::Hz165,
            Self::Hz165 => Self::Hz240,
            Self::Hz240 => Self::Auto,
        }
    }
}

/// GPU class used only as a soft-budget hint (not a hard FPS oracle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuTier {
    #[default]
    Unknown,
    Integrated,
    Discrete,
}

impl GpuTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "inconnu",
            Self::Integrated => "intégré",
            Self::Discrete => "dédié",
        }
    }
}

/// Scoped favorite identity: a channel id *and* the profile it belongs to.
/// Channel ids collide across panels (same numeric id, other titles), so a
/// bare id is ambiguous once several profiles are enabled.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FavoriteRef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<Uuid>,
}

/// One favorite.
///
/// Serde `untagged` (tried in order, content buffered — serde 1.0.229
/// `enum_untagged`): a scoped favorite is the JSON object
/// `{"id": "...", "source_id": "..."}`, a legacy one the bare string
/// `"..."` written by older versions. Old `settings.json` / `favorites.json`
/// files (plain string arrays) therefore still deserialize, and legacy
/// entries keep matching by id alone on every profile, exactly as before.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FavoriteId {
    Scoped(FavoriteRef),
    Legacy(String),
}

impl FavoriteId {
    pub fn scoped(id: impl Into<String>, source_id: Option<Uuid>) -> Self {
        Self::Scoped(FavoriteRef {
            id: id.into(),
            source_id,
        })
    }

    pub fn legacy(id: impl Into<String>) -> Self {
        Self::Legacy(id.into())
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Scoped(r) => &r.id,
            Self::Legacy(s) => s,
        }
    }

    /// Owning profile for a scoped favorite; `None` for legacy entries
    /// (and for a scoped entry recorded without a known profile).
    pub fn source_id(&self) -> Option<Uuid> {
        match self {
            Self::Scoped(r) => r.source_id,
            Self::Legacy(_) => None,
        }
    }

    /// True when this entry marks channel `id` of profile `source`.
    /// Legacy (or profile-less scoped) entries match by id alone — the
    /// pre-scoping behaviour, kept so old favorites keep showing.
    pub fn matches(&self, id: &str, source: Option<Uuid>) -> bool {
        if self.id() != id {
            return false;
        }
        match self.source_id() {
            Some(s) => source == Some(s),
            None => true,
        }
    }

    /// Rewrite the owning profile (profile import assigns a fresh UUID).
    pub fn remap_source(&mut self, old: Uuid, new: Uuid) {
        if let Self::Scoped(r) = self {
            if r.source_id == Some(old) {
                r.source_id = Some(new);
            }
        }
    }
}

/// Missing fields take the values of `Default`: one absent key must not reset
/// the whole settings block (and the favorites with it).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: ThemeMode,
    #[serde(default)]
    pub accent: AccentPreset,
    /// Free color from the gradient picker. When set, it replaces `accent`.
    #[serde(default)]
    pub custom_accent: Option<[u8; 3]>,
    /// Text color. `None` keeps the theme default.
    #[serde(default)]
    pub custom_ink: Option<[u8; 3]>,
    pub last_source_id: Option<Uuid>,
    pub volume: f32,
    pub remember_position: bool,
    #[serde(default)]
    pub player_backend: PlayerBackendPref,
    /// System player for the "Système" backend (`""` = OS default / best installed).
    #[serde(default)]
    pub external_player: String,
    #[serde(default = "default_true")]
    pub hwdec: bool,
    #[serde(default = "default_cache_ms")]
    pub cache_ms: u32,
    #[serde(default = "default_demux_secs")]
    pub demux_secs: f32,
    #[serde(default)]
    pub low_latency: bool,
    /// After ~75% of a series episode, prefetch the next episode to disk.
    #[serde(default = "default_true")]
    pub prefetch_next_episode: bool,
    /// Jump past the opening and the end credits without asking.
    #[serde(default)]
    pub skip_credits_auto: bool,
    /// Cap for GUI periodic work (chrome autohide, prefetch pacing).
    #[serde(default)]
    pub fps_gui: FpsCapPref,
    /// Cap for embedded video present (PlayerTick soft-frame pulls).
    #[serde(default)]
    pub fps_video: FpsCapPref,
    /// Soft/Surface resolution ceiling (360p → 4K).
    #[serde(default)]
    pub video_quality: VideoQualityPref,
    /// LED/LCD vs AMOLED tone curve.
    #[serde(default)]
    pub display_panel: DisplayPanelPref,
    /// SDR / wide gamut / HDR / HDR+.
    #[serde(default)]
    pub hdr_mode: HdrPref,
    /// Android present path (ignored on desktop).
    #[serde(default)]
    pub android_present: AndroidPresentPref,
    /// Default image aspect for new playback.
    #[serde(default)]
    pub aspect: AspectPref,
    #[serde(default)]
    pub deinterlace: DeinterlacePref,
    #[serde(default)]
    pub upscale: UpscalePref,
    /// Soft night eq (gamma/sat) as default.
    #[serde(default)]
    pub night_mode: bool,
    /// Soft tonemap for HDR→SDR on soft present.
    #[serde(default = "default_true")]
    pub tonemap_hdr: bool,
    #[serde(default)]
    pub favorites: Vec<FavoriteId>,
    #[serde(default)]
    pub recent: Vec<RecentChannel>,
    /// OMDb API key (IMDb gateway). Env `OMDB_API_KEY` overrides when set.
    #[serde(default)]
    pub omdb_api_key: String,
    /// TMDB read-access token or v3 key. Env `TMDB_API_KEY` overrides when set.
    #[serde(default)]
    pub tmdb_api_key: String,
    /// The first-launch question was answered. Stays quiet after that.
    #[serde(default)]
    pub tmdb_prompt_done: bool,
    /// DNS / WireGuard prefs for app HTTP (catalog, art, metadata).
    #[serde(default)]
    pub network: NetworkSettings,
    /// One GPU for decode and display. Empty = the GPU wired to the screen.
    #[serde(default)]
    pub gpu_choice: String,
    /// Root folder for film / episode downloads. Empty = platform default
    /// (`~/Téléchargements/FluxPlay` on desktop).
    #[serde(default)]
    pub download_dir: String,
    /// Viewer language (ISO 639-1, e.g. `fr`). Empty = no preference:
    /// synopses stay as fetched and the catalog keeps the portal order.
    #[serde(default)]
    pub pref_lang: String,
    /// Translate synopses / genres into `pref_lang` (Google Translate, no key).
    #[serde(default = "default_true")]
    pub translate_meta: bool,
    /// Hide live channels, films and series not available in `pref_lang`.
    #[serde(default)]
    pub only_pref_lang: bool,
    /// Hide films and series rated at or below this age (`0` = tout public).
    /// `None` keeps the younger titles.
    #[serde(default)]
    pub hide_age_under: Option<u8>,
    /// Hide films and series rated at or above this age (`18` = adults only).
    /// `None` keeps the older titles.
    #[serde(default)]
    pub hide_age_over: Option<u8>,
    /// Resume positions for films and episodes. Not one row per play.
    #[serde(default)]
    pub watch: Vec<WatchPoint>,
    /// Series the viewer asked to be told about when a new episode appears.
    #[serde(default)]
    pub episode_alerts: Vec<EpisodeAlert>,
}

/// A series already on air, watched for a new episode.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodeAlert {
    pub series_id: String,
    pub name: String,
    pub episodes: u32,
}

fn default_true() -> bool {
    true
}
fn default_cache_ms() -> u32 {
    4000
}
fn default_demux_secs() -> f32 {
    8.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentChannel {
    pub channel_id: String,
    pub name: String,
    pub stream_url: String,
    pub played_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Live TV is not kept. Older saves omit this and default to live.
    #[serde(default)]
    pub kind: ContentKind,
    /// Poster saved with the play, so history can show the same art as the catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// Series history: which episode this entry resumes (`S02E04`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Playback position for one film or episode, keyed by its catalog URL.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchPoint {
    pub url: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    /// Unix seconds. Newest watch wins when several episodes of a series were played.
    #[serde(default)]
    pub at: i64,
}

/// `Show — Episode title` and `Show` are the same series in history.
pub fn series_history_key(name: &str) -> String {
    let head = name.split(" — ").next().unwrap_or(name);
    let head = head.split(" – ").next().unwrap_or(head);
    head.trim().to_lowercase()
}

impl RecentChannel {
    /// Films and series only. A save from before `kind` existed still counts
    /// when the group was the VOD / series marker.
    pub fn is_media(&self) -> bool {
        match self.kind {
            ContentKind::Vod | ContentKind::Series => true,
            ContentKind::Live => matches!(self.group.as_deref(), Some("VOD") | Some("Séries")),
        }
    }

    pub fn media_kind(&self) -> ContentKind {
        match self.kind {
            ContentKind::Live if self.group.as_deref() == Some("Séries") => ContentKind::Series,
            ContentKind::Live if self.group.as_deref() == Some("VOD") => ContentKind::Vod,
            other => other,
        }
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            accent: AccentPreset::Teal,
            custom_accent: None,
            custom_ink: None,
            last_source_id: None,
            volume: 0.85,
            remember_position: true,
            player_backend: PlayerBackendPref::Auto,
            external_player: String::new(),
            hwdec: true,
            cache_ms: 4000,
            demux_secs: 8.0,
            low_latency: false,
            prefetch_next_episode: true,
            skip_credits_auto: false,
            fps_gui: FpsCapPref::Auto,
            fps_video: FpsCapPref::Auto,
            video_quality: VideoQualityPref::Auto,
            display_panel: DisplayPanelPref::Auto,
            hdr_mode: HdrPref::Auto,
            android_present: AndroidPresentPref::Auto,
            aspect: AspectPref::Auto,
            deinterlace: DeinterlacePref::Off,
            upscale: UpscalePref::Auto,
            night_mode: false,
            tonemap_hdr: true,
            favorites: Vec::new(),
            recent: Vec::new(),
            omdb_api_key: String::new(),
            tmdb_api_key: String::new(),
            tmdb_prompt_done: false,
            network: NetworkSettings::default(),
            gpu_choice: String::new(),
            download_dir: String::new(),
            pref_lang: String::new(),
            translate_meta: true,
            only_pref_lang: false,
            hide_age_under: None,
            hide_age_over: None,
            watch: Vec::new(),
            episode_alerts: Vec::new(),
        }
    }
}

impl AppSettings {
    /// Toggle the favorite for channel `channel_id` *of profile*
    /// `source_id`. New entries are written scoped to that profile (a
    /// known profile is required — without one the legacy bare-id form is
    /// kept). Toggling a channel shown as favorite removes the entry that
    /// made it match (legacy entry included); toggling the same id on
    /// another profile adds a distinct scoped entry.
    pub fn toggle_favorite(&mut self, channel_id: &str, source_id: Option<Uuid>) {
        if let Some(i) = self
            .favorites
            .iter()
            .position(|f| f.matches(channel_id, source_id))
        {
            self.favorites.remove(i);
            debug!(%channel_id, ?source_id, favorite = false, "toggle_favorite");
        } else {
            let fav = match source_id {
                Some(s) => FavoriteId::scoped(channel_id, Some(s)),
                None => FavoriteId::legacy(channel_id),
            };
            self.favorites.push(fav);
            debug!(%channel_id, ?source_id, favorite = true, "toggle_favorite");
        }
    }

    pub fn is_favorite(&self, channel_id: &str, source_id: Option<Uuid>) -> bool {
        self.favorites
            .iter()
            .any(|f| f.matches(channel_id, source_id))
    }

    pub fn watch_get(&self, url: &str) -> Option<&WatchPoint> {
        self.watch.iter().find(|w| w.url == url)
    }

    /// Fraction watched, when we know the length. `None` if it was only opened.
    pub fn watch_ratio(&self, url: &str) -> Option<f32> {
        let w = self.watch_get(url)?;
        if w.position_secs < 8.0 || w.duration_secs <= 20.0 {
            return None;
        }
        Some((w.position_secs / w.duration_secs).clamp(0.0, 1.0) as f32)
    }

    pub fn note_watch(&mut self, url: &str, position: f64, duration: f64) {
        if url.is_empty() || position < 8.0 {
            return;
        }
        let at = Utc::now().timestamp();
        if let Some(w) = self.watch.iter_mut().find(|w| w.url == url) {
            w.position_secs = position;
            if duration > 1.0 {
                w.duration_secs = duration;
            }
            w.at = at;
        } else {
            self.watch.push(WatchPoint {
                url: url.to_string(),
                position_secs: position,
                duration_secs: duration.max(0.0),
                at,
            });
        }
        if self.watch.len() > 400 {
            self.watch.sort_by_key(|w| w.at);
            let drop_n = self.watch.len() - 400;
            self.watch.drain(0..drop_n);
        }
    }

    /// One history row per series. Older builds stored one row per episode.
    pub fn fold_series_history(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.recent.retain(|r| {
            if r.media_kind() != ContentKind::Series {
                return true;
            }
            seen.insert(series_history_key(&r.name))
        });
    }

    /// Replace every episode row of this series with a single resume entry.
    pub fn push_series_recent(
        &mut self,
        series_id: &str,
        series_name: &str,
        episode_url: &str,
        poster: Option<String>,
        note: Option<String>,
    ) {
        let key = series_history_key(series_name);
        self.recent.retain(|r| {
            if r.media_kind() != ContentKind::Series {
                return true;
            }
            r.channel_id != series_id && series_history_key(&r.name) != key
        });
        self.recent.insert(
            0,
            RecentChannel {
                channel_id: series_id.to_string(),
                name: series_name.to_string(),
                stream_url: episode_url.to_string(),
                played_at: Utc::now(),
                group: Some("Séries".into()),
                kind: ContentKind::Series,
                logo: poster,
                note,
            },
        );
        let mut kept = 0usize;
        self.recent.retain(|r| {
            if r.media_kind() != ContentKind::Series {
                return true;
            }
            kept += 1;
            kept <= 40
        });
    }

    pub fn push_recent(&mut self, ch: &Channel) {
        if ch.kind == ContentKind::Live {
            return;
        }
        trace!(channel_id = %ch.id, name = %ch.name, kind = ?ch.kind, "push_recent");
        self.recent
            .retain(|r| r.is_media() && r.channel_id != ch.id && r.stream_url != ch.stream_url);
        self.recent.insert(
            0,
            RecentChannel {
                channel_id: ch.id.clone(),
                name: ch.name.clone(),
                stream_url: ch.stream_url.clone(),
                played_at: Utc::now(),
                group: ch.group.clone(),
                kind: ch.kind,
                logo: ch.logo.clone().or_else(|| ch.tvg_logo.clone()),
                note: None,
            },
        );
        // Keep films and series apart so one kind does not erase the other.
        let mut kept = 0usize;
        self.recent.retain(|r| {
            if r.media_kind() != ch.kind {
                return true;
            }
            kept += 1;
            kept <= 40
        });
    }

    pub fn clear_recent_kind(&mut self, kind: ContentKind) {
        self.recent.retain(|r| r.media_kind() != kind);
    }

    pub fn remove_recent(&mut self, key: &str) {
        if key.is_empty() {
            return;
        }
        self.recent
            .retain(|r| r.stream_url != key && r.channel_id != key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_without_source_id_still_deserializes() {
        // Payload written before `Category` knew its profile.
        let old = r#"{"id":"42","name":"Films FR","content":"vod"}"#;
        let cat: Category = serde_json::from_str(old).unwrap();
        assert_eq!(cat.id, "42");
        assert_eq!(cat.source_id, None);
        assert_eq!(cat.browse_key(), "42");
        // ... and inside a whole bundle payload.
        let bundle: PlaylistBundle =
            serde_json::from_str(r#"{"channels":[],"categories":[{"id":"7","name":"Sport","content":"live"}],"vod":[],"series":[],"epg":[]}"#)
                .unwrap();
        assert_eq!(bundle.categories[0].source_id, None);
        assert_eq!(bundle.categories[0].browse_key(), "Sport");
    }

    #[test]
    fn category_selection_scopes_by_profile() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let sel = CategorySelection::new(Some(a), "42");
        assert!(sel.matches(Some(a), Some("42")));
        assert!(!sel.matches(Some(b), Some("42")));
        assert!(!sel.matches(None, Some("42")));
        // Legacy unscoped selection matches the key on any profile.
        let unscoped = CategorySelection::new(None, "42");
        assert!(unscoped.matches(Some(b), Some("42")));
        assert!(unscoped.matches(None, Some("42")));
        // Round-trip keeps the profile.
        let raw = serde_json::to_string(&sel).unwrap();
        assert_eq!(
            serde_json::from_str::<CategorySelection>(&raw).unwrap(),
            sel
        );
    }

    #[test]
    fn same_category_id_on_two_profiles_stays_distinct() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let cats = [
            Category {
                id: "42".into(),
                name: "Films A".into(),
                content: ContentKind::Vod,
                source_id: Some(a),
            },
            Category {
                id: "42".into(),
                name: "Films B".into(),
                content: ContentKind::Vod,
                source_id: Some(b),
            },
        ];
        assert_ne!(cats[0].selection(), cats[1].selection());
        assert!(cats[0].selection().matches(Some(a), Some("42")));
        assert!(!cats[0].selection().matches(Some(b), Some("42")));
    }

    #[test]
    fn legacy_favorites_still_read_and_match_by_id_alone() {
        // `settings.json` / `favorites.json` written before scoping.
        let favs: Vec<FavoriteId> = serde_json::from_str(r#"["tf1.fr","123"]"#).unwrap();
        assert_eq!(
            favs,
            vec![FavoriteId::legacy("tf1.fr"), FavoriteId::legacy("123")]
        );
        let settings = AppSettings {
            favorites: favs,
            ..Default::default()
        };
        let a = Uuid::new_v4();
        assert!(settings.is_favorite("123", Some(a)));
        assert!(settings.is_favorite("123", None));
        assert!(!settings.is_favorite("999", Some(a)));
    }

    #[test]
    fn scoped_favorite_round_trips_and_stays_on_its_profile() {
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let fav = FavoriteId::scoped("123", Some(a));
        let raw = serde_json::to_string(&fav).unwrap();
        assert!(raw.contains("\"source_id\""), "{raw}");
        assert_eq!(serde_json::from_str::<FavoriteId>(&raw).unwrap(), fav);

        let mut settings = AppSettings::default();
        settings.toggle_favorite("123", Some(a));
        assert!(settings.is_favorite("123", Some(a)));
        // Same bare id on another panel is a different channel.
        assert!(!settings.is_favorite("123", Some(b)));
        assert!(!settings.is_favorite("123", None));
        // Toggling the other panel adds its own scoped entry…
        settings.toggle_favorite("123", Some(b));
        assert!(settings.is_favorite("123", Some(a)));
        assert!(settings.is_favorite("123", Some(b)));
        assert_eq!(settings.favorites.len(), 2);
        // …and toggling the first one off leaves the second untouched.
        settings.toggle_favorite("123", Some(a));
        assert!(!settings.is_favorite("123", Some(a)));
        assert!(settings.is_favorite("123", Some(b)));
    }

    #[test]
    fn toggling_a_legacy_favorite_removes_it() {
        let a = Uuid::new_v4();
        let mut settings = AppSettings {
            favorites: vec![FavoriteId::legacy("123")],
            ..Default::default()
        };
        settings.toggle_favorite("123", Some(a));
        assert!(settings.favorites.is_empty());
        // Without a known profile, new entries keep the legacy bare form.
        settings.toggle_favorite("tf1.fr", None);
        assert_eq!(settings.favorites, vec![FavoriteId::legacy("tf1.fr")]);
    }

    #[test]
    fn favorite_remap_follows_profile_import() {
        let old = Uuid::new_v4();
        let new = Uuid::new_v4();
        let mut fav = FavoriteId::scoped("123", Some(old));
        fav.remap_source(old, new);
        assert_eq!(fav, FavoriteId::scoped("123", Some(new)));
        let mut legacy = FavoriteId::legacy("123");
        legacy.remap_source(old, new);
        assert_eq!(legacy, FavoriteId::legacy("123"));
    }
}
