# Wasm isolation for third-party provider modules

*2026-12-21*

## Question

A provider module is a third-party wasm component fetched from a GitHub release (D31). What
does "strong isolation" mean concretely in Wasmtime?

## Findings

- **Capabilities, not ambient authority.** Stock WASI hands a guest nothing it is not given:
  an empty WASI context is deny-by-default (no filesystem preopens, no sockets). Outbound HTTP
  goes through `wasi:http`; the host can gate it per request on the concrete URL (scheme, host,
  port, path), and a denial is an ordinary error.
- **Preemption with epochs, not fuel.** Wasmtime's epoch interruption
  (`Config::epoch_interruption`, `Store::set_epoch_deadline`, `Engine::increment_epoch` from a
  ticker) interrupts a spinning guest without cooperative yields; a per-invocation budget in
  epochs aborts a call. `consume_fuel` is deterministic but costs 2–3× — not worth it here.
  The abort carries a **structured kind** (budget · guest trap · host error) so callers can
  tell them apart without parsing prose.
- **Memory:** a per-instance store limit (`StoreLimits`) caps a module's linear memory.
- **Lifetime:** the host owns every handle; dropping the instance reclaims everything.
  Instances can be pooled or fresh; a plugin update gets a fresh instance.
- **Containment is the threat model.** An untrusted plugin can at worst spend its budget and
  use the capabilities it was granted — no ambient filesystem, network, or clock.

## What it means for atomic-router

- Provider host = Wasmtime component instances with: a per-provider outbound-host allowlist
  enforced through the host's http capability; a per-invocation epoch budget with structured
  abort kinds; a per-instance memory limit; no filesystem preopens.
- A provider module's manifest may declare the hosts it needs (Q52).

## Sources

- <https://docs.rs/wasmtime/latest/wasmtime/struct.Config.html#method.epoch_interruption>
- <https://docs.rs/wasmtime/latest/wasmtime/struct.Store.html#method.set_epoch_deadline>
- <https://wasi.dev/>
