//! The update check: GitHub Releases of the BetterSPICE repo
//! itself (owner 2026-11-07: source and releases in one repo, private until it leaves beta, public after). One release per version, tag `betterspice-v<version>`, carrying the packages, `app.json` and its signature:
//!
//!   {"format": 1, "app": "betterspice", "version": "0.2.1", "commit": "abc1234", "date": "2026-11-07", "notes": "...",
//!    "packages": [{"asset": "BetterSPICE-0.2.1-Windows-Patch.exe", "platform": "windows-x64", "kind": "patch",
//!                  "min_from": "0.2.0", "size": n, "sha256": "64 hex"}, ...]}
//!
//! Read access while the repo is private: one fine-grained token, Contents read-only on it, in `update.json` ({"repo", "token"})
//! beside the app or in the settings folder. With no token the app asks anonymously, which is all it needs once the repo is
//! public. BS_UPDATE_TOKEN overrides it (tests). The token is never logged or shown. Pre-releases are offered
//! only with BS_UPDATE_PRERELEASE=1 (the update tests' builds).
//!
//! First source (M3): a small signed file on the project's own site, `<site>/latest.json` with `latest.json.sig` (the same
//! Ed25519 key as `app.json`; the file is `app.json` of the newest stable release plus `download_base`, the folder the package
//! files are downloaded from). GitHub's API is asked only when the site's file can't be had or does not verify, so a public
//! repo's anonymous limit (60 requests an hour per address) is not spent by every start. See docs/RELEASING.md.
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{patch, sign, version, APP};

pub const REPO: &str = "arwidcool/BetterSPICE";
const API: &str = "https://api.github.com";

/// The API address. BS_UPDATE_API replaces it for the update tests (a mock server on this PC), and only for a local
/// address, so no setting can send the token to another host.
/// True only when the host of `v` is exactly a loopback address: "http://localhost.example.com" or
/// "http://127.0.0.1.example.com" must not pass, or a setting could send the token to another host.
fn is_local_base(v: &str) -> bool {
    let Some(rest) = v.strip_prefix("http://") else { return false };
    let host_end = rest.find(|c| c == '/' || c == '?' || c == '#').unwrap_or(rest.len());
    let auth = &rest[..host_end];
    if auth.contains('@') {
        return false;
    }
    // the authority is the host, then nothing or ":port" with digits only
    let (host, rest) = if auth.starts_with('[') {
        match auth.find(']') { Some(i) => (&auth[..=i], &auth[i + 1..]), None => return false }
    } else {
        match auth.find(':') { Some(i) => (&auth[..i], &auth[i..]), None => (auth, "") }
    };
    let port_ok = rest.is_empty() || (rest.len() > 1 && rest.starts_with(':') && rest[1..].bytes().all(|c| c.is_ascii_digit()));
    port_ok && matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// `is_local_base` for the other modules of the crate (the bug report's test address, bugreport.rs).
pub(crate) fn is_local(v: &str) -> bool {
    is_local_base(v)
}

/// An agent for one plain request with no token (the bug report): the platform's certificates, no proxy for a local test
/// server, no redirects, an HTTP error status as an answer.
pub(crate) fn plain_agent(url: &str, body_timeout: Duration) -> ureq::Agent {
    agent(body_timeout.as_secs().max(1), url)
}

fn api_base() -> String {
    match std::env::var("BS_UPDATE_API") {
        Ok(v) if is_local_base(&v) => v.trim_end_matches('/').to_string(),
        _ => API.to_string(),
    }
}
/// Where the signed latest.json lives. BS_UPDATE_SITE replaces it for the update tests, for a local address only.
const SITE: &str = "https://bspicesim.com/update";
const LATEST: &str = "latest.json";
const LATEST_SIGNATURE: &str = "latest.json.sig";

fn site_base() -> String {
    match std::env::var("BS_UPDATE_SITE") {
        Ok(v) if is_local_base(&v) => v.trim_end_matches('/').to_string(),
        _ => SITE.to_string(),
    }
}
const MANIFEST: &str = "app.json";
const SIGNATURE: &str = "app.json.sig";
const CONFIG_NAME: &str = "update.json";
const UA: &str = "BetterSPICE-Update";
const TAG_PREFIX: &str = "betterspice-v";
/// A dropped connection is resumed; this many tries in a row without a new byte end the download.
const DOWNLOAD_TRIES: u32 = 6;
const EXPIRY_WARN_DAYS: i64 = 30;
/// The most of one server answer the update check keeps in memory: a bigger answer is refused, not held, so a
/// broken or hostile server cannot fill the memory this runs in.
const MAX_ANSWER: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Access {
    pub repo: String,
    #[serde(skip)]
    pub token: String,
    /// where the token came from; "" when this PC has none
    pub source: String,
}

/// BS_UPDATE_TOKEN, else update.json in the first of `dirs` that has one.
pub fn access(dirs: &[PathBuf]) -> Access {
    if let Ok(t) = std::env::var("BS_UPDATE_TOKEN") {
        if !t.trim().is_empty() {
            return Access { repo: std::env::var("BS_UPDATE_REPO").unwrap_or_else(|_| REPO.into()), token: t.trim().into(), source: "environment".into() };
        }
    }
    for d in dirs {
        let p = d.join(CONFIG_NAME);
        let Some(v) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { continue };
        if let Some(t) = v.get("token").and_then(|t| t.as_str()).filter(|t| !t.trim().is_empty()) {
            let repo = v.get("repo").and_then(|r| r.as_str()).unwrap_or(REPO).to_string();
            return Access { repo, token: t.trim().into(), source: p.display().to_string() };
        }
    }
    Access { repo: REPO.into(), token: String::new(), source: String::new() }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManifestPackage {
    pub asset: String,
    pub platform: String,
    /// patch, setup, deb, arch, appimage
    pub kind: String,
    #[serde(default)]
    pub min_from: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub app: String,
    pub version: String,
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub notes: String,
    /// latest.json only: the folder the package files are downloaded from (a github.com release folder of this repo)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub download_base: String,
    pub packages: Vec<ManifestPackage>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Package {
    pub asset: String,
    pub platform: String,
    pub kind: String,
    pub size: u64,
    pub sha256: String,
    #[serde(skip)]
    pub url: String,
    /// GitHub's own "sha256:..." when it gives one
    #[serde(skip)]
    pub digest: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Update {
    pub version: String,
    pub tag: String,
    pub date: String,
    pub commit: String,
    pub notes: String,
    /// None: this version exists, but not as something this copy can install (the note in the app says what to do)
    pub package: Option<Package>,
    pub prerelease: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CheckResult {
    /// false only when the server could not be asked
    pub ok: bool,
    pub update: Option<Update>,
    /// the newest version on the server
    pub latest: String,
    pub error: String,
    /// a word for the user about the token running out
    pub warning: String,
    /// GitHub's anonymous limit is used up (the message in `error` says when it asks again); the app stays quiet about it
    #[serde(default)]
    pub rate_limited: bool,
    /// where the answer came from: "site" (the signed latest.json), "github"
    #[serde(default)]
    pub source: String,
}

fn agent(body_timeout_s: u64, url: &str) -> ureq::Agent {
    // the system's certificate store, not a list of our own: on one test PC only Windows could complete the chain
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let mut cfg = ureq::Agent::config_builder();
    // a local test server is asked directly: ureq takes a proxy from HTTP_PROXY / HTTPS_PROXY / ALL_PROXY by itself, and a
    // plain http request through it carried the token in clear text to the proxy's host (HO3)
    if is_local_base(url) {
        cfg = cfg.proxy(None);
    }
    cfg
        .tls_config(tls)
        .http_status_as_error(false)
        // by hand: the asset's storage host must not get the token
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(body_timeout_s)))
        .build()
        .new_agent()
}

type Resp = ureq::http::Response<ureq::Body>;

/// A GET with the token; a redirect is followed once without it (GitHub's signed storage link).
fn open(url: &str, token: &str, accept: &str, start: u64, body_timeout_s: u64) -> Result<Resp, String> {
    let a = agent(body_timeout_s, url);
    let mut q = a.get(url).header("User-Agent", UA).header("Accept", accept).header("X-GitHub-Api-Version", "2022-11-28");
    if !token.is_empty() {
        q = q.header("Authorization", &format!("Bearer {token}"));
    }
    if start > 0 {
        q = q.header("Range", &format!("bytes={start}-"));
    }
    let r = q.call().map_err(|e| e.to_string())?;
    if r.status().is_redirection() {
        let to = r.headers().get("location").and_then(|v| v.to_str().ok()).ok_or("a redirect with no address")?.to_string();
        let mut q = a.get(&to).header("User-Agent", UA);
        if start > 0 {
            q = q.header("Range", &format!("bytes={start}-"));
        }
        return q.call().map_err(|e| e.to_string());
    }
    Ok(r)
}

/// (status, body, token expiry header, rate-limit reset time when the limit is used up)
type Got = (u16, Vec<u8>, String, String);

/// One answer's body, kept only up to [`MAX_ANSWER`].
fn read_answer(body: &mut ureq::Body) -> Result<Vec<u8>, ureq::Error> {
    body.with_config().limit(MAX_ANSWER).read_to_vec()
}

fn get_bytes(url: &str, token: &str, accept: &str) -> Result<Got, String> {
    let mut last = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(1 + 2 * (attempt - 1)));
        }
        match open(url, token, accept, 0, 60) {
            Ok(mut r) => {
                let st = r.status().as_u16();
                let exp = r.headers().get("github-authentication-token-expiration").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                let hv = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").trim().to_string();
                let reset = if hv("x-ratelimit-remaining") == "0" { hv("x-ratelimit-reset") } else { String::new() };
                match read_answer(r.body_mut()) {
                    Ok(b) if st < 500 => return Ok((st, b, exp, reset)),
                    Ok(_) => last = format!("the server answered HTTP {st}"),
                    Err(e) => last = e.to_string(),
                }
            }
            Err(e) => last = e,
        }
    }
    Err(format!("server not reachable ({last})"))
}

/// HH:MM UTC of a unix time, "" when it is not one.
fn clock_utc(secs: &str) -> String {
    match secs.parse::<u64>() {
        Ok(t) if t > 0 => format!("{:02}:{:02} UTC", t % 86400 / 3600, t % 3600 / 60),
        _ => String::new(),
    }
}

/// Is this answer GitHub's "too many requests from this address"?
fn rate_limited(status: u16, body: &[u8], reset: &str) -> bool {
    if status != 403 && status != 429 {
        return false;
    }
    let msg = serde_json::from_slice::<serde_json::Value>(body).ok().and_then(|v| v.get("message").and_then(|m| m.as_str()).map(|m| m.to_lowercase())).unwrap_or_default();
    status == 429 || !reset.is_empty() || msg.contains("rate limit")
}

fn rate_limit_text(body: &[u8], reset: &str, has_token: bool) -> String {
    let when = clock_utc(reset);
    let again = if when.is_empty() { "in about an hour".to_string() } else { format!("after {when}") };
    let who = if has_token { "The update access has" } else { "GitHub allows 60 checks an hour from one network address without a token, and this one has" };
    let said = serde_json::from_slice::<serde_json::Value>(body).ok().and_then(|v| v.get("message").and_then(|m| m.as_str()).map(String::from)).unwrap_or_default();
    let said = if said.is_empty() { String::new() } else { format!(" ({said})") };
    format!("The rate limit of the update server is used up: {who} used them{said}. Nothing is wrong with BetterSPICE: it asks again {again}")
}

fn why(status: u16, body: &[u8]) -> String {
    let msg = serde_json::from_slice::<serde_json::Value>(body).ok().and_then(|v| v.get("message").and_then(|m| m.as_str()).map(String::from)).unwrap_or_default();
    let base = match status {
        401 => "the server refused the app's update access (the token expired or was deleted)".to_string(),
        403 => "the server refused: rate limit or no access".to_string(),
        404 => "the update repository was not found (or the token can't see it)".to_string(),
        s => format!("HTTP {s}"),
    };
    if msg.is_empty() { base } else { format!("{base} ({msg})") }
}

#[derive(Deserialize, Clone, Debug)]
struct RelAsset {
    name: String,
    url: String,
    #[serde(default)]
    digest: Option<String>,
}
#[derive(Deserialize, Clone, Debug)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<RelAsset>,
}

/// The days until `2026-12-31 23:59:59 UTC`, from the date alone.
fn days_until(exp: &str) -> Option<i64> {
    let (y, rest) = exp.split_once('-')?;
    let (m, rest) = rest.split_once('-')?;
    let (y, m, d): (i64, i64, i64) = (y.parse().ok()?, m.parse().ok()?, rest.get(..2)?.parse().ok()?);
    // days from civil
    let yy = if m <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let target = era * 146097 + doe - 719468;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64 / 86400;
    Some(target - now)
}

/// Pick what this copy installs from a release: its platform's patch when the patch reaches this version, else the
/// platform's whole package.
pub fn choose<'a>(packages: &'a [ManifestPackage], platform: &str, current: &str) -> Option<&'a ManifestPackage> {
    let mine: Vec<_> = packages.iter().filter(|p| p.platform == platform).collect();
    mine.iter().find(|p| p.kind == "patch" && !version::newer(&p.min_from, current)).or_else(|| mine.iter().find(|p| p.kind != "patch" && p.kind != "dmg" && p.kind != "pkg")).copied()
}

/// One plain request to the site, no token and no retries (the fallback is GitHub).
fn site_get(url: &str) -> Result<Vec<u8>, String> {
    let mut r = open(url, "", "application/json", 0, 30)?;
    let st = r.status().as_u16();
    if st != 200 {
        return Err(format!("HTTP {st}"));
    }
    r.body_mut().with_config().limit(1024 * 1024).read_to_vec().map_err(|e| e.to_string())
}

/// The signed latest.json of the site. Err: it can't be used (not there, not signed by the release key, not this app),
/// and the caller asks GitHub instead.
fn check_site(current: &str, platform: &str, public_key: &str) -> Result<CheckResult, String> {
    let base = site_base();
    let text = site_get(&format!("{base}/{LATEST}"))?;
    let sig = site_get(&format!("{base}/{LATEST_SIGNATURE}"))?;
    if !sign::verify(&text, &String::from_utf8_lossy(&sig), public_key) {
        return Err("its signature does not match".into());
    }
    let m: Manifest = serde_json::from_slice(&text).map_err(|e| format!("can't be read ({e})"))?;
    if m.app != APP || m.format != 1 || m.version.is_empty() {
        return Err("it is not this app's manifest".into());
    }
    let mut out = CheckResult { ok: true, latest: m.version.clone(), source: "site".into(), ..Default::default() };
    if !version::newer(&m.version, current) {
        return Ok(out);
    }
    // the files come from this repo's release folder on github.com (or a local test server), nowhere else
    let gh = format!("https://github.com/{REPO}/releases/download/");
    let dl = m.download_base.trim_end_matches('/').to_string();
    if !(m.download_base.starts_with(&gh) || is_local_base(&m.download_base)) || dl.contains("..") {
        return Err("its download folder is not this app's".into());
    }
    let package = choose(&m.packages, platform, current).and_then(|p| {
        if p.asset.contains('/') || p.asset.contains('\\') || p.asset.contains("..") {
            return None;
        }
        Some(Package { asset: p.asset.clone(), platform: p.platform.clone(), kind: p.kind.clone(), size: p.size, sha256: p.sha256.to_lowercase(), url: format!("{dl}/{}", p.asset), digest: String::new() })
    });
    out.update = Some(Update { version: m.version.clone(), tag: format!("{TAG_PREFIX}{}", m.version), date: m.date, commit: m.commit, notes: m.notes, package, prerelease: false });
    Ok(out)
}

/// Is there a newer version than `current` for this platform? The site's signed latest.json first (stable releases only),
/// GitHub's API when that can't be used.
pub fn check(acc: &Access, current: &str, platform: &str, public_key: &str) -> CheckResult {
    let prerelease = std::env::var("BS_UPDATE_PRERELEASE").as_deref() == Ok("1");
    let site_failed = if prerelease {
        String::new()
    } else {
        match check_site(current, platform, public_key) {
            Ok(r) => return r,
            Err(e) => e,
        }
    };
    let mut out = check_github(acc, current, platform, public_key, prerelease);
    // the site's reason is added only when GitHub could not answer either
    if !out.ok && !site_failed.is_empty() && !out.rate_limited {
        out.error = format!("{} (the update file on the project's site: {site_failed})", out.error);
    }
    out
}

fn check_github(acc: &Access, current: &str, platform: &str, public_key: &str, prerelease: bool) -> CheckResult {
    let mut out = CheckResult::default();
    let mut rels: Vec<Release> = vec![];
    for page in 1..=5 {
        let (st, body, exp, reset) = match get_bytes(&format!("{}/repos/{}/releases?per_page=100&page={page}", api_base(), acc.repo), &acc.token, "application/vnd.github+json") {
            Ok(x) => x,
            Err(e) => {
                out.error = e;
                return out;
            }
        };
        if st != 200 {
            if rate_limited(st, &body, &reset) {
                out.rate_limited = true;
                out.error = rate_limit_text(&body, &reset, !acc.token.is_empty());
                return out;
            }
            out.error = if st == 404 && acc.token.is_empty() { format!("this copy has no access to the private releases ({CONFIG_NAME} beside the app). A patch file installs without it") } else { why(st, &body) };
            return out;
        }
        if page == 1 {
            if let Some(d) = days_until(&exp).filter(|d| *d < EXPIRY_WARN_DAYS) {
                out.warning = format!("The update access runs out in {d} days ({}): a new token is needed before then", exp.get(..10).unwrap_or(&exp));
            }
        }
        let list: Vec<Release> = match serde_json::from_slice(&body) {
            Ok(l) => l,
            Err(e) => {
                out.error = format!("the server's answer can't be read ({e})");
                return out;
            }
        };
        let n = list.len();
        rels.extend(list.into_iter().filter(|r| !r.draft));
        if n < 100 {
            break;
        }
    }
    let mut mine: Vec<(String, Release)> = rels.into_iter().filter(|r| prerelease || !r.prerelease).filter_map(|r| r.tag_name.strip_prefix(TAG_PREFIX).map(String::from).map(|v| (v, r))).collect();
    mine.sort_by(|a, b| version::compare(&b.0, &a.0));
    out.ok = true;
    out.source = "github".into();
    out.latest = mine.first().map(|x| x.0.clone()).unwrap_or_default();
    for (ver, rel) in &mine {
        if !version::newer(ver, current) {
            break;
        }
        let fetch = |name: &str| -> Result<Vec<u8>, String> {
            let a = rel.assets.iter().find(|a| a.name == name).ok_or(format!("{}: no {name}", rel.tag_name))?;
            let (st, b, _, _) = get_bytes(&a.url, &acc.token, "application/octet-stream")?;
            if st == 200 { Ok(b) } else { Err(format!("{}: {name} not read ({})", rel.tag_name, why(st, &b))) }
        };
        let (text, sig) = match (fetch(MANIFEST), fetch(SIGNATURE)) {
            (Ok(t), Ok(s)) => (t, s),
            (Err(e), _) | (_, Err(e)) => {
                out.warning = e;
                continue;
            }
        };
        if !sign::verify(&text, &String::from_utf8_lossy(&sig), public_key) {
            out.warning = format!("{}: its signature does not match, so it is not offered", rel.tag_name);
            continue;
        }
        let Ok(m) = serde_json::from_slice::<Manifest>(&text) else { continue };
        if m.app != APP || m.version != *ver {
            continue;
        }
        let package = choose(&m.packages, platform, current).and_then(|p| {
            let a = rel.assets.iter().find(|a| a.name == p.asset)?;
            Some(Package { asset: p.asset.clone(), platform: p.platform.clone(), kind: p.kind.clone(), size: p.size, sha256: p.sha256.to_lowercase(), url: a.url.clone(), digest: a.digest.clone().unwrap_or_default() })
        });
        out.update = Some(Update { version: ver.clone(), tag: rel.tag_name.clone(), date: m.date, commit: m.commit, notes: m.notes, package, prerelease: rel.prerelease });
        break;
    }
    out
}

pub struct Cancelled;

/// What does not match (empty: the file is the package).
pub fn verified(path: &Path, p: &Package) -> Vec<&'static str> {
    if !path.is_file() {
        return vec!["file"];
    }
    let mut bad = vec![];
    if std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) != p.size {
        bad.push("size");
    }
    let sha = patch::sha256_file(path).unwrap_or_default();
    if sha != p.sha256 {
        bad.push("SHA-256");
    }
    if let Some(d) = p.digest.strip_prefix("sha256:") {
        if d.to_lowercase() != sha {
            bad.push("server digest");
        }
    }
    bad
}

enum Fetch {
    Done,
    Retry(String),
    Hard(String),
    Cancelled,
}

fn fetch_into(part: &Path, p: &Package, token: &str, progress: &mut impl FnMut(u64, u64), cancel: &impl Fn() -> bool) -> Fetch {
    let mut have = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if have > p.size {
        let _ = std::fs::remove_file(part);
        have = 0;
    }
    if have == p.size {
        return Fetch::Done;
    }
    let mut r = match open(&p.url, token, "application/octet-stream", have, 600) {
        Ok(r) => r,
        Err(e) => return Fetch::Retry(e),
    };
    let st = r.status().as_u16();
    let append = match st {
        206 if have > 0 => true,
        200 => {
            have = 0;
            false
        }
        416 if have > 0 => {
            let _ = std::fs::remove_file(part);
            return Fetch::Retry("the server could not resume the download".into());
        }
        s if s >= 500 || s == 429 => return Fetch::Retry(format!("the server answered HTTP {s}")),
        s => return Fetch::Hard(why(s, &[])),
    };
    let f = if append { std::fs::OpenOptions::new().append(true).open(part) } else { std::fs::File::create(part) };
    let mut f = match f {
        Ok(f) => f,
        Err(e) => return Fetch::Hard(format!("{}: {e}", part.display())),
    };
    let mut rd = r.body_mut().with_config().limit(u64::MAX).reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = have;
    loop {
        if cancel() {
            return Fetch::Cancelled;
        }
        let n = match rd.read(&mut buf) {
            Ok(n) => n,
            Err(e) => return Fetch::Retry(e.to_string()),
        };
        if n == 0 {
            break;
        }
        if let Err(e) = f.write_all(&buf[..n]) {
            return Fetch::Hard(format!("{}: {e}", part.display()));
        }
        done += n as u64;
        progress(done.min(p.size), p.size);
    }
    let _ = f.sync_all();
    if done < p.size {
        return Fetch::Retry(format!("the connection ended at {done} of {} bytes", p.size));
    }
    Fetch::Done
}

/// The package in `folder`, checked. A copy already there that checks is used again; a dropped connection is resumed
/// (6 tries in a row with no progress); a file that doesn't check is fetched once more from the start, then refused.
pub fn download(acc: &Access, p: &Package, folder: &Path, mut progress: impl FnMut(u64, u64), cancel: impl Fn() -> bool) -> Result<PathBuf, String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let final_path = folder.join(&p.asset);
    if final_path.exists() {
        if verified(&final_path, p).is_empty() {
            progress(p.size, p.size);
            return Ok(final_path);
        }
        let _ = std::fs::remove_file(&final_path);
    }
    let part = folder.join(format!("{}.part", p.asset));
    let mut tries = 0;
    let mut fresh_start = false;
    loop {
        let before = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        match fetch_into(&part, p, &acc.token, &mut progress, &cancel) {
            Fetch::Done => {}
            Fetch::Cancelled => {
                let _ = std::fs::remove_file(&part);
                return Err("cancelled".into());
            }
            Fetch::Hard(e) => {
                let _ = std::fs::remove_file(&part);
                return Err(format!("download failed ({e})"));
            }
            Fetch::Retry(e) => {
                let after = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                tries = if after > before { 1 } else { tries + 1 };
                if tries >= DOWNLOAD_TRIES {
                    return Err(format!("download failed after {tries} tries ({e}). What arrived is kept, the next try goes on from there"));
                }
                let wait = (1u64 << tries).min(15);
                for _ in 0..wait * 10 {
                    if cancel() {
                        let _ = std::fs::remove_file(&part);
                        return Err("cancelled".into());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                continue;
            }
        }
        let bad = verified(&part, p);
        if bad.is_empty() {
            break;
        }
        let _ = std::fs::remove_file(&part);
        if fresh_start {
            return Err(format!("the downloaded file is not the release: {} does not match. It was deleted and nothing was installed", bad.join(", ")));
        }
        fresh_start = true;
    }
    std::fs::rename(&part, &final_path).map_err(|e| format!("{}: {e}", final_path.display()))?;
    // earlier downloads: only the new one is kept
    if let Ok(rd) = std::fs::read_dir(folder) {
        for e in rd.flatten() {
            if e.path() != final_path {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pk(asset: &str, platform: &str, kind: &str, min_from: &str) -> ManifestPackage {
        ManifestPackage { asset: asset.into(), platform: platform.into(), kind: kind.into(), min_from: min_from.into(), size: 1, sha256: "0".into() }
    }
    #[test]
    fn a_patch_when_it_reaches_this_version_else_the_setup() {
        let list = [pk("setup.exe", "windows-x64", "setup", ""), pk("patch.exe", "windows-x64", "patch", "0.2.0"), pk("x.deb", "linux-deb-x86_64", "deb", "")];
        assert_eq!(choose(&list, "windows-x64", "0.2.0").unwrap().asset, "patch.exe");
        assert_eq!(choose(&list, "windows-x64", "0.1.0").unwrap().asset, "setup.exe");
        assert_eq!(choose(&list, "linux-deb-x86_64", "0.2.0").unwrap().asset, "x.deb");
        assert!(choose(&list, "linux-nix-x86_64", "0.2.0").is_none());
    }
    #[test]
    fn token_order() {
        let d = std::env::temp_dir().join(format!("bs-update-access-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(CONFIG_NAME), r#"{"repo":"a/b","token":" t1 "}"#).unwrap();
        let a = access(&[PathBuf::from("/none"), d.clone()]);
        assert_eq!((a.repo.as_str(), a.token.as_str()), ("a/b", "t1"));
        assert!(access(&[PathBuf::from("/none")]).token.is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn expiry_days() {
        let in_future = days_until("2999-01-01 00:00:00 UTC").unwrap();
        assert!(in_future > 300_000);
        assert!(days_until("2000-01-01 00:00:00 UTC").unwrap() < 0);
        assert!(days_until("").is_none());
    }

    /// A server answer one byte over the cap is refused, and the read stops at the cap: the byte over it is never
    /// asked for. The body is made up as it is read (a small piece at a time, the test holds none of it).
    #[test]
    fn an_answer_over_the_size_cap_is_refused() {
        use std::io::Read;
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::Arc;
        /// `left` bytes made up as they are read, counting what was handed out.
        struct Over(Arc<AtomicU64>, u64);
        impl Read for Over {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = (buf.len() as u64).min(self.1).min(64 * 1024) as usize;
                if n == 0 {
                    return Ok(0);
                }
                buf[..n].fill(b'.');
                self.1 -= n as u64;
                self.0.fetch_add(n as u64, Ordering::SeqCst);
                Ok(n)
            }
        }
        let seen = Arc::new(AtomicU64::new(0));
        let mut body = ureq::Body::builder().reader(Over(seen.clone(), MAX_ANSWER + 1));
        let e = match read_answer(&mut body) {
            Ok(b) => panic!("an answer of {} bytes over the cap was read", b.len()),
            Err(e) => e.to_string(),
        };
        assert!(e.contains(&MAX_ANSWER.to_string()), "the refusal names the cap: {e}");
        assert_eq!(seen.load(Ordering::SeqCst), MAX_ANSWER, "nothing over the cap was read");
    }
}

#[cfg(test)]
mod local_base_tests {
    use super::is_local_base;
    #[test]
    fn only_exact_loopback_hosts_pass() {
        for ok in ["http://127.0.0.1:8080", "http://localhost:9000/api", "http://[::1]:5000", "http://localhost"] {
            assert!(is_local_base(ok), "{ok}");
        }
        for bad in ["http://localhost.evil.com", "http://127.0.0.1.nip.io", "http://localhost@evil.com", "https://localhost", "http://[::1].evil", "http://evil.com/localhost"] {
            assert!(!is_local_base(bad), "{bad}");
        }
    }

    /// The address overrides are for a test server on this PC: a value that is not a loopback http address is ignored,
    /// so a setting cannot send the update token to another host.
    #[test]
    fn an_address_override_that_is_not_loopback_is_ignored() {
        for bad in ["https://api.github.com", "http://localhost.example.com", "http://127.0.0.1.nip.io", "http://127.0.0.1@evil.example", "http://evil.example/http://127.0.0.1"] {
            std::env::set_var("BS_UPDATE_API", bad);
            std::env::set_var("BS_UPDATE_SITE", bad);
            assert_eq!(super::api_base(), super::API, "{bad}");
            assert_eq!(super::site_base(), super::SITE, "{bad}");
        }
        std::env::set_var("BS_UPDATE_API", "http://127.0.0.1:9/x");
        std::env::set_var("BS_UPDATE_SITE", "http://localhost:9/y/");
        assert_eq!(super::api_base(), "http://127.0.0.1:9/x");
        assert_eq!(super::site_base(), "http://localhost:9/y");
        std::env::remove_var("BS_UPDATE_API");
        std::env::remove_var("BS_UPDATE_SITE");
    }
}
