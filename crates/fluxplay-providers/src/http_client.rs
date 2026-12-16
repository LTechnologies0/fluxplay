//! Shared reqwest clients with optional custom DNS (UDP / DoH / DoT).
//!
//! When the app-scoped WireGuard proxy is active, traffic uses `socks5h://`:
//! hostnames are resolved by the proxy inside the tunnel (see fluxplay `wg_proxy`),
//! so no local resolver is attached. While WireGuard is enabled but not up yet,
//! requests are pointed at a dead proxy instead of leaking to the clearnet.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use fluxplay_core::{DnsMode, NetworkSettings};
use hickory_resolver::config::{
    NameServerConfig, NameServerConfigGroup, ResolverConfig, ResolverOpts,
};
use hickory_resolver::name_server::TokioConnectionProvider;
use hickory_resolver::proto::xfer::Protocol;
use hickory_resolver::TokioResolver;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use tracing::{debug, info, warn};

use crate::{ProviderError, Result};

static NET: OnceLock<Mutex<NetworkSettings>> = OnceLock::new();
static PORTAL: OnceLock<Mutex<Option<reqwest::Client>>> = OnceLock::new();
static GENERIC: OnceLock<Mutex<HashMap<String, reqwest::Client>>> = OnceLock::new();
static SOCKS: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn net_lock() -> &'static Mutex<NetworkSettings> {
    NET.get_or_init(|| Mutex::new(NetworkSettings::default()))
}

fn portal_lock() -> &'static Mutex<Option<reqwest::Client>> {
    PORTAL.get_or_init(|| Mutex::new(None))
}

fn generic_lock() -> &'static Mutex<HashMap<String, reqwest::Client>> {
    GENERIC.get_or_init(|| Mutex::new(HashMap::new()))
}

fn socks_lock() -> &'static Mutex<Option<String>> {
    SOCKS.get_or_init(|| Mutex::new(None))
}

/// Point HTTP clients at the app-scoped WireGuard SOCKS proxy (`socks5://…`).
pub fn set_socks_proxy(url: Option<String>) {
    if let Ok(mut g) = socks_lock().lock() {
        *g = url;
    }
    // Force rebuild so the next request uses / drops the proxy.
    if let Ok(mut g) = portal_lock().lock() {
        *g = None;
    }
    if let Ok(mut g) = generic_lock().lock() {
        g.clear();
    }
}

pub fn socks_proxy() -> Option<String> {
    socks_lock().lock().ok().and_then(|g| g.clone())
}

/// Discard port: connections are refused, so nothing leaves the machine.
const DEAD_PROXY: &str = "socks5h://127.0.0.1:9";

/// Proxy every app request must use: the tunnel, or a dead end while it is
/// enabled but not established (fail closed).
pub fn required_proxy() -> Option<String> {
    socks_proxy().or_else(|| {
        current_network_settings()
            .wireguard_enabled
            .then(|| DEAD_PROXY.to_string())
    })
}

/// Apply DNS / network prefs and drop cached HTTP clients (next call rebuilds).
pub fn apply_network_settings(settings: &NetworkSettings) {
    if let Ok(mut g) = net_lock().lock() {
        *g = settings.clone();
    }
    if let Ok(mut g) = portal_lock().lock() {
        *g = None;
    }
    if let Ok(mut g) = generic_lock().lock() {
        g.clear();
    }
    info!(
        dns = settings.dns_mode.label(),
        wg = settings.wireguard_enabled,
        tunnel = socks_proxy().is_some(),
        "network settings applied (HTTP clients reset)"
    );
}

pub fn current_network_settings() -> NetworkSettings {
    net_lock()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

/// Portal / Xtream client (Smarters UA, no env proxy).
pub fn shared_http() -> Result<reqwest::Client> {
    let mut slot = portal_lock()
        .lock()
        .map_err(|_| ProviderError::Message("http client lock poisoned".into()))?;
    if let Some(c) = slot.as_ref() {
        return Ok(c.clone());
    }
    let net = current_network_settings();
    let client = build_client(
        crate::xtream::SMARTERS_UA,
        Duration::from_secs(120),
        Duration::from_secs(20),
        true,
        true,
        &net,
    )?;
    debug!("shared portal HTTP client initialized");
    *slot = Some(client.clone());
    Ok(client)
}

/// Generic app HTTP (images / metadata) — same DNS prefs, shorter timeouts.
/// One cached client per User-Agent (some CDNs gate art/metadata on the UA).
/// `no_gzip` désactive le codage gzip : requis par les clients de plage
/// (téléchargement resumable, cache vidéo head-first) car on ne peut pas
/// faire de requête `Range` sur un corps déjà compressé.
pub fn app_http(user_agent: &str, timeout_secs: u64, no_gzip: bool) -> Result<reqwest::Client> {
    let timeout = timeout_secs.max(14);
    let key = format!("{user_agent}\u{0}{timeout}\u{0}{no_gzip}");
    let mut cache = generic_lock()
        .lock()
        .map_err(|_| ProviderError::Message("http client lock poisoned".into()))?;
    if let Some(c) = cache.get(&key) {
        return Ok(c.clone());
    }
    let net = current_network_settings();
    let client = build_client(
        user_agent,
        Duration::from_secs(timeout),
        Duration::from_secs(8),
        true,
        !no_gzip,
        &net,
    )?;
    debug!(ua = %user_agent, timeout_secs = timeout, no_gzip, "app HTTP client initialized");
    cache.insert(key, client.clone());
    Ok(client)
}

pub fn build_client(
    user_agent: &str,
    timeout: Duration,
    connect_timeout: Duration,
    no_proxy: bool,
    gzip: bool,
    net: &NetworkSettings,
) -> Result<reqwest::Client> {
    let mut b = reqwest::Client::builder()
        .user_agent(user_agent)
        .timeout(timeout)
        .connect_timeout(connect_timeout)
        .redirect(reqwest::redirect::Policy::limited(8))
        // A redirect must not forward `?username=&password=` to the next host as Referer.
        .referer(false)
        .pool_max_idle_per_host(4);

    if gzip {
        b = b.gzip(true);
    } else {
        // Les requêtes Range (téléchargement resumable, cache vidéo head-first)
        // ne supportent pas un corps déjà compressé : désactivez explicitement
        // le gzip (reqwest l'active par défaut en 0.12).
        b = b.gzip(false);
    }

    let socks = required_proxy();

    // App-scoped WireGuard proxy takes priority over "no env proxy".
    if let Some(ref socks) = socks {
        let proxy = reqwest::Proxy::all(socks)
            .map_err(|e| ProviderError::Message(format!("tunnel proxy URL: {e}")))?;
        b = b.proxy(proxy);
        debug!("HTTP client routed via WireGuard proxy (tunnel DNS)");
    } else {
        if no_proxy {
            // Portals / CDNs often reject Tor exit IPs — never inherit HTTP(S)_PROXY.
            b = b.no_proxy();
        }
        if let Some(resolver) = build_dns_resolver(net) {
            b = b.dns_resolver(resolver);
            debug!(mode = net.dns_mode.label(), "custom DNS resolver attached");
        }
    }

    b.build()
        .map_err(|e| ProviderError::Message(format!("http client build failed: {e}")))
}

struct HickoryResolve {
    resolver: Arc<TokioResolver>,
}

impl Resolve for HickoryResolve {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().trim_end_matches('.').to_string();
        let resolver = Arc::clone(&self.resolver);
        Box::pin(async move {
            let lookup = resolver.lookup_ip(host).await.map_err(|e| {
                std::io::Error::other(e.to_string())
            })?;
            let addrs: Addrs = Box::new(lookup.into_iter().map(|ip| SocketAddr::new(ip, 0)));
            Ok(addrs)
        })
    }
}

fn build_dns_resolver(net: &NetworkSettings) -> Option<Arc<HickoryResolve>> {
    if matches!(net.dns_mode, DnsMode::System) {
        return None;
    }
    let config = match resolver_config(net) {
        Some(c) => c,
        None => {
            warn!(
                mode = net.dns_mode.label(),
                "DNS config incomplete — falling back to system"
            );
            return None;
        }
    };
    let mut opts = ResolverOpts::default();
    opts.timeout = Duration::from_secs(5);
    opts.attempts = 2;
    let resolver = TokioResolver::builder_with_config(config, TokioConnectionProvider::default())
        .with_options(opts)
        .build();
    Some(Arc::new(HickoryResolve {
        resolver: Arc::new(resolver),
    }))
}

fn resolver_config(net: &NetworkSettings) -> Option<ResolverConfig> {
    match net.dns_mode {
        DnsMode::System => None,
        DnsMode::Custom => {
            let group = custom_servers(&net.dns_servers)?;
            Some(ResolverConfig::from_parts(None, vec![], group))
        }
        DnsMode::Doh => Some(doh_config(&net.doh_url)),
        DnsMode::Dot => Some(dot_config(&net.dot_server)),
    }
}

fn parse_server_tokens(raw: &str) -> Vec<String> {
    raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn custom_servers(raw: &str) -> Option<NameServerConfigGroup> {
    // Each token keeps its own port (`1.1.1.1:5353, 9.9.9.9`): building the
    // group per-IP mirrors `from_ips_clear` (one UDP + one TCP config per IP).
    let mut configs: Vec<NameServerConfig> = Vec::new();
    for token in parse_server_tokens(raw) {
        let (host, port) = split_host_port(&token, 53);
        let Ok(ip) = host.parse::<IpAddr>() else {
            warn!(server = %token, "skip non-IP DNS server (use DoH/DoT for hostnames)");
            continue;
        };
        for protocol in [Protocol::Udp, Protocol::Tcp] {
            configs.push(NameServerConfig {
                socket_addr: SocketAddr::new(ip, port),
                protocol,
                tls_dns_name: None,
                http_endpoint: None,
                trust_negative_responses: true,
                bind_addr: None,
            });
        }
    }
    if configs.is_empty() {
        None
    } else {
        Some(NameServerConfigGroup::from(configs))
    }
}

/// Resolve a DoH/DoT hostname to IPs for the `socket_addr` hickory needs.
/// Called only while building a (cached) HTTP client, never per request;
/// the OS resolver is the bootstrap (same chicken-and-egg answer hickory's
/// own presets dodge by hard-coding IPs).
fn resolve_host_ips(host: &str, port: u16) -> Vec<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return vec![ip];
    }
    use std::net::ToSocketAddrs;
    match (host, port).to_socket_addrs() {
        Ok(addrs) => {
            let mut ips: Vec<IpAddr> = Vec::new();
            for addr in addrs {
                if !ips.contains(&addr.ip()) && ips.len() < 4 {
                    ips.push(addr.ip());
                }
            }
            ips
        }
        Err(e) => {
            warn!(%host, error = %e, "custom encrypted-DNS host does not resolve — preset fallback");
            Vec::new()
        }
    }
}

fn split_host_port(token: &str, default_port: u16) -> (&str, u16) {
    if let Some((h, p)) = token.rsplit_once(':') {
        // Avoid treating IPv6 as host:port unless bracketed.
        if h.contains(':') && !token.starts_with('[') {
            return (token, default_port);
        }
        if let Ok(port) = p.parse::<u16>() {
            return (h.trim_matches(['[', ']']), port);
        }
    }
    (token.trim_matches(['[', ']']), default_port)
}

/// DoH group for `url`: known providers keep their hard-coded-IP presets
/// (hickory `*_https()`), any other endpoint is honoured as written —
/// host (IP or resolved), port and path — instead of silently becoming
/// Cloudflare. `None` only when the URL cannot be parsed/resolved.
fn doh_group(raw_url: &str) -> Option<NameServerConfigGroup> {
    let u = raw_url.trim().to_ascii_lowercase();
    if u.contains("cloudflare") || u.contains("1.1.1.1") || u.contains("mozilla") {
        return Some(NameServerConfigGroup::cloudflare_https());
    }
    if u.contains("dns.google") || u.contains("8.8.8.8") || u.contains("google") {
        return Some(NameServerConfigGroup::google_https());
    }
    if u.contains("quad9") || u.contains("9.9.9.9") {
        return Some(NameServerConfigGroup::quad9_https());
    }
    let with_scheme = if u.contains("://") {
        u.clone()
    } else {
        format!("https://{u}")
    };
    let parsed = url::Url::parse(&with_scheme).ok()?;
    let host = parsed.host_str()?.trim_end_matches('.').to_string();
    let port = parsed.port_or_known_default()?;
    let ips = resolve_host_ips(&host, port);
    if ips.is_empty() {
        return None;
    }
    // hickory defaults a missing endpoint to `/dns-query` (connection_provider.rs).
    let path = parsed.path();
    let http_endpoint = (!path.is_empty() && path != "/").then(|| path.to_string());
    let configs: Vec<NameServerConfig> = ips
        .into_iter()
        .map(|ip| NameServerConfig {
            socket_addr: SocketAddr::new(ip, port),
            protocol: Protocol::Https,
            tls_dns_name: Some(host.clone()),
            http_endpoint: http_endpoint.clone(),
            trust_negative_responses: true,
            bind_addr: None,
        })
        .collect();
    Some(NameServerConfigGroup::from(configs))
}

fn doh_config(url: &str) -> ResolverConfig {
    match doh_group(url) {
        Some(group) => ResolverConfig::from_parts(None, vec![], group),
        None => {
            warn!("custom DoH URL unusable — using Cloudflare DoH preset");
            ResolverConfig::cloudflare_https()
        }
    }
}

/// DoT group for `server` (`host` or `host:853`): known providers keep their
/// presets; any other host — IP literal or hostname resolved at client-build
/// time — is honoured instead of silently becoming Cloudflare.
fn dot_group(server: &str) -> Option<NameServerConfigGroup> {
    let s = server.trim().to_ascii_lowercase();
    if s.contains("cloudflare") || s.starts_with("1.1.1.1") || s.starts_with("1.0.0.1") {
        return Some(NameServerConfigGroup::cloudflare_tls());
    }
    if s.contains("google")
        || s.starts_with("8.8.8.8")
        || s.starts_with("8.8.4.4")
        || s.contains("dns.google")
    {
        return Some(NameServerConfigGroup::google_tls());
    }
    if s.contains("quad9") || s.starts_with("9.9.9.9") {
        return Some(NameServerConfigGroup::quad9_tls());
    }
    let (host, port) = split_host_port(&s, 853);
    let host = host.trim_end_matches('.');
    let ips = resolve_host_ips(host, port);
    if ips.is_empty() {
        return None;
    }
    Some(NameServerConfigGroup::from_ips_tls(
        &ips,
        port,
        host.to_string(),
        true,
    ))
}

fn dot_config(server: &str) -> ResolverConfig {
    match dot_group(server) {
        Some(group) => ResolverConfig::from_parts(None, vec![], group),
        None => {
            warn!("custom DoT server unusable — using Cloudflare DoT");
            ResolverConfig::cloudflare_tls()
        }
    }
}

/// Bootstrap resolve (clearnet) using WG profile DNS — Endpoint only, before tunnel up.
pub async fn bootstrap_lookup_ip(bootstrap_dns: &str, host: &str) -> std::io::Result<Vec<IpAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![ip]);
    }
    let group = custom_servers(bootstrap_dns).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "bootstrap DNS empty or invalid",
        )
    })?;
    let config = ResolverConfig::from_parts(None, vec![], group);
    let mut opts = ResolverOpts::default();
    opts.timeout = Duration::from_secs(5);
    opts.attempts = 2;
    let resolver = TokioResolver::builder_with_config(config, TokioConnectionProvider::default())
        .with_options(opts)
        .build();
    let lookup = resolver
        .lookup_ip(host)
        .await
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(lookup.iter().collect())
}

/// Quick connectivity probe for settings UI (does not throw).
pub async fn probe_dns(hostname: &str) -> String {
    let net = current_network_settings();
    let host = hostname.trim_end_matches('.').to_string();
    let Some(resolver) = build_dns_resolver(&net) else {
        return format!("DNS système — résolution déléguée à l’OS ({host})");
    };
    match resolver.resolver.lookup_ip(&host).await {
        Ok(lookup) => {
            let ips: Vec<_> = lookup.iter().map(|ip| ip.to_string()).collect();
            if ips.is_empty() {
                format!("résolveur OK mais aucune adresse pour {host}")
            } else {
                format!("{} → {}", host, ips.join(", "))
            }
        }
        Err(e) => format!("échec résolution {host}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_servers_keep_per_token_ports() {
        let group = custom_servers("1.1.1.1:5353, 9.9.9.9:53").expect("two servers");
        let ports: Vec<u16> = group.iter().map(|c| c.socket_addr.port()).collect();
        assert_eq!(ports, vec![5353, 5353, 53, 53]);
    }

    #[test]
    fn custom_doh_url_is_honoured() {
        let group = doh_group("https://1.2.3.4:8443/custom-path").expect("custom DoH group");
        assert_eq!(group.len(), 1);
        let cfg = &group[0];
        assert_eq!(cfg.socket_addr, SocketAddr::from(([1, 2, 3, 4], 8443)));
        assert_eq!(cfg.protocol, Protocol::Https);
        assert_eq!(cfg.tls_dns_name.as_deref(), Some("1.2.3.4"));
        assert_eq!(cfg.http_endpoint.as_deref(), Some("/custom-path"));
    }

    #[test]
    fn custom_dot_ip_is_honoured() {
        let group = dot_group("1.2.3.4:5353").expect("custom DoT group");
        assert_eq!(group.len(), 1);
        assert_eq!(group[0].socket_addr, SocketAddr::from(([1, 2, 3, 4], 5353)));
        assert_eq!(group[0].protocol, Protocol::Tls);
        assert_eq!(group[0].tls_dns_name.as_deref(), Some("1.2.3.4"));
    }

    #[test]
    fn known_doh_presets_unchanged() {
        let group = doh_group("https://cloudflare-dns.com/dns-query").expect("preset");
        assert!(group
            .iter()
            .all(|c| c.tls_dns_name.as_deref() == Some("cloudflare-dns.com")));
    }
}
