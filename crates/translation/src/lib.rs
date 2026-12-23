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
pub use tools::{CatalogTool, merge_catalog_tools};
