//! Small English stopword table shared by `search_tool` query building (D204) and the
//! `[tools] merge = "matching"` word matcher (D205).

/// Common function words that carry no catalog meaning in natural-language prompts.
pub const STOPWORDS: &[&str] = &[
    "a",
    "about",
    "after",
    "again",
    "all",
    "also",
    "am",
    "an",
    "and",
    "any",
    "are",
    "as",
    "at",
    "be",
    "because",
    "been",
    "before",
    "being",
    "below",
    "between",
    "both",
    "but",
    "by",
    "can",
    "could",
    "did",
    "do",
    "does",
    "doing",
    "down",
    "during",
    "each",
    "exactly",
    "few",
    "for",
    "from",
    "further",
    "get",
    "had",
    "has",
    "have",
    "having",
    "he",
    "her",
    "here",
    "hers",
    "herself",
    "him",
    "himself",
    "his",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "itself",
    "just",
    "like",
    "make",
    "me",
    "more",
    "most",
    "must",
    "my",
    "myself",
    "need",
    "no",
    "nor",
    "not",
    "now",
    "of",
    "off",
    "on",
    "once",
    "one",
    "only",
    "or",
    "other",
    "our",
    "ours",
    "ourselves",
    "out",
    "over",
    "own",
    "please",
    "reply",
    "same",
    "say",
    "she",
    "should",
    "so",
    "some",
    "such",
    "tell",
    "than",
    "that",
    "the",
    "their",
    "theirs",
    "them",
    "themselves",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "through",
    "to",
    "too",
    "under",
    "until",
    "up",
    "use",
    "using",
    "very",
    "via",
    "want",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "whom",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
    "yours",
    "yourself",
    "yourselves",
];

/// True when `word` (already lowercase) is a stopword.
pub fn is_stopword(word: &str) -> bool {
    STOPWORDS.binary_search(&word).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopword_table_is_sorted_and_contains_common_words() {
        assert!(STOPWORDS.windows(2).all(|pair| pair[0] < pair[1]));
        for word in ["with", "from", "exactly", "the", "and", "of", "please"] {
            assert!(is_stopword(word), "{word}");
        }
        for word in ["image", "echo", "cat", "generate", "router"] {
            assert!(!is_stopword(word), "{word}");
        }
    }
}

/// Upper bound on an upstream/provider error message kept in a router error and in
/// `requests.error_message` / `request_attempts.error_message`.
pub const MAX_ERROR_MESSAGE_CHARS: usize = 200;

/// Sanitizes an upstream/provider error text before it becomes a router error message
/// (S-07): control characters (newlines, tabs, NULs) become single spaces, runs of
/// whitespace collapse to one space, and the result is capped at
/// [`MAX_ERROR_MESSAGE_CHARS`] characters (with a trailing `…` when truncated). Never
/// truncates inside a UTF-8 scalar.
pub fn sanitize_error_text(message: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut last_space = false;
    let mut count = 0usize;
    let mut truncated = false;
    for ch in message.chars() {
        let ch = if ch.is_control() || ch == '\n' || ch == '\r' || ch == '\t' {
            ' '
        } else {
            ch
        };
        if ch == ' ' {
            if out.is_empty() || last_space {
                continue;
            }
            last_space = true;
        } else {
            last_space = false;
        }
        if count >= max_chars {
            truncated = true;
            break;
        }
        out.push(ch);
        count += 1;
    }
    let trimmed = out.trim_end().to_string();
    if truncated {
        let mut capped: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        capped.push('…');
        capped
    } else {
        trimmed
    }
}

#[cfg(test)]
mod sanitize_tests {
    use super::sanitize_error_text;

    #[test]
    fn sanitize_error_text_strips_controls_and_caps() {
        assert_eq!(
            sanitize_error_text("bad  request\nerror\t", 200),
            "bad request error"
        );
        assert_eq!(sanitize_error_text("  \r\n ", 200), "");
        let long = "x".repeat(500);
        let out = sanitize_error_text(&long, 200);
        assert_eq!(out.chars().count(), 200);
        assert!(out.ends_with('…'));
        assert_eq!(sanitize_error_text("slow down", 200), "slow down");
    }
}
