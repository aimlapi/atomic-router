//! F3: client-side decode goldens for tool blocks, images, `tool_choice`, assistant/tool
//! roles and multi-turn replay (Anthropic Messages + OpenAI Responses), plus the audio
//! envelope error branches and prompt-text collection branches.

use atomic_router_shared::error::ErrorKind;
use atomic_router_shared::surface::WireFormat;
use atomic_router_translation::{
    ChatStreamEncoder, decode_audio_stt_response, decode_audio_tts_request,
    decode_audio_tts_response, decode_chat_request, decode_chat_response, encode_chat_response,
    estimate_prompt_tokens, parse_chat_event, request_text,
};
use serde_json::{Value, json};

fn decode(wire: WireFormat, body: &Value) -> Value {
    decode_chat_request(wire, body)
        .unwrap_or_else(|error| panic!("decode failed: {error:?}"))
        .normalized
}

#[test]
fn anthropic_tool_use_and_tool_result_golden() {
    let body = json!({
        "model": "claude-x",
        "max_tokens": 256,
        "messages": [
            {"role": "user", "content": "What is the weather in SF?"},
            {"role": "assistant", "content": [
                {"type": "text", "text": "Let me check."},
                {"type": "tool_use", "id": "toolu_1", "name": "get_weather", "input": {"city": "SF"}}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_1", "content": [
                    {"type": "text", "text": "sunny, 20C"}
                ]}
            ]}
        ]
    });
    let normalized = decode(WireFormat::AnthropicMessages, &body);
    assert_eq!(normalized["schema"], "atomic-router.chat.request/v1");
    assert_eq!(normalized["model"], "claude-x");
    assert_eq!(normalized["max_tokens"], 256);
    let messages = normalized["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);

    assert_eq!(messages[0]["role"], "user");
    assert_eq!(
        messages[0]["content"],
        json!([{"type": "text", "text": "What is the weather in SF?"}])
    );

    // Assistant turn: text block + tool_call (args serialized as a JSON string).
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(
        messages[1]["content"],
        json!([
            {"type": "text", "text": "Let me check."},
            {"type": "tool_call", "id": "toolu_1", "name": "get_weather", "arguments": "{\"city\":\"SF\"}"}
        ])
    );

    // An all-tool_result user turn becomes a `tool` role message.
    assert_eq!(messages[2]["role"], "tool");
    assert_eq!(
        messages[2]["content"],
        json!([{
            "type": "tool_result",
            "tool_call_id": "toolu_1",
            "content": [{"type": "text", "text": "sunny, 20C"}],
            "is_error": false
        }])
    );
}

#[test]
fn anthropic_mixed_tool_result_and_text_keeps_user_role() {
    let body = json!({
        "model": "claude-x",
        "max_tokens": 16,
        "messages": [
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_1", "content": [
                    {"type": "text", "text": "sunny"}
                ], "is_error": true},
                {"type": "text", "text": "now put it in a table"}
            ]}
        ]
    });
    let normalized = decode(WireFormat::AnthropicMessages, &body);
    let messages = normalized["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["role"], "user");
    let blocks = messages[0]["content"].as_array().unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(
        blocks[0],
        json!({
            "type": "tool_result",
            "tool_call_id": "toolu_1",
            "content": [{"type": "text", "text": "sunny"}],
            "is_error": true
        })
    );
    assert_eq!(
        blocks[1],
        json!({"type": "text", "text": "now put it in a table"})
    );
}

#[test]
fn anthropic_image_url_and_base64_blocks_are_normalized() {
    let body = json!({
        "model": "claude-x",
        "max_tokens": 16,
        "messages": [{"role": "user", "content": [
            {"type": "text", "text": "what are these?"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "aGk="}},
            {"type": "image", "source": {"type": "url", "url": "https://example.com/cat.png"}}
        ]}]
    });
    let normalized = decode(WireFormat::AnthropicMessages, &body);
    let content = normalized["messages"][0]["content"].as_array().unwrap();
    assert_eq!(
        content[0],
        json!({"type": "text", "text": "what are these?"})
    );
    // Switchyard preserves an Anthropic base64 source as a raw image block.
    assert_eq!(
        content[1],
        json!({
            "type": "image",
            "raw": {
                "type": "image",
                "source": {"type": "base64", "media_type": "image/png", "data": "aGk="}
            }
        })
    );
    assert_eq!(
        content[2],
        json!({
            "type": "image",
            "raw": {
                "type": "image",
                "source": {"type": "url", "url": "https://example.com/cat.png"}
            }
        })
    );
}

#[test]
fn openai_chat_image_data_url_decodes_to_image_block() {
    let body = json!({
        "model": "m",
        "messages": [{"role": "user", "content": [
            {"type": "text", "text": "describe"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,aGk="}}
        ]}]
    });
    let normalized = decode(WireFormat::OpenaiChat, &body);
    let content = normalized["messages"][0]["content"].as_array().unwrap();
    // Switchyard keeps the data URL as a URL image source.
    assert_eq!(
        content[1],
        json!({"type": "image", "url": "data:image/png;base64,aGk="})
    );
}

#[test]
fn openai_chat_base64_image_source_decodes_to_mime_and_data() {
    let body = json!({
        "model": "m",
        "messages": [{"role": "user", "content": [
            {"type": "text", "text": "describe"},
            {"type": "image_url", "image_url": {"url": "https://example.com/a.png"}}
        ]}]
    });
    let normalized = decode(WireFormat::OpenaiChat, &body);
    let content = normalized["messages"][0]["content"].as_array().unwrap();
    assert_eq!(
        content[1],
        json!({"type": "image", "url": "https://example.com/a.png"})
    );
}

#[test]
fn anthropic_tool_choice_variants() {
    let cases = [
        (json!({"type": "auto"}), json!("auto")),
        (json!({"type": "any"}), json!("required")),
        (json!({"type": "none"}), json!("none")),
        (
            json!({"type": "tool", "name": "get_weather"}),
            json!({"name": "get_weather"}),
        ),
    ];
    for (choice, expected) in cases {
        let body = json!({
            "model": "claude-x",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "hi"}],
            "tool_choice": choice
        });
        let normalized = decode(WireFormat::AnthropicMessages, &body);
        assert_eq!(
            normalized["tool_choice"], expected,
            "input tool_choice {choice}"
        );
    }
}

#[test]
fn openai_chat_tool_choice_none_required_tool_and_raw() {
    let tool = json!({"type": "function", "function": {"name": "get_weather", "parameters": {"type": "object"}}});
    for (choice, expected) in [
        (json!("none"), json!("none")),
        (json!("required"), json!("required")),
        (json!("auto"), json!("auto")),
        (
            json!({"type": "function", "function": {"name": "get_weather"}}),
            json!({"name": "get_weather"}),
        ),
    ] {
        let body = json!({
            "model": "m",
            "messages": [{"role": "user", "content": "hi"}],
            "tools": [tool.clone()],
            "tool_choice": choice
        });
        let normalized = decode(WireFormat::OpenaiChat, &body);
        assert_eq!(normalized["tool_choice"], expected, "{choice}");
    }

    // Raw choice: an unrecognized structured choice is preserved verbatim.
    let raw_choice = json!({
        "type": "allowed_tools",
        "mode": "auto",
        "tools": [{"type": "function", "function": {"name": "get_weather"}}]
    });
    let body = json!({
        "model": "m",
        "messages": [{"role": "user", "content": "hi"}],
        "tools": [tool],
        "tool_choice": raw_choice
    });
    let normalized = decode(WireFormat::OpenaiChat, &body);
    assert_eq!(normalized["tool_choice"], raw_choice);
}

#[test]
fn responses_function_call_and_output_multi_turn_replay() {
    let body = json!({
        "model": "m",
        "input": [
            {"role": "user", "content": [{"type": "input_text", "text": "weather in SF?"}]},
            {"type": "function_call", "call_id": "call_1", "name": "get_weather", "arguments": "{\"city\":\"SF\"}"},
            {"type": "function_call_output", "call_id": "call_1", "output": "sunny"},
            {"role": "user", "content": [{"type": "input_text", "text": "and NYC?"}]}
        ]
    });
    let normalized = decode(WireFormat::OpenaiResponses, &body);
    let messages = normalized["messages"].as_array().unwrap();
    assert!(
        messages.len() >= 3,
        "function_call + output replay produces messages: {normalized}"
    );
    let serialized = normalized.to_string();
    assert!(serialized.contains("\"tool_call\""), "{normalized}");
    assert!(serialized.contains("get_weather"), "{normalized}");
    assert!(serialized.contains("\"tool_result\""), "{normalized}");
    assert!(serialized.contains("sunny"), "{normalized}");
    assert!(serialized.contains("and NYC?"), "{normalized}");
    // The tool output message is role `tool`.
    let tool_message = messages
        .iter()
        .find(|message| message["content"].to_string().contains("tool_result"))
        .expect("tool result message");
    assert_eq!(tool_message["role"], "tool");
    assert_eq!(tool_message["content"][0]["tool_call_id"], "call_1");
}

#[test]
fn openai_chat_assistant_tool_calls_and_tool_role_replay() {
    let body = json!({
        "model": "m",
        "messages": [
            {"role": "system", "content": "be brief"},
            {"role": "user", "content": "weather?"},
            {"role": "assistant", "content": null, "tool_calls": [{
                "id": "call_1",
                "type": "function",
                "function": {"name": "get_weather", "arguments": "{\"city\":\"SF\"}"}
            }]},
            {"role": "tool", "tool_call_id": "call_1", "content": "sunny"},
            {"role": "user", "content": "thanks"}
        ]
    });
    let normalized = decode(WireFormat::OpenaiChat, &body);
    let messages = normalized["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 5);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[1]["role"], "user");
    assert_eq!(messages[2]["role"], "assistant");
    assert!(messages[2]["content"].to_string().contains("tool_call"));
    assert_eq!(messages[3]["role"], "tool");
    assert!(messages[3]["content"].to_string().contains("tool_result"));
    assert_eq!(messages[4]["role"], "user");
}

#[test]
fn tool_without_description_omits_description_key() {
    let body = json!({
        "model": "claude-x",
        "max_tokens": 16,
        "messages": [{"role": "user", "content": "hi"}],
        "tools": [
            {"name": "bare", "input_schema": {"type": "object", "properties": {}}},
            {"name": "documented", "description": "has docs", "input_schema": {"type": "object"}}
        ]
    });
    let normalized = decode(WireFormat::AnthropicMessages, &body);
    let tools = normalized["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    let bare = tools
        .iter()
        .find(|tool| tool["name"] == "bare")
        .expect("bare tool");
    assert!(bare.get("description").is_none(), "{bare}");
    assert_eq!(
        bare["parameters"],
        json!({"type": "object", "properties": {}})
    );
    let documented = tools
        .iter()
        .find(|tool| tool["name"] == "documented")
        .expect("documented tool");
    assert_eq!(documented["description"], "has docs");
}

#[test]
fn anthropic_response_round_trip_from_normalized_tool_call() {
    // Normalized tool-call response → Anthropic Messages client shape.
    let normalized = json!({
        "schema": "atomic-router.chat.response/v1",
        "message": {"role": "assistant", "content": [
            {"type": "text", "text": "calling"},
            {"type": "tool_call", "id": "toolu_1", "name": "get_weather", "arguments": "{\"city\":\"SF\"}"}
        ]},
        "finish_reason": "tool_calls",
        "usage": {"input_tokens": 3, "output_tokens": 4, "cached_input_tokens": 0, "measures": {}}
    });
    let bytes = serde_json::to_vec(&normalized).unwrap();
    assert_eq!(decode_chat_response(&bytes).unwrap(), normalized);
    let encoded = encode_chat_response(
        WireFormat::AnthropicMessages,
        "claude-x",
        &normalized,
        &Default::default(),
    )
    .unwrap();
    let content = encoded["content"].as_array().unwrap();
    let tool_use = content
        .iter()
        .find(|block| block["type"] == "tool_use")
        .expect("tool_use block");
    assert_eq!(tool_use["id"], "toolu_1");
    assert_eq!(tool_use["name"], "get_weather");
    assert_eq!(tool_use["input"], json!({"city": "SF"}));
    assert_eq!(encoded["stop_reason"], "tool_use");
}

#[test]
fn stream_encoder_tool_call_and_reasoning_events() {
    let mut encoder = ChatStreamEncoder::new(
        WireFormat::AnthropicMessages,
        "claude-x",
        Default::default(),
    );
    let mut out = Vec::new();
    for event in [
        json!({"schema": "atomic-router.chat.event/v1", "type": "start"}),
        json!({"schema": "atomic-router.chat.event/v1", "type": "reasoning_delta", "text": "thinking"}),
        json!({"schema": "atomic-router.chat.event/v1", "type": "text_delta", "text": "hi"}),
        json!({"schema": "atomic-router.chat.event/v1", "type": "tool_call_start", "index": 0, "id": "toolu_1", "name": "get_weather"}),
        json!({"schema": "atomic-router.chat.event/v1", "type": "tool_call_delta", "index": 0, "arguments_delta": "{\"city\":"}),
        json!({"schema": "atomic-router.chat.event/v1", "type": "tool_call_delta", "index": 0, "arguments_delta": "\"SF\"}"}),
        json!({"schema": "atomic-router.chat.event/v1", "type": "finish", "reason": "tool_calls"}),
    ] {
        let bytes = encoder.push(&event);
        assert!(!bytes.is_empty(), "event {event} emits a frame");
        out.extend_from_slice(&bytes);
    }
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("message_start"), "{text}");
    assert!(text.contains("thinking_delta"), "{text}");
    assert!(text.contains("tool_use"), "{text}");
    assert!(text.contains("get_weather"), "{text}");
    assert!(text.contains("message_stop"), "{text}");
}

#[test]
fn chat_event_and_response_envelope_errors() {
    for bytes in [b"not json".as_slice(), br#"{"schema":"nope"}"#.as_slice()] {
        let error = decode_chat_response(bytes).unwrap_err();
        assert_eq!(error.kind, ErrorKind::ChainExhausted);
        let error = parse_chat_event(bytes).unwrap_err();
        assert_eq!(error.kind, ErrorKind::ChainExhausted);
    }
    let error = parse_chat_event(br#"{"schema":"atomic-router.chat.event/v1","type":"bogus"}"#)
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
    let error = parse_chat_event(br#"{"schema":"atomic-router.chat.event/v1"}"#).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
    let ok =
        parse_chat_event(br#"{"schema":"atomic-router.chat.event/v1","type":"usage"}"#).unwrap();
    assert_eq!(ok["type"], "usage");
}

#[test]
fn audio_envelope_error_branches() {
    // TTS request: non-object body and missing model.
    let error = decode_audio_tts_request(&json!("nope")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    let error = decode_audio_tts_request(&json!({"input": "hi"})).unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.details, Some(json!({"field": "model"})));

    // TTS response: bad JSON, wrong schema, missing/invalid base64, missing/bad mime.
    let error = decode_audio_tts_response(b"not json").unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
    let error = decode_audio_tts_response(br#"{"schema":"other"}"#).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
    let error = decode_audio_tts_response(
        br#"{"schema":"atomic-router.audio_tts.response/v1","mime":"audio/mpeg"}"#,
    )
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
    let error = decode_audio_tts_response(
        br#"{"schema":"atomic-router.audio_tts.response/v1","audio_base64":"***","mime":"audio/mpeg"}"#,
    )
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
    let error = decode_audio_tts_response(
        br#"{"schema":"atomic-router.audio_tts.response/v1","audio_base64":"aGk="}"#,
    )
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
    let error = decode_audio_tts_response(
        br#"{"schema":"atomic-router.audio_tts.response/v1","audio_base64":"aGk=","mime":"bad\nmime"}"#,
    )
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);

    // STT response: bad JSON, wrong schema, missing text.
    let error = decode_audio_stt_response(b"not json").unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
    let error = decode_audio_stt_response(br#"{"schema":"other","text":"x"}"#).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
    let error = decode_audio_stt_response(br#"{"schema":"atomic-router.audio_stt.response/v1"}"#)
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ChainExhausted);
}

#[test]
fn prompt_text_collects_tool_result_tool_calls_and_arguments() {
    let request = json!({
        "messages": [
            {"role": "assistant", "content": [
                {"type": "tool_call", "name": "search_images", "arguments": {"query": "red panda"}}
            ]},
            {"role": "tool", "content": [
                {"type": "tool_result", "result": {"text": "a PHOTO of a cat"}}
            ]},
            {"role": "user", "content": [{"type": "image", "url": "https://example.com/ignored.png"}]}
        ]
    });
    let text = request_text(&request);
    assert!(text.contains("search_images"), "{text}");
    assert!(text.contains("red panda"), "{text}");
    assert!(text.contains("a photo of a cat"), "{text}");
    // Structural strings (url) are not collected.
    assert!(!text.contains("ignored.png"), "{text}");

    // Non-message fields are ignored and `input`/`result` strings are collected.
    let request = json!({
        "model": "should-not-match",
        "messages": "plain string message"
    });
    let text = request_text(&request);
    assert!(text.contains("plain string message"), "{text}");
    assert!(!text.contains("should-not-match"), "{text}");
    assert_eq!(estimate_prompt_tokens(&json!({"a": "b"})), 3);
}
