//! Public server directory (server/desktop side only).
//!
//! Every Monopoly server can act as a node in a decentralized lobby:
//! it fetches a shared list of server addresses (a plain text file on
//! plainraw.com by default), pings every entry to prove it is still a
//! live Monopoly server, and - only if the host explicitly opted in and
//! supplied an edit key - writes the cleaned list back so dead entries
//! disappear and fresh ones appear.
//!
//! Design rules (agreed with the user):
//! *  Listing is OFF by default. Advertising needs explicit consent.
//! *  The shared file is UNTRUSTED INPUT: every entry is ping-verified
//!    before it is shown; unparseable lines are dropped silently.
//! *  Connection check: before treating a missing/empty list as "deleted"
//!    (and falling back to cache / reseed), the site itself is probed. A
//!    failed probe means "site down OR our network down" - never trigger
//!    recovery procedures for that, just keep using the cached copy.
//! *  All blocking HTTP (ureq) runs inside spawn_blocking; the server is
//!    async and must never stall a worker.
//!
//! The pure logic (parse / render / classify / config) lives at the top
//! and is unit-tested; the IO helpers at the bottom are thin wrappers.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use crate::netmap::parse_server_addr;
use crate::protocol::{C2S, DirServer};

pub const DEFAULT_DIRECTORY_URL: &str = "https://plainraw.com/raw/b3c49b5a1e97";
pub const DEFAULT_API_BASE: &str = "https://api.plainraw.com/api";
pub const DEFAULT_INTERVAL_SECS: u64 = 300;
/// Minimum seconds between two writes to the shared list (rate limit).
pub const WRITE_COOLDOWN_SECS: u64 = 600;
/// Cycles to skip after a 429 from the directory API.
pub const BACKOFF_CYCLES: u32 = 3;

fn user_agent() -> String {
    concat!("monopoly3d-server/", env!("CARGO_PKG_VERSION")).to_string()
}

// ---------------------------------------------------------------- config

/// Server directory configuration. Plain `key = value` lines (no TOML dep);
/// `#` or `//` start a comment. Loaded at startup, editable live through
/// the loopback-only SERVER menu (which persists back to the same file).
#[derive(Clone, Debug)]
pub struct DirConfig {
    /// Browse the public list at all? (read-only, harmless) - default on.
    pub directory: bool,
    /// Advertise this server in the shared list - default OFF (consent).
    pub advertise: bool,
    /// Raw URL of the shared list.
    pub directory_url: String,
    /// API base for write-back (update endpoint hangs off this).
    pub api_base: String,
    /// Edit key for the shared snippet. Empty = browse-only, never write.
    pub edit_key: String,
    /// Public address to advertise (set by the --setup wizard). Empty =
    /// do not advertise even if advertise=true (nothing sensible to add).
    pub external_ip: String,
    /// Public port that maps to this server.
    pub external_port: u16,
    /// Seconds between directory cycles.
    pub interval_secs: u64,
}

impl Default for DirConfig {
    fn default() -> Self {
        DirConfig {
            directory: true,
            advertise: false,
            directory_url: DEFAULT_DIRECTORY_URL.to_string(),
            api_base: DEFAULT_API_BASE.to_string(),
            edit_key: String::new(),
            external_ip: String::new(),
            external_port: 7777,
            interval_secs: DEFAULT_INTERVAL_SECS,
        }
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "1" | "yes" | "ja" => Some(true),
        "false" | "off" | "0" | "no" | "nee" => Some(false),
        _ => None,
    }
}

/// Parse `key = value` config text onto the defaults. Unknown keys are
/// ignored (forward compatible); malformed values fall back to the default.
pub fn parse_config(text: &str) -> DirConfig {
    let mut c = DirConfig::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim();
        let v = v.trim();
        match k {
            "directory" => { if let Some(b) = parse_bool(v) { c.directory = b; } }
            "advertise" => { if let Some(b) = parse_bool(v) { c.advertise = b; } }
            "directory_url" => { if !v.is_empty() { c.directory_url = v.to_string(); } }
            "api_base" => { if !v.is_empty() { c.api_base = v.to_string(); } }
            "edit_key" => { c.edit_key = v.to_string(); }
            "external_ip" => { c.external_ip = v.trim_matches(|ch: char| ch == '"' || ch == '\'').to_string(); }
            "external_port" => { if let Ok(p) = v.parse::<u16>() { c.external_port = p; } }
            "interval_secs" => { if let Ok(s) = v.parse::<u64>() { c.interval_secs = s; } }
            _ => {}
        }
    }
    c
}

/// Render the config back to its file form (stable key order, header).
pub fn render_config(c: &DirConfig) -> String {
    let mut s = String::new();
    s.push_str("# MONOPOLY 3D server configuration (key = value, # = comment)\n");
    s.push_str(&format!("# public directory advertising - OFF by default, needs consent\n"));
    s.push_str(&format!("advertise = {}\n", c.advertise));
    s.push_str(&format!("directory = {}\n", c.directory));
    s.push_str(&format!("directory_url = {}\n", c.directory_url));
    s.push_str(&format!("api_base = {}\n", c.api_base));
    s.push_str(&format!("edit_key = {}\n", c.edit_key));
    s.push_str(&format!("external_ip = {}\n", c.external_ip));
    s.push_str(&format!("external_port = {}\n", c.external_port));
    s.push_str(&format!("interval_secs = {}\n", c.interval_secs));
    s
}

pub fn load_config(path: &Path) -> DirConfig {
    match std::fs::read_to_string(path) {
        Ok(t) => parse_config(&t),
        Err(_) => DirConfig::default(),
    }
}

pub fn save_config(path: &Path, c: &DirConfig) -> std::io::Result<()> {
    std::fs::write(path, render_config(c))
}

// ------------------------------------------------------- directory text

/// Parse the shared list text into entries. Tolerant by design: comments
/// (`//` or `#`), blank lines and anything that is not a clean `host:port`
/// are dropped silently - the file is untrusted input and garbage in it
/// must never break the lobby.
pub fn parse_directory_text(text: &str) -> Vec<DirServer> {
    let mut out: Vec<DirServer> = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with("//") || l.starts_with('#') {
            continue;
        }
        let Some(idx) = l.rfind(':') else { continue };
        let (host, port) = (&l[..idx], &l[idx + 1..]);
        if host.is_empty() || host.len() > 253 {
            continue;
        }
        // host: hostname chars, dots, dashes; or a bracketed IPv6 literal.
        // A bare colon inside the host is only allowed inside brackets.
        let host_ok = (host.starts_with('[') && host.ends_with(']') && host[1..host.len() - 1].chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.'))
            || host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if !host_ok {
            continue;
        }
        let Ok(p) = port.parse::<u16>() else { continue };
        if p == 0 {
            // port 0 is not a server endpoint
            continue;
        }
        let addr = format!("{}:{}", host, p);
        if !out.iter().any(|d| d.addr == addr) {
            out.push(DirServer { addr });
        }
    }
    out.sort_by(|a, b| a.addr.cmp(&b.addr));
    out
}

/// Render entries back to the shared file format (with a clean timestamp).
pub fn render_directory(servers: &[DirServer], ts: u64) -> String {
    let mut s = String::from("// MONOPOLY 3D public server directory\n");
    s.push_str("// Format: host:port   (lines starting with // are comments)\n");
    s.push_str(&format!("// Last cleaned: {}\n", ts));
    for d in servers {
        s.push_str(&d.addr);
        s.push('\n');
    }
    s
}

/// The snippet id of a raw URL: last non-empty path segment, restricted to
/// id-safe characters so it can never smuggle anything into the API call.
pub fn extract_uuid(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let last = url.rsplit('/').next()?;
    if last.is_empty() || last.len() > 64 || !last.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    Some(last.to_string())
}

/// scheme://host of a URL (for the connection check probe).
pub fn site_root_url(url: &str) -> Option<String> {
    let i = url.find("://")?;
    let scheme = &url[..i];
    let rest = &url[i + 3..];
    let host = rest.split('/').next()?;
    if host.is_empty() {
        return None;
    }
    Some(format!("{}://{}", scheme, host))
}

// ------------------------------------------------- connection-check logic

/// Outcome of fetching the shared list.
#[derive(Clone, Debug, PartialEq)]
pub enum RawFetch {
    Ok(String),
    NotFound,
    Http(u16),
    Net(String),
}

/// Outcome of probing the directory site itself (the connection check).
#[derive(Clone, Debug, PartialEq)]
pub enum SiteCheck {
    Reachable,
    Unreachable(String),
}

/// What to do with the list this cycle.
#[derive(Clone, Debug, PartialEq)]
pub enum DirAction {
    /// Fetched fine: use the parsed list.
    Fresh(Vec<DirServer>),
    /// File is really gone (site reachable, snippet 404): fall back to the
    /// cached copy if we have one.
    RestoredFromCache(Vec<DirServer>),
    /// File is really gone and no cache: start empty; advertising servers
    /// re-seed it on write-back.
    Reseeded,
    /// Site or network unreachable: keep showing the cached copy, do NOT
    /// run any recovery procedure (this is the user's connection-check rule).
    StaleCache(Vec<DirServer>),
    /// Nothing to show at all.
    Unavailable(String),
}

/// Pure decision tree: raw fetch result + site probe + cache -> action.
/// Kept separate from the IO so every branch is unit-testable.
pub fn classify(raw: RawFetch, site: SiteCheck, cache: Option<Vec<DirServer>>) -> DirAction {
    match raw {
        RawFetch::Ok(text) => DirAction::Fresh(parse_directory_text(&text)),
        RawFetch::NotFound => match site {
            SiteCheck::Reachable => match cache {
                Some(c) if !c.is_empty() => DirAction::RestoredFromCache(c),
                _ => DirAction::Reseeded,
            },
            SiteCheck::Unreachable(e) => match cache {
                Some(c) if !c.is_empty() => DirAction::StaleCache(c),
                _ => DirAction::Unavailable(format!("list gone and site unreachable: {}", e)),
            },
        },
        RawFetch::Http(code) => stale_or_unavail(cache, format!("directory HTTP {}", code)),
        RawFetch::Net(e) => stale_or_unavail(cache, format!("directory unreachable: {}", e)),
    }
}

fn stale_or_unavail(cache: Option<Vec<DirServer>>, why: String) -> DirAction {
    match cache {
        Some(c) if !c.is_empty() => DirAction::StaleCache(c),
        // None OR an empty cache: nothing worth showing
        _ => DirAction::Unavailable(why),
    }
}

/// Human-readable status line for an action (shown in the client).
pub fn action_status(a: &DirAction) -> String {
    match a {
        DirAction::Fresh(_) => "LIVE".to_string(),
        DirAction::RestoredFromCache(_) => "SHARED LIST WAS DELETED - SHOWING CACHED COPY".to_string(),
        DirAction::Reseeded => "SHARED LIST WAS DELETED - REBUILDING".to_string(),
        DirAction::StaleCache(_) => "DIRECTORY UNREACHABLE - SHOWING CACHED COPY".to_string(),
        DirAction::Unavailable(m) => m.to_uppercase(),
    }
}

// ------------------------------------------------------------------ state

/// The server's current view of the directory (shared with connections).
#[derive(Clone, Debug, Default)]
pub struct DirState {
    /// Ping-verified live servers (includes self when external_ip is set).
    pub servers: Vec<DirServer>,
    /// Status line from the last cycle.
    pub status: String,
    /// Unix secs of the last successful fetch.
    pub fetched_at: u64,
    /// Whether this server considers itself listed.
    pub self_listed: bool,
}

pub type DirShared = Arc<Mutex<DirState>>;
pub type CfgShared = Arc<Mutex<DirConfig>>;

fn now_ts() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// -------------------------------------------------------------------- IO

fn http_get(url: &str) -> RawFetch {
    let ua = user_agent();
    match ureq::get(url).header("User-Agent", ua).call() {
        Ok(r) => {
            let code = r.status().as_u16();
            if code != 200 {
                // http_status_as_error is on by default, so a non-200 that
                // still arrives as Ok is unusual - handle it anyway.
                return if code == 404 { RawFetch::NotFound } else { RawFetch::Http(code) };
            }
            let mut body = r.into_body();
            match body.read_to_string() {
                Ok(s) => RawFetch::Ok(s),
                Err(e) => RawFetch::Net(e.to_string()),
            }
        }
        // ureq 3 turns 4xx/5xx into Error::StatusCode by default.
        Err(ureq::Error::StatusCode(404)) => RawFetch::NotFound,
        Err(ureq::Error::StatusCode(code)) => RawFetch::Http(code),
        Err(e) => RawFetch::Net(e.to_string()),
    }
}

pub fn fetch_raw(url: &str) -> RawFetch {
    http_get(url)
}

/// Fetch the shared list through PlainRaw's JSON API as a fallback. The edit
/// key is sent whenever configured (see the note inside): a *private* snippet
/// 404s on the keyless call even though its `/raw/` URL is public. Returns the
/// snippet `content` field verbatim - exactly the shared-list text the raw URL
/// serves.
pub fn fetch_via_api(api_base: &str, uuid: &str, edit_key: &str) -> RawFetch {
    let Some(uuid) = extract_uuid(uuid) else { return RawFetch::Net("bad snippet id".into()) };
    // The edit key is OPTIONAL but not merely accepted-when-present: PlainRaw's
    // `/api/snippet` returns 404 for a *private* snippet when no key is sent,
    // even though the public `/raw/<uuid>` URL serves it to anyone. So we always
    // send the configured key (this server's own snippet key) - that is what
    // makes the fallback see the content. An empty key just means a public
    // snippet, which the keyless call also handles.
    let mut url = format!("{}/snippet?uuid={}&editKey={}", api_base.trim_end_matches('/'), uuid, edit_key.trim());
    let ua = user_agent();
    match ureq::get(&url).header("User-Agent", ua).call() {
        Ok(r) => match r.into_body().read_to_string() {
            Ok(body) => serde_json::from_str::<SnippetJson>(&body)
                .map(|s| RawFetch::Ok(s.content))
                .unwrap_or(RawFetch::Net("api answer was not valid JSON".into())),
            Err(e) => RawFetch::Net(e.to_string()),
        },
        Err(ureq::Error::StatusCode(404)) => RawFetch::NotFound,
        Err(ureq::Error::StatusCode(code)) => RawFetch::Http(code),
        Err(e) => RawFetch::Net(e.to_string()),
    }
}

/// The `content` field of a `/api/snippet` answer (plus timestamps we ignore).
#[derive(serde::Deserialize)]
struct SnippetJson {
    content: String,
}

/// Pure decision: given the raw fetch result and the (optional) API fallback
/// result, which one do we believe? Keeps the flaky-endpoint policy unit-testable
/// without any network access.
///   * raw Ok(_)          -> raw wins (authoritative when it works)
///   * raw NotFound       -> if the API also says NotFound, it is a real deletion;
///                           if the API answers Ok, the raw 404 was a fluke -> use API
///   * raw Http(4xx)      -> a definitive HTTP answer from the raw endpoint;
///                           trust it (no fallback - e.g. a 403/429 is real)
///   * raw Http(5xx)/Net  -> use the API answer whenever it is definitive
///                           (Ok/NotFound/Http); only a transport-level API
///                           failure (Net) leaves the raw failure standing so
///                           the site-check + stale-cache path runs as before
pub fn merge_fetch(raw: RawFetch, api: Option<RawFetch>) -> RawFetch {
    match (&raw, api) {
        (RawFetch::Ok(_), _) => raw,
        (RawFetch::NotFound, Some(a)) => match a {
            // API confirms deletion -> keep NotFound; API has content -> fluke
            RawFetch::NotFound => raw,
            other => other,
        },
        (RawFetch::Http(code), _) if *code < 500 => raw,
        (_, Some(a @ RawFetch::Ok(_))) => a,
        (_, Some(a @ RawFetch::NotFound)) => a,
        // API gave nothing definitive -> keep the raw failure for the site-check
        (_, _) => raw,
    }
}

/// Raw URL first; on a non-definitive raw result, fall back to the JSON API
/// and merge the two answers. Both network calls run in spawn_blocking so the
/// async runtime is never stalled.
pub async fn fetch_with_fallback(cfg: &DirConfig) -> RawFetch {
    let url = cfg.directory_url.clone();
    let raw = {
        let u = url.clone();
        tokio::task::spawn_blocking(move || fetch_raw(&u))
            .await
            .unwrap_or(RawFetch::Net("fetch task failed".into()))
    };
    // Only fall back when the raw answer is not a clean success. A raw 200 is
    // authoritative; everything else gets a second opinion from the API.
    let api = if matches!(raw, RawFetch::Ok(_)) {
        None
    } else {
        let (base, uuid, key) = (cfg.api_base.clone(), url.clone(), cfg.edit_key.clone());
        tokio::task::spawn_blocking(move || {
            let uuid = extract_uuid(&uuid).unwrap_or_default();
            fetch_via_api(&base, &uuid, &key)
        })
        .await
        .ok()
    };
    if let Some(a) = &api {
        match a {
            RawFetch::Net(e) => eprintln!("[dir] api fallback failed: {}", e),
            RawFetch::Http(code) => eprintln!("[dir] api fallback answered HTTP {}", code),
            RawFetch::NotFound => eprintln!("[dir] api fallback: snippet not found (404)"),
            RawFetch::Ok(_) => eprintln!("[dir] api fallback recovered the list (raw endpoint failed)"),
        }
    }
    merge_fetch(raw, api)
}

/// The connection check: is the directory SITE itself reachable at all?
/// Any HTTP answer (even 404/503) proves the site is up - that is exactly
/// what distinguishes "file deleted" from "site down / our network down".
/// Only transport-level failures (DNS, connect, TLS) count as unreachable.
pub fn fetch_site_ok(root: &str) -> SiteCheck {
    let ua = user_agent();
    match ureq::get(root).header("User-Agent", ua).call() {
        Ok(_) => SiteCheck::Reachable,
        Err(ureq::Error::StatusCode(_)) => SiteCheck::Reachable,
        Err(e) => SiteCheck::Unreachable(e.to_string()),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WriteResult {
    Ok,
    Backoff,
    Err(String),
}

/// Write the cleaned list back through the directory API. Requires the
/// edit key; the uuid comes from the raw URL.
pub fn post_update(api_base: &str, uuid: &str, key: &str, content: &str) -> WriteResult {
    let url = format!("{}/update", api_base.trim_end_matches('/'));
    let body = serde_json::json!({ "uuid": uuid, "editKey": key, "content": content });
    let ua = user_agent();
    match ureq::post(&url)
        .header("User-Agent", ua)
        .header("Content-Type", "application/json")
        .send(body.to_string())
    {
        Ok(_) => WriteResult::Ok,
        Err(ureq::Error::StatusCode(429)) => WriteResult::Backoff,
        Err(ureq::Error::StatusCode(code)) => WriteResult::Err(format!("HTTP {}", code)),
        Err(e) => WriteResult::Err(e.to_string()),
    }
}

/// Liveness ping: connect, speak a little protocol, any text answer means
/// "this is a live Monopoly server". TCP-only liveness would let port
/// scanners and wrong services into the list.
pub async fn ping_server(addr: &str) -> bool {
    let (host, port) = match parse_server_addr(addr) {
        Some((h, p)) => (h, p.unwrap_or(7777)),
        None => return false,
    };
    let url = format!("ws://{}:{}", host, port);
    tokio::time::timeout(Duration::from_secs(6), async {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message as W;
        let Ok((mut ws, _)) = tokio_tungstenite::connect_async(&url).await else {
            return false;
        };
        let Ok(txt) = serde_json::to_string(&C2S::List) else {
            return false;
        };
        if ws.send(W::Text(txt.into())).await.is_err() {
            return false;
        }
        matches!(
            tokio::time::timeout(Duration::from_secs(4), ws.next()).await,
            Ok(Some(Ok(W::Text(_))))
        )
    }).await.unwrap_or(false)
}

// ------------------------------------------------ external IP detection

/// Is this a private / local address (RFC1918, loopback, link-local,
/// CGNAT space, IPv6 ULA)? Used to tell "a peer on (or near) our own
/// network" from "a peer out on the internet" for the self-entry
/// adaptation below. Written out explicitly instead of leaning on
/// `IpAddr::is_private`, whose range table varies between std versions.
pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 10
                || (o[0] == 172 && (16..=31).contains(&o[1]))
                || (o[0] == 192 && o[1] == 168)
                || o[0] == 127
                || (o[0] == 169 && o[1] == 254)
                || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unicast_link_local() || (v6.segments()[0] & 0xfe00) == 0xfc00
        }
    }
}

/// Swap the SELF entry of a directory view for an address the given peer
/// can reach THIS server on directly:
/// * a loopback peer (the host machine itself) gets 127.0.0.1 / [::1] -
///   the server always listens there;
/// * a peer in the same /24 as the server's LAN address gets that LAN
///   address - routers frequently refuse to hairpin the public IP back
///   to the server, and the LAN address needs no hairpin at all;
/// * everybody else (the internet) keeps the advertised public address.
///
/// Every OTHER entry is never touched: other servers on the internet keep
/// their address exactly as ping-verified. Returns the input unchanged
/// when there is nothing to adapt (no self entry, no usable LAN address).
pub fn adapt_self_for_peer(
    servers: &[DirServer],
    self_addr: Option<&str>,
    lan_ip: &str,
    peer: IpAddr,
) -> Vec<DirServer> {
    let Some(self_addr) = self_addr else { return servers.to_vec() };
    let Some(idx) = self_addr.rfind(':') else { return servers.to_vec() };
    let port = &self_addr[idx + 1..];
    let repl: String = if peer.is_loopback() {
        if peer.is_ipv6() { format!("[::1]:{}", port) } else { format!("127.0.0.1:{}", port) }
    } else if is_private_ip(peer) {
        let Ok(IpAddr::V4(la)) = lan_ip.trim().parse::<IpAddr>() else { return servers.to_vec() };
        let IpAddr::V4(pa) = peer else { return servers.to_vec() };
        if la.octets()[..3] != pa.octets()[..3] {
            // different subnet: the LAN address may not route to this peer
            return servers.to_vec();
        }
        format!("{}:{}", la, port)
    } else {
        return servers.to_vec();
    };
    servers
        .iter()
        .map(|d| if d.addr == self_addr { DirServer { addr: repl.clone() } } else { d.clone() })
        .collect()
}

/// Parse an IP out of a JSON echo body: accepts `{"ip": "..."}` (ipify)
/// and `{"origin": "..."}` (httpbin) - same idea, different key names.
pub fn parse_json_ip(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body.trim()).ok()?;
    let ip = v.get("ip").or_else(|| v.get("origin"))?.as_str()?.trim();
    if ip.is_empty() || ip.parse::<IpAddr>().is_err() {
        return None;
    }
    Some(ip.to_string())
}

/// Parse the `ip=` line out of a Cloudflare trace body
/// (`https://1.1.1.1/cdn-cgi/trace` answers `key=value` lines).
pub fn parse_cf_trace_ip(body: &str) -> Option<String> {
    let line = body.lines().find(|l| l.starts_with("ip="))?;
    let ip = line[3..].trim();
    if ip.is_empty() || ip.parse::<IpAddr>().is_err() {
        return None;
    }
    Some(ip.to_string())
}

/// Parse a plain-text echo body (icanhazip / ifconfig.me style).
pub fn parse_plain_ip(body: &str) -> Option<String> {
    let ip = body.trim();
    if ip.is_empty() || ip.parse::<IpAddr>().is_err() {
        return None;
    }
    Some(ip.to_string())
}

/// How to read an echo service's answer.
#[derive(Clone, Copy, PartialEq)]
enum EchoKind { CfTrace, Json, Plain }

/// Fetch this machine's external IP the way the internet sees it: query
/// public echo services in order and take the first valid answer. One
/// service failing (down, rate-limited, or - as on networks whose DNS
/// filter hijacks echo domains - blocked by a local filter) is normal;
/// the next one covers it. The FIRST service is queried by IP literal,
/// so it needs no DNS at all and cannot be hijacked by a DNS filter.
/// Returns (ip, service-name); `Err` explains the last failure when NO
/// service answered with a valid IP.
pub fn detect_external_ip() -> Result<(String, String), String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(8)))
        .build()
        .new_agent();
    let ua = user_agent();
    let services: [(&str, &str, EchoKind); 4] = [
        ("CLOUDFLARE (1.1.1.1)", "https://1.1.1.1/cdn-cgi/trace", EchoKind::CfTrace),
        ("API.IPIFY.ORG", "https://api.ipify.org?format=json", EchoKind::Json),
        ("HTTPBIN.ORG", "https://httpbin.org/ip", EchoKind::Json),
        ("ICANHAZIP.COM", "https://icanhazip.com", EchoKind::Plain),
    ];
    let mut last = String::from("no echo service replied");
    for (name, url, kind) in services {
        let body = match agent.get(url).header("User-Agent", ua.clone()).call() {
            Ok(r) => match r.into_body().read_to_string() {
                Ok(b) => b,
                Err(e) => { last = format!("{}: unreadable answer ({})", name, e); continue; }
            },
            Err(ureq::Error::StatusCode(code)) => { last = format!("{}: HTTP {}", name, code); continue; }
            Err(e) => { last = format!("{}: {}", name, e); continue; }
        };
        let parsed = match kind {
            EchoKind::CfTrace => parse_cf_trace_ip(&body),
            EchoKind::Json => parse_json_ip(&body),
            EchoKind::Plain => parse_plain_ip(&body),
        };
        match parsed {
            Some(ip) => return Ok((ip, name.to_string())),
            None => last = format!("{}: answer was not a valid IP", name),
        }
    }
    Err(last)
}

// ------------------------------------------------------------- cache file

fn cache_path_for(config_path: &Path) -> PathBuf {
    let mut p = config_path.to_path_buf();
    p.set_file_name("monopoly3d-dir-cache.txt");
    p
}

fn read_cache(path: &Path) -> Option<Vec<DirServer>> {
    std::fs::read_to_string(path).ok().map(|t| parse_directory_text(&t)).filter(|v| !v.is_empty())
}

/// Decide what (if anything) to write back to the shared list. Pure so the
/// consent / self-removal rules are unit-testable without any IO.
///
/// Returns `(write_entries, should_write, is_removal)`:
/// * `write_entries` - the list to persist. Self is included ONLY while we are
///   advertising. Once advertising is switched off, self is stripped so the
///   next write removes our (now stale) entry from the public file - this is
///   what makes "turn advertising off" actually take effect online.
/// * `should_write` - true only with an edit key AND a reason to touch the
///   file: we are advertising (list self + ping-cleaned peers), or we are no
///   longer advertising but our entry is still in the fetched list (the
///   one-shot self-removal). A server that neither advertises nor is listed
///   never writes, so browsing stays read-only.
/// * `is_removal` - true for the self-removal case. The caller uses this to
///   bypass the write cooldown, so a host that just switched advertising off
///   is removed promptly instead of waiting out the 10-minute rate window.
///   (An empty `write_entries` is allowed here: if we were the only entry,
///   removing us correctly leaves an empty list.)
pub fn plan_writeback(
    cfg: &DirConfig,
    entries: &[DirServer],
    self_addr: Option<&str>,
    self_was_listed: bool,
) -> (Vec<DirServer>, bool, bool) {
    let is_removal = !cfg.advertise && self_was_listed;
    let write_entries: Vec<DirServer> = if cfg.advertise {
        entries.to_vec()
    } else {
        entries
            .iter()
            .filter(|d| self_addr != Some(d.addr.as_str()))
            .cloned()
            .collect()
    };
    let should_write = !cfg.edit_key.is_empty()
        && ((cfg.advertise && !write_entries.is_empty()) || is_removal);
    (write_entries, should_write, is_removal)
}

// ----------------------------------------------------------------- cycles

/// One directory cycle: fetch -> connection-check -> parse -> ping ->
/// update shared state -> (if opted in) write back. `last_written` holds
/// the address set of the last successful write (change detection ignores
/// the timestamp line), `backoff` counts skipped cycles after a 429.
pub async fn directory_cycle(
    cfg: &DirConfig,
    state: &DirShared,
    cache_path: &Path,
    last_written: &mut Option<Vec<String>>,
    backoff: &mut u32,
    last_write_ts: &mut u64,
) {
    let url = cfg.directory_url.clone();
    // The raw URL is the primary source. PlainRaw's raw endpoint has been
    // observed to flap 500<->200 on the same snippet, while its JSON API
    // (`/api/snippet`) stays up - so a failed raw fetch falls back to the
    // API before we declare the list unreachable. A 404 from BOTH is a real
    // deletion; a 500 from both is an outage (stale cache, no recovery).
    let raw = fetch_with_fallback(cfg).await;
    // observability: a failing fetch is otherwise silent (clients only see
    // the status line); one line per failed cycle is cheap and answers
    // "why is the list stale?" without guessing
    match &raw {
        RawFetch::Net(e) => eprintln!("[dir] fetch failed: {}", e),
        RawFetch::Http(code) => eprintln!("[dir] fetch answered HTTP {}", code),
        RawFetch::NotFound => eprintln!("[dir] shared list file not found (404)"),
        RawFetch::Ok(_) => {}
    }

    let cache = read_cache(cache_path);
    // The connection check only runs when the fetch did not plainly
    // succeed - and NEVER to decide "file deleted" without it.
    let action = if matches!(raw, RawFetch::Ok(_)) {
        classify(raw, SiteCheck::Reachable, cache)
    } else {
        let site = match site_root_url(&url) {
            Some(root) => tokio::task::spawn_blocking(move || fetch_site_ok(&root))
                .await
                .unwrap_or(SiteCheck::Unreachable("probe task failed".into())),
            None => SiteCheck::Unreachable("bad directory url".into()),
        };
        classify(raw, site, cache)
    };

    let now = now_ts();
    let base: Vec<DirServer> = match &action {
        DirAction::Fresh(v) | DirAction::RestoredFromCache(v) | DirAction::StaleCache(v) => v.clone(),
        DirAction::Reseeded | DirAction::Unavailable(_) => Vec::new(),
    };

    // Persist the last known good list (pre-ping: ping results are
    // momentary, the file content is not).
    if !matches!(action, DirAction::Unavailable(_)) && !base.is_empty() {
        let cp = cache_path.to_path_buf();
        let txt = render_directory(&base, now);
        let _ = tokio::task::spawn_blocking(move || std::fs::write(cp, txt)).await;
    }

    // Self entry: we know we are alive without pinging ourselves (a public
    // IP behind NAT may not even hairpin back to this machine).
    let self_addr = if cfg.external_ip.trim().is_empty() {
        None
    } else {
        Some(format!("{}:{}", cfg.external_ip.trim(), cfg.external_port))
    };
    // Was our entry already in the fetched list? Captured BEFORE `base` is
    // consumed below; drives the one-shot self-removal write when advertising
    // is switched off (see plan_writeback).
    let self_was_listed = self_addr
        .as_ref()
        .map_or(false, |a| base.iter().any(|d| &d.addr == a));

    // Ping every OTHER entry concurrently; keep only the live ones.
    let futures: Vec<_> = base
        .iter()
        .filter(|d| self_addr.as_deref() != Some(d.addr.as_str()))
        .map(|d| {
            let a = d.addr.clone();
            async move {
                let ok = ping_server(&a).await;
                (a, ok)
            }
        })
        .collect();
    let pinged = futures_util::future::join_all(futures).await;
    let mut entries: Vec<DirServer> = base
        .into_iter()
        .filter(|d| {
            self_addr.as_deref() == Some(d.addr.as_str())
                || pinged.iter().any(|(a, ok)| *a == d.addr && *ok)
        })
        .collect();
    if let Some(a) = &self_addr {
        if !entries.iter().any(|d| &d.addr == a) {
            entries.push(DirServer { addr: a.clone() });
        }
    }

    let status = action_status(&action);
    {
        let mut st = state.lock().await;
        st.servers = entries.clone();
        st.status = status;
        st.fetched_at = now;
        // "listed" means we are actively advertising ourselves into the public
        // file, not merely that we know our own address.
        st.self_listed = cfg.advertise && self_addr.is_some();
    }

    // Write-back. plan_writeback decides the list and whether/why we write:
    //   * advertising + edit key  -> persist self + ping-cleaned peers
    //   * advertising off, but our entry is still in the fetched list
    //                             -> one-shot SELF-REMOVAL (strips our stale
    //                                entry so "turn advertising off" takes
    //                                effect online, even if we were the only
    //                                server and the result is an empty list)
    //   * otherwise               -> no write (browsing stays read-only)
    let (write_entries, should_write, is_removal) =
        plan_writeback(cfg, &entries, self_addr.as_deref(), self_was_listed);
    if should_write {
        if *backoff > 0 {
            *backoff -= 1;
        } else if is_removal || *last_write_ts == 0 || now.saturating_sub(*last_write_ts) >= WRITE_COOLDOWN_SECS {
            let addrs: Vec<String> = write_entries.iter().map(|d| d.addr.clone()).collect();
            if last_written.as_ref() != Some(&addrs) {
                let content = render_directory(&write_entries, now);
                if let Some(uuid) = extract_uuid(&cfg.directory_url) {
                    let (wbase, uuid, key, cont) = (
                        cfg.api_base.clone(),
                        uuid,
                        cfg.edit_key.clone(),
                        content,
                    );
                    let wr = tokio::task::spawn_blocking(move || post_update(&wbase, &uuid, &key, &cont))
                        .await
                        .unwrap_or(WriteResult::Err("write task failed".into()));
                    match wr {
                        WriteResult::Ok => {
                            *last_written = Some(addrs);
                            *last_write_ts = now;
                            if is_removal {
                                eprintln!("[dir] removed our entry from the shared list (advertising off)");
                            } else {
                                eprintln!("[dir] shared list updated ({} servers)", write_entries.len());
                            }
                        }
                        WriteResult::Backoff => {
                            *backoff = BACKOFF_CYCLES;
                            eprintln!("[dir] rate limited - skipping {} cycles", BACKOFF_CYCLES);
                        }
                        WriteResult::Err(e) => eprintln!("[dir] write failed: {}", e),
                    }
                }
            }
        }
    }
}

/// The background agent: one cycle at startup (after a short delay so the
/// server finishes booting first), then every `interval_secs`. Config is
/// re-read every cycle so the loopback SERVER menu can flip advertising
/// without a restart.
pub async fn directory_agent(cfg: CfgShared, state: DirShared, config_path: PathBuf) {
    let cache_path = cache_path_for(&config_path);
    let mut last_written: Option<Vec<String>> = None;
    let mut backoff = 0u32;
    let mut last_write_ts = 0u64;
    tokio::time::sleep(Duration::from_secs(3)).await;
    loop {
        let c = cfg.lock().await.clone();
        if c.directory {
            directory_cycle(&c, &state, &cache_path, &mut last_written, &mut backoff, &mut last_write_ts).await;
        }
        let interval = c.interval_secs.max(30);
        tokio::time::sleep(Duration::from_secs(interval)).await;
    }
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> DirServer {
        DirServer { addr: s.to_string() }
    }

    #[test]
    fn parse_tolerates_comments_and_junk() {
        let text = "// comment\n# hash comment\n\n  \ngood.example:7777\nbad\nalso bad:port\n1.2.3.4:7777\ndup.example:7777\ndup.example:7777\nhost with spaces:1\n[::1]:7777\nx:99999\ny:0\nz:-1\n";
        let got = parse_directory_text(text);
        let addrs: Vec<&str> = got.iter().map(|s| s.addr.as_str()).collect();
        // dup.example appears twice in the input but dedup keeps one copy;
        // y:0 is rejected (port 0), x:99999 and z:-1 fail the u16 parse
        assert_eq!(addrs, vec!["1.2.3.4:7777", "[::1]:7777", "dup.example:7777", "good.example:7777"]);
    }

    #[test]
    fn parse_sorts_and_dedups() {
        let got = parse_directory_text("b.example:1\na.example:2\nb.example:1\n");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].addr, "a.example:2");
        assert_eq!(got[1].addr, "b.example:1");
    }

    /// The write-back gate: advertising + key writes self; switching
    /// advertising off while listed triggers a one-shot self-removal (even
    /// when we are the only entry); a server that is neither advertising nor
    /// listed - or has no key - never writes.
    #[test]
    fn plan_writeback_consent_and_self_removal() {
        let self_addr = "1.2.3.4:7777";
        let two = vec![d("1.2.3.4:7777"), d("9.9.9.9:7777")];
        let only_self = vec![d("1.2.3.4:7777")];

        // advertising ON + key: persist the whole list, self included
        let mut cfg = DirConfig::default();
        cfg.advertise = true;
        cfg.edit_key = "k".to_string();
        let (we, sw, rem) = plan_writeback(&cfg, &two, Some(self_addr), true);
        assert!(sw && !rem);
        assert_eq!(we.len(), 2);

        // advertising OFF + key + we are still listed: strip self (removal)
        cfg.advertise = false;
        let (we, sw, rem) = plan_writeback(&cfg, &two, Some(self_addr), true);
        assert!(sw && rem, "switching advertising off must write a removal");
        assert_eq!(we.len(), 1);
        assert_eq!(we[0].addr, "9.9.9.9:7777");

        // ...and even when we were the ONLY entry (result is an empty list)
        let (we, sw, rem) = plan_writeback(&cfg, &only_self, Some(self_addr), true);
        assert!(sw && rem);
        assert!(we.is_empty());

        // advertising OFF + we are NOT listed: browsing stays read-only
        let (_we, sw, rem) = plan_writeback(&cfg, &two, Some(self_addr), false);
        assert!(!sw && !rem);

        // no edit key: never write, even while advertising
        cfg.advertise = true;
        cfg.edit_key = String::new();
        let (_we, sw, _rem) = plan_writeback(&cfg, &two, Some(self_addr), true);
        assert!(!sw);
    }

    #[test]
    fn render_roundtrips() {
        let entries = vec![d("a.example:7777"), d("b.example:1")];
        let text = render_directory(&entries, 12345);
        assert_eq!(parse_directory_text(&text), entries);
        assert!(text.contains("// Last cleaned: 12345"));
    }

    #[test]
    fn classify_fresh() {
        let a = classify(RawFetch::Ok("x.example:1".into()), SiteCheck::Reachable, None);
        assert_eq!(a, DirAction::Fresh(vec![d("x.example:1")]));
    }

    #[test]
    fn classify_deleted_with_cache() {
        let cache = Some(vec![d("old.example:1")]);
        let a = classify(RawFetch::NotFound, SiteCheck::Reachable, cache.clone());
        assert_eq!(a, DirAction::RestoredFromCache(cache.clone().unwrap()));
        // no cache -> reseed
        let a = classify(RawFetch::NotFound, SiteCheck::Reachable, None);
        assert_eq!(a, DirAction::Reseeded);
    }

    #[test]
    fn classify_site_down_never_triggers_recovery() {
        // the user's connection-check rule: site unreachable => stale cache,
        // NEVER "deleted" handling even though the fetch failed
        let cache = Some(vec![d("old.example:1")]);
        let a = classify(RawFetch::Net("dns boom".into()), SiteCheck::Unreachable("boom".into()), cache);
        assert_eq!(a, DirAction::StaleCache(vec![d("old.example:1")]));
        let a = classify(RawFetch::Http(503), SiteCheck::Unreachable("boom".into()), None);
        // the message is stored lowercase; action_status() uppercases for display
        assert_eq!(a, DirAction::Unavailable("directory HTTP 503".to_string()));
        assert_eq!(action_status(&a), "DIRECTORY HTTP 503");
    }

    /// The flaky-raw-endpoint policy: the JSON API fallback rescues a raw
    /// 5xx/Net failure, but a raw success always wins and a raw 404 is only
    /// believed when the API agrees it is a real deletion.
    #[test]
    fn merge_fetch_fallback_policy() {
        let ok = RawFetch::Ok("a.example:1\n".into());
        // raw success is authoritative - the API result is ignored
        assert_eq!(merge_fetch(ok.clone(), Some(RawFetch::Http(500))), ok);
        // raw 500 + API recovered -> use the API content
        assert_eq!(merge_fetch(RawFetch::Http(500), Some(ok.clone())), ok);
        // raw net failure + API recovered -> use the API content
        assert_eq!(merge_fetch(RawFetch::Net("boom".into()), Some(ok.clone())), ok);
        // raw 500 + API also down -> keep the raw failure (site-check path)
        assert_eq!(merge_fetch(RawFetch::Http(500), Some(RawFetch::Http(500))), RawFetch::Http(500));
        // raw 500 + no API answer -> keep raw
        assert_eq!(merge_fetch(RawFetch::Http(503), None), RawFetch::Http(503));
        // raw 404 + API has content -> the 404 was a fluke, use the content
        assert_eq!(merge_fetch(RawFetch::NotFound, Some(ok.clone())), ok);
        // raw 404 + API also 404 -> real deletion, keep NotFound
        assert_eq!(merge_fetch(RawFetch::NotFound, Some(RawFetch::NotFound)), RawFetch::NotFound);
        // raw 404 + API still failing (5xx): neither endpoint has content, so
        // we surface the API's server-error status (the site-check then decides
        // cache-vs-reseed exactly as it would for any 5xx).
        assert_eq!(merge_fetch(RawFetch::NotFound, Some(RawFetch::Http(500))), RawFetch::Http(500));
        // raw 500 (server error) is only rescued by a definitive API answer
        assert_eq!(merge_fetch(RawFetch::Http(500), Some(RawFetch::Http(500))), RawFetch::Http(500));
    }

    #[test]
    fn classify_status_strings() {
        assert_eq!(action_status(&DirAction::Fresh(vec![])), "LIVE");
        assert!(action_status(&DirAction::Reseeded).contains("DELETED"));
        assert!(action_status(&DirAction::StaleCache(vec![])).contains("UNREACHABLE"));
    }

    #[test]
    fn config_parse_and_render() {
        let text = "# comment\nadvertise = true\ndirectory_url = http://x/raw/abc\nexternal_port = 80\nunknown_key = 5\n";
        let c = parse_config(text);
        assert!(c.advertise);
        assert!(c.directory); // default kept
        assert_eq!(c.directory_url, "http://x/raw/abc");
        assert_eq!(c.external_port, 80);
        let round = parse_config(&render_config(&c));
        assert_eq!(round.advertise, c.advertise);
        assert_eq!(round.directory_url, c.directory_url);
        assert_eq!(round.external_port, c.external_port);
    }

    #[test]
    fn detect_parsers() {
        // JSON: ipify's "ip" key AND httpbin's "origin" key
        assert_eq!(parse_json_ip(r#"{"ip":"45.142.234.243"}"#).as_deref(), Some("45.142.234.243"));
        assert_eq!(parse_json_ip("  {\"origin\": \"84.22.12.7\"}  ").as_deref(), Some("84.22.12.7"));
        assert_eq!(parse_json_ip("not json"), None);
        assert_eq!(parse_json_ip(r#"{"ip":"999.1.1.1"}"#), None);
        assert_eq!(parse_json_ip(r#"{"nope":1}"#), None);
        // Cloudflare trace: key=value lines, the ip= one
        assert_eq!(parse_cf_trace_ip("fl=abc\nip=45.142.234.243\nts=\n").as_deref(), Some("45.142.234.243"));
        assert_eq!(parse_cf_trace_ip("no ip here\nfoo=bar"), None);
        assert_eq!(parse_cf_trace_ip("ip=\n"), None);
        // plain text
        assert_eq!(parse_plain_ip("  84.22.12.7 \n").as_deref(), Some("84.22.12.7"));
        assert_eq!(parse_plain_ip("::1"), Some("::1".to_string()));
        assert_eq!(parse_plain_ip("hello"), None);
        assert_eq!(parse_plain_ip(""), None);
    }

    #[test]
    fn private_ip_ranges() {
        let p = |s: &str| s.parse::<IpAddr>().unwrap();
        for t in ["10.0.0.1", "172.16.0.1", "172.31.255.255", "192.168.1.5", "127.0.0.1", "169.254.10.1", "100.64.0.1", "::1", "fe80::1", "fd12::3"] {
            assert!(is_private_ip(p(t)), "{} should be private", t);
        }
        for f in ["8.8.8.8", "45.142.234.243", "172.15.0.1", "172.32.0.1", "192.169.1.1", "100.128.0.1", "2001:4860:4860::8888"] {
            assert!(!is_private_ip(p(f)), "{} should be public", f);
        }
    }

    #[test]
    fn adapt_self_entry() {
        let srvs = vec![d("45.142.234.243:7777"), d("other.example:7777")];
        let self_a = Some("45.142.234.243:7777");
        let lan = "192.168.1.224";
        let p = |s: &str| s.parse::<IpAddr>().unwrap();
        // loopback peer (the host machine) -> 127.0.0.1, others untouched
        let got = adapt_self_for_peer(&srvs, self_a, lan, p("127.0.0.1"));
        assert_eq!(got[0].addr, "127.0.0.1:7777");
        assert_eq!(got[1].addr, "other.example:7777");
        // IPv6 loopback peer -> [::1]
        let got = adapt_self_for_peer(&srvs, self_a, lan, p("::1"));
        assert_eq!(got[0].addr, "[::1]:7777");
        // same-/24 LAN peer -> the LAN address (no hairpin needed)
        let got = adapt_self_for_peer(&srvs, self_a, lan, p("192.168.1.50"));
        assert_eq!(got[0].addr, "192.168.1.224:7777");
        assert_eq!(got[1].addr, "other.example:7777");
        // different subnet -> untouched (the LAN address may not route)
        let got = adapt_self_for_peer(&srvs, self_a, lan, p("192.168.2.50"));
        assert_eq!(got[0].addr, "45.142.234.243:7777");
        // internet peer -> untouched
        let got = adapt_self_for_peer(&srvs, self_a, lan, p("8.8.8.8"));
        assert_eq!(got[0].addr, "45.142.234.243:7777");
        // no self entry / no usable LAN -> untouched
        let got = adapt_self_for_peer(&srvs, None, lan, p("192.168.1.50"));
        assert_eq!(got[0].addr, "45.142.234.243:7777");
        let got = adapt_self_for_peer(&srvs, self_a, "", p("192.168.1.50"));
        assert_eq!(got[0].addr, "45.142.234.243:7777");
        let got = adapt_self_for_peer(&srvs, self_a, "unknown", p("192.168.1.50"));
        assert_eq!(got[0].addr, "45.142.234.243:7777");
        // IPv6 peer with an IPv4 LAN -> untouched (no common subnet)
        let got = adapt_self_for_peer(&srvs, self_a, lan, p("fe80::1"));
        assert_eq!(got[0].addr, "45.142.234.243:7777");
    }

    #[test]
    fn uuid_and_site_extraction() {
        assert_eq!(extract_uuid("https://plainraw.com/raw/b3c49b5a1e97"), Some("b3c49b5a1e97".into()));
        assert_eq!(extract_uuid("https://plainraw.com/raw/b3c49b5a1e97/"), Some("b3c49b5a1e97".into()));
        assert_eq!(extract_uuid("https://plainraw.com/raw/.."), None);
        assert_eq!(extract_uuid("https://plainraw.com/raw/has space"), None);
        assert_eq!(site_root_url("https://plainraw.com/raw/b3c49b5a1e97"), Some("https://plainraw.com".into()));
        assert_eq!(site_root_url("http://127.0.0.1:8080/raw/x"), Some("http://127.0.0.1:8080".into()));
    }
}
