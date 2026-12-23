//! Switchyard adapter: client wire format ↔ router-owned normalized JSON payloads,
//! extensions, tool helpers and error mapping (D2, D13, D60, D75, D88, D103, D108).
//! Only this crate imports Switchyard.

pub mod chat;
pub mod errors;
pub mod extensions;
pub mod tools;

pub use chat::{
    ChatStreamEncoder, DecodedChat, decode_chat_request, decode_chat_response,
    encode_chat_response, parse_chat_event, protocol_error, switchyard_format,
};
pub use errors::{error_body, mid_stream_error_body};
pub use extensions::Extensions;
pub use tools::{
    CatalogTool, ToolCall, ToolCallCollector, arguments_string, assistant_message,
    assistant_message_from_content, complete_tool_calls, merge_catalog_tools, opaque_error_text,
    opaque_request, parse_arguments, tool_result_content, tool_result_message, usage_json,
};
