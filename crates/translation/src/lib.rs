//! Switchyard adapter: client wire format ↔ router-owned normalized JSON payloads,
//! extensions, tool helpers and error mapping (D2, D13, D60, D75, D88, D103, D108).
//! Only this crate imports Switchyard.

pub mod audio;
pub mod chat;
pub mod decisions;
pub mod embedding;
pub mod errors;
pub mod extensions;
pub mod prompt;
pub mod tools;

pub use audio::{
    DecodedAudioTts, DecodedAudioTtsResponse, decode_audio_stt_response, decode_audio_tts_request,
    decode_audio_tts_response, encode_audio_stt_request, encode_audio_stt_response,
};
pub use chat::{
    ChatStreamEncoder, DecodedChat, decode_chat_request, decode_chat_response,
    encode_chat_response, inject_system_prompt, parse_chat_event, protocol_error,
    switchyard_format,
};
pub use decisions::{
    DecodedDecision, decode_decision_request, decode_decision_response, encode_decision_response,
};
pub use embedding::{
    DecodedEmbedding, decode_embedding_request, decode_embedding_response,
    encode_embedding_response,
};
pub use errors::{error_body, mid_stream_error_body};
pub use extensions::Extensions;
pub use prompt::{estimate_prompt_tokens, request_text};
pub use tools::{
    CatalogTool, CatalogToolMode, CatalogToolRef, ToolCall, ToolCallCollector, apply_catalog_tools,
    arguments_string, assistant_message, assistant_message_from_content, complete_tool_calls,
    merge_catalog_tools, merge_catalog_tools_with_mode, opaque_error_text, opaque_request,
    parse_arguments, select_catalog_tool_indices, select_catalog_tools_for_merge,
    tool_matches_request, tool_result_content, tool_result_message, usage_json,
};
