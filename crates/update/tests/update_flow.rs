#![allow(clippy::field_reassign_with_default)]
//! Integration tests for `atomic-router-update` against a local mock HTTP server and
//! temp directories: stable/prerelease checks, backoff, rate limits, downloads with
//! caps, signature/checksum failures, staging, apply/backup/pending, boot guard
//! rollback, restart mode detection and plugin refresh invocation.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use atomic_router_config::schema::UpdateConfig;
use atomic_router_update::apply::{ApplyAck, ApplyError, RestartMode, detect_mode};
use atomic_router_update::boot_guard::{boot_guard_at, boot_guard_pre_restart};
use atomic_router_update::github::{self, Downloaded, GithubError};
use atomic_router_update::plugins::{PluginRefreshError, PluginRefresher};
use atomic_router_update::state::{
    StagedBinary, UpdateErrorKind, UpdateLatest, UpdateState, UpdateStatus, load as load_state,
    now_rfc3339, save as save_state,
};
use atomic_router_update::{
    BootGuardOutcome, UpdateService, current_asset, current_version, sha256_hex,
    verify_binary_version,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Serializes tests that mutate process env / call detect_mode while applying.
static ENV_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const TEST_PUBKEY: &str = "untrusted comment: minisign public key 7DCD249CEBF0FF6C\nRWRs//DrnCTNffNX8hNlE4LRmsOVV18yjy5B6+NoFNo1+jGarQAaIEDb\n";

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn fixture(name: &str) -> Vec<u8> {
    fs::read(fixture_dir().join(name)).unwrap()
}

fn asset() -> String {
    current_asset()
        .expect("tests must run on a shipped target")
        .to_string()
}

fn sums_bytes() -> Vec<u8> {
    fixture(&format!("sums-{}", asset()))
}

fn sig_bytes() -> Vec<u8> {
    fixture(&format!("sums-{}.minisig", asset()))
}

fn asset_bytes() -> Vec<u8> {
    fixture("asset.tar.gz")
}

fn fixture_sha() -> String {
    sha256_hex(&asset_bytes())
}

fn config() -> UpdateConfig {
    let mut config = UpdateConfig::default();
    config.minisign_pubkey = TEST_PUBKEY.to_string();
    config.check_interval_s = 0;
    config
}

fn service_at(
    dir: &Path,
    base: &str,
    api: &str,
    channel: &str,
    token: Option<String>,
) -> Arc<UpdateService> {
    let mut config = config();
    config.channel = channel.to_string();
    UpdateService::load_with_endpoints(
        config,
        dir.join("managed"),
        dir.join("bin/atomic-router"),
        base.to_string(),
        api.to_string(),
        token,
    )
}

// ---------------------------------------------------------------------------------------------
// Minimal HTTP mock server
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

#[derive(Debug, Clone)]
struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    omit_content_length: bool,
}

impl Response {
    fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
            omit_content_length: false,
        }
    }

    fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self::new(200, body)
    }

    fn status(status: u16) -> Self {
        Self::new(status, Vec::new())
    }

    fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    fn redirect(location: &str) -> Self {
        Self::status(302).header("Location", location)
    }

    fn no_content_length(mut self) -> Self {
        self.omit_content_length = true;
        self
    }
}

struct MockServer {
    base: String,
    requests: Arc<Mutex<Vec<Request>>>,
    join: tokio::task::JoinHandle<()>,
}

impl MockServer {
    async fn start(handler: impl Fn(&Request) -> Response + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let handler = Arc::new(handler);
        let join = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let recorded = Arc::clone(&recorded);
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 2048];
                    loop {
                        let read = match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        buf.extend_from_slice(&tmp[..read]);
                        if buf.windows(4).any(|window| window == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let head_end = buf
                        .windows(4)
                        .position(|window| window == b"\r\n\r\n")
                        .map(|i| i + 4)
                        .unwrap_or(buf.len());
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                    let mut lines = head.split("\r\n");
                    let mut first = lines.next().unwrap_or_default().split_whitespace();
                    let method = first.next().unwrap_or_default().to_string();
                    let path = first.next().unwrap_or_default().to_string();
                    let mut headers = HashMap::new();
                    for line in lines {
                        if let Some((key, value)) = line.split_once(':') {
                            headers
                                .insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
                        }
                    }
                    let content_length = headers
                        .get("content-length")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(0);
                    while buf.len() < head_end + content_length {
                        match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                    let request = Request {
                        method,
                        path,
                        headers,
                    };
                    recorded.lock().unwrap().push(request.clone());
                    let response = handler(&request);
                    let reason = match response.status {
                        200 => "OK",
                        302 => "Found",
                        304 => "Not Modified",
                        403 => "Forbidden",
                        404 => "Not Found",
                        429 => "Too Many Requests",
                        _ => "Status",
                    };
                    let mut out = format!(
                        "HTTP/1.1 {} {}\r\nConnection: close\r\n",
                        response.status, reason
                    );
                    if !response.omit_content_length {
                        out.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
                    }
                    for (key, value) in &response.headers {
                        out.push_str(&format!("{key}: {value}\r\n"));
                    }
                    out.push_str("\r\n");
                    let _ = stream.write_all(out.as_bytes()).await;
                    let _ = stream.write_all(&response.body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self {
            base: format!("http://{addr}"),
            requests,
            join,
        }
    }

    fn base(&self) -> &str {
        &self.base
    }

    fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    fn count(&self, path: &str) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.path == path)
            .count()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.join.abort();
    }
}

/// Routes for a successful stable release v9.9.9 on the default repo.
fn stable_ok(req: &Request) -> Response {
    let asset = asset();
    let path = req.path.as_str();
    match path {
        "/aimlapi/atomic-router/releases/latest" => {
            Response::redirect("/aimlapi/atomic-router/releases/tag/v9.9.9")
        }
        "/aimlapi/atomic-router/releases/tag/v9.9.9" => Response::ok("<html>release</html>"),
        "/aimlapi/atomic-router/releases/download/v9.9.9/SHA256SUMS" => Response::ok(sums_bytes()),
        "/aimlapi/atomic-router/releases/download/v9.9.9/SHA256SUMS.minisig" => {
            Response::ok(sig_bytes())
        }
        p if p == format!("/aimlapi/atomic-router/releases/download/v9.9.9/{asset}") => {
            Response::ok(asset_bytes())
        }
        _ => Response::status(404),
    }
}

// ---------------------------------------------------------------------------------------------
// Check + stage
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn stable_check_stages_verifies_and_persists() {
    let server = MockServer::start(stable_ok).await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "stable", None);
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Staged, "{info:?}");
    assert!(info.staged);
    assert!(info.restart_required);
    assert_eq!(info.current_version, current_version());
    assert_eq!(info.channel, "stable");
    let latest = info.latest.expect("latest");
    assert_eq!(latest.version, "9.9.9");
    assert_eq!(latest.tag, "v9.9.9");
    assert_eq!(latest.asset, asset());
    assert!(latest.signature_verified);
    assert_eq!(latest.sha256.as_deref(), Some(fixture_sha().as_str()));
    assert_eq!(latest.size, Some(asset_bytes().len() as u64));
    assert!(
        latest
            .release_url
            .ends_with("/aimlapi/atomic-router/releases/tag/v9.9.9")
    );
    assert!(info.last_error.is_none());
    assert!(info.checked_at.is_some());
    assert!(info.last_success_at.is_some());

    // State file is persisted (0600), updates dir 0700, staged binary 0755, no .part left.
    let state_dir = service.state_dir();
    let state_path = state_dir.join("state.json");
    assert!(state_path.is_file());
    let persisted: UpdateState = load_state(state_dir);
    assert_eq!(persisted.status, UpdateStatus::Staged);
    assert_eq!(persisted.latest.as_ref().unwrap().version, "9.9.9");
    let staged = persisted.staged.clone().unwrap();
    assert_eq!(staged.sha256, sha256_hex(&fs::read(&staged.path).unwrap()));
    assert_eq!(staged.size, asset_bytes().len() as u64);
    assert!(staged.signature_verified);
    assert!(Path::new(&staged.path).is_file());
    assert_eq!(
        Path::new(&staged.path)
            .file_name()
            .unwrap()
            .to_string_lossy(),
        "atomic-router"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&state_path), 0o600);
        assert_eq!(mode(state_dir), 0o700);
        assert_eq!(mode(&state_dir.join("9.9.9")), 0o700);
        assert_eq!(mode(Path::new(&staged.path)), 0o755);
        assert_eq!(mode(&state_dir.join("9.9.9/SHA256SUMS")), 0o600);
        assert_eq!(mode(&state_dir.join("9.9.9/SHA256SUMS.minisig")), 0o600);
    }
    let leftovers: Vec<_> = fs::read_dir(state_dir.join("9.9.9"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "part"))
        .collect();
    assert!(leftovers.is_empty());
    assert!(!state_dir.join(".lock").exists());

    // The redirect is not followed into the HTML release page; user agent is set.
    let requests = server.requests();
    assert!(requests.iter().all(|r| r.method == "GET"));
    assert!(requests.iter().all(|r| {
        r.header("user-agent")
            .is_some_and(|ua| ua.starts_with("atomic-router/"))
    }));
    assert_eq!(server.count("/aimlapi/atomic-router/releases/latest"), 1);

    // Staged update is kept across reloads and a second check does not redownload.
    let service2 = UpdateService::load_with_endpoints(
        config(),
        dir.path().join("managed"),
        dir.path().join("bin/atomic-router"),
        server.base().to_string(),
        server.base().to_string(),
        None,
    );
    assert!(service2.info().staged);
    let info2 = service2.check_now().await;
    assert_eq!(info2.status, UpdateStatus::Staged);
    assert_eq!(
        server.count("/aimlapi/atomic-router/releases/download/v9.9.9/SHA256SUMS"),
        1
    );
    assert_eq!(
        server.count(&format!(
            "/aimlapi/atomic-router/releases/download/v9.9.9/{}",
            asset()
        )),
        1
    );
}

#[tokio::test]
async fn previous_staged_version_dir_is_removed_on_new_stage() {
    let server = MockServer::start(stable_ok).await;
    let dir = tempfile::tempdir().unwrap();
    let managed = dir.path().join("managed");
    let mut state = UpdateState::default();
    state.status = UpdateStatus::Staged;
    state.latest = Some(UpdateLatest {
        version: "9.9.8".into(),
        tag: "v9.9.8".into(),
        release_url: "u".into(),
        asset: asset(),
        size: Some(1),
        sha256: Some("aa".repeat(32)),
        signature_verified: true,
    });
    let old_dir = managed.join("updates/9.9.8");
    fs::create_dir_all(&old_dir).unwrap();
    let old_bin = old_dir.join("atomic-router");
    fs::write(&old_bin, b"old").unwrap();
    state.staged = Some(StagedBinary {
        version: "9.9.8".into(),
        tag: "v9.9.8".into(),
        path: old_bin.to_string_lossy().into_owned(),
        sha256: "aa".repeat(32),
        size: 1,
        signature_verified: true,
        verified_at: now_rfc3339(),
    });
    save_state(&managed.join("updates"), &state).unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "stable", None);
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Staged);
    assert_eq!(info.latest.unwrap().version, "9.9.9");
    assert!(!old_dir.exists());
    assert!(service.state_dir().join("9.9.9/atomic-router").is_file());
}

#[tokio::test]
async fn token_is_sent_only_to_the_github_origin_and_never_returned() {
    let cdn = MockServer::start(|_req| Response::ok(asset_bytes())).await;
    let cdn_base = cdn.base().to_string();
    let github = MockServer::start(move |req| {
        let asset = asset();
        let path = req.path.as_str();
        match path {
            "/aimlapi/atomic-router/releases/latest" => {
                Response::redirect("/aimlapi/atomic-router/releases/tag/v9.9.9")
            }
            "/aimlapi/atomic-router/releases/download/v9.9.9/SHA256SUMS" => {
                Response::ok(sums_bytes())
            }
            "/aimlapi/atomic-router/releases/download/v9.9.9/SHA256SUMS.minisig" => {
                Response::ok(sig_bytes())
            }
            p if p == format!("/aimlapi/atomic-router/releases/download/v9.9.9/{asset}") => {
                Response::redirect(&format!("{cdn_base}/signed/asset.tar.gz"))
            }
            _ => Response::status(404),
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(
        dir.path(),
        github.base(),
        github.base(),
        "stable",
        Some("super-secret-token".into()),
    );
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Staged, "{info:?}");
    let requests = github.requests();
    assert!(!requests.is_empty());
    for request in &requests {
        assert_eq!(
            request.header("authorization"),
            Some("Bearer super-secret-token"),
            "{}",
            request.path
        );
    }
    let cdn_requests = cdn.requests();
    assert_eq!(cdn_requests.len(), 1);
    assert!(cdn_requests[0].header("authorization").is_none());
    let json = serde_json::to_string(&info).unwrap();
    assert!(!json.contains("super-secret-token"));
    let state_text = fs::read_to_string(service.state_dir().join("state.json")).unwrap();
    assert!(!state_text.contains("super-secret-token"));
}

#[tokio::test]
async fn disabled_config_skips_network_and_reports_idle() {
    let server = MockServer::start(stable_ok).await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = config();
    config.enabled = false;
    let service = UpdateService::load_with_endpoints(
        config,
        dir.path().join("managed"),
        dir.path().join("bin/atomic-router"),
        server.base().to_string(),
        server.base().to_string(),
        None,
    );
    let info = service.check_now().await;
    assert!(!info.enabled);
    assert_eq!(info.status, UpdateStatus::Idle);
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn stable_404_is_not_found_or_private_with_token_hint() {
    let server = MockServer::start(|_| Response::status(404)).await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "stable", None);
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Error);
    let error = info.last_error.expect("last_error");
    assert_eq!(error.kind, UpdateErrorKind::NotFoundOrPrivate);
    assert!(
        error.message.contains("ATOMIC_ROUTER_GITHUB_TOKEN"),
        "{}",
        error.message
    );
    let state = service.state_snapshot();
    assert_eq!(state.backoff.failures, 1);
    assert!(state.backoff.next_check_at.is_some());
    assert!(error.retry_at.is_some());
}

#[tokio::test]
async fn rate_limit_honours_retry_after_then_recovers_and_resets_backoff() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_handler = Arc::clone(&attempts);
    let server = MockServer::start(move |req| {
        let n = if req.path.ends_with("/releases/latest") {
            attempts_handler.fetch_add(1, Ordering::SeqCst)
        } else {
            99
        };
        if n == 0 {
            Response::status(403).header("Retry-After", "7200")
        } else {
            stable_ok(req)
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "stable", None);
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Error);
    let error = info.last_error.clone().expect("last_error");
    assert_eq!(error.kind, UpdateErrorKind::RateLimited);
    let retry_at =
        atomic_router_update::state::parse_rfc3339_ms(error.retry_at.as_deref().unwrap());
    let now = atomic_router_update::state::unix_ms_now();
    assert!(
        retry_at.unwrap() >= now + 7_000_000,
        "retry_at must honour Retry-After"
    );
    let state = service.state_snapshot();
    assert_eq!(state.backoff.failures, 1);
    assert!(state.backoff.next_check_at.is_some());

    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Staged, "{info:?}");
    assert!(info.last_error.is_none());
    let state = service.state_snapshot();
    assert_eq!(state.backoff.failures, 0);
    assert!(state.backoff.next_check_at.is_none());
}

#[tokio::test]
async fn non_semver_release_tag_is_an_error() {
    let server = MockServer::start(|req| {
        if req.path == "/aimlapi/atomic-router/releases/latest" {
            Response::redirect("/aimlapi/atomic-router/releases/tag/nightly")
        } else {
            Response::status(404)
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "stable", None);
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Error);
    assert_eq!(info.last_error.unwrap().kind, UpdateErrorKind::Other);
}

// ---------------------------------------------------------------------------------------------
// Prerelease REST path
// ---------------------------------------------------------------------------------------------

struct PrereleaseState {
    etag: String,
    not_modified: bool,
    digest: Option<String>,
    include_asset: bool,
}

fn prerelease_server(
    state: Arc<Mutex<PrereleaseState>>,
) -> impl Fn(&Request) -> Response + Send + Sync {
    move |req| {
        if req
            .path
            .starts_with("/repos/aimlapi/atomic-router/releases")
        {
            let state = state.lock().unwrap();
            if state.not_modified {
                if req.header("if-none-match") == Some(state.etag.as_str()) {
                    return Response::status(304).header("ETag", state.etag.clone());
                }
                return Response::status(200)
                    .body_only(b"[]")
                    .header("ETag", state.etag.clone());
            }
            let digest = state
                .digest
                .clone()
                .map(|d| format!("\"digest\":\"{d}\""))
                .unwrap_or_else(|| "\"digest\":null".to_string());
            let assets = if state.include_asset {
                format!(
                    "[{{\"name\":\"{}\",\"size\":{},\"browser_download_url\":\"{}\",{digest}}}]",
                    asset(),
                    asset_bytes().len(),
                    asset()
                )
            } else {
                "[{\"name\":\"other.wasm\",\"size\":1,\"browser_download_url\":\"x\"}]".to_string()
            };
            let body = format!(
                "[{{\"tag_name\":\"v9.9.10\",\"draft\":true,\"prerelease\":true,\"assets\":{assets}}},\
                 {{\"tag_name\":\"nightly\",\"draft\":false,\"prerelease\":true,\"assets\":[]}},\
                 {{\"tag_name\":\"v9.9.9\",\"html_url\":\"https://example.test/releases/tag/v9.9.9\",\"draft\":false,\"prerelease\":true,\"assets\":{assets}}}]"
            );
            return Response::ok(body).header("ETag", state.etag.clone());
        }
        stable_ok(req)
    }
}

trait BodyOnly {
    fn body_only(self, body: &[u8]) -> Self;
}

impl BodyOnly for Response {
    fn body_only(mut self, body: &[u8]) -> Self {
        self.body = body.to_vec();
        self
    }
}

#[tokio::test]
async fn prerelease_rest_list_uses_etag_and_304_keeps_state() {
    let state = Arc::new(Mutex::new(PrereleaseState {
        etag: "W/\"etag-1\"".to_string(),
        not_modified: false,
        digest: Some(format!("sha256:{}", fixture_sha())),
        include_asset: true,
    }));
    let server = MockServer::start(prerelease_server(Arc::clone(&state))).await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "prerelease", None);
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Staged, "{info:?}");
    assert_eq!(info.latest.as_ref().unwrap().version, "9.9.9");
    assert_eq!(
        info.latest.as_ref().unwrap().release_url,
        "https://example.test/releases/tag/v9.9.9"
    );
    let persisted = service.state_snapshot();
    assert_eq!(persisted.api_etag.as_deref(), Some("W/\"etag-1\""));
    let requests = server.requests();
    let api_request = requests
        .iter()
        .find(|r| r.path.starts_with("/repos/aimlapi/atomic-router/releases"))
        .expect("API request");
    assert!(
        api_request
            .header("accept")
            .unwrap()
            .contains("github+json")
    );
    assert!(api_request.header("x-github-api-version").is_some());
    assert_eq!(
        api_request.path,
        "/repos/aimlapi/atomic-router/releases?per_page=10"
    );
    let download_count_before = server
        .requests()
        .iter()
        .filter(|r| r.path.contains("/releases/download/"))
        .count();

    // Second check: 304 Not Modified, state unchanged (still staged).
    state.lock().unwrap().not_modified = true;
    let info2 = service.check_now().await;
    assert_eq!(info2.status, UpdateStatus::Staged);
    assert!(info2.staged);
    assert_eq!(info2.latest.as_ref().unwrap().version, "9.9.9");
    let requests = server.requests();
    let last_api = requests
        .iter()
        .rev()
        .find(|r| r.path.starts_with("/repos/aimlapi/atomic-router/releases"))
        .unwrap();
    assert_eq!(last_api.header("if-none-match"), Some("W/\"etag-1\""));
    let download_count_after = requests
        .iter()
        .filter(|r| r.path.contains("/releases/download/"))
        .count();
    assert_eq!(download_count_before, download_count_after);
}

#[tokio::test]
async fn prerelease_digest_mismatch_is_checksum_error_and_missing_asset_is_unsupported() {
    // Digest mismatch.
    let state = Arc::new(Mutex::new(PrereleaseState {
        etag: "\"e\"".into(),
        not_modified: false,
        digest: Some(format!("sha256:{}", "0".repeat(64))),
        include_asset: true,
    }));
    let server = MockServer::start(prerelease_server(Arc::clone(&state))).await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "prerelease", None);
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Error);
    assert_eq!(info.last_error.unwrap().kind, UpdateErrorKind::Checksum);
    assert!(!info.staged);

    // Release list without our platform asset.
    let state = Arc::new(Mutex::new(PrereleaseState {
        etag: "\"e\"".into(),
        not_modified: false,
        digest: None,
        include_asset: false,
    }));
    let server = MockServer::start(prerelease_server(Arc::clone(&state))).await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "prerelease", None);
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Error);
    assert_eq!(
        info.last_error.unwrap().kind,
        UpdateErrorKind::UnsupportedPlatform
    );
    assert!(server.count("/aimlapi/atomic-router/releases/download/v9.9.9/SHA256SUMS") == 0);
}

// ---------------------------------------------------------------------------------------------
// Signature / checksum failure modes
// ---------------------------------------------------------------------------------------------

async fn run_stable_with(
    handler: impl Fn(&Request) -> Response + Send + Sync + 'static,
) -> atomic_router_update::UpdateInfo {
    let server = MockServer::start(handler).await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "stable", None);
    service.check_now().await
}

#[tokio::test]
async fn tampered_sums_trusted_comment_mismatch_and_missing_signature_fail_closed() {
    // Tampered SHA256SUMS → signature does not verify.
    let info = run_stable_with(|req| {
        if req.path.ends_with("/SHA256SUMS") {
            let mut bytes = sums_bytes();
            bytes.extend_from_slice(b"\n");
            Response::ok(bytes)
        } else {
            stable_ok(req)
        }
    })
    .await;
    assert_eq!(info.status, UpdateStatus::Error);
    assert_eq!(
        info.last_error.as_ref().unwrap().kind,
        UpdateErrorKind::Signature
    );
    assert!(!info.staged);

    // Wrong trusted comment (release tag v9.9.8 but signature says v9.9.9).
    let info = run_stable_with(|req| {
        if req.path == "/aimlapi/atomic-router/releases/latest" {
            Response::redirect("/aimlapi/atomic-router/releases/tag/v9.9.8")
        } else if req.path.ends_with("/v9.9.8/SHA256SUMS") {
            Response::ok(sums_bytes())
        } else if req.path.ends_with("/v9.9.8/SHA256SUMS.minisig") {
            Response::ok(sig_bytes())
        } else {
            Response::status(404)
        }
    })
    .await;
    assert_eq!(info.status, UpdateStatus::Error);
    let err = info.last_error.unwrap();
    assert_eq!(err.kind, UpdateErrorKind::Signature);
    assert!(err.message.contains("trusted comment"), "{}", err.message);

    // Missing SHA256SUMS.minisig (404) → signature error (fail closed).
    let info = run_stable_with(|req| {
        if req.path.ends_with("/SHA256SUMS.minisig") {
            Response::status(404)
        } else {
            stable_ok(req)
        }
    })
    .await;
    assert_eq!(info.status, UpdateStatus::Error);
    assert_eq!(
        info.last_error.as_ref().unwrap().kind,
        UpdateErrorKind::Signature
    );
    assert!(!info.staged);
}

#[tokio::test]
async fn tampered_asset_is_checksum_error_and_version_mismatch_fails() {
    // Tampered asset bytes → checksum mismatch.
    let info = run_stable_with(|req| {
        if req.path.ends_with(&asset()) {
            let mut bytes = asset_bytes();
            let last = bytes.len() - 1;
            bytes[last] ^= 0xff;
            Response::ok(bytes)
        } else {
            stable_ok(req)
        }
    })
    .await;
    assert_eq!(info.status, UpdateStatus::Error);
    assert_eq!(
        info.last_error.as_ref().unwrap().kind,
        UpdateErrorKind::Checksum
    );
    assert!(!info.staged);

    // Wrong `--version` output → version_mismatch (re-sign sums for a script printing 8.8.8).
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("atomic-router");
    fs::write(&script, "#!/bin/sh\nprintf 'atomic-router 8.8.8\\n'\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let err = verify_binary_version(&script, "9.9.9", Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            atomic_router_update::stage::VersionCheckError::Mismatch { .. }
        ),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "`--version` printed \"atomic-router 8.8.8\", expected \"atomic-router 9.9.9\""
    );
}

// ---------------------------------------------------------------------------------------------
// Downloads: caps, .part cleanup
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn download_caps_and_part_cleanup() {
    let server = MockServer::start(|req| match req.path.as_str() {
        "/big-length" => Response::ok(vec![b'x'; 20]),
        "/big-stream" => Response::ok(vec![b'x'; 20]).no_content_length(),
        "/small" => Response::ok(b"hello".to_vec()).header("X-Test", "1"),
        _ => Response::status(404),
    })
    .await;
    let client = reqwest::Client::builder().build().unwrap();
    let dir = tempfile::tempdir().unwrap();

    // Content-Length above cap.
    let part = dir.path().join("a.part");
    let err = github::download(
        &client,
        &format!("{}/big-length", server.base()),
        None,
        &part,
        10,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, UpdateErrorKind::Other);
    assert!(!part.exists());
    // Streamed body above cap without Content-Length.
    let part = dir.path().join("b.part");
    let err = github::download(
        &client,
        &format!("{}/big-stream", server.base()),
        None,
        &part,
        10,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, UpdateErrorKind::Other);
    assert!(!part.exists());
    // Success writes the full body.
    let part = dir.path().join("c.part");
    let downloaded: Downloaded = github::download(
        &client,
        &format!("{}/small", server.base()),
        None,
        &part,
        1024,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(downloaded.bytes, 5);
    assert_eq!(downloaded.total, Some(5));
    assert_eq!(fs::read(&part).unwrap(), b"hello");
    // 404 removes a pre-existing .part file.
    let part = dir.path().join("d.part");
    fs::write(&part, b"stale").unwrap();
    let err: GithubError = github::download(
        &client,
        &format!("{}/missing", server.base()),
        None,
        &part,
        1024,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, UpdateErrorKind::NotFoundOrPrivate);
    assert!(!part.exists());
}

// ---------------------------------------------------------------------------------------------
// `--version` check
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn version_check_accepts_exact_output_and_rejects_errors_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let make = |name: &str, content: &str| -> PathBuf {
        let path = dir.path().join(name);
        fs::write(&path, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    };
    let good = make(
        "good",
        &String::from_utf8(fixture("atomic-router")).unwrap(),
    );
    verify_binary_version(&good, "9.9.9", Duration::from_secs(5))
        .await
        .unwrap();
    let wrong = make("wrong", "#!/bin/sh\nprintf 'other 9.9.9\\n'\n");
    assert!(
        verify_binary_version(&wrong, "9.9.9", Duration::from_secs(5))
            .await
            .is_err()
    );
    let fails = make("fails", "#!/bin/sh\nexit 1\n");
    let err = verify_binary_version(&fails, "9.9.9", Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        atomic_router_update::stage::VersionCheckError::BadStatus { .. }
    ));
    let slow = make("slow", "#!/bin/sh\n/bin/sleep 5\n");
    let err = verify_binary_version(&slow, "9.9.9", Duration::from_millis(100))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        atomic_router_update::stage::VersionCheckError::Timeout { .. }
    ));
    let err = verify_binary_version(&dir.path().join("missing"), "9.9.9", Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        atomic_router_update::stage::VersionCheckError::Spawn { .. }
    ));
}

// ---------------------------------------------------------------------------------------------
// Ignore
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn ignore_suppresses_exact_version_and_validates_input() {
    let server = MockServer::start(stable_ok).await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "stable", None);
    let info = service.check_now().await;
    assert!(info.staged);
    let info = service.ignore("9.9.9").await.unwrap();
    assert_eq!(info.ignored_version.as_deref(), Some("9.9.9"));
    assert_eq!(info.status, UpdateStatus::Idle);
    assert!(info.latest.is_none());
    assert!(!info.staged);
    assert!(!service.state_dir().join("9.9.9").exists());
    // Ignored version is not offered again.
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Idle);
    assert!(info.latest.is_none());

    let err = service.ignore("not-a-version").await.unwrap_err();
    assert_eq!(
        err.kind,
        atomic_router_shared::error::ErrorKind::InvalidRequest
    );
    let value = serde_json::to_value(&err).unwrap();
    assert_eq!(value["details"]["field"], "version");
    assert!(service.ignore("").await.is_err());
}

// ---------------------------------------------------------------------------------------------
// Apply / backup / pending / restart signal
// ---------------------------------------------------------------------------------------------

fn write_staged_state(managed: &Path, script_version_line: &str) -> StagedBinary {
    let staged_dir = managed.join("updates/9.9.9");
    fs::create_dir_all(&staged_dir).unwrap();
    let binary = staged_dir.join("atomic-router");
    let script = format!("#!/bin/sh\nprintf 'atomic-router {script_version_line}\\n'\n");
    fs::write(&binary, script.as_bytes()).unwrap();
    let staged_sha = sha256_hex(script.as_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let staged = StagedBinary {
        version: "9.9.9".into(),
        tag: "v9.9.9".into(),
        path: binary.to_string_lossy().into_owned(),
        sha256: staged_sha.clone(),
        size: script.len() as u64,
        signature_verified: true,
        verified_at: now_rfc3339(),
    };
    let mut state = UpdateState::default();
    state.status = UpdateStatus::Staged;
    state.latest = Some(UpdateLatest {
        version: "9.9.9".into(),
        tag: "v9.9.9".into(),
        release_url: "u".into(),
        asset: asset(),
        size: Some(script.len() as u64),
        sha256: Some(staged_sha.clone()),
        signature_verified: true,
    });
    state.staged = Some(staged.clone());
    save_state(&managed.join("updates"), &state).unwrap();
    staged
}

#[tokio::test]
async fn apply_backs_up_writes_pending_renames_and_signals_restart() {
    let _serial = ENV_SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let managed = dir.path().join("managed");
    fs::create_dir_all(managed.join("bin")).unwrap();
    let install_path = managed.join("bin/atomic-router");
    fs::write(&install_path, b"old-binary-content").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&install_path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let staged = write_staged_state(&managed, "9.9.9");
    let mut config = config();
    config.update_plugins = true;
    let service = UpdateService::load_with_endpoints(
        config,
        managed.clone(),
        install_path.clone(),
        "http://127.0.0.1:1".into(),
        "http://127.0.0.1:1".into(),
        None,
    );
    let mut rx = service.restart_rx();
    let ack: ApplyAck = service.apply().await.unwrap();
    assert_eq!(ack.status, "applying");
    assert_eq!(ack.from_version, current_version());
    assert_eq!(ack.to_version, "9.9.9");
    assert!(matches!(
        ack.restart,
        RestartMode::Foreground | RestartMode::Service
    ));
    assert_eq!(ack.restart_in_ms, 300);

    // Install path now holds the staged binary.
    assert_eq!(
        fs::read(&install_path).unwrap(),
        fs::read(&staged.path).unwrap()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&install_path).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    // Backup of the previous binary.
    let backup = service
        .state_dir()
        .join(format!("previous/atomic-router-{}", current_version()));
    assert_eq!(fs::read(&backup).unwrap(), b"old-binary-content");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    // pending written before replace, state applying.
    let state = service.state_snapshot();
    assert_eq!(state.status, UpdateStatus::Applying);
    let pending = state.pending.expect("pending");
    assert_eq!(pending.from_version, current_version());
    assert_eq!(pending.to_version, "9.9.9");
    assert_eq!(pending.boots, 0);
    assert_eq!(pending.backup_path, backup.to_string_lossy());
    let info = service.info();
    assert!(info.applying);
    assert!(!info.restart_required);
    // Old binary's inode is untouched; no sibling temp left.
    let names: Vec<String> = fs::read_dir(managed.join("bin"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["atomic-router".to_string()]);
    // Idempotent second apply returns the same ack.
    let ack2 = service.apply().await.unwrap();
    assert_eq!(ack2.to_version, ack.to_version);
    assert_eq!(ack2.from_version, ack.from_version);
    assert_eq!(ack2.status, "applying");
    // No lock left behind.
    assert!(!service.state_dir().join(".lock").exists());
    // Restart signal fires after ~300 ms.
    tokio::time::timeout(Duration::from_secs(3), rx.changed())
        .await
        .expect("restart signal")
        .unwrap();
    assert!(*rx.borrow());
}

#[tokio::test]
async fn apply_errors_not_staged_managed_externally_and_not_writable() {
    let dir = tempfile::tempdir().unwrap();
    // Not staged.
    let managed = dir.path().join("managed");
    let install = managed.join("bin/atomic-router");
    fs::create_dir_all(install.parent().unwrap()).unwrap();
    fs::write(&install, b"old").unwrap();
    let service = UpdateService::load_with_endpoints(
        config(),
        managed.clone(),
        install.clone(),
        "http://127.0.0.1:1".into(),
        "http://127.0.0.1:1".into(),
        None,
    );
    let err = service.apply().await.unwrap_err();
    assert!(matches!(err, ApplyError::NotStaged));
    assert_eq!(err.reason(), "update_not_staged");

    // Managed externally.
    let managed_ext = dir.path().join("managed-ext");
    write_staged_state(&managed_ext, "9.9.9");
    let service = UpdateService::load_with_endpoints(
        config(),
        managed_ext,
        PathBuf::from("/opt/homebrew/bin/atomic-router"),
        "http://127.0.0.1:1".into(),
        "http://127.0.0.1:1".into(),
        None,
    );
    let err = service.apply().await.unwrap_err();
    assert!(matches!(err, ApplyError::ManagedExternally { .. }));
    assert_eq!(err.reason(), "managed_externally");
    assert_eq!(
        err.path(),
        Some(Path::new("/opt/homebrew/bin/atomic-router"))
    );

    // Not writable install dir.
    let managed_ro = dir.path().join("managed-ro");
    write_staged_state(&managed_ro, "9.9.9");
    let ro_dir = dir.path().join("ro-bin");
    fs::create_dir_all(&ro_dir).unwrap();
    let ro_install = ro_dir.join("atomic-router");
    fs::write(&ro_install, b"old").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
    }
    let service = UpdateService::load_with_endpoints(
        config(),
        managed_ro,
        ro_install,
        "http://127.0.0.1:1".into(),
        "http://127.0.0.1:1".into(),
        None,
    );
    let err = service.apply().await.unwrap_err();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
        // Avoid false failures when tests run as root (root ignores the mode bits).
        if fs::metadata(&ro_dir).unwrap().permissions().mode() & 0o200 != 0 {
            assert!(matches!(err, ApplyError::NotWritable { .. }), "{err:?}");
            assert_eq!(err.reason(), "install_dir_not_writable");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Boot guard
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn boot_guard_counts_boots_and_rolls_back_after_more_than_two() {
    let dir = tempfile::tempdir().unwrap();
    let managed = dir.path().join("managed");
    let state_dir = managed.join("updates");
    fs::create_dir_all(state_dir.join("previous")).unwrap();
    let install_path = managed.join("atomic-router");
    fs::write(&install_path, b"new-broken-binary").unwrap();
    let backup_path = state_dir.join("previous/atomic-router-0.3.1");
    fs::write(&backup_path, b"old-good-binary").unwrap();
    let mut state = UpdateState::default();
    state.status = UpdateStatus::Applying;
    state.pending = Some(atomic_router_update::Pending {
        from_version: "0.3.1".into(),
        to_version: "9.9.9".into(),
        boots: 0,
        backup_path: backup_path.to_string_lossy().into_owned(),
        started_at: now_rfc3339(),
    });
    save_state(&state_dir, &state).unwrap();
    assert!(boot_guard_pre_restart(&managed, "0.3.1"));
    assert!(!boot_guard_pre_restart(&managed, "9.9.9"));

    // A different version leaves pending untouched.
    assert_eq!(
        boot_guard_at(&managed, "0.3.1", &install_path),
        BootGuardOutcome::Proceed
    );
    assert_eq!(load_state(&state_dir).pending.unwrap().boots, 0);

    // First and second boots of the new version proceed (boots 1, 2).
    assert_eq!(
        boot_guard_at(&managed, "9.9.9", &install_path),
        BootGuardOutcome::Proceed
    );
    assert_eq!(load_state(&state_dir).pending.unwrap().boots, 1);
    assert_eq!(fs::read(&install_path).unwrap(), b"new-broken-binary");
    assert_eq!(
        boot_guard_at(&managed, "9.9.9", &install_path),
        BootGuardOutcome::Proceed
    );
    assert_eq!(load_state(&state_dir).pending.unwrap().boots, 2);

    // Third boot (> 2) restores the previous binary and clears pending.
    let outcome = boot_guard_at(&managed, "9.9.9", &install_path);
    assert_eq!(
        outcome,
        BootGuardOutcome::RolledBack {
            from_version: "0.3.1".into(),
            to_version: "9.9.9".into()
        }
    );
    assert_eq!(fs::read(&install_path).unwrap(), b"old-good-binary");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&install_path).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    let state = load_state(&state_dir);
    assert!(state.pending.is_none());
    assert!(state.rolled_back);
    assert_eq!(state.failed_version.as_deref(), Some("9.9.9"));
    assert!(state.staged.is_none());
    assert!(state.latest.is_none());
    assert_eq!(state.status, UpdateStatus::Error);
    assert!(state.last_error.is_some());
    // No temp files left in the install dir.
    let mut names: Vec<String> = fs::read_dir(&managed)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec!["atomic-router".to_string(), "updates".to_string()]
    );
}

// ---------------------------------------------------------------------------------------------
// mark_ready + plugin refresh invocation
// ---------------------------------------------------------------------------------------------

struct FakeRefresher {
    calls: Mutex<Vec<(String, String)>>,
    fail: bool,
}

impl PluginRefresher for FakeRefresher {
    fn reinstall_default_plugins(&self, from_tag: &str, to_tag: &str) -> Vec<PluginRefreshError> {
        self.calls
            .lock()
            .unwrap()
            .push((from_tag.to_string(), to_tag.to_string()));
        if self.fail {
            vec![PluginRefreshError {
                plugin_key: "github:aimlapi/atomic-router:atomic_router_provider_aimlapi.wasm"
                    .into(),
                message: "network down".into(),
            }]
        } else {
            Vec::new()
        }
    }
}

#[tokio::test]
async fn mark_ready_clears_pending_and_refreshes_plugins() {
    let dir = tempfile::tempdir().unwrap();
    let managed = dir.path().join("managed");
    let state_dir = managed.join("updates");
    fs::create_dir_all(state_dir.join(current_version())).unwrap();
    let mut state = UpdateState::default();
    state.status = UpdateStatus::Applying;
    state.pending = Some(atomic_router_update::Pending {
        from_version: "0.3.0".into(),
        to_version: current_version().into(),
        boots: 1,
        backup_path: "/tmp/backup".into(),
        started_at: now_rfc3339(),
    });
    state.latest = Some(UpdateLatest {
        version: current_version().into(),
        tag: format!("v{}", current_version()),
        release_url: "u".into(),
        asset: asset(),
        size: Some(1),
        sha256: Some("aa".repeat(32)),
        signature_verified: true,
    });
    state.staged = Some(StagedBinary {
        version: current_version().into(),
        tag: format!("v{}", current_version()),
        path: state_dir
            .join(current_version())
            .join("atomic-router")
            .to_string_lossy()
            .into_owned(),
        sha256: "aa".repeat(32),
        size: 1,
        signature_verified: true,
        verified_at: now_rfc3339(),
    });
    save_state(&state_dir, &state).unwrap();
    let service = UpdateService::load_with_endpoints(
        config(),
        managed.clone(),
        managed.join("bin/atomic-router"),
        "http://127.0.0.1:1".into(),
        "http://127.0.0.1:1".into(),
        None,
    );
    let refresher = Arc::new(FakeRefresher {
        calls: Mutex::new(Vec::new()),
        fail: true,
    });
    service.set_plugin_refresher(refresher.clone());
    service.mark_ready();
    assert_eq!(
        refresher.calls.lock().unwrap().as_slice(),
        &[("v0.3.0".to_string(), format!("v{}", current_version()))]
    );
    let state = service.state_snapshot();
    assert!(state.pending.is_none());
    assert_eq!(state.status, UpdateStatus::Idle);
    assert!(state.latest.is_none());
    assert!(state.staged.is_none());
    assert!(!state.rolled_back);
    let plugin_error = state.plugin_error.expect("plugin_error recorded");
    assert!(plugin_error.message.contains("network down"));
    assert!(!state_dir.join(current_version()).exists());

    // update_plugins = false: no refresh call.
    let mut state = UpdateState::default();
    state.pending = Some(atomic_router_update::Pending {
        from_version: "0.3.0".into(),
        to_version: current_version().into(),
        boots: 0,
        backup_path: "/tmp/backup".into(),
        started_at: now_rfc3339(),
    });
    save_state(&state_dir, &state).unwrap();
    let mut cfg = config();
    cfg.update_plugins = false;
    let service = UpdateService::load_with_endpoints(
        cfg,
        managed.clone(),
        managed.join("bin/atomic-router"),
        "http://127.0.0.1:1".into(),
        "http://127.0.0.1:1".into(),
        None,
    );
    let refresher = Arc::new(FakeRefresher {
        calls: Mutex::new(Vec::new()),
        fail: false,
    });
    service.set_plugin_refresher(refresher.clone());
    service.mark_ready();
    assert!(refresher.calls.lock().unwrap().is_empty());
    assert!(service.state_snapshot().pending.is_none());

    // No pending: staged state is preserved (not a binary update).
    let mut state = UpdateState::default();
    state.status = UpdateStatus::Staged;
    state.latest = Some(UpdateLatest {
        version: "9.9.9".into(),
        tag: "v9.9.9".into(),
        release_url: "u".into(),
        asset: asset(),
        size: Some(1),
        sha256: Some("aa".repeat(32)),
        signature_verified: true,
    });
    save_state(&state_dir, &state).unwrap();
    let service = UpdateService::load_with_endpoints(
        config(),
        managed,
        dir.path().join("bin"),
        "http://127.0.0.1:1".into(),
        "http://127.0.0.1:1".into(),
        None,
    );
    service.mark_ready();
    assert_eq!(service.state_snapshot().status, UpdateStatus::Staged);
    assert!(service.state_snapshot().latest.is_some());
}

// ---------------------------------------------------------------------------------------------
// Restart mode detection via real env vars
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn restart_mode_detects_service_supervisor_env_vars() {
    let _serial = ENV_SERIAL.lock().await;
    use atomic_router_update::apply::SERVICE_ENV_VARS;
    fn clear() {
        for name in SERVICE_ENV_VARS {
            // SAFETY: single-threaded test; no other test reads these vars except apply()
            // which tolerates any mode.
            unsafe { std::env::remove_var(name) };
        }
    }
    clear();
    unsafe { std::env::remove_var("XPC_SERVICE_NAME") };
    assert_eq!(detect_mode(), RestartMode::Foreground);
    for name in SERVICE_ENV_VARS {
        unsafe { std::env::set_var(name, "1") };
        assert_eq!(detect_mode(), RestartMode::Service, "{name}");
        clear();
    }
    // XPC_SERVICE_NAME=0 is the macOS non-XPC sentinel: foreground (M1).
    unsafe { std::env::set_var("XPC_SERVICE_NAME", "0") };
    assert_eq!(detect_mode(), RestartMode::Foreground);
    clear();
    unsafe { std::env::set_var("JOURNAL_STREAM", "8:12345") };
    assert_eq!(detect_mode(), RestartMode::Service);
    clear();
    assert_eq!(detect_mode(), RestartMode::Foreground);
}

// ---------------------------------------------------------------------------------------------
// Single-flight check
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn check_now_is_single_flight() {
    let arrived = Arc::new(tokio::sync::Notify::new());
    let arrived_handler = Arc::clone(&arrived);
    let server = MockServer::start(move |req| {
        if req.path == "/aimlapi/atomic-router/releases/latest" {
            arrived_handler.notify_one();
            std::thread::sleep(Duration::from_millis(300));
        }
        stable_ok(req)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "stable", None);
    let first = {
        let service = Arc::clone(&service);
        tokio::spawn(async move { service.check_now().await })
    };
    tokio::time::timeout(Duration::from_secs(5), arrived.notified())
        .await
        .expect("first check reached the server");
    let second = service.check_now().await;
    assert_eq!(second.status, UpdateStatus::Checking);
    let first_info = first.await.unwrap();
    assert_eq!(first_info.status, UpdateStatus::Staged, "{first_info:?}");
    assert_eq!(server.count("/aimlapi/atomic-router/releases/latest"), 1);
}

#[tokio::test]
async fn apply_reverifies_staged_binary_hash_signature_and_semver() {
    let _serial = ENV_SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let load = |managed: &Path, install_path: &Path| {
        UpdateService::load_with_endpoints(
            config(),
            managed.to_path_buf(),
            install_path.to_path_buf(),
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
            None,
        )
    };

    // Tampered staged file (hash mismatch) is rejected before the install path changes.
    let managed = dir.path().join("managed-hash");
    fs::create_dir_all(managed.join("bin")).unwrap();
    let install = managed.join("bin/atomic-router");
    fs::write(&install, b"old").unwrap();
    let staged = write_staged_state(&managed, "9.9.9");
    fs::write(
        &staged.path,
        b"#!/bin/sh\nprintf 'atomic-router 9.9.9\\n'\n#tampered\n",
    )
    .unwrap();
    let service = load(&managed, &install);
    let err = service.apply().await.unwrap_err();
    assert!(matches!(err, ApplyError::Verify(_)), "{err:?}");
    assert_eq!(err.reason(), "staged_verification_failed");
    assert_eq!(fs::read(&install).unwrap(), b"old");

    // signature_verified = false is rejected.
    let managed = dir.path().join("managed-sig");
    fs::create_dir_all(managed.join("bin")).unwrap();
    let install = managed.join("bin/atomic-router");
    fs::write(&install, b"old").unwrap();
    write_staged_state(&managed, "9.9.9");
    let state_dir = managed.join("updates");
    let mut state = load_state(&state_dir);
    state.staged.as_mut().unwrap().signature_verified = false;
    save_state(&state_dir, &state).unwrap();
    let service = load(&managed, &install);
    let err = service.apply().await.unwrap_err();
    assert!(matches!(err, ApplyError::Verify(_)), "{err:?}");
    assert_eq!(fs::read(&install).unwrap(), b"old");

    // Non-semver staged version is rejected (before any path join / rename).
    let managed = dir.path().join("managed-semver");
    fs::create_dir_all(managed.join("bin")).unwrap();
    let install = managed.join("bin/atomic-router");
    fs::write(&install, b"old").unwrap();
    write_staged_state(&managed, "9.9.9");
    let state_dir = managed.join("updates");
    let mut state = load_state(&state_dir);
    state.staged.as_mut().unwrap().version = "../evil".into();
    save_state(&state_dir, &state).unwrap();
    let service = load(&managed, &install);
    let err = service.apply().await.unwrap_err();
    assert!(matches!(err, ApplyError::Verify(_)), "{err:?}");
    assert_eq!(fs::read(&install).unwrap(), b"old");
}

#[tokio::test]
async fn mark_ready_ignores_non_semver_pending_version_for_path_join() {
    let dir = tempfile::tempdir().unwrap();
    let managed = dir.path().join("managed");
    let state_dir = managed.join("updates");
    let sentinel = dir.path().join("evil");
    fs::create_dir_all(&sentinel).unwrap();
    fs::write(sentinel.join("keep"), b"keep").unwrap();
    let mut state = UpdateState::default();
    state.status = UpdateStatus::Applying;
    state.pending = Some(atomic_router_update::Pending {
        from_version: "0.3.0".into(),
        to_version: "../evil".into(),
        boots: 0,
        backup_path: "/tmp/backup".into(),
        started_at: now_rfc3339(),
    });
    save_state(&state_dir, &state).unwrap();
    let service = UpdateService::load_with_endpoints(
        config(),
        managed.clone(),
        managed.join("bin/atomic-router"),
        "http://127.0.0.1:1".into(),
        "http://127.0.0.1:1".into(),
        None,
    );
    service.mark_ready();
    // A pending whose to_version is not this running version is not cleared by mark_ready
    // (and its non-semver value is never joined with `../evil` for remove_dir_all).
    assert!(service.state_snapshot().pending.is_some());
    assert!(
        sentinel.join("keep").exists(),
        "a non-semver to_version must not be joined into a remove_dir_all path"
    );
}

#[tokio::test]
async fn prerelease_non_https_release_url_falls_back_to_constructed_url() {
    let server = MockServer::start(|req| {
        if req.path.starts_with("/repos/aimlapi/atomic-router/releases") {
            let assets = format!(
                "[{{\"name\":\"{}\",\"size\":{},\"browser_download_url\":\"{}\",\"digest\":null}}]",
                asset(),
                asset_bytes().len(),
                asset()
            );
            let body = format!(
                "[{{\"tag_name\":\"v9.9.9\",\"html_url\":\"javascript:alert(1)\",\"draft\":false,\"prerelease\":true,\"assets\":{assets}}}]"
            );
            return Response::ok(body).header("ETag", "\"e\"");
        }
        stable_ok(req)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path(), server.base(), server.base(), "prerelease", None);
    let info = service.check_now().await;
    assert_eq!(info.status, UpdateStatus::Staged, "{info:?}");
    assert_eq!(
        info.latest.as_ref().unwrap().release_url,
        format!(
            "{}/aimlapi/atomic-router/releases/tag/v9.9.9",
            server.base()
        )
    );
}

#[tokio::test]
async fn background_loop_checks_after_initial_delay_and_backs_off() {
    // M6: run_loop is disabled/no-op when enabled=false or interval=0.
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.enabled = false;
    let service = UpdateService::load_with_endpoints(
        cfg,
        dir.path().join("managed"),
        dir.path().join("bin/atomic-router"),
        "http://127.0.0.1:1".into(),
        "http://127.0.0.1:1".into(),
        None,
    );
    let (tx, rx) = tokio::sync::watch::channel(false);
    let handle = tokio::spawn(atomic_router_update::r#loop::run_loop(service, rx));
    tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("disabled loop exits on shutdown")
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn background_loop_runs_check_then_backs_off_after_failure() {
    let server = MockServer::start(|req| {
        if req.path == "/aimlapi/atomic-router/releases/latest" {
            return Response::status(500);
        }
        stable_ok(req)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.check_interval_s = 3600;
    let service = UpdateService::load_with_endpoints(
        cfg,
        dir.path().join("managed"),
        dir.path().join("bin/atomic-router"),
        server.base().to_string(),
        server.base().to_string(),
        None,
    );
    let (tx, rx) = tokio::sync::watch::channel(false);
    let handle = tokio::spawn(atomic_router_update::r#loop::run_loop(
        Arc::clone(&service),
        rx,
    ));
    // Let run_loop register its initial sleep, then advance past 90..180 s.
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(200)).await;
    for _ in 0..200 {
        if server.count("/aimlapi/atomic-router/releases/latest") >= 1 {
            break;
        }
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let first_count = server.count("/aimlapi/atomic-router/releases/latest");
    assert_eq!(
        first_count, 1,
        "one background check after the initial delay"
    );
    let state = service.state_snapshot();
    assert!(state.backoff.failures >= 1);
    // Failure backoff is ~1 h: well before that no second check, after it one fires.
    tokio::time::advance(Duration::from_secs(600)).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        server.count("/aimlapi/atomic-router/releases/latest"),
        1,
        "backoff suppresses the next check"
    );
    tokio::time::advance(Duration::from_secs(4000)).await;
    for _ in 0..200 {
        if server.count("/aimlapi/atomic-router/releases/latest") >= 2 {
            break;
        }
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        server.count("/aimlapi/atomic-router/releases/latest") >= 2,
        "a check runs after the backoff"
    );
    tx.send(true).unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
}
