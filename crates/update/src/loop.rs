//! Background update loop (D247, r1 §8.3): one task spawned after readiness. First
//! check 90 s + jitter 0–90 s, then `check_interval_s` + jitter 0–30 min; failures back
//! off 1 h → 24 h (±10 %, honouring `Retry-After` / `x-ratelimit-reset`); single-flight
//! (delegated to `UpdateService::check_inner`). Disabled when `enabled = false` or
//! `check_interval_s = 0` (manual only).

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::UpdateService;
use crate::state::{UpdateState, parse_rfc3339_ms, unix_ms_now};

/// First check delay (seconds).
pub const INITIAL_DELAY_S: u64 = 90;
/// Maximum jitter added to the first check (seconds).
pub const INITIAL_JITTER_MAX_S: u64 = 90;
/// Maximum jitter added to the periodic check (seconds): 30 min.
pub const DAILY_JITTER_MAX_S: u64 = 1800;
/// Backoff base (1 h) and cap (24 h).
pub const BACKOFF_BASE_MS: u64 = 3_600_000;
pub const BACKOFF_MAX_MS: u64 = 86_400_000;

/// First check delay: `90 s + jitter` (jitter clamped to 0–90 s).
pub fn initial_delay(jitter_s: u64) -> Duration {
    Duration::from_secs(INITIAL_DELAY_S + jitter_s.min(INITIAL_JITTER_MAX_S))
}

/// Periodic check delay: `interval_s + jitter` (jitter clamped to 0–30 min).
pub fn period_delay(interval_s: u64, jitter_s: u64) -> Duration {
    Duration::from_secs(interval_s + jitter_s.min(DAILY_JITTER_MAX_S))
}

/// Failure backoff: 1 h → 2 h → 4 h → 8 h → 16 h → 24 h (cap), ±10 % jitter
/// (`jitter_permille` in -100..=100), never shorter than a server-provided retry delay.
pub fn backoff_delay_ms(failures: u32, retry_after_ms: Option<u64>, jitter_permille: i64) -> u64 {
    let shift = failures.saturating_sub(1).min(10);
    let base = BACKOFF_BASE_MS.saturating_mul(1u64 << shift.min(5));
    let base = base.min(BACKOFF_MAX_MS);
    let permille = jitter_permille.clamp(-100, 100);
    let jittered = (base as i128 + (base as i128 * permille as i128) / 1000).max(0) as u64;
    jittered.max(retry_after_ms.unwrap_or(0))
}

/// Delay after a check from the persisted state: the remaining backoff when set, else
/// the periodic interval plus jitter.
pub fn next_wait(state: &UpdateState, now_ms: u64, interval_s: u64, jitter_s: u64) -> Duration {
    if let Some(next) = state
        .backoff
        .next_check_at
        .as_deref()
        .and_then(parse_rfc3339_ms)
    {
        if next > now_ms {
            return Duration::from_millis(next - now_ms);
        }
        return Duration::from_secs(1);
    }
    period_delay(interval_s, jitter_s)
}

/// Delay after a check from a persisted `next_check_at` ms timestamp: the remaining
/// backoff when set and in the future, 1 s when an elapsed backoff is due, else the
/// periodic interval plus jitter. Shared by the router loop and the plugin update loop.
pub fn next_wait_at(
    next_check_at_ms: Option<i64>,
    now_ms: u64,
    interval_s: u64,
    jitter_s: u64,
) -> Duration {
    if let Some(next) = next_check_at_ms {
        let next = next.max(0) as u64;
        if next > now_ms {
            return Duration::from_millis(next - now_ms);
        }
        return Duration::from_secs(1);
    }
    period_delay(interval_s, jitter_s)
}

/// Spawns the background update task; registers `restart_tx` on the service so `apply`
/// wakes the composition root's restart watch.
pub fn spawn_loop(
    service: Arc<UpdateService>,
    restart_tx: watch::Sender<bool>,
    shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    service.set_restart_sender(restart_tx);
    tokio::spawn(async move { run_loop(service, shutdown).await })
}

pub async fn run_loop(service: Arc<UpdateService>, mut shutdown: watch::Receiver<bool>) {
    let enabled = service.config().enabled;
    let interval_s = service.config().check_interval_s.max(0) as u64;
    if !enabled || interval_s == 0 {
        wait_shutdown(&mut shutdown).await;
        return;
    }
    let first_jitter = (crate::random_unit() * INITIAL_JITTER_MAX_S as f64) as u64;
    if sleep_or_shutdown(initial_delay(first_jitter), &mut shutdown).await {
        return;
    }
    loop {
        service.check_background().await;
        let state = service.state_snapshot();
        let jitter = (crate::random_unit() * DAILY_JITTER_MAX_S as f64) as u64;
        let wait = next_wait(&state, unix_ms_now(), interval_s, jitter);
        if sleep_or_shutdown(wait, &mut shutdown).await {
            return;
        }
    }
}

async fn wait_shutdown(shutdown: &mut watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        if shutdown.changed().await.is_err() {
            return;
        }
    }
}

/// Sleeps for `duration`, returning `true` early when shutdown fires.
async fn sleep_or_shutdown(duration: Duration, shutdown: &mut watch::Receiver<bool>) -> bool {
    if *shutdown.borrow() {
        return true;
    }
    let sleep = tokio::time::sleep(duration);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return *shutdown.borrow(),
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Backoff, UpdateState};

    #[test]
    fn initial_and_period_delays_include_bounded_jitter() {
        assert_eq!(initial_delay(0), Duration::from_secs(90));
        assert_eq!(initial_delay(45), Duration::from_secs(135));
        assert_eq!(initial_delay(10_000), Duration::from_secs(180));
        assert_eq!(period_delay(86_400, 0), Duration::from_secs(86_400));
        assert_eq!(period_delay(86_400, 600), Duration::from_secs(87_000));
        assert_eq!(period_delay(86_400, 99_999), Duration::from_secs(88_200));
    }

    #[test]
    fn backoff_grows_one_hour_to_twenty_four_hours() {
        let hour = 3_600_000u64;
        assert_eq!(backoff_delay_ms(1, None, 0), hour);
        assert_eq!(backoff_delay_ms(2, None, 0), 2 * hour);
        assert_eq!(backoff_delay_ms(3, None, 0), 4 * hour);
        assert_eq!(backoff_delay_ms(4, None, 0), 8 * hour);
        assert_eq!(backoff_delay_ms(5, None, 0), 16 * hour);
        assert_eq!(backoff_delay_ms(6, None, 0), 24 * hour);
        assert_eq!(backoff_delay_ms(50, None, 0), 24 * hour);
        // ±10 % jitter.
        assert_eq!(backoff_delay_ms(1, None, 100), hour + hour / 10);
        assert_eq!(backoff_delay_ms(1, None, -100), hour - hour / 10);
        // Server Retry-After wins when larger.
        assert_eq!(backoff_delay_ms(1, Some(5 * hour), 0), 5 * hour);
        assert_eq!(backoff_delay_ms(1, Some(60_000), 0), hour);
    }

    #[test]
    fn next_wait_at_honours_persisted_timestamp_then_interval() {
        let now = 1_798_205_043_000u64;
        assert_eq!(
            next_wait_at(None, now, 21_600, 0),
            Duration::from_secs(21_600)
        );
        assert_eq!(
            next_wait_at(Some((now + 3_600_000) as i64), now, 21_600, 0),
            Duration::from_secs(3600)
        );
        assert_eq!(
            next_wait_at(Some((now - 500) as i64), now, 21_600, 0),
            Duration::from_secs(1)
        );
        assert_eq!(
            next_wait_at(None, now, 21_600, 99_999),
            Duration::from_secs(21_600 + 1800)
        );
    }

    #[test]
    fn next_wait_honours_backoff_then_interval() {
        let mut state = UpdateState::default();
        let now = 1_798_205_043_000u64;
        assert_eq!(
            next_wait(&state, now, 86_400, 0),
            Duration::from_secs(86_400)
        );
        state.backoff = Backoff {
            failures: 1,
            next_check_at: Some(crate::state::rfc3339_from_unix_ms(now + 3_600_000)),
        };
        assert_eq!(next_wait(&state, now, 86_400, 0), Duration::from_secs(3600));
        // An elapsed backoff retries promptly.
        state.backoff.next_check_at = Some(crate::state::rfc3339_from_unix_ms(now - 1000));
        assert_eq!(next_wait(&state, now, 86_400, 0), Duration::from_secs(1));
    }
}
