//! Media output extraction (D143): the URL(s) and metadata a media entry returned,
//! persisted on the request record (`requests.media_output`) and returned by
//! `POST /v1/images/generations`. Only URLs and small metadata are extracted — never the
//! prompt or the rest of the provider response.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum number of media items kept on a record or returned by the images route.
pub const MAX_MEDIA_OUTPUT_ITEMS: usize = 8;
/// Maximum URL length persisted on a record (long base64 data URIs are skipped there).
pub const MAX_MEDIA_URL_CHARS: usize = 2048;

/// One media output item: `kind` is `image`, `video`, `audio` or `file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaOutput {
    pub url: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
}

fn is_media_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://") || url.starts_with("data:")
}

fn media_url(value: &Value) -> Option<&str> {
    value.as_str().filter(|url| is_media_url(url))
}

fn kind_for(content_type: Option<&str>, default_kind: &str) -> String {
    match content_type {
        Some(ct) if ct.starts_with("video/") => "video".to_string(),
        Some(ct) if ct.starts_with("audio/") => "audio".to_string(),
        Some(ct) if ct.starts_with("image/") => "image".to_string(),
        _ => default_kind.to_string(),
    }
}

fn push_object(
    out: &mut Vec<MediaOutput>,
    seen: &mut Vec<String>,
    object: &Value,
    default_kind: &str,
) {
    let Some(url) = object.get("url").and_then(media_url) else {
        return;
    };
    if seen.iter().any(|existing| existing == url) || out.len() >= MAX_MEDIA_OUTPUT_ITEMS {
        return;
    }
    let content_type = object
        .get("content_type")
        .or_else(|| object.get("mimeType"))
        .and_then(Value::as_str)
        .map(str::to_string);
    out.push(MediaOutput {
        url: url.to_string(),
        kind: kind_for(content_type.as_deref(), default_kind),
        width: object.get("width").and_then(Value::as_i64),
        height: object.get("height").and_then(Value::as_i64),
        content_type,
    });
    seen.push(url.to_string());
}

fn scan_json(value: &Value, out: &mut Vec<MediaOutput>, seen: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            if let Some(items) = object.get("images").and_then(Value::as_array) {
                for item in items {
                    if let Some(url) = item.as_str().filter(|url| is_media_url(url)) {
                        if !seen.iter().any(|existing| existing == url)
                            && out.len() < MAX_MEDIA_OUTPUT_ITEMS
                        {
                            out.push(MediaOutput {
                                url: url.to_string(),
                                kind: "image".to_string(),
                                content_type: None,
                                width: None,
                                height: None,
                            });
                            seen.push(url.to_string());
                        }
                    } else {
                        push_object(out, seen, item, "image");
                    }
                }
            }
            for key in ["image", "video", "audio"] {
                if let Some(item) = object.get(key)
                    && item.is_object()
                {
                    push_object(out, seen, item, key);
                }
            }
            if let Some(items) = object.get("data").and_then(Value::as_array) {
                for item in items {
                    push_object(out, seen, item, "image");
                }
            }
            if let Some(items) = object.get("files").and_then(Value::as_array) {
                for item in items {
                    push_object(out, seen, item, "file");
                }
            }
            // 3D generation outputs (D278, mesh_generate): GLB/mesh/PBR/thumbnail files.
            for key in ["model_glb", "model_mesh", "pbr_model", "thumbnail"] {
                if let Some(item) = object.get(key)
                    && item.is_object()
                {
                    push_object(out, seen, item, "file");
                }
            }
            if let Some(urls) = object.get("model_urls").and_then(Value::as_object) {
                // Prefer the GLB output; other formats follow in a stable order.
                let mut keys: Vec<&String> = urls.keys().collect();
                keys.sort_by(|a, b| {
                    let rank = |key: &str| if key == "glb" { 0 } else { 1 };
                    rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
                });
                for key in keys {
                    if let Some(item) = urls.get(key)
                        && item.is_object()
                    {
                        push_object(out, seen, item, "file");
                    }
                }
            }
            for child in object.values() {
                scan_json(child, out, seen);
            }
        }
        Value::Array(items) => {
            for item in items {
                scan_json(item, out, seen);
            }
        }
        _ => {}
    }
}

/// Extracts media URLs and metadata from an opaque response's content blocks: JSON text
/// blocks contribute `images[].url` / `image.url` / `video.url` / `audio.url` /
/// `data[].url` / `files[].url`; `image` blocks contribute a `data:` URI. Deduplicated by
/// URL, at most [`MAX_MEDIA_OUTPUT_ITEMS`] items.
pub fn extract_media_outputs(blocks: &[Value]) -> Vec<MediaOutput> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str)
                    && let Ok(parsed) = serde_json::from_str::<Value>(text)
                {
                    scan_json(&parsed, &mut out, &mut seen);
                }
            }
            Some("image") => {
                if let Some(data) = block.get("data").and_then(Value::as_str)
                    && !data.is_empty()
                    && out.len() < MAX_MEDIA_OUTPUT_ITEMS
                {
                    let mime = block
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .unwrap_or("image/png");
                    out.push(MediaOutput {
                        url: format!("data:{mime};base64,{data}"),
                        kind: "image".to_string(),
                        content_type: Some(mime.to_string()),
                        width: None,
                        height: None,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// The record-persisted form of [`extract_media_outputs`]: skips URLs longer than
/// [`MAX_MEDIA_URL_CHARS`] and returns `None` when nothing remains.
pub fn media_output_json(blocks: &[Value]) -> Option<Value> {
    let items: Vec<MediaOutput> = extract_media_outputs(blocks)
        .into_iter()
        .filter(|item| item.url.chars().count() <= MAX_MEDIA_URL_CHARS)
        .collect();
    if items.is_empty() {
        None
    } else {
        serde_json::to_value(items).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_fal_output_urls_and_metadata() {
        let blocks = [json!({
            "type": "text",
            "text": json!({
                "images": [{
                    "url": "https://v3b.fal.media/a.jpg",
                    "width": 1024, "height": 768, "content_type": "image/jpeg"
                }],
                "prompt": "a cat"
            }).to_string()
        })];
        let items = extract_media_outputs(&blocks);
        assert_eq!(
            items,
            vec![MediaOutput {
                url: "https://v3b.fal.media/a.jpg".to_string(),
                kind: "image".to_string(),
                content_type: Some("image/jpeg".to_string()),
                width: Some(1024),
                height: Some(768),
            }]
        );
        let persisted = media_output_json(&blocks).unwrap();
        assert_eq!(persisted[0]["url"], "https://v3b.fal.media/a.jpg");
        assert_eq!(persisted[0]["kind"], "image");
    }

    #[test]
    fn extracts_image_video_audio_data_and_dedupes() {
        let blocks = [
            json!({"type": "text", "text": json!({
                "data": [{"url": "https://cdn/x.png", "content_type": "image/png"}],
                "image": {"url": "https://cdn/x.png", "content_type": "image/png"},
                "video": {"url": "https://cdn/v.mp4"},
                "audio": {"url": "https://cdn/a.wav"}
            }).to_string()}),
            json!({"type": "image", "data": "QUJD", "mimeType": "image/png"}),
            json!({"type": "text", "text": "not json"}),
            json!({"type": "text", "text": json!({"url": "https://cdn/ignored"}).to_string()}),
        ];
        let items = extract_media_outputs(&blocks);
        let urls: Vec<&str> = items.iter().map(|item| item.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://cdn/x.png",
                "https://cdn/v.mp4",
                "https://cdn/a.wav",
                "data:image/png;base64,QUJD",
            ]
        );
        assert_eq!(items[0].kind, "image");
        assert_eq!(items[0].content_type.as_deref(), Some("image/png"));
        assert_eq!(items[1].kind, "video");
        assert_eq!(items[2].kind, "audio");
        assert_eq!(items[3].kind, "image");
    }

    #[test]
    fn extracts_mesh_generation_outputs() {
        // Meshy (aimlapi) shape: `model_glb` + thumbnails.
        let meshy = json!({
            "type": "text",
            "text": json!({
                "id": "job-1",
                "model_glb": {"url": "https://cdn/model.glb"},
                "thumbnail": {"url": "https://cdn/thumb.png"},
                "model_urls": {
                    "fbx": {"url": "https://cdn/model.fbx"},
                    "glb": {"url": "https://cdn/preferred.glb"}
                },
                "pbr_model": {"url": "https://cdn/pbr.glb"}
            }).to_string()
        });
        let items = extract_media_outputs(&[meshy]);
        let urls: Vec<&str> = items.iter().map(|item| item.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://cdn/model.glb",
                "https://cdn/pbr.glb",
                "https://cdn/thumb.png",
                "https://cdn/preferred.glb",
                "https://cdn/model.fbx",
            ]
        );
        assert!(items.iter().all(|item| item.kind == "file"));

        // Magic shape: `model_mesh` only; `data[0].url` still works as a fallback.
        let magic = json!({"type": "text", "text": json!({
            "model_mesh": {"url": "https://cdn/magic.obj"}
        }).to_string()});
        let items = extract_media_outputs(&[magic]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].url, "https://cdn/magic.obj");
        assert_eq!(items[0].kind, "file");

        let generic = json!({"type": "text", "text": json!({
            "data": [{"url": "https://cdn/fallback.glb"}]
        }).to_string()});
        assert_eq!(
            extract_media_outputs(&[generic])[0].url,
            "https://cdn/fallback.glb"
        );

        // model_urls prefers glb over other formats regardless of JSON order.
        let ordered = json!({"type": "text", "text": json!({
            "model_urls": {
                "gltf": {"url": "https://cdn/model.gltf"},
                "glb": {"url": "https://cdn/glb.glb"},
                "usdz": {"url": "https://cdn/model.usdz"}
            }
        }).to_string()});
        let items = extract_media_outputs(&[ordered]);
        assert_eq!(items[0].url, "https://cdn/glb.glb");
    }

    #[test]
    fn persisted_output_skips_long_data_uris_and_empty() {
        let long = format!("data:image/png;base64,{}", "A".repeat(MAX_MEDIA_URL_CHARS));
        let blocks = [
            json!({"type": "image", "data": long.trim_start_matches("data:image/png;base64,"), "mimeType": "image/png"}),
        ];
        assert_eq!(media_output_json(&blocks), None);
        assert_eq!(
            media_output_json(&[json!({"type": "text", "text": "ok"})]),
            None
        );
    }
}
