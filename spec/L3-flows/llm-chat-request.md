# Flow — LLM chat request

- **Trigger.** A client sends a chat request (`/v1/chat/completions`, `/v1/responses`,
  `/v1/messages`, …) to `ingress`.
- **Preconditions.** Configuration loaded; at least one provider module registered.
- **Boundary.** Normalized (D13): the client's wire format is decoded at the edge; a provider
  module never sees it.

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

    C->>I: request in its native wire format
    I->>I: detect wire format · authenticate
    I->>T: decode(client wire format)
    T-->>I: normalized request (Switchyard)
    I->>R: target(identity, model name)
    R->>Cat: lookup model name
    Cat-->>R: fallback chain — providers serving it, in order
    R->>R: take the first provider
    R-->>I: target — provider · model

    I->>H: normalized request
    H->>P: invoke(normalized request, credentials)
    P->>U: provider's own wire
    U-->>P: provider response stream
    P-->>H: normalized LlmResponseStream
    H-->>I: normalized stream
    I->>T: encode(client wire format)
    T-->>I: client-format stream
    I-->>C: stream in client format
    I-)Tel: request record
```

## Passthrough (D16)

Passthrough is the router's posture, not a lane: it validates nothing beyond what routing
needs, rewrites nothing, and returns whatever the provider module answers — success or error.
Anything a module exposes is reachable through the router API without the router learning its
schema.

## Failure paths

- **Fail over immediately** (D22): any upstream error or timeout moves to the next provider in
  the fallback chain; no retries within a provider. One configurable default timeout (Q38).
- If the whole chain fails, the last provider's own error is what the client gets (D16).
- A provider module trap or missing capability counts as a failure like any other.

## Open

- Q25 (WIT world, stream shape) · Q26 (provider pinning) · Q37 (reliability re-ordering) ·
  Q38 (the default timeout).
