# Flow — Catalog discovery (an agent picks up all models)

- **Trigger.** An agent pointed at the router asks what models it offers: `GET /v1/models`.
- **Preconditions.** At least one plugin active.

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent
    participant I as ingress
    participant Cat as catalog

    A->>I: GET /v1/models (any key — D15)
    I->>I: detect shape — Anthropic iff anthropic-version or x-api-key header, else OpenAI
    I->>Cat: canonical model names (all standardized surfaces)
    Cat-->>I: canonical names + owned_by
    I-->>A: OpenAI list shape, or Anthropic list shape
```

## Notes

- Lists **canonical** names after aliases: chat, realtime, decision, audio-tts, audio-stt and
  embedding models (D76). Opaque entries (tools, media) are not here — they are MCP tools
  discovered via `tools/list` and `search_tool` ([mcp-tool-call.md](./mcp-tool-call.md)).
- OpenAI shape: `{"object":"list","data":[{"id","object":"model","created":0,"owned_by":"atomic-router"}]}`.
  Anthropic shape: `{"data":[{"id","display_name","created_at":"…","type":"model"}],"has_more":false,"first_id":…,"last_id":…}`.
- A model from an unhealthy or unconfigured plugin stays listed as long as the plugin is
  active: listing is catalog state, not health (D49, D56).
