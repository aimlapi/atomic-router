//! `jobs` combo plugin (`provider-jobs`, D151) for atomic-router (contract 0.2.0).
//!
//! Six `jobs_*` workflow tools and the bundled `jobs` skill over three declared
//! dependencies called through `call-plugin` (D148):
//! `github:aimlapi/atomic-router:atomic_router_provider_hirebase.wasm`,
//! `github:aimlapi/atomic-router:atomic_router_provider_atomic_mail.wasm` and
//! `github:aimlapi/atomic-router:atomic_router_provider_jev.wasm`. No settings, no
//! hosts, static catalog (`catalog_ttl_s = 0`), local state under `/data`
//! (`profile.json`, `resume.md`, `applications.jsonl`, plus private caches).
//! `jobs_send_resume` never sends without `confirm:true`; `jobs_profile` ingest and
//! `jobs_create_resume` embed upload to Hirebase only with `consent_upload:true`.
//! `/data` PII files are written 0600 inside 0700 directories on unix (D207).

#![recursion_limit = "256"]

mod fsutil;
mod profile;
mod resume;
mod tools;

use std::path::Path;

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Value, json};

use crate::tools::{
    ATOMIC_MAIL_DEP, DependencyResponse, Deps, HIREBASE_DEP, JEV_DEP, OPAQUE_REQUEST_SCHEMA,
    ToolOutcome,
};

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";
const DATA_DIR: &str = "/data";

fn provider_error(status: u16, code: &str, message: impl Into<String>) -> ProviderError {
    ProviderError {
        status,
        code: code.to_string(),
        message: message.into(),
    }
}

fn skill_description(contents: &str) -> String {
    contents
        .lines()
        .find_map(|line| line.strip_prefix("description:"))
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

fn skill() -> Skill {
    let contents = include_str!("../../../skills/jobs/SKILL.md");
    Skill {
        name: "jobs".to_string(),
        description: skill_description(contents),
        files: vec![SkillFile {
            path: "SKILL.md".to_string(),
            contents: contents.to_string(),
        }],
    }
}

fn descriptor() -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models: vec![],
        entries: tools::entries(),
        skills: vec![skill()],
        settings: vec![],
        hosts: vec![],
        dependencies: vec![
            HIREBASE_DEP.to_string(),
            ATOMIC_MAIL_DEP.to_string(),
            JEV_DEP.to_string(),
        ],
        catalog_ttl_s: 0,
        oauth: None,
    }
}

/// The real dependency calls and clock over the WIT host imports.
struct HostDeps;

impl Deps for HostDeps {
    fn now_ms(&self) -> u64 {
        host_api::now_ms()
    }

    async fn sleep_ms(&self, ms: u64) {
        atomic_router_provider_sdk::wasi::clocks::monotonic_clock::wait_for(
            ms.saturating_mul(1_000_000),
        )
        .await;
    }

    async fn call_tool(
        &self,
        plugin: &str,
        entry: &str,
        arguments: Value,
    ) -> Result<DependencyResponse, ProviderError> {
        let payload = serde_json::to_vec(&json!({
            "schema": OPAQUE_REQUEST_SCHEMA,
            "arguments": arguments,
        }))
        .map_err(|error| provider_error(500, "internal", format!("serialize request: {error}")))?;
        let call = host_api::PluginCall {
            plugin: plugin.to_string(),
            surface: Surface::Tool,
            model: None,
            entry: Some(entry.to_string()),
            payload,
        };
        match host_api::call_plugin(call).await? {
            CallResult::Complete(bytes) => tools::parse_opaque_response(&bytes),
            _ => Err(provider_error(
                502,
                "dependency_error",
                "unexpected stream result from a dependency",
            )),
        }
    }

    async fn call_decision(
        &self,
        plugin: &str,
        model: &str,
        payload: Value,
    ) -> Result<Value, ProviderError> {
        let bytes = serde_json::to_vec(&payload).map_err(|error| {
            provider_error(500, "internal", format!("serialize request: {error}"))
        })?;
        let call = host_api::PluginCall {
            plugin: plugin.to_string(),
            surface: Surface::Decision,
            model: Some(model.to_string()),
            entry: None,
            payload: bytes,
        };
        match host_api::call_plugin(call).await? {
            CallResult::Complete(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                provider_error(
                    502,
                    "dependency_error",
                    format!("dependency decision response is not JSON: {error}"),
                )
            }),
            _ => Err(provider_error(
                502,
                "dependency_error",
                "unexpected stream result from a dependency",
            )),
        }
    }
}

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        Ok(SyncReport { message: None })
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        if call.surface != Surface::Tool {
            return Err(provider_error(
                400,
                "unsupported_surface",
                "jobs supports tool entries only",
            ));
        }
        let entry = call
            .entry
            .as_deref()
            .filter(|entry| !entry.is_empty())
            .ok_or_else(|| {
                provider_error(400, "invalid_request", "jobs invocation has no entry")
            })?;
        let payload: Value = serde_json::from_slice(&call.payload).map_err(|error| {
            provider_error(
                400,
                "invalid_request",
                format!("invalid tool payload: {error}"),
            )
        })?;
        let request = payload.as_object().ok_or_else(|| {
            provider_error(400, "invalid_request", "tool payload must be a JSON object")
        })?;
        match request.get("schema").and_then(Value::as_str) {
            Some(found) if found == OPAQUE_REQUEST_SCHEMA => {}
            Some(other) => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("tool payload schema is `{other}`"),
                ));
            }
            None => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    "tool payload has no schema",
                ));
            }
        }
        let args = match request.get("arguments") {
            None | Some(Value::Null) => serde_json::Map::new(),
            Some(Value::Object(map)) => map.clone(),
            Some(_) => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    "tool payload arguments must be a JSON object",
                ));
            }
        };
        let outcome: ToolOutcome =
            tools::dispatch(&HostDeps, Path::new(DATA_DIR), entry, args).await?;
        Ok(CallResult::Complete(tools::opaque_response(&outcome)?))
    }
}

atomic_router_provider_sdk::export!(Component);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::tool_names;

    #[test]
    fn descriptor_matches_d151() {
        let descriptor = descriptor();
        assert_eq!(descriptor.contract, "atomic-router:provider@0.4.0");
        assert_eq!(descriptor.catalog_ttl_s, 0);
        assert!(descriptor.models.is_empty());
        assert!(descriptor.settings.is_empty());
        assert!(descriptor.hosts.is_empty());
        assert_eq!(
            descriptor.dependencies,
            vec![
                "github:aimlapi/atomic-router:atomic_router_provider_hirebase.wasm",
                "github:aimlapi/atomic-router:atomic_router_provider_atomic_mail.wasm",
                "github:aimlapi/atomic-router:atomic_router_provider_jev.wasm",
            ]
        );
        assert_eq!(
            tool_names(),
            vec![
                "jobs_profile",
                "jobs_create_resume",
                "jobs_find_companies",
                "jobs_get_contacts",
                "jobs_match",
                "jobs_send_resume",
            ]
        );
        assert_eq!(descriptor.entries.len(), 6);
        for entry in &descriptor.entries {
            assert_eq!(entry.kind, EntryKind::Tool);
            assert_eq!(entry.manifest.price.currency, "USD");
            assert_eq!(entry.manifest.price.rules.len(), 1);
            assert_eq!(entry.manifest.price.rules[0].measure, "calls");
            assert_eq!(entry.manifest.price.rules[0].rate, 0.0);
            assert_eq!(entry.manifest.price.rules[0].per, 1.0);
            assert!(entry.manifest.output_schema.is_some());
            let input: Value =
                serde_json::from_str(&entry.manifest.input_schema).expect("input schema JSON");
            assert_eq!(input["type"], "object");
            let output: Value =
                serde_json::from_str(entry.manifest.output_schema.as_deref().expect("output"))
                    .expect("output schema JSON");
            assert_eq!(output["type"], "object");
        }
        // First entry is the free, dependency-free profile read (conformance first call).
        assert_eq!(descriptor.entries[0].manifest.name, "jobs_profile");
    }

    #[test]
    fn descriptor_carries_the_jobs_skill() {
        let descriptor = descriptor();
        assert_eq!(descriptor.skills.len(), 1);
        let skill = &descriptor.skills[0];
        assert_eq!(skill.name, "jobs");
        assert!(!skill.description.is_empty());
        assert_eq!(skill.files.len(), 1);
        assert_eq!(skill.files[0].path, "SKILL.md");
        assert_eq!(
            skill.description,
            skill.files[0]
                .contents
                .lines()
                .find_map(|line| line.strip_prefix("description:"))
                .map(|value| value.trim().to_string())
                .expect("frontmatter description")
        );
        assert!(skill.files[0].contents.starts_with("---\nname: jobs\n"));
        assert!(skill.files[0].contents.len() <= 128 * 1024);
    }

    #[test]
    fn skill_documents_workflow_costs_privacy_and_confirmation() {
        let contents = skill().files[0].contents.clone();
        for needle in [
            "jobs_profile",
            "jobs_create_resume",
            "jobs_find_companies",
            "jobs_get_contacts",
            "jobs_match",
            "jobs_send_resume",
            "confirm:true",
            "consent_upload:true",
            "resend:true",
            "Hirebase",
            "Jev",
            "Atomic Mail",
            "1,000",
            "25 insights",
            "[MISSING:",
            "passionate",
            "show",
        ] {
            assert!(contents.contains(needle), "jobs skill missing {needle}");
        }
        // The skill states the data flows and the current prices.
        assert!(contents.contains("$0.042/Mtok"));
        assert!(contents.contains("100 messages/day"));
        assert!(contents.contains("$0.005"));
        for needle in [
            "needs_confirmation",
            "refetched_job_ids",
            "total_matches",
            "parsed_locally",
            "local@domain.tld",
            "https://api.hirebase.org/v2/billing/portal",
        ] {
            assert!(contents.contains(needle), "jobs skill missing {needle}");
        }
    }
}
