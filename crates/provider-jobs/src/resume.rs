//! Deterministic resume helpers (D151): the brief (profile + target + required sections +
//! the anti-slop checklist) and the anti-slop validation list — required headings, banned
//! clichés, first-person pronouns, long bullets, `[MISSING: …]` markers, dates present and
//! at least one quantified achievement. The agent writes the prose; nothing here calls a
//! model.

use serde_json::{Value, json};

pub(crate) const REQUIRED_SECTIONS: [&str; 5] = [
    "name/contact",
    "summary",
    "experience",
    "skills",
    "education",
];

/// D151's banned clichés (checked case-insensitively, hyphen/space variants too).
pub(crate) const BANNED_PHRASES: [&str; 11] = [
    "passionate",
    "results-driven",
    "detail-oriented",
    "dynamic professional",
    "proven track record",
    "leverage",
    "spearhead",
    "synergy",
    "rockstar",
    "ninja",
    "wear many hats",
];

pub(crate) const FIRST_PERSON: [&str; 10] = [
    "i",
    "me",
    "my",
    "mine",
    "myself",
    "we",
    "our",
    "ours",
    "ourselves",
    "us",
];

pub(crate) const MAX_BULLET_CHARS: usize = 220;

pub(crate) const ANTI_SLOP_RULES: [&str; 9] = [
    "Truthful only: every fact comes from the profile (or the user's answer); gaps are [MISSING: …], never invented.",
    "Modern single-column reverse-chronological layout; headline = target role.",
    "A 2–3 line summary that says what the candidate does and the strongest evidence.",
    "Bullets start with a concrete past-tense verb + object + outcome, one line each (≤ ~220 chars), quantifying only numbers from the profile.",
    "No banned clichés: passionate, results-driven, detail-oriented, dynamic professional, proven track record, leverage, spearhead, synergy, rockstar, ninja, wear many hats.",
    "No adjectives without evidence, no first-person pronouns, no buzzword keyword salad.",
    "ATS-safe headings (Summary, Experience, Skills, Education) and no tables, columns or graphics.",
    "Dates as Mon YYYY – Mon YYYY.",
    "One page per ~10 years of experience.",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Warning {
    pub code: &'static str,
    pub message: String,
}

impl Warning {
    fn new(code: &'static str, message: impl Into<String>) -> Warning {
        Warning {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn to_value(&self) -> Value {
        json!({"code": self.code, "message": self.message})
    }
}

pub(crate) fn brief(
    profile: &Value,
    format: &str,
    target_role: Option<&str>,
    target_company: Option<&str>,
    job_id: Option<&str>,
) -> Value {
    json!({
        "format": format,
        "profile": profile,
        "target": {
            "role": target_role,
            "company": target_company,
            "job_id": job_id,
        },
        "required_sections": REQUIRED_SECTIONS,
        "anti_slop": {
            "rules": ANTI_SLOP_RULES,
            "banned_phrases": BANNED_PHRASES,
            "first_person_pronouns": FIRST_PERSON,
            "max_bullet_chars": MAX_BULLET_CHARS,
        },
    })
}

fn heading_lines(text: &str) -> Vec<(bool, String)> {
    // (is_markdown_heading, normalized text)
    text.lines()
        .map(|line| {
            let trimmed = line.trim();
            let (is_heading, rest) = match trimmed.strip_prefix('#') {
                Some(rest) => (true, rest.trim_start_matches('#').trim()),
                None => (false, trimmed),
            };
            let normalized = rest.trim_end_matches(':').trim().to_ascii_lowercase();
            (is_heading, normalized)
        })
        .collect()
}

fn has_heading(text: &str, keywords: &[&str]) -> bool {
    for (is_markdown, line) in heading_lines(text) {
        if line.is_empty() {
            continue;
        }
        let matches = keywords.iter().any(|keyword| {
            line == *keyword
                || line
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| word == *keyword)
        });
        if !matches {
            continue;
        }
        if is_markdown {
            return true;
        }
        if line.chars().count() <= 60 && !line.ends_with('.') {
            return true;
        }
    }
    false
}

fn has_email(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '<' | '>'))
        .any(|token| {
            let token = token.trim_matches(|c: char| matches!(c, '.' | ':' | '"' | '\''));
            match token.split_once('@') {
                Some((local, domain)) => {
                    !local.is_empty()
                        && domain.contains('.')
                        && !domain.starts_with('.')
                        && !domain.ends_with('.')
                }
                None => false,
            }
        })
}

fn has_phone(text: &str) -> bool {
    let digits = text.chars().filter(char::is_ascii_digit).count();
    digits >= 7
}

fn has_name(text: &str) -> bool {
    let Some(first) = text.lines().find(|line| !line.trim().is_empty()) else {
        return false;
    };
    let cleaned = first.trim().trim_start_matches('#').trim();
    if cleaned.is_empty() || cleaned.chars().count() > 80 {
        return false;
    }
    let lower = cleaned.to_ascii_lowercase();
    if ["summary", "experience", "skills", "education", "name"]
        .iter()
        .any(|heading| lower.trim_end_matches(':') == *heading)
    {
        return false;
    }
    cleaned.chars().any(char::is_alphabetic) && !cleaned.starts_with(['-', '*', '•'])
}

fn contains_phrase(text_lower: &str, phrase: &str) -> bool {
    if text_lower.contains(phrase) {
        return true;
    }
    let hyphenated = phrase.replace(' ', "-");
    if hyphenated != phrase && text_lower.contains(&hyphenated) {
        return true;
    }
    let spaced = phrase.replace('-', " ");
    spaced != phrase && text_lower.contains(&spaced)
}

fn tokens(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphabetic())
        .filter(|token| !token.is_empty())
        .collect()
}

const MONTHS: [&str; 24] = [
    "jan",
    "feb",
    "mar",
    "apr",
    "may",
    "jun",
    "jul",
    "aug",
    "sep",
    "oct",
    "nov",
    "dec",
    "january",
    "february",
    "march",
    "april",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "may",
];

fn year_token(token: &str) -> Option<u32> {
    let digits: String = token
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    if digits.len() != 4 {
        return None;
    }
    let year: u32 = digits.parse().ok()?;
    (1950..=2100).contains(&year).then_some(year)
}

fn has_date(text: &str) -> bool {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '|' | '•'))
        .filter(|word| !word.is_empty())
        .collect();
    for (index, word) in words.iter().enumerate() {
        let lower = word
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_ascii_lowercase();
        if !MONTHS.iter().any(|month| {
            lower == *month
                || lower.starts_with(month)
                    && lower.chars().count() > 3
                    && month.len() >= 3
                    && lower.starts_with(month)
        }) {
            continue;
        }
        if year_token(word).is_some() {
            return true;
        }
        if let Some(next) = words.get(index + 1)
            && year_token(next).is_some()
        {
            return true;
        }
    }
    for pair in words.windows(2) {
        if let (Some(_), Some(_)) = (year_token(pair[0]), year_token(pair[1])) {
            return true;
        }
    }
    false
}

fn strip_dates(line: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut index = 0;
    while index < words.len() {
        let lower = words[index]
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_ascii_lowercase();
        let is_month = MONTHS
            .iter()
            .any(|month| lower == *month || (month.len() >= 3 && lower.starts_with(month)));
        if is_month {
            if let Some(next) = words.get(index + 1)
                && year_token(next).is_some()
            {
                index += 2;
                continue;
            }
            if year_token(words[index]).is_some() {
                index += 1;
                continue;
            }
        }
        if year_token(words[index]).is_some() {
            index += 1;
            continue;
        }
        out.push(words[index].to_string());
        index += 1;
    }
    out.join(" ")
}

fn bullet_content(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    for marker in ["- ", "* ", "• ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            return Some(rest.trim());
        }
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let rest = trimmed[digits..].trim_start();
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some(rest.trim());
        }
    }
    None
}

fn has_metric(text: &str) -> bool {
    for line in text.lines() {
        let Some(content) = bullet_content(line) else {
            continue;
        };
        let stripped = strip_dates(content);
        if stripped.chars().any(|c| c.is_ascii_digit())
            || stripped.contains('%')
            || stripped.contains('$')
            || stripped.contains('€')
            || stripped.contains('£')
            || stripped.contains('×')
        {
            return true;
        }
    }
    false
}

/// D151 anti-slop validation list; empty warnings means `ok: true`.
pub(crate) fn validate_resume(resume: &str) -> Vec<Warning> {
    let lower = resume.to_ascii_lowercase();
    let mut warnings = Vec::new();

    if !(has_name(resume) && (has_email(resume) || has_phone(resume))) {
        warnings.push(Warning::new(
            "missing_heading",
            "missing name/contact section: add your name and an email or phone",
        ));
    }
    for (section, keywords) in [
        ("summary", &["summary", "objective"][..]),
        ("experience", &["experience", "employment"][..]),
        ("skills", &["skills"][..]),
        ("education", &["education"][..]),
    ] {
        if !has_heading(resume, keywords) {
            warnings.push(Warning::new(
                "missing_heading",
                format!("missing required `{section}` heading"),
            ));
        }
    }

    for phrase in BANNED_PHRASES {
        if contains_phrase(&lower, phrase) {
            warnings.push(Warning::new(
                "banned_phrase",
                format!("banned cliché `{phrase}`: replace it with concrete evidence"),
            ));
        }
    }

    let mut flagged_pronouns: Vec<String> = Vec::new();
    for token in tokens(resume) {
        let lower_token = token.to_ascii_lowercase();
        if FIRST_PERSON.contains(&lower_token.as_str()) {
            // Skip the country abbreviation "US".
            if lower_token == "us" && token.chars().all(|c| !c.is_ascii_lowercase()) {
                continue;
            }
            if !flagged_pronouns.contains(&lower_token) {
                flagged_pronouns.push(lower_token.clone());
                warnings.push(Warning::new(
                    "first_person",
                    format!("first-person pronoun `{token}`: rewrite in implied first person"),
                ));
            }
        }
    }

    for (index, line) in resume.lines().enumerate() {
        if let Some(content) = bullet_content(line)
            && content.chars().count() > MAX_BULLET_CHARS
        {
            warnings.push(Warning::new(
                "long_bullet",
                format!(
                    "bullet on line {} is {} characters (max ~{MAX_BULLET_CHARS})",
                    index + 1,
                    content.chars().count()
                ),
            ));
        }
    }

    if resume.contains("[MISSING:") || resume.contains("[missing:") {
        warnings.push(Warning::new(
            "missing_marker",
            "unresolved [MISSING: …] marker: ask the user for the fact or remove the claim",
        ));
    }

    if !has_date(resume) {
        warnings.push(Warning::new(
            "missing_dates",
            "no dates found: write dates as Mon YYYY – Mon YYYY",
        ));
    }

    if !has_metric(resume) {
        warnings.push(Warning::new(
            "no_metric",
            "no quantified achievement found: add at least one bullet with a number, %, $ or similar from the profile",
        ));
    }

    warnings
}

/// Plain-text rendering for `format: "text"` (drops markdown heading/emphasis markers).
pub(crate) fn plain_text(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    for (index, line) in markdown.lines().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let mut stripped = line;
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim_start();
            out.push_str(heading);
            continue;
        }
        while let Some(rest) = stripped.strip_prefix("**") {
            if let Some(end) = rest.find("**") {
                out.push_str(&rest[..end]);
                stripped = &rest[end + 2..];
            } else {
                break;
            }
        }
        if stripped == line {
            out.push_str(line);
        } else {
            out.push_str(&stripped.replace("__", ""));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good_resume() -> &'static str {
        "Ada Lovelace\nada@example.com | +44 20 7946 0958\n\n## Summary\n\
         Mathematician building analytical engines.\n\n## Experience\n\
         - Built a calculation pipeline for 12 test programs, cutting manual work by 40% (Jan 2020 – Mar 2022)\n\
         - Wrote notes on the Analytical Engine\n\n## Skills\nRust, Python, Algorithms\n\n## Education\n\
         BA Mathematics, University of London (Sep 2016 – Jun 2019)\n"
    }

    fn codes(resume: &str) -> Vec<&'static str> {
        validate_resume(resume)
            .into_iter()
            .map(|w| w.code)
            .collect()
    }

    #[test]
    fn clean_resume_has_no_warnings() {
        assert_eq!(validate_resume(good_resume()), Vec::new());
    }

    #[test]
    fn flags_banned_phrase() {
        let resume = good_resume().replace("Wrote notes", "Passionate about notes");
        let warnings = validate_resume(&resume);
        assert!(
            warnings
                .iter()
                .any(|w| w.code == "banned_phrase" && w.message.contains("passionate"))
        );
        let resume = good_resume().replace("Wrote notes", "Results driven notes");
        assert!(
            validate_resume(&resume)
                .iter()
                .any(|w| w.code == "banned_phrase")
        );
    }

    #[test]
    fn flags_first_person_pronouns() {
        let resume = good_resume().replace("Wrote notes", "I wrote my notes");
        let warnings = validate_resume(&resume);
        assert!(warnings.iter().any(|w| w.code == "first_person"));
        // "US" as a country is not flagged.
        let resume = good_resume().replace("Wrote notes", "Wrote notes for US teams");
        assert!(
            !validate_resume(&resume)
                .iter()
                .any(|w| w.code == "first_person")
        );
    }

    #[test]
    fn flags_long_bullet_missing_marker_and_missing_metric() {
        let long = format!("- {}", "x".repeat(230));
        let resume = good_resume().replace("Wrote notes", &long);
        assert!(codes(&resume).contains(&"long_bullet"));

        let resume = good_resume().replace("Wrote notes", "Wrote notes [MISSING: degree date]");
        assert!(codes(&resume).contains(&"missing_marker"));
        // A missing marker has no digit, so the remaining metric bullet still counts.

        let resume = "Ada Lovelace\nada@example.com\n\nSummary\nAnalyst.\n\nExperience\n- Wrote notes\n\nSkills\nRust\n\nEducation\nBA\n\nDates\nJan 2020 – Jan 2021";
        let warnings = codes(resume);
        assert!(warnings.contains(&"no_metric"));
    }

    #[test]
    fn flags_missing_sections_and_dates() {
        let resume = "Summary\nOnly a summary.\n";
        let warnings = codes(resume);
        assert!(warnings.contains(&"missing_heading"));
        assert!(warnings.contains(&"missing_dates"));
        assert!(warnings.contains(&"no_metric"));
        assert!(!warnings.contains(&"missing_marker"));
    }

    #[test]
    fn brief_lists_sections_banned_phrases_and_target() {
        let value = brief(
            &json!({"full_name": "Ada"}),
            "markdown",
            Some("Engineer"),
            Some("Acme"),
            Some("job1"),
        );
        assert_eq!(
            value["required_sections"]
                .as_array()
                .expect("sections")
                .len(),
            5
        );
        assert_eq!(
            value["anti_slop"]["banned_phrases"]
                .as_array()
                .expect("phrases")
                .len(),
            11
        );
        assert_eq!(value["target"]["role"], "Engineer");
        assert_eq!(value["target"]["company"], "Acme");
        assert_eq!(value["target"]["job_id"], "job1");
        assert_eq!(value["format"], "markdown");
    }

    #[test]
    fn plain_text_strips_markdown_headings_and_emphasis() {
        let text = plain_text("## Summary\n**Built** engines with __care__\n- bullet");
        assert_eq!(text, "Summary\nBuilt engines with care\n- bullet");
    }
}
