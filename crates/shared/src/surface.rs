//! Surface, wire-format and kind enums — the code's names (glossary, D54, D95).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

macro_rules! string_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident { $($variant:ident => $text:literal $(,)?)* }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant,)*
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: &'static [$name] = &[$($name::$variant,)*];

            /// The canonical token used in SQLite and JSON.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text,)*
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = String;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($text => Ok($name::$variant),)*
                    other => Err(format!("unknown {} token: {other}", stringify!($name))),
                }
            }
        }
    };
}

string_enum! {
    /// A class of agent need (glossary). Canonical snake_case tokens (D95).
    pub enum Surface {
        Chat => "chat",
        Realtime => "realtime",
        Decision => "decision",
        AudioTts => "audio_tts",
        AudioStt => "audio_stt",
        Embedding => "embedding",
        Tool => "tool",
        Media => "media",
    }
}

impl Surface {
    /// True for a standardized model surface; false for an opaque entry kind.
    pub fn is_standardized(self) -> bool {
        !self.is_opaque()
    }

    /// True for the opaque entry kinds `tool` and `media`.
    pub fn is_opaque(self) -> bool {
        matches!(self, Surface::Tool | Surface::Media)
    }
}

string_enum! {
    /// The kind of an opaque entry.
    pub enum EntryKind {
        Tool => "tool",
        Media => "media",
    }
}

impl From<EntryKind> for Surface {
    fn from(kind: EntryKind) -> Self {
        match kind {
            EntryKind::Tool => Surface::Tool,
            EntryKind::Media => Surface::Media,
        }
    }
}

string_enum! {
    /// An API shape a client speaks natively (glossary).
    pub enum WireFormat {
        OpenaiChat => "openai_chat",
        OpenaiResponses => "openai_responses",
        AnthropicMessages => "anthropic_messages",
        OpenaiRealtime => "openai_realtime",
        OpenaiAudio => "openai_audio",
        OpenaiEmbeddings => "openai_embeddings",
        Decisions => "decisions",
        OpenaiImages => "openai_images",
        Mcp => "mcp",
    }
}

string_enum! {
    /// The kind of a plugin setting descriptor (D73).
    pub enum SettingKind {
        String => "string",
        Secret => "secret",
        Bool => "bool",
        Number => "number",
        Url => "url",
        Oauth => "oauth",
    }
}

string_enum! {
    /// Where a plugin module came from (D77).
    pub enum PluginSource {
        Github => "github",
        Local => "local",
    }
}

string_enum! {
    /// Plugin record status (`plugins.status`).
    pub enum PluginStatus {
        Active => "active",
        Error => "error",
        Incompatible => "incompatible",
    }
}

string_enum! {
    /// Who owns the effective price of a model or entry row (D62).
    pub enum PriceSource {
        Plugin => "plugin",
        Operator => "operator",
    }
}

string_enum! {
    /// `requests.kind`.
    pub enum RequestKind {
        Chat => "chat",
        Realtime => "realtime",
        Decision => "decision",
        AudioTts => "audio_tts",
        AudioStt => "audio_stt",
        Embedding => "embedding",
        Image => "image",
        McpTool => "mcp_tool",
    }
}

string_enum! {
    /// `requests.status`.
    pub enum RequestStatus {
        Ok => "ok",
        Error => "error",
        Cancelled => "cancelled",
    }
}

string_enum! {
    /// `request_attempts.kind`.
    pub enum AttemptKind {
        Model => "model",
        Tool => "tool",
        Media => "media",
    }
}

string_enum! {
    /// `request_attempts.status`.
    pub enum AttemptStatus {
        Ok => "ok",
        Error => "error",
        Timeout => "timeout",
        Cancelled => "cancelled",
    }
}

/// The closed set of model capabilities (provider-contract.md, D86).
pub const CAPABILITIES: [&str; 6] = [
    "streaming",
    "tools",
    "vision",
    "reasoning",
    "audio_in",
    "audio_out",
];

/// True when `value` is one of the closed-set capabilities.
pub fn is_capability(value: &str) -> bool {
    CAPABILITIES.contains(&value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_round_trip() {
        for surface in Surface::ALL {
            let token = surface.as_str();
            assert_eq!(token.parse::<Surface>().unwrap(), *surface);
            let json = serde_json::to_string(surface).unwrap();
            assert_eq!(json, format!("\"{token}\""));
        }
        assert_eq!(Surface::AudioTts.as_str(), "audio_tts");
        assert_eq!("tool".parse::<Surface>().unwrap(), Surface::Tool);
        assert!("audio-tts".parse::<Surface>().is_err());
        assert_eq!(WireFormat::OpenaiChat.as_str(), "openai_chat");
        assert_eq!(SettingKind::Url.as_str(), "url");
        assert_eq!(RequestKind::McpTool.as_str(), "mcp_tool");
        assert_eq!(RequestKind::Image.as_str(), "image");
        assert_eq!(WireFormat::OpenaiImages.as_str(), "openai_images");
        assert_eq!(Surface::from(EntryKind::Media), Surface::Media);
    }

    #[test]
    fn capability_membership() {
        assert!(is_capability("streaming"));
        assert!(is_capability("audio_out"));
        assert!(!is_capability("embedding"));
    }
}
