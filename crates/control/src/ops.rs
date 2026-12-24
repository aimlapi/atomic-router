//! Operator-facing status/metrics helpers (D136): readiness check and the Prometheus text
//! exposition for `GET /metrics` on the admin listener. No secrets: only aggregate counters.

use atomic_router_shared::budget::{BudgetPeriod, window_start_ms};
use atomic_router_shared::error::{ErrorKind, RouterError};
use serde_json::{Value, json};

use crate::Control;

impl Control {
    /// `GET /readyz`: the database answers a trivial query.
    pub fn ready(&self) -> bool {
        self.db.user_version().is_ok()
    }

    /// `GET /metrics`: Prometheus text exposition (requests, errors, cost, plugins, entries,
    /// uptime). Reads one aggregate query per series group; no secrets.
    pub fn prometheus_metrics(&self, uptime_seconds: f64) -> Result<String, RouterError> {
        let metrics = self
            .db
            .request_metrics()
            .map_err(|error| RouterError::new(ErrorKind::Internal, format!("store: {error}")))?;
        let mut out = String::new();
        out.push_str("# HELP atomic_router_uptime_seconds Process uptime in seconds.\n");
        out.push_str("# TYPE atomic_router_uptime_seconds gauge\n");
        out.push_str(&format!(
            "atomic_router_uptime_seconds {uptime_seconds:.3}\n"
        ));
        out.push_str("# HELP atomic_router_requests_total Request records by kind.\n");
        out.push_str("# TYPE atomic_router_requests_total counter\n");
        for (kind, count) in &metrics.by_kind {
            out.push_str(&format!(
                "atomic_router_requests_total{{kind=\"{kind}\"}} {count}\n"
            ));
        }
        if metrics.by_kind.is_empty() {
            out.push_str("atomic_router_requests_total 0\n");
        }
        out.push_str(
            "# HELP atomic_router_request_errors_total Request records with a non-ok status.\n",
        );
        out.push_str("# TYPE atomic_router_request_errors_total counter\n");
        out.push_str(&format!(
            "atomic_router_request_errors_total {}\n",
            metrics.errors
        ));
        out.push_str("# HELP atomic_router_cost_usd_total Sum of request cost_usd.\n");
        out.push_str("# TYPE atomic_router_cost_usd_total counter\n");
        out.push_str(&format!(
            "atomic_router_cost_usd_total {:.6}\n",
            metrics.cost_usd
        ));
        out.push_str("# HELP atomic_router_plugins Installed plugin records.\n");
        out.push_str("# TYPE atomic_router_plugins gauge\n");
        out.push_str(&format!("atomic_router_plugins {}\n", metrics.plugins));
        out.push_str("# HELP atomic_router_entries Catalog tool/media entries.\n");
        out.push_str("# TYPE atomic_router_entries gauge\n");
        out.push_str(&format!("atomic_router_entries {}\n", metrics.entries));
        let budget = self.budget_status()?;
        let period = budget["period"].as_str().unwrap_or("month");
        out.push_str("# HELP atomic_router_budget_usd Configured spend cap in USD per period (0 = unlimited).\n");
        out.push_str("# TYPE atomic_router_budget_usd gauge\n");
        out.push_str(&format!(
            "atomic_router_budget_usd{{budget_period=\"{period}\"}} {:.6}\n",
            budget["budget_usd"].as_f64().unwrap_or(0.0)
        ));
        out.push_str("# HELP atomic_router_budget_spent_usd Spend in the current budget period.\n");
        out.push_str("# TYPE atomic_router_budget_spent_usd gauge\n");
        out.push_str(&format!(
            "atomic_router_budget_spent_usd{{budget_period=\"{period}\"}} {:.6}\n",
            budget["spent_usd"].as_f64().unwrap_or(0.0)
        ));
        if let Some(remaining) = budget["remaining_usd"].as_f64() {
            out.push_str("# HELP atomic_router_budget_remaining_usd Remaining spend cap in the current period.\n");
            out.push_str("# TYPE atomic_router_budget_remaining_usd gauge\n");
            out.push_str(&format!(
                "atomic_router_budget_remaining_usd{{budget_period=\"{period}\"}} {:.6}\n",
                remaining
            ));
        }
        Ok(out)
    }

    /// Current spend cap status for the admin surface and `/metrics` (D141).
    pub fn budget_status(&self) -> Result<Value, RouterError> {
        let period = self
            .budget_period
            .parse::<BudgetPeriod>()
            .unwrap_or(BudgetPeriod::Month);
        let since = window_start_ms(period, crate::plugins::now_ms());
        let persisted = self
            .db
            .spent_since(since)
            .map_err(|error| RouterError::new(ErrorKind::Internal, format!("store: {error}")))?;
        let pending = self
            .pending_spend_micros
            .load(std::sync::atomic::Ordering::SeqCst) as f64
            / 1_000_000.0;
        let spent = persisted + pending;
        let remaining = if self.budget_usd > 0.0 {
            Some((self.budget_usd - spent).max(0.0))
        } else {
            None
        };
        Ok(json!({
            "budget_usd": self.budget_usd,
            "period": period.as_str(),
            "spent_usd": spent,
            "remaining_usd": remaining,
        }))
    }
}
