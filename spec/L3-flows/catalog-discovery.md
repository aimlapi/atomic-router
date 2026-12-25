# Flow — Catalog discovery (an agent picks up all models)

- **Trigger.** An agent pointed at the router asks what models it offers: `GET /v1/models`.
- **Preconditions.** At least one plugin active.

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent
    participant I as ingress
    participant Cat as catalog

    A->>I: GET /v1/models[?include=pricing,aliases][&surface=…] (any key unless data_tokens / require_token)
    I->>I: detect shape — Anthropic iff the request carries the anthropic-version or x-api-key header (presence, any value), else OpenAI
    I->>Cat: canonical model names (requested surfaces or all, deduplicated, sorted by id)
    Cat-->>I: canonical names + owned_by; with include: cheapest price row, alias map
    I-->>A: OpenAI list shape, or Anthropic list shape (+ pricing/aliases when included)
```

## Notes

- Lists **canonical** names after aliases: chat, realtime, decision, audio_tts, audio_stt and
  embedding models (D76). Opaque entries (tools, media) are not here — they are MCP tools
  discovered via `tools/list` and `search_tool` ([mcp-tool-call.md](./mcp-tool-call.md)).
- Ordered by `id` ascending and deduplicated. OpenAI shape:
  `{"object":"list","data":[{"id","object":"model","created":0,"owned_by":"atomic-router"}]}`.
  Anthropic shape: `{"data":[{"id","display_name":"<id>","created_at":"1970-01-01T00:00:00Z","type":"model"}],"has_more":false,"first_id":<id|null>,"last_id":<id|null>}`.
- Listing is catalog state, not health: rows of `active` and `status = 'error'` plugins stay
  listed and routable (an error plugin keeps its last good catalog, D77); an `incompatible`
  plugin has no catalog rows and is not listed (D84).
- **`?include=pricing,aliases` (D141)** — opt-in, comma-separated; unknown values → 400
  `invalid_request`. `pricing` adds `{currency, input_per_million, output_per_million,
  cached_input_per_million, rules, source, surface}` from the cheapest standardized-surface
  target ordered `sort_price`, `plugin_id`, `declared_name` like routing (input/output rules
  absent → null). `aliases` adds the sorted alias names targeting
  that canonical name (`[]` when none). Without `include`, the default shape is unchanged and
  aliases are not listed (aliases are routing metadata, visible in `admin_aliases_list`).
- **`?surface=` (D202)** — repeatable or comma-separated (`chat`, `realtime`, `decision`,
  `audio_tts`, `audio_stt`, `embedding`); keeps a canonical name when at least one of its
  model rows is on a requested surface; an unknown value → 400 `invalid_request`, an
  empty value is ignored; combines with `include` and the Anthropic shape.
- A spend-budget rejection (429 `budget_exceeded`, D141) never blocks `/v1/models`.


## Dynamic catalogs (D147)

- `/v1/models`, `tools/list` and `search_tool` read catalog rows as before; the rows come
  from the plugin's `describe()`, which returns the last `/data` snapshot (D147). A
  `sync()` after install, on `admin_plugins_refresh`, or from the background
  `catalog_sync_loop` when `catalog_ttl_s` expires re-describes and replaces the plugin's
  rows, so new models/tools appear and removed ones disappear without a new plugin
  version. `tools/list` stays 100/page; agents pick one tool via `search_tool`.
- Prices may be unknown (`rules: []`): `?include=pricing` shows `null` token rates,
  `sort_price` is the sentinel 1e30.
