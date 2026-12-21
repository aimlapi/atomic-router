# Flow — Router judgement (a decision model picks the bucket)

- **Trigger.** A request whose policy names a decision model: a route table with two or more
  buckets, or a router preset.
- **Preconditions.** The decision model is in `catalog`; its deadline is known (D11).
- **Pattern.** aimlapi's Dynamic Router (`docs/research/2026-12-21-aimlapi-surface-map.md`).

```mermaid
sequenceDiagram
    autonumber
    participant R as routing
    participant Cat as catalog
    participant H as provider_host
    participant D as decision model module
    participant U as Decision model API

    R->>R: build one choice question: options = buckets (name, when)
    R->>Cat: resolve decision model
    Cat-->>R: provider · model · wire format
    R->>H: judge(state, questions)
    H->>D: invoke(decision request)
    D->>U: provider's native decisions wire
    U-->>D: choice · confidence · probabilities
    D-->>H: answer
    H-->>R: choice · confidence
    alt confidence below the floor, or judgement failed
        R->>R: default bucket
    else
        R->>R: chosen bucket
    end
    R->>R: first model of the bucket that can take the request
    Note over R: bucket with models: [] ends the request at the decision (Q24)
```

## Failure paths

- Decision model error / timeout / breaker open → `default bucket` (aimlapi pattern); the
  exact behaviour is Q19.
- Malformed route table → refused before any judgement is bought (Q24).

## Open

- Q24 (the route-table payload) · Q19 (failure semantics) · Q8 (how a router is addressed).
