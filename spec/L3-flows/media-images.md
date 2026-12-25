# Flow — Images endpoint (`POST /v1/images/generations`)

- **Trigger.** A client calls `POST /v1/images/generations` on `ingress` with the OpenAI
  Images body `{"model","prompt","n"?,"size"?,"response_format"?}` (D143).
- **Preconditions.** Boot config loaded; an installed plugin declares a `media` entry
  (e.g. fal/aimlapi `image_generate`, D126).

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant I as ingress
    participant Cat as catalog
    participant H as provider_host
    participant P as provider module
    participant U as Upstream API
    participant Tel as telemetry

    C->>I: POST /v1/images/generations {model, prompt, n?, size?, response_format?}
    I->>I: request id (UUIDv7) · Content-Type check · required fields
    I->>Cat: resolve_tool(model) — registered mcp_name, <short>:<local_name> (e.g. fal:image_generate) or unique declared entry name
    Cat-->>I: media entry (one lazy refresh on a miss)
    I->>I: map prompt; n → n|num_images; size → image_size {width,height}; response_format=url
    I->>H: invoke(surface=media, entry=manifest.name, opaque request envelope)
    H->>P: invoke(call)
    P->>U: provider's own wire
    U-->>P: response
    P-->>H: complete(opaque response envelope)
    H-->>I: content blocks + usage measures
    I->>I: extract image URLs + media_output metadata
    I-->>C: 200 {created, data:[{url}]} (X-Request-Id)
    I->>Tel: request row (kind=image, wire_format=openai_images, media_output) + one media attempt row; cost from entry price (D62)
```

## Notes

- `model` must resolve to a `media` entry; a tool entry or unknown name is 400
  `invalid_request` / 404 `unknown_model`. An ambiguous declared name lists the candidates
  (priced/curated first) and a resolvable provider-qualified example; missing/unknown/
  not-media messages use a resolvable example from the installed media entries (D201).
  `response_format` only `"url"`.
- The entry runs on the media invoke path (`media_ms`, `surface = media`, one attempt row
  kind `media`); there is no fallback chain across media entries. Host failures and opaque
  `is_error` results map to the OpenAI error envelope, last-failure-wins as elsewhere
  (D81); the record marks the failure and keeps the attempt row.
- The returned image URLs and metadata are stored on the record (`media_output`, D143) and
  shown in the admin UI record detail; the prompt is not stored.
