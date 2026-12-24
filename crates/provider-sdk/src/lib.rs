//! Guest-side re-export of the `wit-bindgen` bindings for plugin authors (P1).
//!
//! Generates the bindings for the `atomic-router:provider@0.2.0` world
//! (`wit/provider.wit`, world `provider-world`) once, for every plugin crate.
//! `pub_export_macro` exposes `export!` across crates; `default_bindings_module`
//! makes the expansion in a plugin crate point back at this crate's items.

wit_bindgen::generate!({
    path: "../../wit",
    world: "provider-world",
    generate_all,
    pub_export_macro: true,
    default_bindings_module: "atomic_router_provider_sdk",
});

pub use wit_bindgen;
