//! GitHub release discovery and downloads (D247, r1 §3):
//!
//! - stable channel: `GET {base}/{repo}/releases/latest` web redirect → tag (no REST
//!   quota);
//! - prerelease channel: `GET {api_base}/repos/{repo}/releases?per_page=10` with `ETag`
//!   / `If-None-Match`;
//! - downloads stream to a `.part` file with a byte cap and `Content-Length` check; the
//!   token is sent only to the origin of the first request (never to the asset CDN on a
//!   cross-origin redirect) and is never logged.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::HeaderMap;
use reqwest::{Client, Url};
use serde::Deserialize;

use crate::state::{UpdateError, UpdateErrorKind, rfc3339_ms};

/// Maximum release-list API body read (generous; the list is ~10 releases).
pub const API_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Timeout for a metadata request.
pub const METADATA_TIMEOUT: Duration = Duration::from_secs(30);

/// User-Agent required by GitHub (`atomic-router/<version> (+repo)`).
pub fn user_agent() -> String {
    format!(
        "atomic-router/{} (+https://github.com/aimlapi/atomic-router)",
        crate::current_version()
    )
}

/// A classified GitHub failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubError {
    pub kind: UpdateErrorKind,
    pub message: String,
    pub retry_after: Option<Duration>,
}

impl GithubError {
    fn new(kind: UpdateErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            retry_after: None,
        }
    }

    fn with_retry(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }

    /// Converts into the wire `UpdateError`, stamping `retry_at` from `retry_after`.
    pub fn into_update_error(self) -> UpdateError {
        let retry_at = self.retry_after.map(|delay| {
            let at = SystemTime::now() + delay;
            rfc3339_ms(at)
        });
        UpdateError::new(self.kind, self.message).with_retry_at(retry_at)
    }
}

impl std::fmt::Display for GithubError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind.as_str(), self.message)
    }
}

impl std::error::Error for GithubError {}

type Origin = (String, Option<String>, Option<u16>);

fn origin_of(url: &Url) -> Origin {
    (
        url.scheme().to_string(),
        url.host_str().map(str::to_string),
        url.port_or_known_default(),
    )
}

fn origin_of_str(url: &str) -> Option<Origin> {
    Url::parse(url).ok().map(|parsed| origin_of(&parsed))
}

fn retry_after_from_headers(headers: &HeaderMap) -> Option<Duration> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut best: Option<u64> = None;
    if let Some(value) = headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        best = Some(best.map_or(value, |b| b.max(value)));
    }
    if let Some(reset) = headers
        .get("x-ratelimit-reset")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        && reset > now
    {
        let delta = reset - now;
        best = Some(best.map_or(delta, |b| b.max(delta)));
    }
    best.map(Duration::from_secs)
}

fn classify_status(status: u16, headers: &HeaderMap, url: &str) -> GithubError {
    let rate_limited = status == 429
        || (status == 403
            && (headers.contains_key("retry-after")
                || headers
                    .get("x-ratelimit-remaining")
                    .and_then(|v| v.to_str().ok())
                    .map(|v| v.trim() == "0")
                    .unwrap_or(false)));
    if rate_limited {
        return GithubError::new(
            UpdateErrorKind::RateLimited,
            format!("GET {url} returned {status} (rate limited)"),
        )
        .with_retry(retry_after_from_headers(headers));
    }
    match status {
        401 | 404 => GithubError::new(
            UpdateErrorKind::NotFoundOrPrivate,
            format!(
                "GET {url} returned {status}; repository may be private — set ATOMIC_ROUTER_GITHUB_TOKEN"
            ),
        ),
        500..=599 => GithubError::new(
            UpdateErrorKind::Network,
            format!("GET {url} returned {status}"),
        ),
        _ => GithubError::new(
            UpdateErrorKind::Other,
            format!("GET {url} returned {status}"),
        ),
    }
}

fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// Extracts the release tag from a `/releases/tag/<tag>` path.
fn tag_from_release_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let path = parsed.path();
    let (_, tag) = path.rsplit_once("/releases/tag/")?;
    let tag = tag.trim_matches('/');
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

/// Resolves the latest stable release tag via the `releases/latest` web redirect.
/// Returns `(tag, release_url)`. No REST API call, so no unauthenticated quota is used.
pub async fn latest_tag(
    client: &Client,
    repo: &str,
    token: Option<&str>,
    base_url: &str,
) -> Result<(String, String), GithubError> {
    let base = base_url.trim_end_matches('/');
    let initial = format!("{base}/{repo}/releases/latest");
    let origin = origin_of_str(&initial)
        .ok_or_else(|| GithubError::new(UpdateErrorKind::Other, "invalid GitHub base URL"))?;
    let mut current = initial.clone();
    for _ in 0..=10 {
        let mut request = client.get(&current).header("User-Agent", user_agent());
        if let Some(token) = token
            && origin_of_str(&current).as_ref() == Some(&origin)
        {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let response = tokio::time::timeout(METADATA_TIMEOUT, request.send())
            .await
            .map_err(|_| {
                GithubError::new(UpdateErrorKind::Network, format!("GET {current} timed out"))
            })?
            .map_err(|error| {
                GithubError::new(UpdateErrorKind::Network, format!("GET {current}: {error}"))
            })?;
        let status = response.status().as_u16();
        if is_redirect(status)
            && let Some(location) = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
        {
            let next = Url::parse(&current)
                .and_then(|base_url| base_url.join(location))
                .map_err(|error| {
                    GithubError::new(
                        UpdateErrorKind::Other,
                        format!("invalid redirect from {current}: {error}"),
                    )
                })?;
            let next_str = next.to_string();
            if let Some(tag) = tag_from_release_url(&next_str) {
                let release_url = format!("{base}/{repo}/releases/tag/{tag}");
                let release_url = Url::parse(&release_url)
                    .map(|url| url.to_string())
                    .unwrap_or(release_url);
                return Ok((tag, release_url));
            }
            current = next_str;
            continue;
        }
        if status == 200
            && let Some(tag) = tag_from_release_url(&current)
        {
            let release_url = format!("{base}/{repo}/releases/tag/{tag}");
            return Ok((tag, release_url));
        }
        return Err(classify_status(status, response.headers(), &current));
    }
    Err(GithubError::new(
        UpdateErrorKind::Other,
        format!("GET {initial}: too many redirects"),
    ))
}

/// One release asset from the GitHub REST API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
    /// `sha256:<hex>` when the API provides it.
    pub digest: Option<String>,
}

/// One release from the GitHub REST API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag_name: String,
    pub html_url: Option<String>,
    pub draft: bool,
    pub prerelease: bool,
    pub assets: Vec<ReleaseAsset>,
}

/// Outcome of the conditonal releases list request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleasesOutcome {
    List {
        etag: Option<String>,
        releases: Vec<Release>,
    },
    NotModified,
}

#[derive(Deserialize)]
struct ApiRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

/// Lists releases from the REST API (prerelease channel), sending `If-None-Match` when
/// `etag` is set. `304` yields [`ReleasesOutcome::NotModified`].
pub async fn releases(
    client: &Client,
    api_base: &str,
    repo: &str,
    token: Option<&str>,
    etag: Option<&str>,
) -> Result<ReleasesOutcome, GithubError> {
    let api = api_base.trim_end_matches('/');
    let url = format!("{api}/repos/{repo}/releases?per_page=10");
    let origin = origin_of_str(&url)
        .ok_or_else(|| GithubError::new(UpdateErrorKind::Other, "invalid GitHub API base URL"))?;
    let mut request = client
        .get(&url)
        .header("User-Agent", user_agent())
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2026-03-10");
    if let Some(token) = token
        && origin_of_str(&url).as_ref() == Some(&origin)
    {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    if let Some(etag) = etag.filter(|value| !value.is_empty()) {
        request = request.header("If-None-Match", etag);
    }
    let response = tokio::time::timeout(METADATA_TIMEOUT, request.send())
        .await
        .map_err(|_| GithubError::new(UpdateErrorKind::Network, format!("GET {url} timed out")))?
        .map_err(|error| {
            GithubError::new(UpdateErrorKind::Network, format!("GET {url}: {error}"))
        })?;
    let status = response.status().as_u16();
    if status == 304 {
        return Ok(ReleasesOutcome::NotModified);
    }
    if status != 200 {
        return Err(classify_status(status, response.headers(), &url));
    }
    let etag = response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    if let Some(length) = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        && length > API_MAX_BYTES
    {
        return Err(GithubError::new(
            UpdateErrorKind::Other,
            format!("GET {url}: response is {length} bytes, above the {API_MAX_BYTES} byte cap"),
        ));
    }
    let body = response.bytes().await.map_err(|error| {
        GithubError::new(UpdateErrorKind::Network, format!("GET {url}: {error}"))
    })?;
    if body.len() > API_MAX_BYTES {
        return Err(GithubError::new(
            UpdateErrorKind::Other,
            format!("GET {url}: response exceeds {API_MAX_BYTES} bytes"),
        ));
    }
    let raw: Vec<ApiRelease> = serde_json::from_slice(&body).map_err(|error| {
        GithubError::new(
            UpdateErrorKind::Other,
            format!("GET {url}: invalid releases JSON: {error}"),
        )
    })?;
    let releases = raw
        .into_iter()
        .map(|release| Release {
            tag_name: release.tag_name,
            html_url: release.html_url,
            draft: release.draft,
            prerelease: release.prerelease,
            assets: release
                .assets
                .into_iter()
                .map(|asset| ReleaseAsset {
                    name: asset.name,
                    size: asset.size,
                    browser_download_url: asset.browser_download_url,
                    digest: asset.digest,
                })
                .collect(),
        })
        .collect();
    Ok(ReleasesOutcome::List { etag, releases })
}

/// Result of a downloadable asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    pub bytes: u64,
    pub total: Option<u64>,
}

/// Streams `url` to `dest_part` with a byte cap and optional progress callback. The
/// caller passes the `.part` path and renames on success; on any error the `.part` file
/// is removed.
pub async fn download(
    client: &Client,
    url: &str,
    token: Option<&str>,
    dest_part: &Path,
    cap_bytes: u64,
    timeout: Duration,
) -> Result<Downloaded, GithubError> {
    download_with_progress(client, url, token, dest_part, cap_bytes, timeout, |_, _| {}).await
}

/// [`download`] with a progress callback `(bytes_so_far, content_length)`.
pub async fn download_with_progress<F>(
    client: &Client,
    url: &str,
    token: Option<&str>,
    dest_part: &Path,
    cap_bytes: u64,
    timeout: Duration,
    mut progress: F,
) -> Result<Downloaded, GithubError>
where
    F: FnMut(u64, Option<u64>),
{
    let result = tokio::time::timeout(
        timeout,
        download_inner(client, url, token, dest_part, cap_bytes, &mut progress),
    )
    .await;
    match result {
        Ok(Ok(downloaded)) => Ok(downloaded),
        Ok(Err(error)) => {
            let _ = fs::remove_file(dest_part);
            Err(error)
        }
        Err(_) => {
            let _ = fs::remove_file(dest_part);
            Err(GithubError::new(
                UpdateErrorKind::Network,
                format!("GET {url} timed out after {}s", timeout.as_secs()),
            ))
        }
    }
}

async fn download_inner<F>(
    client: &Client,
    url: &str,
    token: Option<&str>,
    dest_part: &Path,
    cap_bytes: u64,
    progress: &mut F,
) -> Result<Downloaded, GithubError>
where
    F: FnMut(u64, Option<u64>),
{
    if let Some(parent) = dest_part.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::remove_file(dest_part);
    let parsed = Url::parse(url).map_err(|error| {
        GithubError::new(
            UpdateErrorKind::Other,
            format!("invalid URL {url}: {error}"),
        )
    })?;
    let origin = origin_of(&parsed);
    let mut current = url.to_string();
    for _ in 0..=10 {
        let mut request = client.get(&current).header("User-Agent", user_agent());
        if let Some(token) = token
            && origin_of_str(&current).as_ref() == Some(&origin)
        {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let response = request.send().await.map_err(|error| {
            GithubError::new(UpdateErrorKind::Network, format!("GET {current}: {error}"))
        })?;
        let status = response.status().as_u16();
        if is_redirect(status)
            && let Some(location) = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
        {
            let next = Url::parse(&current)
                .and_then(|base_url| base_url.join(location))
                .map_err(|error| {
                    GithubError::new(
                        UpdateErrorKind::Other,
                        format!("invalid redirect from {current}: {error}"),
                    )
                })?;
            current = next.to_string();
            continue;
        }
        if status != 200 {
            return Err(classify_status(status, response.headers(), &current));
        }
        let total = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());
        if let Some(length) = total
            && length > cap_bytes
        {
            return Err(GithubError::new(
                UpdateErrorKind::Other,
                format!(
                    "GET {current}: response is {length} bytes, above the {cap_bytes} byte cap"
                ),
            ));
        }
        let mut response = response;
        let mut file = fs::File::create(dest_part).map_err(|error| {
            GithubError::new(
                UpdateErrorKind::Permission,
                format!("create {}: {error}", dest_part.display()),
            )
        })?;
        let mut written: u64 = 0;
        progress(0, total);
        loop {
            let chunk = response.chunk().await.map_err(|error| {
                GithubError::new(UpdateErrorKind::Network, format!("GET {current}: {error}"))
            })?;
            let Some(chunk) = chunk else { break };
            written += chunk.len() as u64;
            if written > cap_bytes {
                let _ = file.flush();
                drop(file);
                return Err(GithubError::new(
                    UpdateErrorKind::Other,
                    format!("GET {current}: response body exceeds {cap_bytes} bytes"),
                ));
            }
            file.write_all(&chunk).map_err(|error| {
                let kind = if error.kind() == std::io::ErrorKind::StorageFull {
                    UpdateErrorKind::DiskFull
                } else {
                    UpdateErrorKind::Permission
                };
                GithubError::new(kind, format!("write {}: {error}", dest_part.display()))
            })?;
            progress(written, total);
        }
        let _ = file.flush();
        let _ = file.sync_all();
        return Ok(Downloaded {
            bytes: written,
            total,
        });
    }
    Err(GithubError::new(
        UpdateErrorKind::Other,
        format!("GET {url}: too many redirects"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_statuses_and_retry_after() {
        let mut headers = HeaderMap::new();
        headers.insert("retry-after", "120".parse().unwrap());
        let err = classify_status(403, &headers, "u");
        assert_eq!(err.kind, UpdateErrorKind::RateLimited);
        assert_eq!(err.retry_after, Some(Duration::from_secs(120)));
        let err = classify_status(404, &HeaderMap::new(), "u");
        assert_eq!(err.kind, UpdateErrorKind::NotFoundOrPrivate);
        assert!(err.message.contains("ATOMIC_ROUTER_GITHUB_TOKEN"));
        let err = classify_status(502, &HeaderMap::new(), "u");
        assert_eq!(err.kind, UpdateErrorKind::Network);
        let mut remaining = HeaderMap::new();
        remaining.insert("x-ratelimit-remaining", "0".parse().unwrap());
        let err = classify_status(403, &remaining, "u");
        assert_eq!(err.kind, UpdateErrorKind::RateLimited);
    }

    #[test]
    fn extracts_tags_from_release_urls() {
        assert_eq!(
            tag_from_release_url("https://github.com/aimlapi/atomic-router/releases/tag/v0.4.0"),
            Some("v0.4.0".to_string())
        );
        assert_eq!(
            tag_from_release_url("https://github.com/aimlapi/atomic-router/releases/latest"),
            None
        );
    }

    #[test]
    fn token_origin_is_compared_by_scheme_host_port() {
        let a = origin_of_str("https://github.com/x/y/releases/download/v1/a").unwrap();
        let b = origin_of_str("https://github.com/other/path").unwrap();
        let c = origin_of_str("https://objects.githubusercontent.com/a").unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
