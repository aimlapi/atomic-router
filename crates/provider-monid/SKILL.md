---
name: monid
description: Discover, inspect and run Monid's pay-per-call endpoints through the monid_* tools — the discover → inspect → run loop, cost caps, run status and error handling.
---

# Monid — the tool gateway

Monid is a pay-per-call gateway for third-party data and AI endpoints: one key, one wallet.
Every endpoint is addressed by `provider` + `endpoint` (for example `litescrape` +
`/greenhouse/jobs`) and has its own input schema and price.

## Loop: discover → inspect → run

1. `monid_discover` — describe the need in plain language (`q`, optional `category`,
   `limit`, `readonly`, `tags`). Returns ranked cards with `provider`, `endpoint`,
   `displayName`, `price`, `tags`, `categories`, `metrics`, `score`.
2. `monid_inspect` — pass the card's `provider` and `endpoint`. Returns the input schema
   (`input.queryParams` / `input.body` / `input.pathParams`), `price`, `notes`, `method`,
   `metrics`. Free. Never guess the input shape: inspect first.
3. `monid_run` — pass `provider`, `endpoint` and `input` matching the inspect schema:
   `{"queryParams": {...}}`, `{"body": {...}}`, `{"pathParams": {...}}` (any combination).
   - Synchronous endpoint → `COMPLETED` with `output`, `cost.value` and
     `providerResponse.httpStatus` in the result.
   - Async endpoint → `202`: the tool polls until terminal within its budget (~55 s). If the
     run is still pending you get `{ runId, status, ... }` — call `monid_run_get` with
     `run_id` later (use `output: "slice"` and `output_offset: nextOutputOffset` for large
     outputs, or `output: "link"` for a download link).
   - `BLOCKED` (workspace budget/run cap) is returned as an error 402 `blocked` with
     Monid's reason.

## Budget rules

- `max_cost_usd` (plugin setting, default 0.50) is sent as `maxCost` on every run; a
  per-call `max_cost_usd` argument overrides it for that run. Monid rejects a run whose
  estimated cost exceeds it with `MAX_COST_EXCEEDED` (400) and charges nothing — raise the
  cap only when the price justifies it.
- `maxCost: 0` allows only endpoints Monid charges nothing for.
- Metered and per-result endpoints (e.g. per result) are billed on actual usage and can end
  above `maxCost`.
- Show the inspected `price` to the user and get agreement before any run estimated above
  a few cents; prefer `tags: ["free"]` or `no-markup` cheap endpoints for exploration.
- The optional `tag` setting (or per-run `tag` argument) labels runs for `GET /v1/runs?tag=`.

## Checking and controlling runs

- `monid_run_get` — one run by `run_id` (status, output, cost, provider status). A read:
  the cost is in the returned JSON; `monid_run` recorded it on the run call.
- `monid_run_stop` — ask Monid to stop a running run (only `stoppable` runs; 202 means
  `STOPPING` — poll `monid_run_get` until it ends; 409 when terminal or not stoppable).
- `monid_balance` — wallet `balance` (spendable) and `held` (reserved for runs).
- `monid_catalog` — browse the public endpoint catalog by category/provider/keyword with
  cursor pagination (free).
- `monid_whoami` — check the user, workspace and key scopes.

Run statuses are UPPERCASE: pending `READY`, `RUNNING`, `STOPPING`; terminal `COMPLETED`
(read `providerResponse.httpStatus` — the provider's own status), `FAILED`, `BLOCKED`,
`STOPPED`, `TIMED_OUT`.

## Errors

Errors from Monid arrive as `{code, message, errorCode}` and are surfaced as tool errors
with the HTTP status, the `errorCode` and the message. Common ones:

- `402 blocked` — workspace budget/run cap refused the run; read `reason`.
- `400 MAX_COST_EXCEEDED` — the estimate is above `maxCost`; inspect the price and raise
  `max_cost_usd` deliberately.
- `410 ENDPOINT_RETIRED` — the endpoint was retired; `monid_discover` for an alternative.
- `429 RATE_LIMITED` — wait `Retry-After` seconds and retry.
- `404 NOT_FOUND` — wrong `provider`/`endpoint` or unknown `run_id`.
- `400 VALIDATION_FAILED` / `BAD_REQUEST` — the input does not match the inspect schema.
- `401` / `403` — API key missing/invalid or lacks a scope; check `monid_whoami`.
