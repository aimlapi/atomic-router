# Flow — Standardized surfaces: decisions, audio, embeddings

- **Trigger.** A client calls `POST /v1/decisions`, `POST /v1/embeddings`,
  `POST /v1/audio/speech` (TTS) or `POST /v1/audio/transcriptions` (STT, multipart) on
  `ingress`.
- **Preconditions.** Boot config loaded; a plugin declares a model for the surface.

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

    C->>I: POST /v1/decisions | /v1/embeddings | /v1/audio/speech | /v1/audio/transcriptions
    I->>I: request id · route → surface + wire format
    I->>T: decode body → normalized request envelope
    T-->>I: decision | embedding | audio_tts | audio_stt request JSON
    I->>R: plan(surface, model name)
    R-->>I: ordered chain (aliases applied, sort_price order)
    loop attempts before commit (D56)
        I->>H: invoke(surface, model, payload)
        H->>P: invoke(call)
        P->>U: provider's own wire
        U-->>P: response
        P-->>H: complete(envelope)  (audio is complete-only, D85)
        H-->>I: normalized response
    end
    I->>T: encode normalized response to the client's wire format
    T-->>I: client JSON (audio bytes for TTS; text for STT)
    I-->>C: response (X-Request-Id)
    I->>Tel: request row + attempt rows; cost from usage measures (D62)
```

## Notes

- No tool-resolution loop and no streaming tool calls on these surfaces (D61).
- Deadlines: `decision_ms`, `audio_ms`, `embedding_ms` bound the whole attempt (`first_event_ms`
  and `idle_ms` do not apply to these complete-only surfaces; D82); failover before commit is
  the same as chat (D56) — these complete-only surfaces have no wire/content commit split
  (D248) — and chain exhaustion follows last-failure-wins (D81).
- `/v1/decisions` wire request carries `model` in the body:
  `{"model","state","questions","assets"?}` — a question is a choice (`options`, `type`
  omitted or `"choice"`) or typed `"noul"` (optional `criteria {true?, false?}`),
  `"score"` (ordered `criteria`, 1–10) or `"box"` (no extra field; image in `assets`);
  `assets` maps `<placeholder>` → `{mime, data_base64}` and is omitted when empty (D150).
  Missing/empty `model` → 400 `invalid_request`; unknown model for surface `decision` → 404
  `unknown_model`; the response is the normalized `decision.response/v1` with `schema`
  stripped (D92; data-shapes §5). Audio responses are `complete` only — no audio stream
  envelope exists in v1 (D85).
- `/v1/audio/transcriptions` accepts `multipart/form-data` and normalizes the audio file to
  `audio_base64` + `mime` (provider-contract.md); `/v1/audio/speech` returns the encoded
  audio bytes in the OpenAI response content type.
- Embeddings are served by provider modules that declare an `embedding` model; the router
  itself runs no model and its `search_tool` does not use embeddings in v1 (D70).
- `POST /v1/images/generations` is the OpenAI Images shim over an opaque media entry; it
  has its own flow in [media-images.md](./media-images.md) (D143).
