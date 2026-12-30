# atomic-router — Decisions

The ADR log. Append-only: an entry is never edited once written; a later entry supersedes
it and says so. One entry per decision, numbered `D1`, `D2`, … Statements of intent live
in the cluster files; `spec/` is where the mechanism is drawn.

**This file is a generated index.** The entries live in `docs/decisions/<cluster>.md`, one
file per semantic cluster. Edit the owning cluster file, then run
`scripts/gen-adr-index.py` (CI runs it with `--check`). Do not hand-edit the region
between the generated markers below.

Rules:

1. **ADR IDs are permanent addresses.** `D<n>` stays `D<n>` forever, wherever it lives;
   never renumber, never reuse. Cross-reference by ID, never by file path.
2. **This index is non-authoritative.** It holds pointers and status, never reasoning.
3. **Append-only; supersede, never edit.** A new decision gets the next free `D<n>` in the
   semantically appropriate cluster file; a changed decision is superseded by a new entry
   (its old heading may carry a trailing `*(superseded by D<n> — reason)*` note). The old
   body stays.
4. **Where to start.** Read `docs/architecture.md` for the consolidated design, then open
   the cluster file the ID points to (or the index below) for the reasoning.

<!-- BEGIN GENERATED -->

## Foundations, stack, and the provider contract

- [D1](decisions/01-foundations-and-provider-contract.md#d1-rust-one-binary-modular) — Rust, one binary, modular
- [D2](decisions/01-foundations-and-provider-contract.md#d2-switchyard-is-the-api-format-library) — Switchyard is the API-format library
- [D3](decisions/01-foundations-and-provider-contract.md#d3-providers-are-webassembly-components) — Providers are WebAssembly components
- [D4](decisions/01-foundations-and-provider-contract.md#d4-passthrough-first-translate-on-crossing) — Passthrough first, translate on crossing
- [D10](decisions/01-foundations-and-provider-contract.md#d10-local-daemon-for-one-developer-on-one-machine) — Local daemon for one developer on one machine
- [D13](decisions/01-foundations-and-provider-contract.md#d13-the-provider-boundary-is-switchyard-normalized-not-wire-bytes) — The provider boundary is Switchyard-normalized, not wire bytes
- [D14](decisions/01-foundations-and-provider-contract.md#d14-models-are-addressed-by-bare-name-routing-picks-the-provider) — Models are addressed by bare name; routing picks the provider
- [D15](decisions/01-foundations-and-provider-contract.md#d15-the-router-owns-the-provider-keys-clients-need-no-real-key-everything-is-discoverable) — The router owns the provider keys; clients need no real key; everything is discoverable
- [D16](decisions/01-foundations-and-provider-contract.md#d16-the-router-is-transparent-no-validation-of-its-own) — The router is transparent: no validation of its own
- [D23](decisions/01-foundations-and-provider-contract.md#d23-only-providers-are-wasm-modules) — Only providers are wasm modules
- [D46](decisions/01-foundations-and-provider-contract.md#d46-three-listeners-data-plane-mcp-plane-admin-api) — Three listeners: data plane, MCP plane, admin API
- [D52](decisions/01-foundations-and-provider-contract.md#d52-any-agent-any-protocol-any-model) — Any agent, any protocol, any model
- [D54](decisions/01-foundations-and-provider-contract.md#d54-canonical-vocabulary-and-names) — Canonical vocabulary and names
- [D57](decisions/01-foundations-and-provider-contract.md#d57-provider-contract-wit-world-atomic-routerprovider010) — Provider contract: WIT world `atomic-router:provider@0.1.0`
- [D75](decisions/01-foundations-and-provider-contract.md#d75-tech-stack-pins-crates-and-versions-switchyard-libsy-dropped-normalized-payload-is-router-owned-json) — Tech stack pins: crates and versions; `switchyard-libsy` dropped; normalized payload is router-owned JSON
- [D78](decisions/01-foundations-and-provider-contract.md#d78-v1-scope-phases-workspace-verification-and-non-goals) — v1 scope, phases, workspace, verification, and non-goals
- [D84](decisions/01-foundations-and-provider-contract.md#d84-contract-version-predicate-descriptor-validation-and-the-incompatible-outcome) — Contract version predicate, descriptor validation, and the `incompatible` outcome
- [D85](decisions/01-foundations-and-provider-contract.md#d85-provider-contract-amendments-wasi-imports-naming-representations-payload-fixes) — Provider contract amendments: WASI imports, naming, representations, payload fixes
- [D106](decisions/01-foundations-and-provider-contract.md#d106-remaining-dependency-pins-and-their-sources) — Remaining dependency pins and their sources
- [D108](decisions/01-foundations-and-provider-contract.md#d108-provider-contract-clarifications-conflict-kinds-realtime-wording-extensions-validation-rules) — Provider contract clarifications: conflict kinds, realtime wording, extensions, validation rules
- [D111](decisions/01-foundations-and-provider-contract.md#d111-final-provider-wit-provider-world-escapes-async-invoke-invocationinbound) — Final provider WIT: `provider-world`, escapes, async `invoke`, `invocation.inbound`
- [D112](decisions/01-foundations-and-provider-contract.md#d112-guest-build-command-plain-cargo-wasm32-wasip2-not-cargo-component-build) — Guest build command: plain cargo `wasm32-wasip2`, not `cargo component build`
- [D145](decisions/01-foundations-and-provider-contract.md#d145-conformance-kit-runs-network-provider-plugins-from-its-loopback-stub-spec-drift-fixes) — Conformance kit runs network provider plugins from its loopback stub; spec drift fixes
- [D146](decisions/01-foundations-and-provider-contract.md#d146-conformance-kit-budget-overrides-network-plugin-test-uses-generous-budgets) — Conformance kit budget overrides; network-plugin test uses generous budgets
- [D154](decisions/01-foundations-and-provider-contract.md#d154-contract-020-host-core-caps-validation-migration-0004-sync-loop-token-helper-and-conformance-stream-1-of-d147d148) — Contract 0.2.0 host core: caps, validation, migration 0004, sync loop, token helper and conformance (Stream 1 of D147/D148)
- [D155](decisions/01-foundations-and-provider-contract.md#d155-dynamic-sync-trigger-details-merge-cap-counting-and-token-scope-stream-1-completion) — Dynamic sync trigger details, merge cap counting and token scope (Stream 1 completion)
- [D270](decisions/01-foundations-and-provider-contract.md#d270-provider-contract-040-host-owned-oauth-setting-kind-oauth-descriptor-oauth-config-token-via-get_setting) — Provider contract 0.4.0: host-owned OAuth, `setting-kind oauth`, descriptor `oauth-config`, token via `get_setting`
- [D348](decisions/01-foundations-and-provider-contract.md#d348-http-stream-a-streaming-host-http-response-provider-aimlapi-chat-streams-incrementally) — `http-stream`: a streaming host HTTP response; provider-aimlapi chat streams incrementally

## Surfaces, wire formats, and realtime

- [D11](decisions/02-surfaces-and-realtime.md#d11-decision-models-system-one-judges-and-a-surface) — Decision models: System One judges, and a surface
- [D12](decisions/02-surfaces-and-realtime.md#d12-surface-semantics-come-from-aimlapi) — Surface semantics come from aimlapi
- [D17](decisions/02-surfaces-and-realtime.md#d17-decision-models-are-a-surface-not-a-judge-inside-the-router) — Decision models are a surface, not a judge inside the router
- [D36](decisions/02-surfaces-and-realtime.md#d36-embeddings-are-configurable-embeddings-and-v1models-are-standardised-api-surfaces) — Embeddings are configurable; embeddings and `/v1/models` are standardised API surfaces
- [D38](decisions/02-surfaces-and-realtime.md#d38-realtime-is-the-openai-realtime-standard-plus-provider-native-families-not-a-unified-protocol) — Realtime is the OpenAI Realtime standard plus provider-native families, not a unified protocol
- [D42](decisions/02-surfaces-and-realtime.md#d42-realtime-unifies-on-openai-realtime-from-day-0) — Realtime unifies on OpenAI Realtime from day 0
- [D44](decisions/02-surfaces-and-realtime.md#d44-realtime-sessions-are-module-side-adaptation) — Realtime sessions are module-side adaptation
- [D50](decisions/02-surfaces-and-realtime.md#d50-the-embedding-model-is-configurable-the-default-is-a-small-open-model-from-hugging-face-fetched-at-first-need) — The embedding model is configurable; the default is a small open model from Hugging Face, fetched at first need
- [D58](decisions/02-surfaces-and-realtime.md#d58-realtime-crosses-the-wasm-boundary-as-openai-realtime-event-json-exception-to-invariant-4) — Realtime crosses the wasm boundary as OpenAI Realtime event JSON (exception to invariant 4)
- [D60](decisions/02-surfaces-and-realtime.md#d60-transparency-parse-only-what-routing-and-translation-need-extensions-preserve-unknown-fields) — Transparency: parse only what routing and translation need; `extensions` preserve unknown fields
- [D67](decisions/02-surfaces-and-realtime.md#d67-one-router-error-model-and-one-envelope-per-listener) — One router error model and one envelope per listener
- [D76](decisions/02-surfaces-and-realtime.md#d76-data-plane-routes-and-wire-format-detection-three-chat-formats-bedrock-deferred) — Data-plane routes and wire-format detection; three chat formats; Bedrock deferred
- [D83](decisions/02-surfaces-and-realtime.md#d83-realtime-usage-and-cost-rejects-before-upgrade-pre-commit-failure-outcome) — Realtime: usage and cost, rejects before upgrade, pre-commit failure outcome
- [D88](decisions/02-surfaces-and-realtime.md#d88-transparency-qualified-extensions-everywhere-catalog-tools-offered-to-chat-models) — Transparency qualified; `extensions` everywhere; catalog tools offered to chat models
- [D92](decisions/02-surfaces-and-realtime.md#d92-v1decisions-wire-request-and-response-carry-model) — `/v1/decisions` wire request and response carry `model`
- [D95](decisions/02-surfaces-and-realtime.md#d95-surface-spelling-and-json-naming-convention) — Surface spelling and JSON naming convention
- [D100](decisions/02-surfaces-and-realtime.md#d100-realtime-amendments-attempt-rows-per-target-open-deadline-token-convention-session-payload) — Realtime amendments: attempt rows per target, open deadline, token convention, session payload
- [D103](decisions/02-surfaces-and-realtime.md#d103-extensions-are-re-emitted-on-the-response-of-the-route-that-carried-them) — `extensions` are re-emitted on the response of the route that carried them
- [D118](decisions/02-surfaces-and-realtime.md#d118-model-reasoning-controls-travel-in-extensions-reasoning_effort-passthrough) — Model reasoning controls travel in `extensions` (`reasoning_effort` passthrough)
- [D120](decisions/02-surfaces-and-realtime.md#d120-spec-clarifications-mcp-2026-07-28-headers_meta-v1models-shape-trigger) — Spec clarifications: MCP 2026-07-28 headers/`_meta`; `/v1/models` shape trigger
- [D123](decisions/02-surfaces-and-realtime.md#d123-ws-upgrade-refusals-surface-the-upstream-status-text-and-bounded-body) — WS upgrade refusals surface the upstream status text and bounded body
- [D124](decisions/02-surfaces-and-realtime.md#d124-realtime-relay-one-long-lived-session-event-loop-ws-handlerecv-is-async-func) — Realtime relay: one long-lived session event loop; `ws-handle.recv` is `async func`
- [D143](decisions/02-surfaces-and-realtime.md#d143-wire-format-validation-media-search-prices-v1imagesgenerations-media-output-persistence-issues-18-17) — Wire-format validation, media search prices, `/v1/images/generations`, media output persistence (issues #18, #17)
- [D168](decisions/02-surfaces-and-realtime.md#d168-decision-envelope-assets-in-translationdecisions-stream-5-d150) — Decision envelope `assets` in `translation::decisions` (Stream 5, D150)
- [D202](decisions/02-surfaces-and-realtime.md#d202-v1modelssurface-filter) — `/v1/models?surface=` filter
- [D295](decisions/02-surfaces-and-realtime.md#d295-per-model-media-entry-invocation-pinned-target-sync-vs-submitpoll-poll-budget-from-timeout_ms) — Per-model media entry invocation: pinned target, sync vs submit+poll, poll budget from `timeout_ms`
- [D296](decisions/02-surfaces-and-realtime.md#d296-per-tool-entry-invocation-flattened-tool-schema--runtime-controls-collisions-actual-usd) — Per-tool entry invocation: flattened tool schema + runtime controls, collisions, actual `usd`
- [D338](decisions/02-surfaces-and-realtime.md#d338-timeout-error-code-is-upstream_timeout-the-host-also-classifies-legacy-timeout) — Timeout error code is `upstream_timeout`; the host also classifies legacy `timeout`

## Routing, aliases, pricing, and failover

- [D18](decisions/03-routing-pricing-failover.md#d18-same-name-models-form-a-fallback-chain-provider-model-tables-operator-aliases) — Same-name models form a fallback chain; provider model tables; operator aliases
- [D22](decisions/03-routing-pricing-failover.md#d22-fail-over-immediately-the-chain-is-sorted-by-price-prices-come-from-provider-modules) — Fail over immediately; the chain is sorted by price; prices come from provider modules
- [D53](decisions/03-routing-pricing-failover.md#d53-prices-are-the-plugins-it-creates-its-model-table-writes-defaults-to-the-database-the-user-can-edit-them) — Prices are the plugin's: it creates its model table, writes defaults to the database, the user can edit them
- [D56](decisions/03-routing-pricing-failover.md#d56-failover-routing-returns-the-ordered-chain-the-caller-drives-attempts-commit-point-defined) — Failover: `routing` returns the ordered chain, the caller drives attempts, commit point defined
- [D62](decisions/03-routing-pricing-failover.md#d62-pricing-rate-rules-over-usage-measures-computed-by-telemetry-sort_price-sorts-chains) — Pricing: rate rules over usage measures, computed by `telemetry`; `sort_price` sorts chains
- [D72](decisions/03-routing-pricing-failover.md#d72-aliases-a-single-step-rename-map-applied-before-catalog-lookup) — Aliases: a single-step rename map applied before catalog lookup
- [D91](decisions/03-routing-pricing-failover.md#d91-routingplansurface-model_name) — `routing.plan(surface, model_name)`
- [D140](decisions/03-routing-pricing-failover.md#d140-catalog-tool-merge-modes-tools-merge-and-record-prompt-breakdown-issue-12-supersedes-d88s-unconditional-merge) — Catalog tool merge modes (`\[tools\] merge`) and record prompt breakdown (issue #12, supersedes D88's unconditional merge)
- [D141](decisions/03-routing-pricing-failover.md#d141-spend-budget-v1models-pricing-and-aliases-record-filterscountscsv-multi-key-semantics-issue-15) — Spend budget, `/v1/models` pricing and aliases, record filters/counts/CSV, multi-key semantics (issue #15)
- [D142](decisions/03-routing-pricing-failover.md#d142-egm-review-fixes-for-d140d141-pending-spend-budget-accounting-unpaginated-csv-semantic-matching-text-pricing-tie-break) — EGM review fixes for D140/D141: pending-spend budget accounting, unpaginated CSV, semantic matching text, pricing tie-break
- [D187](decisions/03-routing-pricing-failover.md#d187-aliases-merge-rows-into-the-targets-chain-immediately-d72-clarified) — Aliases merge rows into the target's chain immediately (D72 clarified)
- [D188](decisions/03-routing-pricing-failover.md#d188-in-band-provider-stream-error-before-commit-fails-over-amends-d56-d81-d109) — In-band provider stream error before commit fails over (amends D56, D81, D109)
- [D189](decisions/03-routing-pricing-failover.md#d189-admin-aliases-page-clarifies-fallback-semantics-and-refreshes-canonical-targets) — Admin Aliases page clarifies fallback semantics and refreshes canonical targets
- [D200](decisions/03-routing-pricing-failover.md#d200-alias-keys-allow--alias-target-and-unknown-model-errors-name-the-fix) — Alias keys allow `/`; alias-target and unknown-model errors name the fix
- [D201](decisions/03-routing-pricing-failover.md#d201-provider-qualified-mediatool-names-priced-first-ambiguity-and-resolvable-examples) — Provider-qualified media/tool names, priced-first ambiguity and resolvable examples
- [D203](decisions/03-routing-pricing-failover.md#d203-rate_limited--retry-after-provider-attribution-model-before-budget-adminconnect-fixes) — `rate_limited` + `Retry-After`, provider attribution, model-before-budget, admin/connect fixes
- [D205](decisions/03-routing-pricing-failover.md#d205-tool-merge-stopwordwhole-word-matching-default-merge_max-32-merged-count-header) — Tool merge: stopword/whole-word matching, default `merge_max` 32, merged-count header
- [D294](decisions/03-routing-pricing-failover.md#d294-pricing-and-measures-for-full-catalogs-usd-authoritative-cost-toolmedia-sort_price-decision-canonical-usage) — Pricing and measures for full catalogs: `usd`-authoritative cost, Tool/Media `sort_price`, decision canonical usage
- [D336](decisions/03-routing-pricing-failover.md#d336-token-detail-measures-are-subsets-of-the-base-token-counters-and-are-carved-out-price-aware) — Token-detail measures are subsets of the base token counters and are carved out price-aware

## Provider: AI/ML API

- [D117](decisions/04-provider-aimlapi.md#d117-aiml-api-provider-module-cratesprovider-aimlapi-phase-c1) — AI/ML API provider module (`crates/provider-aimlapi`, Phase C1)
- [D119](decisions/04-provider-aimlapi.md#d119-aimlapi-descriptor-add-deepseekdeepseek-v41-flash-1214-descriptor-models-are-static) — aimlapi descriptor: add `deepseek/deepseek-v4.1-flash-1214`; descriptor models are static
- [D121](decisions/04-provider-aimlapi.md#d121-aimlapi-provider-every-surface--eight-opaque-toolmedia-entries) — aimlapi provider: every surface + eight opaque tool/media entries
- [D122](decisions/04-provider-aimlapi.md#d122-aimlapi-provider-free-video_get-read-tools_search-limit-40-observed-media-default-prices) — aimlapi provider: free `video_get` read, `tools_search` limit 40, observed media default prices
- [D158](decisions/04-provider-aimlapi.md#d158-provider-aimlapi-dynamic-catalog-modelstools-mapping-pricing-derivation-and-snapshot-stream-2b-of-d147) — `provider-aimlapi` dynamic catalog: models/tools mapping, pricing derivation and snapshot (Stream 2b of D147)
- [D278](decisions/04-provider-aimlapi.md#d278-3d-generation-no-formal-standard--provider-aimlapi-mesh_generate-media-entry-only) — 3D generation: no formal standard — `provider-aimlapi` `mesh_generate` media entry only
- [D303](decisions/04-provider-aimlapi.md#d303-provider-aimlapi-full-catalog-448-models-371-per-model-media-entries-968-per-tool-entries-corrected-pricing-and-flows) — `provider-aimlapi` full catalog: 448 models, 371 per-model media entries, 968 per-tool entries, corrected pricing and flows
- [D310](decisions/04-provider-aimlapi.md#d310-provider-aimlapi-snapshot-v2-per-item-schema-cache-fingerprint-reuse--bounded-refresh) — `provider-aimlapi` snapshot v2 per-item schema cache: fingerprint reuse + bounded refresh
- [D311](decisions/04-provider-aimlapi.md#d311-provider-aimlapi-hosts-add-filesaimlapicom-for-the-v1tts-audio-url) — `provider-aimlapi` hosts add `files.aimlapi.com` for the `/v1/tts` audio URL
- [D312](decisions/04-provider-aimlapi.md#d312-provider-aimlapi-keyless-sync-bounds-the-public-docsjson-phase-90-s) — `provider-aimlapi` keyless sync bounds the public docsJson phase (90 s)
- [D337](decisions/04-provider-aimlapi.md#d337-aimlapi-per-tool-usd-is-forced-to-0-only-on-failed-runs-schema_unavailable-reserves-a-tag-slot) — aimlapi per-tool `usd` is forced to 0 only on failed runs; `schema_unavailable` reserves a tag slot

## Providers: OpenRouter, fal, Monid

- [D125](decisions/05-provider-openrouter-fal-monid.md#d125-openrouter-provider-module-cratesprovider-openrouter) — OpenRouter provider module (`crates/provider-openrouter`)
- [D126](decisions/05-provider-openrouter-fal-monid.md#d126-falai-provider-module-cratesprovider-fal) — fal.ai provider module (`crates/provider-fal`)
- [D127](decisions/05-provider-openrouter-fal-monid.md#d127-monid-tool-provider-module-cratesprovider-monid) — Monid tool provider module (`crates/provider-monid`)
- [D156](decisions/05-provider-openrouter-fal-monid.md#d156-provider-openrouter-dynamic-catalog-489-chat--43-embedding-models-public-listing-capabilityprice-mapping-stream-2a) — `provider-openrouter` dynamic catalog: 489 chat + 43 embedding models, public listing, capability/price mapping (Stream 2a)
- [D157](decisions/05-provider-openrouter-fal-monid.md#d157-provider-fal-dynamic-catalog-1493-dynamic-media-entries--8-curated--fal_schema-pricing-prose-catalog-base-url-settings-stream-2a) — `provider-fal` dynamic catalog: 1,493 dynamic media entries + 8 curated + `fal_schema`, pricing prose, catalog base-URL settings (Stream 2a)
- [D159](decisions/05-provider-openrouter-fal-monid.md#d159-provider-monid-dynamic-endpoint-catalog-provider-hirebase-static-no-op-stream-2b-of-d147) — `provider-monid` dynamic endpoint catalog, `provider-hirebase` static no-op (Stream 2b of D147)
- [D304](decisions/05-provider-openrouter-fal-monid.md#d304-provider-fal-full-catalog-1499-per-model-entries-with-own-schemapricing-curated-entries-retired) — `provider-fal` full catalog: 1,499 per-model entries with own schema/pricing, curated entries retired
- [D305](decisions/05-provider-openrouter-fal-monid.md#d305-provider-openrouter-full-catalog-625-models-across-six-surfaces--133-entries) — `provider-openrouter` full catalog: 625 models across six surfaces + 133 entries
- [D306](decisions/05-provider-openrouter-fal-monid.md#d306-provider-monid-full-catalog-5300-entries-with-per-endpoint-schemasprices-9-embedding-models-incremental-schema-cache) — `provider-monid` full catalog: 5,300 entries with per-endpoint schemas/prices, 9 embedding models, incremental schema cache
- [D315](decisions/05-provider-openrouter-fal-monid.md#d315-provider-sync-retrypacing-sleeps-use-stdthreadsleep-not-wit_bindgenblock_on) — Provider `sync()` retry/pacing sleeps use `std::thread::sleep`, not `wit_bindgen::block_on`
- [D316](decisions/05-provider-openrouter-fal-monid.md#d316-provider-fal-pricing-404-handling-batch-split-to-8-then-single-id-probes) — `provider-fal` pricing 404 handling: batch split to 8, then single-id probes
- [D317](decisions/05-provider-openrouter-fal-monid.md#d317-provider-fal-category--timeout_ms-mapping-details-left-implicit-by-d304) — `provider-fal` category → `timeout_ms` mapping (details left implicit by D304)
- [D320](decisions/05-provider-openrouter-fal-monid.md#d320-provider-openrouter-ttsstt-sort_price-finite-rule-rows-1e30-sentinel-for-seconds-canonical-rows) — `provider-openrouter` TTS/STT `sort_price`: finite-rule rows, 1e30 sentinel for seconds-canonical rows
- [D321](decisions/05-provider-openrouter-fal-monid.md#d321-provider-openrouter-realtime-pricing-units-inferred-from-catalog-rates--billing-docs) — `provider-openrouter` realtime pricing units inferred from catalog rates + billing docs
- [D322](decisions/05-provider-openrouter-fal-monid.md#d322-provider-openrouter-native-realtime-protocols-are-best-effort) — `provider-openrouter` native realtime protocols are best-effort
- [D325](decisions/05-provider-openrouter-fal-monid.md#d325-provider-monid-first-sync-is-budget-sliced-43-minute-inspect-budget) — `provider-monid` first sync is budget-sliced: 43-minute inspect budget
- [D326](decisions/05-provider-openrouter-fal-monid.md#d326-provider-monid-pending-attempts-bill-the-listed-calls-floor-terminal-monid_run_get-bills-actual-usd-once) — `provider-monid` pending attempts bill the listed `calls` floor; terminal `monid_run_get` bills actual `usd` once

## Providers: Atomic Mail and Jev

- [D149](decisions/06-provider-atomic-mail-jev.md#d149-provider-atomic-mail-the-hosted-atomic-mail-mcp-as-a-dynamic-tool-plugin) — `provider-atomic-mail`: the hosted Atomic Mail MCP as a dynamic tool plugin
- [D150](decisions/06-provider-atomic-mail-jev.md#d150-provider-jev-typesafe-system-one-on-the-decision-surface) — `provider-jev`: TypeSafe System One on the decision surface
- [D165](decisions/06-provider-atomic-mail-jev.md#d165-provider-atomic-mail-mcp-client-snapshot-and-invoke-details-stream-4-of-d149) — `provider-atomic-mail` MCP client, snapshot and invoke details (Stream 4 of D149)
- [D166](decisions/06-provider-atomic-mail-jev.md#d166-provider-atomic-mail-live-smoke-record-stream-4-of-d149) — `provider-atomic-mail` live smoke record (Stream 4 of D149)
- [D167](decisions/06-provider-atomic-mail-jev.md#d167-provider-jev-implementation-system-one-requestresponse-mapping-assets-errors-catalog-and-pricing-stream-5-d150) — `provider-jev` implementation: System One request/response mapping, assets, errors, catalog and pricing (Stream 5, D150)
- [D208](decisions/06-provider-atomic-mail-jev.md#d208-atomic-mail-skill-matches-verbatim-jmap-responses-recordentry-names-the-mcp_tool-in-records) — Atomic Mail skill matches verbatim JMAP responses; `Record.entry` names the `mcp_tool` in records
- [D301](decisions/06-provider-atomic-mail-jev.md#d301-remove-api-key-atomic-mail-atomic-mail-agentic-is-the-only-atomic-mail-plugin-jobs-depends-on-it) — Remove API-key `atomic-mail`; `atomic-mail-agentic` is the only Atomic Mail plugin; `jobs` depends on it

## Provider: Hirebase (and the superseded Jobs API plugin)

- [D128](decisions/07-provider-hirebase.md#d128-jobs-api-plugin-cratesprovider-jobs) — Jobs API plugin (`crates/provider-jobs`)
- [D130](decisions/07-provider-hirebase.md#d130-hirebase-tool-provider-module--the-jobs-skill-supersedes-d128) — Hirebase tool provider module + the `jobs` skill (supersedes D128)
- [D172](decisions/07-provider-hirebase.md#d172-live-hirebase-contacts-contract-hirebase_contacts-tool-v2jobscontacts-v2contactsreveal-and-the-hirebase-skill-rename-stream-6-of-d151-risk-3) — Live Hirebase contacts contract: `hirebase_contacts` tool (`/v2/jobs/contacts`, `/v2/contacts/reveal`) and the `hirebase` skill rename (Stream 6 of D151, risk 3)

## Provider: jobs combo, `jobs` skill, and job-hunt tools

- [D139](decisions/08-provider-jobs.md#d139-hirebase-usage-tool-self-describing-estimate-and-jobs-skill-accuracy) — Hirebase `usage` tool, self-describing estimate and `jobs` skill accuracy
- [D151](decisions/08-provider-jobs.md#d151-provider-jobs-the-job-hunt-combo-plugin-and-its-jobs-skill) — `provider-jobs`: the job-hunt combo plugin and its `jobs` skill
- [D171](decisions/08-provider-jobs.md#d171-provider-jobs-implementation-six-workflow-tools-data-state-confirmation-duplicate-guard-and-dependency-attribution-stream-6-of-d151) — `provider-jobs` implementation: six workflow tools, `/data` state, confirmation, duplicate guard and dependency attribution (Stream 6 of D151)
- [D173](decisions/08-provider-jobs.md#d173-provider-jobs-live-smoke-record-stream-6-of-d151) — `provider-jobs` live smoke record (Stream 6 of D151)
- [D206](decisions/08-provider-jobs.md#d206-jobs_match-scores-the-same-job-text-from-objects-or-job_ids-estimate-limit-0-returns-the-total-match-count) — `jobs_match` scores the same job text from objects or `job_ids`; estimate `limit: 0` returns the total match count
- [D207](decisions/08-provider-jobs.md#d207-jobs-profile-validation-optional-links-free-plan-ingest-fallback-send-resume-safety-private-data-files) — Jobs profile validation, optional links, Free-plan ingest fallback, send-resume safety, private `/data` files
- [D229](decisions/08-provider-jobs.md#d229-jobs_send_resume-confirmation-is-bound-to-its-preview-hash) — `jobs_send_resume` confirmation is bound to its preview hash

## Plugins: install, lifecycle, settings, sync, boot defaults

- [D24](decisions/09-plugins.md#d24-settings-are-declared-by-the-module-live-in-sqlite-and-are-dynamic-hot-swappable) — Settings are declared by the module, live in SQLite, and are dynamic (hot-swappable)
- [D29](decisions/09-plugins.md#d29-plugins-install-from-git-repositories) — Plugins install from git repositories
- [D30](decisions/09-plugins.md#d30-an-opaque-entry-is-its-manifest-the-mcp-tool-definition-comes-from-the-module) — An opaque entry is its manifest; the MCP tool definition comes from the module
- [D31](decisions/09-plugins.md#d31-plugins-are-github-release-assets-by-id-the-wasm-host-isolates-them-hard) — Plugins are GitHub release assets by id; the wasm host isolates them hard
- [D40](decisions/09-plugins.md#d40-local-plugins-installed-from-a-wasm-file-on-disk) — Local plugins: installed from a `.wasm` file on disk
- [D43](decisions/09-plugins.md#d43-the-boot-config-lists-the-plugins-installed-by-default) — The boot config lists the plugins installed by default
- [D48](decisions/09-plugins.md#d48-plugins-have-an-install-hook-and-a-private-data-directory) — Plugins have an install hook and a private data directory
- [D49](decisions/09-plugins.md#d49-provider-lists-refresh-on-demand-only) — Provider lists refresh on demand only
- [D65](decisions/09-plugins.md#d65-provider-bundled-skills-travel-in-the-descriptor-the-router-bundles-two-skills) — Provider-bundled skills travel in the descriptor; the router bundles two skills
- [D66](decisions/09-plugins.md#d66-opaque-calls-sync-single-in--single-out-in-v1-manifest-fields-no-async-run-handle) — Opaque calls: sync single-in → single-out in v1; manifest fields; no async run handle
- [D77](decisions/09-plugins.md#d77-plugin-lifecycle-ids-install-update-refresh-lazy-and-admin-boot-defaults) — Plugin lifecycle: ids, install, update, refresh (lazy and admin), boot defaults
- [D80](decisions/09-plugins.md#d80-plugin-identity-child-rows-key-on-plugin_key-settings-and-operator-prices-survive-update-and-rollback) — Plugin identity: child rows key on `plugin_key`; settings and operator prices survive update and rollback
- [D86](decisions/09-plugins.md#d86-catalog-state-described_at-entriessort_price-one-sort_price-writer-capabilities-exposed-reserved-names) — Catalog state: `described_at`, `entries.sort_price`, one `sort_price` writer, capabilities exposed, reserved names
- [D87](decisions/09-plugins.md#d87-install-hook-sees-declared-defaults-operator-values-when-they-already-exist) — Install hook sees declared defaults; operator values when they already exist
- [D99](decisions/09-plugins.md#d99-plugin-lifecycle-lazy-refresh-on-a-tool-miss-refresh-validation-update-hook-rollback-github-fetch) — Plugin lifecycle: lazy refresh on a tool miss, refresh validation, update hook rollback, GitHub fetch
- [D109](decisions/09-plugins.md#d109-refresh-outcome-install_ms-budget-record-and-admin-semantics) — Refresh outcome, install_ms budget, record and admin semantics
- [D184](decisions/09-plugins.md#d184-keyless-no-op-sync-leaves-a-dynamic-catalog-due-missing_settings-catalog-counts-fix-b) — Keyless no-op sync leaves a dynamic catalog due; `missing_settings`, catalog counts (Fix B)
- [D185](decisions/09-plugins.md#d185-admin_settings_set-wakes-the-background-sync-loop-in-flight-setting-changes-stay-due-fix-b) — `admin_settings_set` wakes the background sync loop; in-flight setting changes stay due (Fix B)
- [D186](decisions/09-plugins.md#d186-admin-ui-catalog-sync-states-sync-now-progress-settings-save-feedback-and-live-verification-fix-b) — Admin UI catalog sync states, "Sync now" progress, settings-save feedback and live verification (Fix B)
- [D216](decisions/09-plugins.md#d216-bootinstall-latency-parallel-default-fetch-install-no-longer-blocks-on-sync) — Boot/install latency: parallel default fetch; install no longer blocks on `sync()`
- [D220](decisions/09-plugins.md#d220-atomic-modulewasm-replacement-and-per-plugin-lifecycle-lock) — Atomic `module.wasm` replacement and per-plugin lifecycle lock
- [D221](decisions/09-plugins.md#d221-in-memory-wasm-module-cache-blocking-file-reads-off-tokio-workers) — In-memory wasm module cache; blocking file reads off tokio workers
- [D245](decisions/09-plugins.md#d245-v031-zero-price-mcp-tools-bypass-the-budget-gate-plugin-remove-short-refs-version-v031) — v0.3.1: zero-price MCP tools bypass the budget gate, plugin remove short refs, version v0.3.1
- [D249](decisions/09-plugins.md#d249-default-plugins-only-the-aimlapi-provider-installs-at-boot) — Default plugins: only the aimlapi provider installs at boot
- [D261](decisions/09-plugins.md#d261-plugin-registries-github-repo-registryjson-schema-1-default-registry-trust-model) — Plugin registries: GitHub-repo `registry.json` schema 1, default registry, trust model
- [D262](decisions/09-plugins.md#d262-plugin-repository-split-aimlapiatomic-router-plugins-vendored-sdk--wit-drift-check) — Plugin repository split: `aimlapi/atomic-router-plugins`, vendored SDK + WIT, drift check
- [D263](decisions/09-plugins.md#d263-plugin-install-source-grammar-release-asset-url-and-file-primary-githubabsolute-path-aliases) — Plugin install source grammar: release asset URL and `file:` primary; `github:`/absolute-path aliases
- [D265](decisions/09-plugins.md#d265-plugin-auto-updates-registry-first-candidates-compatibility-gate-manual-apply-sqlite-state) — Plugin auto-updates: registry-first candidates, compatibility gate, manual apply, SQLite state
- [D273](decisions/09-plugins.md#d273-atomic-mail-agentic-plugin-and-the-contract-040-rebuild-of-all-plugins) — `atomic-mail-agentic` plugin and the contract 0.4.0 rebuild of all plugins
- [D344](decisions/09-plugins.md#d344-per-plugin-release-tags-id-vxyz-router-accepts-prefixed-version-tags-and-resolves-the-latest-release-per-asset) — Per-plugin release tags `<id>-v<X.Y.Z>`; router accepts prefixed version tags and resolves the latest release per asset
- [D345](decisions/09-plugins.md#d345-exa-plugin-exa--six-opaque-search-tools-plus-the-exa-skill) — Exa plugin (`exa`) — six opaque search tools plus the `exa` skill
- [D346](decisions/09-plugins.md#d346-dependency-tag-resolution-with-per-plugin-tags-the-same-repo-shortcut-applies-only-to-legacy-repo-wide-vxyz-tags) — Dependency tag resolution with per-plugin tags: the same-repo shortcut applies only to legacy repo-wide `vX.Y.Z` tags
- [D347](decisions/09-plugins.md#d347-a-dependencys-missing_setting-names-the-dependency-plugin-in-its-message) — A dependency's `missing_setting` names the dependency plugin in its message

## Plugin dependencies, tool naming, and dynamic catalogs

- [D137](decisions/10-plugin-deps-and-catalogs.md#d137-mcp-tool-and-skill-name-resolution-short-names-and-uris) — MCP tool and skill name resolution (short names and URIs)
- [D138](decisions/10-plugin-deps-and-catalogs.md#d138-opaque-tool-authoring-example-name-rule-and-conformance-verdict) — Opaque-tool authoring example, name rule and conformance verdict
- [D147](decisions/10-plugin-deps-and-catalogs.md#d147-provider-contract-020-dynamic-catalogs-sync-catalog_ttl_s-raised-caps-unknown-prices-and-the-merge-cap-supersedes-d119) — Provider contract 0.2.0: dynamic catalogs (`sync`, `catalog_ttl_s`), raised caps, unknown prices and the merge cap (supersedes D119)
- [D148](decisions/10-plugin-deps-and-catalogs.md#d148-plugin-dependencies-descriptordependencies-the-call-plugin-host-import-resolution-attribution-and-the-uninstall-guard-same-repo-dependency-tag-for-per-plugin-tags-superseded-by-d346) — Plugin dependencies: `descriptor.dependencies`, the `call-plugin` host import, resolution, attribution and the uninstall guard — *status: same-repo dependency tag for per-plugin tags superseded by D346*
- [D160](decisions/10-plugin-deps-and-catalogs.md#d160-call-plugin-host-details-and-nested-attempt-attribution-stream-3-of-d148) — `call-plugin` host details and nested attempt attribution (Stream 3 of D148)
- [D161](decisions/10-plugin-deps-and-catalogs.md#d161-dependency-install-resolution-cycle-validation-and-boot-repair-stream-3) — Dependency install resolution, cycle validation and boot repair (Stream 3)
- [D162](decisions/10-plugin-deps-and-catalogs.md#d162-remove-guard-admin-args-conformance-dependency-map-and-fixtures-stream-3) — Remove guard, admin args, conformance dependency map and fixtures (Stream 3)
- [D218](decisions/10-plugin-deps-and-catalogs.md#d218-catalog-hot-path-entry-metadata-cache-keyset-paged-toolslist-single-row-get_tool) — Catalog hot path: entry-metadata cache, keyset-paged `tools/list`, single-row `get_tool`
- [D219](decisions/10-plugin-deps-and-catalogs.md#d219-incremental-per-plugin-fts5-maintenance) — Incremental per-plugin FTS5 maintenance
- [D267](decisions/10-plugin-deps-and-catalogs.md#d267-bounded-plugin-caches-lru-wasmcomponent-caches-single-flight-compile_async-wasmtime-disk-cache) — Bounded plugin caches: LRU wasm/component caches, single-flight `compile_async`, Wasmtime disk cache
- [D268](decisions/10-plugin-deps-and-catalogs.md#d268-lazy-boot-persisted-descriptor-snapshot-background-sweep-due-time-catalog-sync-generation-caches) — Lazy boot: persisted descriptor snapshot, background sweep, due-time catalog sync, generation caches
- [D290](decisions/10-plugin-deps-and-catalogs.md#d290-full-provider-catalogs-one-standardized-model-row-per-upstream-model-per-surface) — Full provider catalogs: one standardized `Model` row per upstream model per surface
- [D291](decisions/10-plugin-deps-and-catalogs.md#d291-full-provider-catalogs-per-model-media-and-tool-entry-rows--naming-kind-tags-helpers-baseline) — Full provider catalogs: per-model media and tool `Entry` rows — naming, kind, tags, helpers, baseline
- [D292](decisions/10-plugin-deps-and-catalogs.md#d292-catalog-snapshot-schema-v2-full-replacement-sync-partial-failure-sequential-budget-v1-fallback) — Catalog snapshot schema v2: full-replacement sync, partial failure, sequential budget, v1 fallback
- [D293](decisions/10-plugin-deps-and-catalogs.md#d293-per-entry-input-schema-provider-source-compaction-allowlist-16-kib-cap-fallback-ladder) — Per-entry input schema: provider source, compaction allowlist, 16 KiB cap, fallback ladder

## Boot config, settings, CLI, service mode, and connect

- [D33](decisions/11-config-cli-service-connect.md#d33-boot-settings-come-from-one-small-file-read-once-at-start) — Boot settings come from one small file, read once at start
- [D45](decisions/11-config-cli-service-connect.md#d45-boot-config-toml-at-atomic-routerconfigtoml---config-override-default-state-in-the-repo) — Boot config: TOML at `~/.atomic-router/config.toml`, `--config` override, default state in the repo
- [D71](decisions/11-config-cli-service-connect.md#d71-boot-config-schema-managed-directory-layout-and-default-ports) — Boot config schema, managed directory layout and default ports
- [D73](decisions/11-config-cli-service-connect.md#d73-settings-descriptors-host-delivery-invocation-snapshot-hot-swap-semantics) — Settings: descriptors, host delivery, invocation snapshot, hot-swap semantics
- [D101](decisions/11-config-cli-service-connect.md#d101-boot-config-validation-ranges-syntax-and-cross-field-limits) — Boot config validation: ranges, syntax and cross-field limits
- [D102](decisions/11-config-cli-service-connect.md#d102-settings-value-null-clears-a-value-snapshot-delivered-through-sharedsettingssource) — Settings: `{"value": null}` clears a value; snapshot delivered through `shared::SettingsSource`
- [D129](decisions/11-config-cli-service-connect.md#d129-system-prompt-injection-the-router-instruction) — System-prompt injection: the router instruction
- [D180](decisions/11-config-cli-service-connect.md#d180-busy-listener-port-falls-back-to-an-os-assigned-port-on-the-same-host-cli-listener-overrides) — Busy listener port falls back to an OS-assigned port on the same host; CLI listener overrides
- [D181](decisions/11-config-cli-service-connect.md#d181---help-documents-config-discovery-listeners-readiness-line-flags-and-the-service-subcommands) — `--help` documents config discovery, listeners, readiness line, flags and the service subcommands
- [D182](decisions/11-config-cli-service-connect.md#d182-atomic-router-service-installuninstallstatusstartstoprestart-launchd--systemd-user-unit) — `atomic-router service install|uninstall|status|start|stop|restart` (launchd / systemd user unit)
- [D183](decisions/11-config-cli-service-connect.md#d183-installsh-step-progress--download-progress-bar-service-auto-install-atomic_router_no_service1-opts-out) — `install.sh`: step progress + download progress bar, service auto-install (`ATOMIC_ROUTER_NO_SERVICE=1` opts out)
- [D190](decisions/11-config-cli-service-connect.md#d190-admin_connect_info-get-connect-bound-urls-client-key-rule-snippets-no-secret-values) — `admin_connect_info` (`GET /connect`): bound URLs, client key rule, snippets, no secret values
- [D192](decisions/11-config-cli-service-connect.md#d192-atomic-router-connect-cli-subcommand) — `atomic-router connect` CLI subcommand
- [D196](decisions/11-config-cli-service-connect.md#d196-runtime-address-file-managed_dirrunjson-connect-and-service-status-read-it) — Runtime address file `<managed_dir>/run.json`; `connect` and `service status` read it
- [D197](decisions/11-config-cli-service-connect.md#d197-service-mode-hardening-per-config-launchd-label-install-time-home-idempotent-install-verified-status-honest-installer) — Service mode hardening: per-config launchd label, install-time HOME, idempotent install, verified status, honest installer
- [D231](decisions/11-config-cli-service-connect.md#d231-connect-key-guidance-separates-the-data-plane-from-the-mcp-plane) — Connect key guidance separates the data plane from the MCP plane
- [D232](decisions/11-config-cli-service-connect.md#d232-atomic-router-connect-probes---admin-addr-before-the-configured-listener) — `atomic-router connect` probes `--admin-addr` before the configured listener
- [D233](decisions/11-config-cli-service-connect.md#d233-connects-freehand-sample-uses-a-configured-plugins-chat-model-or-chat-model) — Connect's Freehand sample uses a configured plugin's chat model or `<chat-model>`
- [D234](decisions/11-config-cli-service-connect.md#d234-linux-systemd-user-unit-is-unique-per-canonical-config-path) — Linux systemd user unit is unique per canonical config path
- [D240](decisions/11-config-cli-service-connect.md#d240-installer-edge-cases---help-client-key-rule-flaghelp-wording) — Installer edge cases, `--help` client-key rule, flag/help wording

## Security posture, budgets, timeouts, and host limits

- [D59](decisions/12-security-and-limits.md#d59-deadlines-cancellation-cpumemory-budgets-and-concurrency-limits) — Deadlines, cancellation, CPU/memory budgets and concurrency limits
- [D69](decisions/12-security-and-limits.md#d69-threat-model-and-security-posture-admin-bearer-token-redaction-unsigned-but-hashed-plugins) — Threat model and security posture: admin bearer token, redaction, unsigned-but-hashed plugins
- [D79](decisions/12-security-and-limits.md#d79-admin-auth-the-bearer-token-gates-the-rest-admin-listener-only-mcp-admin-tools-are-any-key) — Admin auth: the bearer token gates the REST admin listener only; MCP admin tools are any-key
- [D82](decisions/12-security-and-limits.md#d82-timeouts-scoped-per-surface-describe_msinstall_ms-pool-and-overload-boot-config-canonical) — Timeouts scoped per surface, `describe_ms`/`install_ms`, pool and overload; boot config canonical
- [D135](decisions/12-security-and-limits.md#d135-mcp-secret-reveal-gate-0600-state-files-mcp-host-allowlist-issues-9-10) — MCP secret reveal gate, 0600 state files, MCP Host allowlist (issues #9, #10)
- [D136](decisions/12-security-and-limits.md#d136-self-hosting-ops-hardening-issue-16) — Self-hosting ops hardening (issue #16)
- [D199](decisions/12-security-and-limits.md#d199-file-permission-hardening-umask0o077-and-0700-dirs--0600-files) — File permission hardening: `umask(0o077)` and 0700 dirs / 0600 files
- [D211](decisions/12-security-and-limits.md#d211-mcp-require_token-opt-in-token-auth-on-the-mcp-plane-admin_connect_infomcp_requires_token) — `\[mcp\] require_token`: opt-in token auth on the MCP plane; `admin_connect_info.mcp_requires_token`
- [D217](decisions/12-security-and-limits.md#d217-nested-call-plugin-shares-the-outer-pool-permit-deadline-aware-nesting) — Nested `call-plugin` shares the outer pool permit; deadline-aware nesting
- [D222](decisions/12-security-and-limits.md#d222-admin-token-re-read-fails-closed) — Admin token re-read fails closed
- [D223](decisions/12-security-and-limits.md#d223-host-side-memory-bounds-table-limits-stream-caps-bounded-channels) — Host-side memory bounds: table limits, stream caps, bounded channels
- [D224](decisions/12-security-and-limits.md#d224-cumulative-cpu_budget_ms-per-invocation) — Cumulative `cpu_budget_ms` per invocation
- [D225](decisions/12-security-and-limits.md#d225-scheme-aware-descriptor-hosts-allowlist) — Scheme-aware descriptor `hosts` allowlist
- [D226](decisions/12-security-and-limits.md#d226-limits-rate_limit_rpm-and-cors-allowed_origins-on-mcp) — `\[limits\] rate_limit_rpm` and `\[cors\] allowed_origins` on `/mcp`
- [D227](decisions/12-security-and-limits.md#d227-sanitize-upstream-error-text-before-it-becomes-error_message) — Sanitize upstream error text before it becomes `error_message`
- [D228](decisions/12-security-and-limits.md#d228-bounded-streaming-github-fetch-and-shared-http-client) — Bounded streaming GitHub fetch and shared HTTP client
- [D248](decisions/12-security-and-limits.md#d248-streaming-keepalive-and-the-timeout-model-per-format-keepalive-frames-content-vs-wire-commit-new-defaults-per-entry-timeout_ms-opt-in-per-request-headers) — Streaming keepalive and the timeout model: per-format keepalive frames, content vs wire commit, new defaults, per-entry `timeout_ms`, opt-in per-request headers
- [D269](decisions/12-security-and-limits.md#d269-scale-limits-config-metrics-and-the-pooling-allocator-decision-gated-on-the-n1000-benchmark) — Scale limits config, metrics and the pooling-allocator decision gated on the N=1000 benchmark
- [D271](decisions/12-security-and-limits.md#d271-oauth-manager-discovery-dcr-pkce-grantsflows-storage-refresh-rotation-callback-security) — OAuth manager: discovery, DCR, PKCE, grants/flows storage, refresh rotation, callback security
- [D280](decisions/12-security-and-limits.md#d280-oauth-implementation-notes-remembered-oauth_configs-block-resource-wit-escape-client-auth-from-the-remembered-block) — OAuth implementation notes: remembered `oauth_configs` block, `%resource` WIT escape, client-auth from the remembered block
- [D297](decisions/12-security-and-limits.md#d297-host-limits-and-budgets-for-5000-entry-catalogs-64-mib-descriptor-16-kib-schema-cap-30-s-describe-45-min-sync-120-s-cpu-512-mib) — Host limits and budgets for 5,000-entry catalogs (64 MiB descriptor, 16 KiB schema cap, 30 s describe, 45 min sync, 120 s CPU, 512 MiB)
- [D300](decisions/12-security-and-limits.md#d300-oauth-correctness-oauth-kind-settings-do-not-block-sync-connect-wakes-sync-non-blocking-status-with-expiry-locked-disconnectstart) — OAuth correctness: oauth-kind settings do not block sync, connect wakes sync, non-blocking status with expiry, locked disconnect/start
- [D335](decisions/12-security-and-limits.md#d335-remembered-oauth-config-oauth_configs-stays-fresh-from-the-persisted-descriptor-snapshot) — Remembered OAuth config (`oauth_configs`) stays fresh from the persisted descriptor snapshot
- [D340](decisions/12-security-and-limits.md#d340-oauth-pending-reconnect-keeps-the-grant-admin_plugin_oauth_cancel-is-op-40) — OAuth pending reconnect keeps the grant; `admin_plugin_oauth_cancel` is op 40

## Storage, request records, usage analytics, and telemetry

- [D20](decisions/13-storage-records-analytics-telemetry.md#d20-one-local-database-is-the-state-the-admin-api-is-the-only-writer) — One local database is the state; the admin API is the only writer
- [D25](decisions/13-storage-records-analytics-telemetry.md#d25-one-request-record-per-request-in-sqlite-read-through-the-admin-api) — One request record per request, in SQLite, read through the admin API
- [D55](decisions/13-storage-records-analytics-telemetry.md#d55-store-is-the-only-module-that-touches-sqlite-three-writers-go-through-it) — `store` is the only module that touches SQLite; three writers go through it
- [D68](decisions/13-storage-records-analytics-telemetry.md#d68-request-records-one-requests-row-per-client-request-one-request_attempts-row-per-attempt) — Request records: one `requests` row per client request, one `request_attempts` row per attempt
- [D81](decisions/13-storage-records-analytics-telemetry.md#d81-error-model-closed-last-failure-wins-lifecycle-kinds-code-rule-total_ms-outcome) — Error model closed: last-failure-wins, lifecycle kinds, `code` rule, `total_ms` outcome
- [D89](decisions/13-storage-records-analytics-telemetry.md#d89-telemetry-invariant-bounded-a-full-queue-drops-the-record-and-counts-it) — Telemetry invariant bounded: a full queue drops the record and counts it
- [D105](decisions/13-storage-records-analytics-telemetry.md#d105-data-shape-and-admin-clarifications) — Data-shape and admin clarifications
- [D198](decisions/13-storage-records-analytics-telemetry.md#d198-backup-restore-self-heal-effective-plugin-status-in-listget-documented-backup-set) — Backup restore self-heal, effective plugin status in list/get, documented backup set
- [D230](decisions/13-storage-records-analytics-telemetry.md#d230-cheap-low-findings-engine-ticker-install-rollback-parity-records-n1-alias-race-deferred-items) — Cheap Low findings: engine ticker, install rollback parity, records N+1, alias race; deferred items
- [D250](decisions/13-storage-records-analytics-telemetry.md#d250-anonymous-usage-telemetry-vendor-neutral-exporter-posthog-eu-capture-v1-default-opt-out-with-first-run-notice-no-secrets) — Anonymous usage telemetry: vendor-neutral exporter, PostHog EU capture v1 default, opt-out with first-run notice, no secrets
- [D251](decisions/13-storage-records-analytics-telemetry.md#d251-user-usage-analytics-sqlite-native-hourly-rollups-covering-indexes-structured-query-op-rest--mcp--csv-read-only-reader-retention-percentiles) — User usage analytics: SQLite-native hourly rollups, covering indexes, structured query op (REST + MCP + CSV), read-only reader, retention, percentiles
- [D255](decisions/13-storage-records-analytics-telemetry.md#d255-anonymous-telemetry-without-signoz-or-posthog-first-party-collector-design-github-native-interim-baseline-implementation-deferred-from-v040) — Anonymous telemetry without SigNoz or PostHog: first-party collector design, GitHub-native interim baseline; implementation deferred from v0.4.0
- [D298](decisions/13-storage-records-analytics-telemetry.md#d298-host-storageingest-scale-fixes-timeout-columns-inside-the-refresh-transaction-hash-only-snapshot-validity-conditional-boot-fts-rebuild-wal-bounding) — Host storage/ingest scale fixes: timeout columns inside the refresh transaction, hash-only snapshot validity, conditional boot FTS rebuild, WAL bounding
- [D342](decisions/13-storage-records-analytics-telemetry.md#d342-descriptor-timeout-digest-adds-per-row-hashes-d298-amendment) — Descriptor timeout digest adds per-row hashes (D298 amendment)

## Admin API, admin operations, and the Admin UI

- [D19](decisions/14-admin-api-and-ui.md#d19-the-control-plane-is-a-local-admin-http-api-no-cli) — The control plane is a local admin HTTP API, no CLI
- [D34](decisions/14-admin-api-and-ui.md#d34-the-admin-api-is-rest-resources-under-a-prefix-with-room-for-a-web-ui) — The admin API is REST resources under a prefix, with room for a web UI
- [D37](decisions/14-admin-api-and-ui.md#d37-admin-operations-are-rust-functions-one-macro-generates-the-rest-route-and-the-mcp-tool) — Admin operations are Rust functions; one macro generates the REST route and the MCP tool
- [D63](decisions/14-admin-api-and-ui.md#d63-admin-operations-19-operations-canonical-resources-rest-and-mcp-from-one-function) — Admin operations: 19 operations, canonical resources, REST and MCP from one function
- [D93](decisions/14-admin-api-and-ui.md#d93-admin-operation-shapes-path-keys-flat-mcp-arguments-one-list-wrapper-error-details) — Admin operation shapes: path keys, flat MCP arguments, one list wrapper, error details
- [D114](decisions/14-admin-api-and-ui.md#d114-error-details-live-on-routererror-data-plane-envelopes-carry-no-details) — Error `details` live on `RouterError`; data-plane envelopes carry no `details`
- [D115](decisions/14-admin-api-and-ui.md#d115-admin-rest-request-validation-applicationjson-415-and-body_limit_bytes-413) — Admin REST request validation: `application/json` (415) and `body_limit_bytes` (413)
- [D131](decisions/14-admin-api-and-ui.md#d131-admin-ui-a-solidjs--tailwind-v4-spa-embedded-into-the-binary) — Admin UI: a SolidJS + Tailwind v4 SPA embedded into the binary
- [D132](decisions/14-admin-api-and-ui.md#d132-admin-listener-serving-and-the-spa-auth-model) — Admin listener serving and the SPA auth model
- [D174](decisions/14-admin-api-and-ui.md#d174-admin-ui-dependency-and-sync-views-stream-7-of-d147d148) — Admin UI dependency and sync views (Stream 7 of D147/D148)
- [D191](decisions/14-admin-api-and-ui.md#d191-admin-ui-connect-page-first-run-overview-guidance-and-login-token-hint) — Admin UI Connect page, first-run Overview guidance and Login token hint
- [D209](decisions/14-admin-api-and-ui.md#d209-connect-page-copy-pasteable-freehand-commands-mcp--admin-warning-required-mode-placeholder) — Connect page: copy-pasteable Freehand commands, MCP = admin warning, required-mode placeholder
- [D210](decisions/14-admin-api-and-ui.md#d210-admin-ui-clarity-plugin-help-map-records-entry-name-first-run-checklist-login-token-prominence) — Admin UI clarity: plugin help map, records entry name, first-run checklist, login token prominence
- [D237](decisions/14-admin-api-and-ui.md#d237-admin-ui-friendly-overview-labels-accessibility-cluster-thead-class-merge-helper-tests) — Admin UI: friendly Overview labels, accessibility cluster, THead class merge, helper tests
- [D252](decisions/14-admin-api-and-ui.md#d252-admin-ui-rebuilt-on-the-aimlapi-ui-kit-isolated-uisrcuikit-copy-new-analytics-updates-and-telemetry-surfaces) — Admin UI rebuilt on the aimlapi UI kit (isolated `ui/src/uikit/` copy), new Analytics, Updates and Telemetry surfaces
- [D256](decisions/14-admin-api-and-ui.md#d256-v040-integration-decisions-rust-r_percentile-aggregate-no-sqlite-flag-admin_opstatus--202-mcp-option-deadlines--per-entry-timeout_ms-embedded-dist-file-serving) — v0.4.0 integration decisions: Rust `r_percentile` aggregate (no SQLite flag), `#\[admin_op(status = 202)\]`, MCP Option deadlines + per-entry `timeout_ms`, embedded dist file serving
- [D264](decisions/14-admin-api-and-ui.md#d264-actionable-adminmcp-error-envelope-detailshint-detailsexample-detailsdocs) — Actionable admin/MCP error envelope: `details.hint`, `details.example`, `details.docs`
- [D266](decisions/14-admin-api-and-ui.md#d266-plugin-update-wire--admin-ops-2629-pluginupdate-pluginupdates-update-all-outcomes) — Plugin update wire + admin ops 26–29: `Plugin.update`, `PluginUpdates`, update-all outcomes
- [D272](decisions/14-admin-api-and-ui.md#d272-oauth-admin-surface-ops-3639-oauthstatus-callback-route-kind-oauth-settings) — OAuth admin surface: ops 36–39, `OauthStatus`, callback route, kind-`oauth` settings
- [D275](decisions/14-admin-api-and-ui.md#d275-admin-ui-information-architecture-grouped-sidebar-instance-only-settings-connect-tabs) — Admin UI information architecture: grouped sidebar, instance-only Settings, Connect tabs
- [D276](decisions/14-admin-api-and-ui.md#d276-floating-primitives-portal-to-documentbody-with-fixed-positioning-and-one-layer-scale) — Floating primitives portal to `document.body` with fixed positioning and one layer scale
- [D277](decisions/14-admin-api-and-ui.md#d277-ui-docs-links-docslinkhelphint-one-anchor-map-in-uisrclibdocsts-anchor-guard-test) — UI docs links: `DocsLink`/`HelpHint`, one anchor map in `ui/src/lib/docs.ts`, anchor guard test
- [D299](decisions/14-admin-api-and-ui.md#d299-admin-exposure-and-ui-at-5000-entries-pagedsummary-admin_tools_list-descriptor-mode-on-admin_plugins_get-paged-ui-tables-lazy-full-descriptor) — Admin exposure and UI at 5,000 entries: paged/summary `admin_tools_list`, `descriptor` mode on `admin_plugins_get`, paged UI tables, lazy full descriptor
- [D307](decisions/14-admin-api-and-ui.md#d307-oauth-settings-flicker-fix-name-keyed-cards-edge-triggered-onchanged-loading-badge-in-flight-status-dedupe) — OAuth Settings flicker fix: name-keyed cards, edge-triggered `onChanged`, loading badge, in-flight status dedupe
- [D339](decisions/14-admin-api-and-ui.md#d339-admin_tools_list-server-side-filters-exact-name-lookup-and-paged-fts-with-a-real-total) — `admin_tools_list` server-side filters, exact-name lookup and paged FTS with a real total
- [D341](decisions/14-admin-api-and-ui.md#d341-admin-ui-treats-oauth-settings-as-connection-state-plugin-help-and-sync-text-match-v06) — Admin UI treats OAuth settings as connection state; plugin help and sync text match v0.6

## MCP plane, tool search, tool resolution, and opaque tools

- [D21](decisions/15-mcp-tools.md#d21-the-router-runs-tools-and-resolves-tool-calls-itself) — The router runs tools, and resolves tool calls itself
- [D26](decisions/15-mcp-tools.md#d26-one-generic-opaque-invoke-standardised-surfaces-get-first-class-apis-the-rest-is-opaque) — One generic opaque invoke; standardised surfaces get first-class APIs, the rest is opaque
- [D27](decisions/15-mcp-tools.md#d27-the-router-is-an-mcp-server-everything-non-standard-the-standardised-models-and-itself) — The router is an MCP server: everything non-standard, the standardised models, and itself
- [D28](decisions/15-mcp-tools.md#d28-mcp-tool-search-one-search_tool-hybrid-full-text--semantic-vamana) — MCP tool search: one `search_tool`, hybrid full-text + semantic (Vamana)
- [D32](decisions/15-mcp-tools.md#d32-the-mcp-server-is-streamable-http-on-the-loopback) — The MCP server is Streamable HTTP on the loopback
- [D35](decisions/15-mcp-tools.md#d35-tool-resolution-is-always-on-with-a-priority-client--router-catalog--provider) — Tool resolution is always on, with a priority: client → router catalog → provider
- [D39](decisions/15-mcp-tools.md#d39-mcp-tool-names-are-org_repo__asset__tool-one-installed-version-per-plugin) — MCP tool names are `<org>_<repo>__<asset>__<tool>`; one installed version per plugin
- [D41](decisions/15-mcp-tools.md#d41-the-router-is-a-skill-store-agent-skills-over-the-mcp-skills-extension) — The router is a skill store: Agent Skills over the MCP Skills extension
- [D47](decisions/15-mcp-tools.md#d47-the-router-bundles-its-own-skills-the-mcp-instructions-field-points-agents-at-them) — The router bundles its own skills; the MCP `instructions` field points agents at them
- [D61](decisions/15-mcp-tools.md#d61-tool-resolution-always-on-for-chat-ingress-owns-the-loop-5-rounds-errors-become-tool-results) — Tool resolution: always on for chat; `ingress` owns the loop; 5 rounds; errors become tool results
- [D64](decisions/15-mcp-tools.md#d64-mcp-tool-names-one-composite-rule-local-plugins-64-char-normalization-router-owned-names) — MCP tool names: one composite rule, local plugins, 64-char normalization, router-owned names
- [D70](decisions/15-mcp-tools.md#d70-tool-search-in-v1-is-sqlite-fts5-only-semantic-search-embedding-index-and-local-embedding-model-deferred) — Tool search in v1 is SQLite FTS5 only; semantic search, embedding index and local embedding model deferred
- [D74](decisions/15-mcp-tools.md#d74-standardized-models-are-not-exposed-as-mcp-tools-in-v1) — Standardized models are not exposed as MCP tools in v1
- [D90](decisions/15-mcp-tools.md#d90-tool-resolution-invocation-addressing-surface--entrykind-entry--manifestname-full-opaque-envelope) — Tool-resolution invocation addressing: `surface = entry.kind`, `entry = manifest.name`, full opaque envelope
- [D104](decisions/15-mcp-tools.md#d104-fts5-index-search_tool-query-and-skill-uris-recorded) — FTS5 index, `search_tool` query and skill URIs recorded
- [D113](decisions/15-mcp-tools.md#d113-skill-uris-and-result-shapes-follow-rmcp-317-skillmd-skill) — Skill URIs and result shapes follow rmcp 3.17 (`…/SKILL.md`, `Skill`)
- [D204](decisions/15-mcp-tools.md#d204-mcp-get-mcp-405-toolslist-order-protocol-negotiation-search_tool-orprefix-ranking) — MCP `GET /mcp` 405, `tools/list` order, protocol negotiation, `search_tool` OR/prefix ranking
- [D215](decisions/15-mcp-tools.md#d215-mcp-catalog-toolscall-enforces-the-limits-budget_usd-spend-cap) — MCP catalog `tools/call` enforces the `\[limits\] budget_usd` spend cap
- [D308](decisions/15-mcp-tools.md#d308-mcp-exposure-under-5000-entry-catalogs-paginated-toolslist-unchanged-search_tool-first-class-bounded-chat-merge-long-name-truncation) — MCP exposure under 5,000-entry catalogs: paginated `tools/list` unchanged, `search_tool` first-class, bounded chat merge, long-name truncation

## Docs, spec, skills, and agent workflow

- [D5](decisions/16-docs-and-agent-process.md#d5-documentation-layout) — Documentation layout
- [D6](decisions/16-docs-and-agent-process.md#d6-agentsmd-is-the-instruction-file-claudemd-imports-it) — AGENTS.md is the instruction file; CLAUDE.md imports it
- [D7](decisions/16-docs-and-agent-process.md#d7-skills-are-the-unit-of-repeatable-workflow) — Skills are the unit of repeatable workflow
- [D8](decisions/16-docs-and-agent-process.md#d8-the-spec-is-layered-diagrams-every-change-starts-at-a-diagram) — The spec is layered diagrams; every change starts at a diagram
- [D9](decisions/16-docs-and-agent-process.md#d9-gap-interview-is-a-skill-gaps-live-in-a-ledger) — Gap interview is a skill; gaps live in a ledger
- [D51](decisions/16-docs-and-agent-process.md#d51-diagrams-are-best-effort-documentation-not-a-gate) — Diagrams are best-effort documentation, not a gate
- [D94](decisions/16-docs-and-agent-process.md#d94-implementation-boundary-file-manifest-crate-dependency-map-per-phase-write-allowlist-test-doubles-and-harness) — Implementation boundary: file manifest, crate dependency map, per-phase write allowlist, test doubles and harness
- [D96](decisions/16-docs-and-agent-process.md#d96-supersession-index-every-superseded-or-amended-clause-has-one-pointer) — Supersession index: every superseded or amended clause has one pointer
- [D97](decisions/16-docs-and-agent-process.md#d97-workspace-phases-dependency-map-and-verification-corrected) — Workspace, phases, dependency map and verification corrected
- [D98](decisions/16-docs-and-agent-process.md#d98-test-doubles-harness-fixtures-and-named-tests-corrected) — Test doubles, harness, fixtures and named tests corrected
- [D107](decisions/16-docs-and-agent-process.md#d107-test-doubles-and-harness-install-settings-incompatible-fixture-scripted-upstream-conformance-host) — Test doubles and harness: install settings, incompatible fixture, scripted upstream, conformance host
- [D110](decisions/16-docs-and-agent-process.md#d110-documentation-consistency-after-d106) — Documentation consistency after D106
- [D116](decisions/16-docs-and-agent-process.md#d116-implementation-plan-and-status-docs-match-the-shipped-tree) — Implementation plan and status docs match the shipped tree
- [D214](decisions/16-docs-and-agent-process.md#d214-agents-clean-up-build-artifacts-worktrees-temp-state-and-test-services) — Agents clean up build artifacts, worktrees, temp state and test services
- [D238](decisions/16-docs-and-agent-process.md#d238-bundled-skills-budget-raised-to-64-kib-with-a-headroom-assertion) — Bundled-skills budget raised to 64 KiB with a headroom assertion
- [D239](decisions/16-docs-and-agent-process.md#d239-egm-review-6-docs-truth-pass-f1f11-adr-bounds-d1d240-d163d164-numbering-note) — EGM review 6 docs truth pass (F1–F11; ADR bounds D1–D240; D163–D164 numbering note)
- [D241](decisions/16-docs-and-agent-process.md#d241-test-only-seams-and-graceful-teardown-to-make-coverage-measurable) — Test-only seams and graceful teardown to make coverage measurable
- [D246](decisions/16-docs-and-agent-process.md#d246-manager-workflow-skill-orchestrate-big-work-into-waves-with-isolated-children-gates-and-adversarial-review) — Manager workflow skill: orchestrate big work into waves with isolated children, gates and adversarial review
- [D253](decisions/16-docs-and-agent-process.md#d253-public-presentation-readme-rewrite-bannersocial-assets-design-skill-repo-metadata) — Public presentation: README rewrite, banner/social assets, design skill, repo metadata
- [D259](decisions/16-docs-and-agent-process.md#d259-decision-log-is-a-tree-of-semantic-cluster-files-with-a-generated-index) — Decision log is a tree of semantic cluster files with a generated index
- [D279](decisions/16-docs-and-agent-process.md#d279-design-assets-readme-banner-recomposed-for-github-width-aiml-api-mark-as-banner-logo-and-favicon) — Design assets: README banner recomposed for GitHub width, AI/ML API mark as banner logo and favicon
- [D309](decisions/16-docs-and-agent-process.md#d309-v06-design-truth-pass-docsspecskills-updated-in-the-design-commit-open-questions-q92q95) — v0.6 design truth pass: docs/spec/skills updated in the design commit, open questions Q92–Q95
- [D343](decisions/16-docs-and-agent-process.md#d343-v06-docs-truth-pass-fal-entriesexceptions-oauth-missing-setting-wording-version-agnostic-references) — v0.6 docs truth pass: fal entries/exceptions, OAuth missing-setting wording, version-agnostic references

## Release waves, truth passes, and CI hardening

- [D144](decisions/17-release-waves-and-docs-truth.md#d144-dependabot-hygiene-grouped-bumps-solid-majors-ignored-uidist-rebuild-workflow-issue-8) — Dependabot hygiene: grouped bumps, Solid majors ignored, `ui/dist` rebuild workflow (issue #8)
- [D153](decisions/17-release-waves-and-docs-truth.md#d153-documentation-as-bundled-skills-four-router-skills-a-size-budget-readme-slimmed) — Documentation as bundled skills: four router skills, a size budget, README slimmed
- [D175](decisions/17-release-waves-and-docs-truth.md#d175-four-bundled-router-skills-embedded-mcp-instructions-and-default-system-prompt-stream-9-of-d153) — Four bundled router skills embedded: MCP instructions and default system prompt (Stream 9 of D153)
- [D176](decisions/17-release-waves-and-docs-truth.md#d176-final-truth-pass-adr-bounds-ledger-references-conformance-network-coverage-and-store-test-cleanup-stream-9) — Final truth pass: ADR bounds, ledger references, conformance network coverage and store test cleanup (Stream 9)
- [D177](decisions/17-release-waves-and-docs-truth.md#d177-final-integration-gate-full-verification-sequence-green-stream-9) — Final integration gate: full verification sequence green (Stream 9)
- [D178](decisions/17-release-waves-and-docs-truth.md#d178-live-smoke-on-the-v010-default-plugin-list-stream-9) — Live smoke on the v0.1.0 default plugin list (Stream 9)
- [D193](decisions/17-release-waves-and-docs-truth.md#d193-readme-slimming-user-docs-consolidation-and-bundled-skills-refresh-budget-held-at-40-kib) — README slimming, user-docs consolidation and bundled-skills refresh (budget held at 40 KiB)
- [D194](decisions/17-release-waves-and-docs-truth.md#d194-v020-release-prep-workspace-version-020-and-plugins-default-ids-at-v020) — v0.2.0 release prep: workspace version 0.2.0 and `\[plugins\] default` ids at v0.2.0
- [D195](decisions/17-release-waves-and-docs-truth.md#d195-docs-and-spec-brought-to-d180d192-truth-adr-bounds-to-d1d195) — Docs and spec brought to D180–D192 truth; ADR bounds to D1–D195
- [D212](decisions/17-release-waves-and-docs-truth.md#d212-docs-spec-and-skills-truth-pass-for-d196d210-bundled-skills-cap-raised-to-48-kib) — Docs, spec and skills truth pass for D196–D210; bundled-skills cap raised to 48 KiB
- [D213](decisions/17-release-waves-and-docs-truth.md#d213-v021-release-prep-workspaceui-version-021-and-plugins-default-ids-at-v021) — v0.2.1 release prep: workspace/UI version 0.2.1 and `\[plugins\] default` ids at `v0.2.1`
- [D235](decisions/17-release-waves-and-docs-truth.md#d235-ci-and-release-hardening-aimlapi-tests-all-targets-clippy-release-gate) — CI and release hardening: aimlapi tests, all-targets clippy, release gate
- [D236](decisions/17-release-waves-and-docs-truth.md#d236-unused-deps-removed-workspace-metadata-and-thin-lto-release-profile) — Unused deps removed; workspace metadata and thin-LTO release profile
- [D242](decisions/17-release-waves-and-docs-truth.md#d242-v030-prep-and-the-three-v021-acceptance-lows) — v0.3.0 prep and the three v0.2.1 acceptance lows
- [D243](decisions/17-release-waves-and-docs-truth.md#d243-verification-gate-drift-repair-ci-coverage-job-and-docsspecskills-truth-pass) — Verification-gate drift repair, CI coverage job and docs/spec/skills truth pass
- [D244](decisions/17-release-waves-and-docs-truth.md#d244-v030-verification-gate) — v0.3.0 verification gate
- [D254](decisions/17-release-waves-and-docs-truth.md#d254-anti-slop-gates-dependency-cruiser-knip-jscpd-cargo-machete-cargo-deny-ci-wiring-dependabot-policy-including-pr-20-and-the-solid-2-note) — Anti-slop gates: dependency-cruiser, knip, jscpd, cargo-machete, cargo-deny; CI wiring; Dependabot policy including PR #20 and the Solid 2 note

## Releases, distribution, and auto-update

- [D133](decisions/18-release-distribution-updates.md#d133-open-source-license-apache-20) — Open-source license: Apache-2.0
- [D134](decisions/18-release-distribution-updates.md#d134-repository-conventions-protected-main-ci-gate-squash-only-agent-entry-points) — Repository conventions: protected `main`, CI gate, squash-only, agent entry points
- [D152](decisions/18-release-distribution-updates.md#d152-distribution-public-repository-release-assets-installsh-github-ids-as-plugins-default-github-token-and-the-v010-tag) — Distribution: public repository, release assets, `install.sh`, GitHub ids as `\[plugins\] default`, GitHub token and the v0.1.0 tag
- [D169](decisions/18-release-distribution-updates.md#d169-installsh-and---version-details-stream-8-of-d152) — `install.sh` and `--version` details (Stream 8 of D152)
- [D170](decisions/18-release-distribution-updates.md#d170-release-pipeline-eight-wasm-assets-both-macos-binaries-sha256sums-dry-run-and-ci-shellcheck-stream-8-of-d152) — Release pipeline: eight wasm assets, both macOS binaries, `SHA256SUMS`, dry run and CI shellcheck (Stream 8 of D152)
- [D179](decisions/18-release-distribution-updates.md#d179-release-binary-matrix-x86_64-apple-darwin-cross-built-on-macos-latest-macos-13-retired) — Release binary matrix: `x86_64-apple-darwin` cross-built on `macos-latest` (`macos-13` retired)
- [D247](decisions/18-release-distribution-updates.md#d247-auto-update-github-release-check-signed-staged-binary-applyrestart-exit-75-or-execv-crash-loop-guard-plugin-update) — Auto-update: GitHub release check, signed staged binary, apply/restart (exit 75 or execv), crash-loop guard, plugin update
- [D257](decisions/18-release-distribution-updates.md#d257-v040-review-wave-fixes-contract-030-header-clamps-update-restartverify-hardening-analytics-concurrency-mcp-arg-flexibility-ui-fixes-docscoherence-sweep) — v0.4.0 review-wave fixes: contract 0.3.0, header clamps, update restart/verify hardening, analytics concurrency, MCP arg flexibility, UI fixes, docs/coherence sweep
- [D258](decisions/18-release-distribution-updates.md#d258-v040-release-version-bump-contract-030-default-plugin-tag-v040-release-contents-and-verification) — v0.4.0 release: version bump, contract 0.3.0 default plugin tag v0.4.0, release contents and verification
- [D260](decisions/18-release-distribution-updates.md#d260-v050-release-train-contract-040-routerplugins-repo-boundary-versions) — v0.5.0 release train: contract 0.4.0, router/plugins repo boundary, versions
- [D274](decisions/18-release-distribution-updates.md#d274-ci-e2e-smoke-script--loopback-stub--empty-network-namespace) — CI e2e smoke: script + loopback stub + empty network namespace
- [D281](decisions/18-release-distribution-updates.md#d281-v050-integration-seven-stream-union-merge-real-registry-index-seam-39-ops-release-version-050--contract-040) — v0.5.0 integration: seven-stream union merge, real registry index seam, 39 ops, release version 0.5.0 / contract 0.4.0
- [D302](decisions/18-release-distribution-updates.md#d302-v060-release-train-router-v060-plugins-v020-contract-stays-040-plugins-min_router_version-060) — v0.6.0 release train: router v0.6.0, plugins v0.2.0, contract stays 0.4.0, plugins `min_router_version 0.6.0`

<!-- END GENERATED -->
