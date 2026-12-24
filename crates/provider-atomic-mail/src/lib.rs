//! Stream 0 stub guest crate: typed by `atomic-router:provider@0.2.0`, exposes the empty
//! static descriptor until its implementation stream fills it in.

use atomic_router_provider_sdk::atomic_router::provider::types::*;

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.2.0";

fn descriptor() -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models: vec![],
        entries: vec![],
        skills: vec![],
        settings: vec![],
        hosts: vec![],
        dependencies: vec![],
        catalog_ttl_s: 0,
    }
}

fn unsupported() -> ProviderError {
    ProviderError {
        status: 400,
        code: "invalid_request".to_string(),
        message: "plugin is a stub".to_string(),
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

    async fn invoke(_call: Invocation) -> Result<CallResult, ProviderError> {
        Err(unsupported())
    }
}

atomic_router_provider_sdk::export!(Component);
