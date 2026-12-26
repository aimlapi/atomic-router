# Flow — LLM chat request (attempt loop, commit points)

- **Trigger.** A client sends `POST /v1/chat/completions`, `POST /v1/responses` or
  `POST /v1/messages` to `ingress` (route table: [`data-shapes.md`](../data-shapes.md) §5).
- **Preconditions.** Boot config loaded; at least one plugin active.
- **Boundary (D60).** `translation` decodes the client wire format into the normalized JSON
  request (unknown top-level fields kept in `extensions`); the provider module never sees a
  wire format. Only `translation` imports Switchyard (D75).

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant I as ingress
    participant T as translation
    participant R as routing
    participant Cat as catalog
    participant H as provider_host
    participant P as provider module
    participant U as Upstream API
    participant Tel as telemetry

    C->>I: POST /v1/chat/completions | /v1/responses | /v1/messages
    I->>I: request id (UUIDv7) · route → wire format
    I->>T: decode(client body, wire format)
    T-->>I: normalized chat request (extensions kept)
    I->>I: system-prompt injection (D129) · catalog tool merge per `[tools] merge` (D88, D140) · prompt-breakdown estimate (D140)
    I->>R: plan(surface=chat, model name)
    R->>Cat: resolve alias → canonical name, targets + sort_price
    Cat-->>R: targets
    R-->>I: ordered chain [target...]

    loop attempts until content commit (D56, D248) — no retries within a provider
        I->>H: invoke(surface=chat, model=target.declared_name, payload)
        H->>P: invoke(call) — JSON payload
        P->>U: provider's own wire
        U-->>P: provider response / stream
        P-->>H: complete(bytes) or stream<list<u8>>
        H-->>I: normalized response / event stream
        Note over I: wire commit = response headers sent (200 + SSE headers) — failover still allowed
        loop while silent between real frames (every keepalive_ms)
            I-->>C: keepalive frame (Chat `: keepalive`, Responses keepalive event, Anthropic ping)
        end
        Note over I: content commit = first content/state frame queued — failover stops, idle_ms runs
    end

    I->>T: encode(normalized events, client wire format)
    T-->>I: SSE / JSON chunks (+ error events)
    I-->>C: response in client format (X-Request-Id)
    I->>Tel: request row + one attempt row per target tried
    Tel->>Tel: compute cost (D62), write async (D68)
```

## Commit points and keepalive (D248)

A streaming chat request returns HTTP 200 and SSE headers as soon as the request is
validated and the attempt loop starts (the **wire commit**): failover is still allowed
until the **content commit** (the first real content/state frame queued), after which
`idle_ms` runs and errors are in-protocol. While a stream is open between real frames the
router writes a keepalive every `[timeouts] keepalive_ms` (Chat `: keepalive\n\n`,
Responses `event: keepalive` + `{"type":"keepalive"}`, Anthropic `event: ping` +
`{"type":"ping"}`), reset after each real frame and never after the terminal frame;
keepalives are wire bytes, not content — they move neither commit and reset neither
`first_event_ms` nor `idle_ms`. A pre-content failure after headers is an in-protocol SSE
error frame on HTTP 200 (never followed by `[DONE]`); before headers it is the normal HTTP
error envelope (504 `timeout` when the deadline expired). Non-streaming requests have no
wire commit; `nonstream_ms` bounds the whole attempt.

## Aliases and chain composition (D72, D187)

`plan` applies the single-step alias map once before building the chain: a request for
`alias` resolves to `target`, and every `models` row's canonical `name` is
`alias(declared_name)` else `declared_name`, recomputed in the same transaction on
`admin_aliases_set` / `admin_aliases_remove` (no refresh needed). Shadowing a real model
name is legal — the alias wins for requests, and the shadowed model's rows are renamed to
the target, so provider rows declared under either name join one `(surface, target)` chain,
ordered by `sort_price` (D62). A request for the target then fails over across provider
plugins/families before the content commit (D56, D248); removing the alias restores the shadowed names and
splits the chains immediately. `aliases_set` requires an existing canonical target that is
not itself an alias key and `alias != target`; dangling aliases stay stored and resolve to
`unknown_model` 404 (D105).

## System-prompt injection (D129)

When `[system_prompt] enabled` (the default, `spec/data-shapes.md` §2), `ingress` prepends
the configured router instruction as the first system message of the normalized request
after decoding — before the catalog tool merge and planning:
`messages[0] = {role: "system", content: [{type: "text", text: <instruction>}]}`. All three
client wire formats share this path, so the instruction precedes any client-provided
system/developer message, reaches every provider module's upstream wire in stream and
non-stream, and is present once in every tool-loop round (each round reuses the same
normalized request). It is idempotent: if the request already starts with a system message
whose text begins with the instruction, no second copy is added. `text` overrides the
default instruction and `mcp_url` overrides the endpoint inferred from the bound
`[listen].mcp` listener. Decisions, embeddings, audio and realtime have no system prompt
and are not injected.

## Catalog tool merge modes and prompt breakdown (D88, D140, D147)

`[tools] merge` decides what the merge adds to the normalized `tools`: `matching`
(default) only entries whose manifest tags or plugin-local-name words (≥ 2 chars) equal a
case-insensitive alphanumeric word of the client message text (excluding the injected
instruction) or that word plus a plural `s`; `all` every catalog entry not already
client-declared; `off` nothing (no `tools` field when the client sent none). After
filtering, at most `[tools] merge_max = 32` entries are merged (first in `mcp_name` order;
0 = uncapped), so thousand-entry dynamic catalogs stay bounded; `matching` ignores request
stopwords and 1–2 character words (D205). The response carries
`X-Atomic-Router-Merged-Tools: <n>`. The merge runs once in
`prepare`, shared by every tool-loop round and all three chat wire formats. Each chat
request record stores the estimated `prompt_breakdown` (`router_prompt` = injected system
message, `merged_tools` = catalog-added tools, `client` = decoded request before router
additions; `ceil(serialized JSON chars / 4)`, not upstream tokenizer counts).

## Spend budget (D141)

Before dispatch, a billable request (chat included) checks `[limits] budget_usd` against
recorded spend in the current `budget_period` window; when reached, `ingress` answers 429
`budget_exceeded` in the route's envelope and records a 0-attempt error row, never calling a
provider.

## Passthrough and validation (D16, D60, D143)

Beyond the configured system-prompt instruction (D129) and the catalog tool merge (D88, D140), the
router validates no policy and rewrites nothing: it reads `model` (JSON body required,
string), the fields the codec decodes, and tool calls when it resolves them (D61). Unknown
top-level fields are kept in `extensions` and re-emitted on the response to that request
(D88, D103); `ingress` merges catalog entries into the normalized `tools` array (D88). A body that is not JSON, has no
`model`, or cannot be decoded → 400 `invalid_request` (D67). The wire format's obvious
required fields are checked locally before decoding (D143, conservative presence/type
checks): `/v1/chat/completions` requires a non-empty `messages` array;
`/v1/responses` requires `input` as a non-empty string or non-empty array — a chat-shaped
body (`messages`, no `input`) → 400 `invalid_request` "`input` is required for
/v1/responses (did you mean /v1/chat/completions?)" (`details.field = "input"`);
`/v1/messages` requires a non-empty `messages` array and `max_tokens`. Each missing, empty
or wrong-type required field is a local 400 `invalid_request` naming the field
(`details.field`). The provider's error or success is returned in the client's envelope.

## Failure paths

- **Before the content commit** (headers may already be sent): an upstream error,
  `provider-error`, a provider stream whose first event is `finish` with `reason = "error"`
  (the attempt row records the event's code/message, `http_status` NULL, D188), timeout
  (`first_event_ms`), wasm trap, `cpu_budget`, or missing required setting discards the
  attempt (cancelled in `provider_host`, D59) and moves to the next target in the chain
  (D56). No retries within a provider (D22). Queue wait counts only against `total_ms`, not
  against `first_event_ms` (D82).
- **Chain exhausted before headers — last-failure-wins (D81)**: the client receives the
  last attempt's failure in its own kind — provider error → `provider_error` (provider
  status when the provider returned one, else 502 for an in-band pre-content stream error;
  code and message unchanged), deadline → `timeout` 504, trap/`cpu_budget`/memory →
  `wasm_trap` 502, missing setting → `configuration_error` 400, module protocol failure →
  `chain_exhausted` 502 only when no more specific kind applies. `total_ms` expiry before
  headers is `timeout` 504 (`RouterError.details.deadline = "total_ms"`; the data-plane
  envelope carries code and message only, D114); after headers a pre-content failure is an
  in-protocol SSE error frame on HTTP 200 (no `[DONE]`); after the content commit, `idle_ms`
  or `total_ms` expiry is the wire format's error event with code `timeout` (D67).
- **Unknown model** (after alias lookup and one lazy refresh, D77): 404 `unknown_model`.
- **After the content commit**: a mid-stream failure is encoded as the wire format's error
  event and the stream closes (D67); no failover.
- **Client disconnects**: the in-flight invocation is cancelled (D59); the request record is
  `status = cancelled` (499).
- **Tool calls in the answer**: `ingress` runs the tool-resolution loop (D61) —
  [tool-resolution.md](./tool-resolution.md) — within the same client stream.
