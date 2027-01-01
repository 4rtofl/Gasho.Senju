// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! gasho-senju's registration with the Gasho server, as gasho-daemon registers a working server (its config.rs): a
//! registration code is exchanged at `/api/pair` (`kind: "senju"`) for the device's id and token, kept in
//! ~/.config/gasho/senju.json (mode 0600; on Windows %APPDATA%\gasho\senju.json, in the profile only its owner, the
//! administrators and the system can read).
use std::fs;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gasho_protocol::{DeviceKind, PairRequest, PairResponse};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    /// Base URL of the Gasho server, e.g. http://192.168.1.10:7742
    pub server: String,
    pub device_id: String,
    pub token: String,
    pub name: String,
}

/// GASHO_SENJU_CONFIG, else ~/.config/gasho/senju.json (%APPDATA%\gasho\senju.json on Windows).
pub fn credentials_path() -> PathBuf {
    if let Some(p) = std::env::var_os("GASHO_SENJU_CONFIG") {
        return PathBuf::from(p);
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default()
    } else {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(".config")
    };
    base.join("gasho").join("senju.json")
}

pub fn load_credentials(file: &Path) -> Result<Credentials, String> {
    let raw = fs::read_to_string(file).map_err(|_| {
        format!(
            "{} not found. Register gasho-senju first: gasho-senju register --server <url> --code <code>",
            file.display()
        )
    })?;
    let c: Credentials =
        serde_json::from_str(&raw).map_err(|e| format!("{}: {e}; register gasho-senju again", file.display()))?;
    if c.server.is_empty() || c.device_id.is_empty() || c.token.is_empty() {
        return Err(format!("{} is incomplete; register gasho-senju again", file.display()));
    }
    crate::runlog::secret(&c.token);
    Ok(c)
}

/// Writes a file beside `file` and renames it over, so that a save that fails, or ends on the way, leaves the
/// registration before. Through a link, the file it links to is replaced.
pub fn save_credentials(file: &Path, c: &Credentials) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        let mut d = fs::DirBuilder::new();
        d.recursive(true);
        #[cfg(unix)]
        d.mode(0o700);
        d.create(dir)?;
    }
    let mut text = serde_json::to_string_pretty(c).map_err(std::io::Error::other)?;
    text.push('\n');
    // A link to a file not there yet is written through too.
    let file = fs::canonicalize(file).unwrap_or_else(|_| match (fs::read_link(file), file.parent()) {
        (Ok(to), Some(dir)) => dir.join(to),
        _ => file.to_path_buf(),
    });
    let mut tmp = file.clone().into_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    // What a save that ended on the way left, with whatever mode it has.
    let _ = fs::remove_file(&tmp);
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    o.mode(0o600);
    let mut f = o.open(&tmp)?;
    let written = f.write_all(text.as_bytes()).and_then(|()| f.sync_all());
    drop(f);
    written.and_then(|()| fs::rename(&tmp, &file)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// `URL.origin`: http(s)://host[:port], without the default port, the path, the query and the fragment.
pub fn origin(url: &str) -> Result<String, String> {
    let (scheme, rest) = url.split_once("://").ok_or_else(|| format!("Invalid URL: {url}"))?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(format!("not an http(s) URL: {url}"));
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() {
        return Err(format!("Invalid URL: {url}"));
    }
    let host = match (scheme.as_str(), host.rsplit_once(':')) {
        ("http", Some((h, "80"))) | ("https", Some((h, "443"))) => h.to_string(),
        _ => host,
    };
    Ok(format!("{scheme}://{host}"))
}

/// http(s)://host:port -> ws(s)://host:port/ws/senju: the Gasho server's door for Senjus.
pub fn senju_url(server: &str) -> Result<String, String> {
    let base = origin(server)?;
    let (scheme, host) = base.split_once("://").unwrap_or(("http", &base));
    Ok(format!(
        "{}://{host}/ws/senju",
        if scheme == "https" { "wss" } else { "ws" }
    ))
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .new_agent()
}

/// Exchanges a registration code for this Senju's id and token.
pub fn register(server: &str, code: &str, name: &str) -> Result<Credentials, String> {
    let base = origin(server)?;
    let body = PairRequest {
        code: code.trim().to_string(),
        kind: DeviceKind::Senju,
        name: name.to_string(),
    };
    let mut res = agent()
        .post(&format!("{base}/api/pair"))
        .header("content-type", "application/json")
        .send(serde_json::to_string(&body).map_err(|e| e.to_string())?)
        .map_err(|e| format!("fetch failed: {e}"))?;
    let status = res.status();
    let text = res.body_mut().read_to_string().unwrap_or_default();
    let data: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
    match serde_json::from_value::<PairResponse>(data.clone()) {
        Ok(PairResponse {
            device_id,
            token: Some(token),
            name: given,
        }) if status.is_success() && !device_id.is_empty() && !token.is_empty() => Ok(Credentials {
            server: base,
            device_id,
            token,
            name: if given.is_empty() { name.to_string() } else { given },
        }),
        _ => {
            let why = data
                .get("error")
                .and_then(|e| e.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| status.canonical_reason().unwrap_or("").to_string());
            Err(format!("registration failed ({}): {why}", status.as_u16()))
        }
    }
}

/// The host of `origin`, without its user name and its port (an IPv6 address in its brackets).
fn host(origin: &str) -> &str {
    let authority = origin.split_once("://").map_or(origin, |(_, a)| a);
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    match host.rsplit_once(':') {
        Some((h, port)) if port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => host,
    }
}

/// Whether `host` is this machine, or one of Tailscale's (its addresses, and the names of its MagicDNS).
fn here_or_tailscale(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".ts.net") {
        return true;
    }
    // Tailscale's are in 100.64.0.0/10 and fd7a:115c:a1e0::/48.
    let v4 = |a: Ipv4Addr| a.is_loopback() || (a.octets()[0] == 100 && (a.octets()[1] & 0xc0) == 64);
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => v4(a),
        Ok(IpAddr::V6(a)) => match a.to_ipv4_mapped() {
            Some(a) => v4(a),
            None => a.is_loopback() || a.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        },
        Err(_) => false,
    }
}

/// What to tell the person of a registration with `server` over plain http, unless it is on this machine or at a
/// Tailscale address: as gasho-daemon tells.
pub fn http_warning(server: &str) -> Option<String> {
    let base = origin(server).ok()?;
    let host = host(&base);
    if !base.starts_with("http://") || here_or_tailscale(host) {
        return None;
    }
    Some(format!(
        "http://{host} is not encrypted: use it only on a network you trust. On a machine you take elsewhere, register \
         with the Gasho server's Tailscale address or an https:// URL"
    ))
}

/// Why `discover_hub` gives no URL.
#[derive(Debug, PartialEq, Eq)]
pub enum Undiscovered {
    /// The server did not say.
    Unsaid(String),
    /// It pointed where gasho-senju does not go by itself: the person registers it again.
    NotFollowed(String),
}

impl From<String> for Undiscovered {
    fn from(why: String) -> Undiscovered {
        Undiscovered::Unsaid(why)
    }
}

/// Whether gasho-senju goes by itself from the URL `from` to `to` (origins), as gasho-daemon does: to the same host only
/// (any port), and from http to https but not back. Else, where it was pointed to.
fn may_go(from: &str, to: &str) -> Result<(), String> {
    if from == to {
        Ok(())
    } else if to.contains('@') {
        Err("a URL with a user name".into())
    } else if host(from) != host(to) {
        Err(format!("another host ({to:?})"))
    } else if from.starts_with("https://") && !to.starts_with("https://") {
        Err(format!("http from https ({to:?})"))
    } else {
        Ok(())
    }
}

/// Where a redirect to `location` leads from the page at `path` of `base`: the origin, and the path with the query.
fn redirected(base: &str, path: &str, location: &str) -> Result<(String, String), String> {
    let location = location.split('#').next().unwrap_or("");
    let (scheme, _) = base.split_once("://").unwrap_or(("http", base));
    let absolute = if location.starts_with("//") {
        format!("{scheme}:{location}")
    } else if location.starts_with('/') {
        return Ok((base.to_string(), location.to_string()));
    } else if location.contains("://") {
        location.to_string()
    } else {
        let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
        return Ok((base.to_string(), format!("{dir}{location}")));
    };
    let to = origin(&absolute)?;
    let (_, rest) = absolute.split_once("://").unwrap_or(("", &absolute));
    let path = rest.find(['/', '?']).map_or("", |i| &rest[i..]);
    let slash = if path.starts_with('/') { "" } else { "/" };
    Ok((to, format!("{slash}{path}")))
}

/// How long the server has to say where the Gasho server is, with its redirects.
const DISCOVER: Duration = Duration::from_secs(5);
const MAX_REDIRECTS: usize = 10;

/// Where `server` says the Gasho server now is: its `/.well-known/gasho-hub` answers `{"hub":"http://<host>:7742"}` once
/// the screen (gasho-web) has taken over its port (4rtofl/Gasho.Epic#4), as gasho-daemon follows it. Only a URL that
/// gasho-senju may go to by itself (`may_go`), found through redirects that it may follow as well.
pub fn discover_hub(server: &str) -> Result<String, Undiscovered> {
    let registered = origin(server)?;
    // The redirects are followed here, one by one, where they may be.
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0);
    #[cfg(test)]
    let config = config.tls_config(tests::trusting());
    let agent = config.build().new_agent();
    let end = Instant::now() + DISCOVER;
    let (mut base, mut path) = (registered.clone(), "/.well-known/gasho-hub".to_string());
    for _ in 0..=MAX_REDIRECTS {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let mut res = agent
            .get(&format!("{base}{path}"))
            .config()
            .timeout_global(Some(left))
            .build()
            .header("accept", "application/json")
            .call()
            .map_err(|e| format!("fetch failed: {e}"))?;
        let location = res.headers().get("location").and_then(|l| l.to_str().ok());
        if res.status().is_redirection()
            && let Some(location) = location
        {
            let (to, rest) = redirected(&base, &path, location)?;
            may_go(&base, &to).map_err(Undiscovered::NotFollowed)?;
            (base, path) = (to, rest);
            continue;
        }
        if !res.status().is_success() {
            return Err(format!("{base}{path}: {}", res.status().as_u16()).into());
        }
        let text = res
            .body_mut()
            .with_config()
            .limit(64 * 1024)
            .read_to_string()
            .map_err(|e| e.to_string())?;
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("not JSON: {e}"))?;
        let hub = v
            .get("hub")
            .and_then(|h| h.as_str())
            .ok_or_else(|| "no hub in the answer".to_string())?;
        let hub = origin(hub)?;
        may_go(&registered, &hub).map_err(Undiscovered::NotFollowed)?;
        return Ok(hub);
    }
    Err(format!("{registered}: too many redirects, or too slow").into())
}

/// Writes `server` into the registration in `file`, keeping the rest, when it still holds `device_id`'s.
pub fn move_server(file: &Path, device_id: &str, server: &str) -> Result<(), String> {
    let mut c = load_credentials(file)?;
    if c.device_id != device_id {
        return Err(format!("{} now holds another registration", file.display()));
    }
    c.server = server.to_string();
    save_credentials(file, &c).map_err(|e| format!("{}: {e}", file.display()))
}

#[cfg(test)]
pub(crate) mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// The certificate of the tests' own https server (127.0.0.1 and localhost, until 2126), in DER: hub/tests.rs has
    /// its key.
    pub(crate) const CERTIFICATE: &str = "\
        MIIBvjCCAWSgAwIBAgIUH/XWypHPdmQQsh62LCp7yxO+MWwwCgYIKoZIzj0EAwIwHDEaMBgGA1UEAwwRZ2FzaG8tc2VuanUgdGVz\
        dHMwIBcNMjYxMjIyMTM0OTQ3WhgPMjEyNjExMjgxMzQ5NDdaMBwxGjAYBgNVBAMMEWdhc2hvLXNlbmp1IHRlc3RzMFkwEwYHKoZI\
        zj0CAQYIKoZIzj0DAQcDQgAE2UhaZAajQNkmPc+7g76agsTbh9ovhCwSVelVK/m1tN/YXolXspIa2rOLdUSFLPVITYh8Nkms0m4c\
        jvnr2Jzc/aOBgTB/MB0GA1UdDgQWBBQgmr7kbQNb2VNkMF0VhUeki+Z0GjAfBgNVHSMEGDAWgBQgmr7kbQNb2VNkMF0VhUeki+Z0\
        GjAaBgNVHREEEzARgglsb2NhbGhvc3SHBH8AAAEwDAYDVR0TAQH/BAIwADATBgNVHSUEDDAKBggrBgEFBQcDATAKBggqhkjOPQQD\
        AgNIADBFAiEAgBG9xndRma4akQss6GDVWjEjgK0FEByy8hEEfGAkVgECID3kYOTg0ztf3bWyQ3LxlIcd6PnKQLO8HrIewIjuq1TO";

    /// Trusts the tests' own https server.
    pub(crate) fn trusting() -> ureq::tls::TlsConfig {
        use base64::Engine;
        let der = base64::engine::general_purpose::STANDARD.decode(CERTIFICATE).unwrap();
        let root = ureq::tls::Certificate::from_der(&der).to_owned();
        ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::new_with_certs(&[root]))
            .build()
    }

    #[test]
    fn urls_are_made_as_gasho_daemon_makes_them() {
        assert_eq!(origin("http://Host:80/x?y").unwrap(), "http://host");
        assert_eq!(origin("https://h:7740/").unwrap(), "https://h:7740");
        assert!(origin("ftp://h").is_err());
        assert!(origin("h:7740").is_err());
        assert_eq!(senju_url("http://h:7740").unwrap(), "ws://h:7740/ws/senju");
        assert_eq!(senju_url("https://h").unwrap(), "wss://h/ws/senju");
    }

    #[test]
    fn it_goes_by_itself_to_the_same_host_and_from_http_to_https_only() {
        let goes = |from: &str, to: &str| may_go(&origin(from).unwrap(), &origin(to).unwrap()).is_ok();
        // Another port of the same host.
        assert!(goes("http://h:7740", "http://h:7742"));
        assert!(goes("http://h:7740", "http://H"));
        assert!(goes("https://h", "https://h:7742"));
        assert!(goes("http://192.168.1.10:7740", "http://192.168.1.10:7742"));
        assert!(goes("http://[fd00::1]:7740", "http://[fd00::1]:7742"));
        assert!(goes("http://[fd00::1]", "http://[fd00::1]:7742"));
        // From http to https, not back.
        assert!(goes("http://h:7740", "https://h"));
        assert!(!goes("https://h", "http://h"));
        assert!(!goes("https://h:7740", "http://h:7742"));
        // Another host.
        assert!(!goes("http://h:7740", "http://other:7742"));
        assert!(!goes("http://h:7740", "https://other"));
        assert!(!goes("http://h:7740", "http://h.other:7742"));
        assert!(!goes("http://192.168.1.10:7740", "http://192.168.1.11:7740"));
        assert!(!goes("http://[fd00::1]:7740", "http://[fd00::2]:7740"));
        assert!(!goes("http://h:7740", "http://h:7742.other"));
        // A user name.
        assert!(!goes("http://h:7740", "http://user@h:7742"));
        assert!(!goes("http://h:7740", "http://user:pass@h:7742"));
        assert!(!goes("http://h:7740", "http://h:7742@other"));
        // A registration that has one already stays as it is, and goes on.
        assert!(goes("http://user@h:7740", "http://user@h:7740"));
        assert!(goes("http://user@h:7740", "http://h:7742"));
    }

    #[test]
    fn a_redirect_leads_where_its_location_says() {
        let to = |location: &str| redirected("https://h:1", "/.well-known/gasho-hub", location);
        let at = |base: &str, path: &str| -> Result<(String, String), String> { Ok((base.into(), path.into())) };
        assert_eq!(to("http://Other:2/a?b#c"), at("http://other:2", "/a?b"));
        assert_eq!(to("https://h"), at("https://h", "/"));
        assert_eq!(to("https://h?b"), at("https://h", "/?b"));
        assert_eq!(to("//other/a"), at("https://other", "/a"));
        assert_eq!(to("/a/b?c=http://d"), at("https://h:1", "/a/b?c=http://d"));
        assert_eq!(to("a"), at("https://h:1", "/.well-known/a"));
        assert!(to("ftp://h/a").is_err());
        assert!(to("https:///a").is_err());
    }

    #[test]
    fn plain_http_is_warned_of_except_to_this_machine_and_tailscale() {
        for quiet in [
            "https://hub.example",
            "https://192.168.1.10:7742",
            "http://localhost:7742",
            "http://gasho.localhost:7742",
            "http://127.0.0.1:7742",
            "http://127.1.2.3",
            "http://[::1]:7742",
            "http://[::ffff:127.0.0.1]:7742",
            "http://100.64.0.1:7742",
            "http://100.127.255.254:7742",
            "http://[fd7a:115c:a1e0::1]:7742",
            "http://desk.tail1234.ts.net:7742",
            "http://desk.tail1234.ts.net.:7742",
        ] {
            assert_eq!(http_warning(quiet), None, "{quiet}");
        }
        for warned in [
            "http://192.168.1.10:7742",
            "http://10.0.0.1:7742",
            "http://172.16.0.1",
            "http://203.0.113.1:7742",
            "http://100.63.255.255:7742",
            "http://100.128.0.1:7742",
            "http://[fd00::1]:7742",
            "http://[2001:db8::1]:7742",
            "http://desk:7742",
            "http://desk.local:7742",
            "http://hub.example",
            "http://localhost.example:7742",
            "http://tail.ts.net.example:7742",
        ] {
            assert!(http_warning(warned).is_some(), "{warned}");
        }
        // A password in the URL is not told.
        let told = http_warning("http://user:pass@desk:7742").unwrap();
        assert!(told.contains("http://desk") && !told.contains("pass"), "{told}");
    }

    #[test]
    fn the_registration_is_kept_for_its_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("gasho").join("senju.json");
        let c = Credentials {
            server: "http://h:7740".into(),
            device_id: "d1".into(),
            token: "t".into(),
            name: "desk".into(),
        };
        save_credentials(&file, &c).unwrap();
        assert_eq!(load_credentials(&file).unwrap(), c);
        #[cfg(unix)]
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["deviceId"], "d1");
        move_server(&file, "d1", "http://h:7742").unwrap();
        assert_eq!(load_credentials(&file).unwrap().server, "http://h:7742");
        assert!(move_server(&file, "d2", "http://x").is_err());
        assert!(load_credentials(&dir.path().join("none.json")).is_err());
    }

    fn registration(server: &str) -> Credentials {
        Credentials {
            server: server.into(),
            device_id: "d1".into(),
            token: "t".into(),
            name: "desk".into(),
        }
    }

    /// The names of the files in `dir`.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// The Gasho server's URL changes in a process that may write nothing into a file (`ulimit -f 0`): the write fails,
    /// as on a full disk, or, where SIGXFSZ is not ignored, the process ends there.
    #[cfg(unix)]
    #[test]
    fn a_save_that_fails_or_ends_on_the_way_leaves_the_registration_before() {
        const MOVES: &str = "GASHO_SENJU_TEST_MOVES";
        if let Some(file) = std::env::var_os(MOVES) {
            // The process started below.
            assert!(move_server(Path::new(&file), "d1", "http://h:7742").is_err());
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("senju.json");
        let before = registration("http://h:7740");
        save_credentials(&file, &before).unwrap();
        for (ignore, code) in [("trap '' XFSZ; ", Some(0)), ("", None)] {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("{ignore}ulimit -f 0; exec \"$0\" \"$@\""))
                .arg(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("credentials::tests::a_save_that_fails_or_ends_on_the_way_leaves_the_registration_before")
                .env(MOVES, &file)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), code, "{out:?}");
            assert_eq!(load_credentials(&file), Ok(before.clone()));
            if code.is_some() {
                assert_eq!(names(dir.path()), ["senju.json"]);
            }
        }
        move_server(&file, "d1", "http://h:7742").unwrap();
        assert_eq!(load_credentials(&file), Ok(registration("http://h:7742")));
        assert_eq!(names(dir.path()), ["senju.json"]);
    }

    #[test]
    fn a_save_replaces_the_registration_and_what_a_save_before_it_left() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("senju.json");
        for f in [&file, &dir.path().join("senju.json.tmp")] {
            fs::write(f, "x".repeat(4096)).unwrap();
            #[cfg(unix)]
            fs::set_permissions(f, fs::Permissions::from_mode(0o644)).unwrap();
        }
        save_credentials(&file, &registration("http://h:7740")).unwrap();
        assert_eq!(load_credentials(&file), Ok(registration("http://h:7740")));
        #[cfg(unix)]
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(names(dir.path()), ["senju.json"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_registration_that_is_a_link_stays_one() {
        let dir = tempfile::tempdir().unwrap();
        let (file, kept) = (dir.path().join("senju.json"), dir.path().join("kept.json"));
        std::os::unix::fs::symlink("kept.json", &file).unwrap();
        // The file it links to is not there yet, then is.
        save_credentials(&file, &registration("http://h:7740")).unwrap();
        assert_eq!(load_credentials(&kept), Ok(registration("http://h:7740")));
        move_server(&file, "d1", "http://h:7742").unwrap();
        assert_eq!(load_credentials(&kept), Ok(registration("http://h:7742")));
        assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
        assert_eq!(names(dir.path()), ["kept.json", "senju.json"]);
    }
}
