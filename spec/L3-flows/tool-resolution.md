# Flow — Router-side tool resolution (D35, D61)

- **Trigger.** A chat answer round carries tool calls that resolve to the router's catalog.
- **Preconditions.** Chat request on one of the three chat wire formats; `catalog` has entries
  whose registered MCP names match the tool calls.
- **Priority (D35).** Client-declared tools shadow the catalog; the catalog shadows the
  provider's own tools. The router runs a tool only when the name resolves to its catalog.
- **Names reach the model (D88, D140, D205).** Before the first invoke, `ingress` merges
  catalog entries into the request's `tools` per `[tools] merge`: `matching` (default)
  merges only entries whose whole tag/plugin-local-name words match a meaningful
  client-message word (3+ characters, not an English stopword; simple plural `s` allowed),
  `all` merges every entry whose `mcp_name` is not already client-declared, `off` adds
  none; entries are `{name: mcp_name, description, parameters: input_schema}` in
  `mcp_name` order, capped at `[tools] merge_max = 32` (default D205; 0 = uncapped, D147).
  The number of added entries is returned in the `X-Atomic-Router-Merged-Tools` response
  header. Client-declared tools are never altered and shadow a same-name catalog entry.

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant I as ingress
    participant T as translation
    participant H as provider_host
    participant M as model module
    participant TP as tool module
    participant MU as Model API
    participant TU as Tool upstream

    C->>I: chat request (tools[], stream)
    loop at most tool_rounds = 5 (D59) rounds that run tools
        I->>H: invoke(chat) for the current normalized request
        H->>M: invoke(call)
        M->>MU: provider request
        MU-->>M: text and/or tool calls
        M-->>H: normalized events
        H-->>I: events
        I->>T: collect tool calls of the round
        alt every tool call resolves to catalog and none is client-declared
            I-->>C: forward text/reasoning deltas only (tool-call events suppressed)
            loop each tool call, in order
                I->>H: invoke(surface=entry.kind, entry=manifest.name, opaque.request/v1 envelope)
                H->>TP: invoke(call)
                TP->>TU: tool upstream call
                TU-->>TP: result
                TP-->>H: complete(result)
                H-->>I: result
                Note over I: failure/timeout → error result fed back (is_error)
            end
            I->>T: append tool results to normalized conversation
        else any tool call is left for the client (client-declared, unknown, none)
            I-->>C: forward the whole round's tool calls
            Note over I: loop ends
        end
    end
    I-->>C: final round encoded (finish reason, summed usage)
```

## Notes

- The loop runs for streaming and non-streaming requests alike; the client sees one
  response in its wire format. Text and reasoning deltas are forwarded live as they arrive.
- **Commit point** (D56): the first event written to the client. If nothing has been written
  yet (a round with only suppressed tool calls), the next round may still fail over.
- A failed or timed-out tool run is not retried: its result is `is_error = true` with text
  `{"error":{"code","message"}}`, appended as a `tool` message and given back to the model.
- After **5 tool rounds** (`tool_rounds`), further tool calls are forwarded to the client
  and the loop ends.
- **Addressing rule (D90):** `surface = entry.kind` (`tool` → `tool_run_ms`, `media` →
  `media_ms`), `model = none`, `entry = manifest.name` (plugin-local, never the registered
  `mcp_name`), payload = the full `atomic-router.opaque.request/v1` envelope including
  `schema`. `request_attempts.entry` records that same `manifest.name`.
- Every model round and tool run is a `request_attempts` row on the same `requests` row
  (`kind = model | tool | media` — an opaque entry run records its entry kind, D105);
  `tool_rounds` counts rounds that ran tools (D68).
