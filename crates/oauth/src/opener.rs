//! Opening the system browser for the authorization URL (D271): `open` crate,
//! fire-and-forget, never fatal; `ATOMIC_ROUTER_NO_BROWSER=1` or `[oauth]
//! open_browser = false` disables it.

/// Launches the authorization URL in the operator's browser; `true` when a launch was
/// attempted successfully. Implementations must never block the flow on failure.
pub trait BrowserOpener: Send + Sync {
    fn open(&self, url: &str) -> bool;
}

/// The real opener: `open::that_detached` (macOS `open`, Windows `start`, Linux
/// `xdg-open`).
#[derive(Debug, Default, Clone, Copy)]
pub struct OpenBrowser;

impl BrowserOpener for OpenBrowser {
    fn open(&self, url: &str) -> bool {
        open::that_detached(url).is_ok()
    }
}

/// A no-op opener (tests, headless).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoBrowser;

impl BrowserOpener for NoBrowser {
    fn open(&self, _url: &str) -> bool {
        false
    }
}

/// `ATOMIC_ROUTER_NO_BROWSER=1` disables browser launches (D271).
pub fn disabled_by_env() -> bool {
    std::env::var("ATOMIC_ROUTER_NO_BROWSER")
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}
