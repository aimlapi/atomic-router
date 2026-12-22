# Flow — LLM chat request (attempt loop, commit point)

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
    I->>R: plan(model name)
    R->>Cat: resolve alias → canonical name, targets + sort_price
    Cat-->>R: targets
    R-->>I: ordered chain [target...]

    loop attempts before commit (D56) — no retries within a provider
        I->>H: invoke(surface=chat, model=target.model, payload)
        H->>P: invoke(call) — JSON payload
        P->>U: provider's own wire
        U-->>P: provider response / stream
        P-->>H: complete(bytes) or stream<list<u8>>
        H-->>I: normalized response / event stream
        Note over I: commit point = first event written to the client
    end

    I->>T: encode(normalized events, client wire format)
    T-->>I: SSE / JSON chunks (+ error events)
    I-->>C: response in client format (X-Request-Id)
    I->>Tel: request row + one attempt row per target tried
    Tel->>Tel: compute cost (D62), write async (D68)
```

## Passthrough and validation (D16, D60)

The router validates no policy and rewrites nothing: it reads `model` (JSON body required,
string), the fields the codec decodes, and tool calls when it resolves them (D61). A body
that is not JSON, has no `model`, or cannot be decoded → 400 `invalid_request` (D67). The
provider's error or success is returned in the client's envelope.

## Failure paths

- **Before the commit point** (nothing written to the client yet): an upstream error,
  `provider-error`, timeout (`first_event_ms`), wasm trap, `cpu_budget`, or missing required
  setting discards the attempt (cancelled in `provider_host`, D59) and moves to the next
  target in the chain (D56). No retries within a provider (D22).
- **Chain exhausted**: the last attempt's provider error is returned unchanged in the
  client's envelope; if the last failure was a timeout, trap or configuration error the
  router returns `chain_exhausted` 502 (D67).
- **Unknown model** (after alias lookup and one lazy refresh, D77): 404 `unknown_model`.
- **After the commit point**: a mid-stream failure is encoded as the wire format's error
  event and the stream closes (D67); no failover.
- **Client disconnects**: the in-flight invocation is cancelled (D59); the request record is
  `status = cancelled` (499).
- **Tool calls in the answer**: `ingress` runs the tool-resolution loop (D61) —
  [tool-resolution.md](./tool-resolution.md) — within the same client stream.
