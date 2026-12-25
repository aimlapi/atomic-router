//! Interview state for the `jobs` combo plugin (D151): the persisted `/data/profile.json`
//! skeleton, fixed field list + templated next question, type-checked shallow merge,
//! ingest suggestions (`/data/profile_suggestions.json`) and atomic writes.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::{ProviderError, provider_error};

pub(crate) const PROFILE_FILE: &str = "profile.json";
pub(crate) const SUGGESTIONS_FILE: &str = "profile_suggestions.json";

pub(crate) const TOP_FIELDS: [&str; 10] = [
    "full_name",
    "email",
    "phone",
    "location",
    "links",
    "summary",
    "experience",
    "education",
    "skills",
    "preferences",
];
pub(crate) const PREFERENCE_FIELDS: [&str; 6] = [
    "target_titles",
    "locations",
    "work_arrangement",
    "seniority",
    "salary_floor",
    "visa",
];

/// The fixed missing-field order and the templated interview question for each (D151).
const QUESTIONS: [(&str, &str); 14] = [
    ("full_name", "What is your full name?"),
    (
        "email",
        "Which email address should employers use to reach you?",
    ),
    (
        "phone",
        "Which phone number should employers use (with country code)?",
    ),
    (
        "location",
        "Where are you based (city, region, country) and what is your work authorization?",
    ),
    (
        "summary",
        "In two or three lines, what do you do and what is your strongest evidence?",
    ),
    (
        "experience",
        "Walk me through your work experience: title, company, dates, responsibilities and achievements.",
    ),
    (
        "education",
        "What is your education (degree, school, dates)?",
    ),
    (
        "skills",
        "Which concrete skills and tools do you use (no buzzwords)?",
    ),
    (
        "preferences.target_titles",
        "Which job titles are you targeting?",
    ),
    (
        "preferences.locations",
        "Which locations do you want to work in (or Remote)?",
    ),
    (
        "preferences.work_arrangement",
        "Do you prefer Remote, Hybrid or In-Person work?",
    ),
    (
        "preferences.seniority",
        "What seniority level are you targeting (Entry, Junior, Mid, Senior, Executive)?",
    ),
    (
        "preferences.salary_floor",
        "What is your minimum salary (amount and currency)?",
    ),
    ("preferences.visa", "Do you need visa sponsorship?"),
];

pub(crate) fn empty_profile() -> Value {
    json!({
        "full_name": null,
        "email": null,
        "phone": null,
        "location": null,
        "links": [],
        "summary": null,
        "experience": [],
        "education": [],
        "skills": [],
        "preferences": {
            "target_titles": [],
            "locations": [],
            "work_arrangement": null,
            "seniority": null,
            "salary_floor": null,
            "visa": null
        }
    })
}

fn object_mut(value: &mut Value) -> &mut Map<String, Value> {
    value
        .as_object_mut()
        .expect("profile is always a JSON object")
}

/// Fills any absent keys from the empty skeleton so reads tolerate older/partial files.
fn fill_skeleton(value: &Value) -> Value {
    let mut out = empty_profile();
    let Some(map) = value.as_object() else {
        return out;
    };
    for key in TOP_FIELDS {
        if let Some(found) = map.get(key) {
            if key == "preferences" {
                let mut prefs = out["preferences"].clone();
                if let Some(found) = found.as_object() {
                    for pref in PREFERENCE_FIELDS {
                        if let Some(value) = found.get(pref) {
                            object_mut(&mut prefs).insert(pref.to_string(), value.clone());
                        }
                    }
                }
                out["preferences"] = prefs;
            } else {
                out[key] = found.clone();
            }
        }
    }
    out
}

pub(crate) fn load_profile(dir: &Path) -> Value {
    let Ok(bytes) = std::fs::read(dir.join(PROFILE_FILE)) else {
        return empty_profile();
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => fill_skeleton(&value),
        Err(_) => empty_profile(),
    }
}

fn write_json_atomic(dir: &Path, file: &str, value: &Value) -> Result<(), ProviderError> {
    let bytes = serde_json::to_vec(value)
        .map_err(|error| provider_error(500, "internal", format!("serialize {file}: {error}")))?;
    crate::fsutil::write_bytes_atomic(dir, file, &bytes)
}

pub(crate) fn save_profile(dir: &Path, profile: &Value) -> Result<(), ProviderError> {
    write_json_atomic(dir, PROFILE_FILE, profile)
}

pub(crate) fn clear_profile(dir: &Path) -> Result<(), ProviderError> {
    match std::fs::remove_file(dir.join(PROFILE_FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(provider_error(
            500,
            "internal",
            format!("remove profile: {error}"),
        )),
    }
}

pub(crate) fn save_suggestions(dir: &Path, suggestions: &Value) -> Result<(), ProviderError> {
    write_json_atomic(dir, SUGGESTIONS_FILE, suggestions)
}

pub(crate) fn load_suggestions(dir: &Path) -> Option<Value> {
    let bytes = std::fs::read(dir.join(SUGGESTIONS_FILE)).ok()?;
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) if value.is_object() => Some(value),
        _ => None,
    }
}

pub(crate) fn clear_suggestions(dir: &Path) -> Result<(), ProviderError> {
    match std::fs::remove_file(dir.join(SUGGESTIONS_FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(provider_error(
            500,
            "internal",
            format!("remove profile suggestions: {error}"),
        )),
    }
}

fn field_value<'a>(profile: &'a Value, field: &str) -> Option<&'a Value> {
    if let Some(key) = field.strip_prefix("preferences.") {
        profile.get("preferences").and_then(|prefs| prefs.get(key))
    } else {
        profile.get(field)
    }
}

fn is_empty(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.trim().is_empty(),
        Some(Value::Array(items)) => items.is_empty(),
        Some(Value::Object(map)) => map.is_empty(),
        Some(Value::Bool(_)) => false,
        Some(Value::Number(_)) => false,
    }
}

pub(crate) fn missing_fields(profile: &Value) -> Vec<Value> {
    QUESTIONS
        .iter()
        .filter(|(field, _)| is_empty(field_value(profile, field)))
        .map(|(field, question)| json!({"field": field, "question": question}))
        .collect()
}

pub(crate) fn profile_view(profile: &Value) -> Value {
    let missing = missing_fields(profile);
    let next_question = missing
        .first()
        .and_then(|item| item.get("question"))
        .cloned()
        .unwrap_or(Value::Null);
    json!({
        "profile": profile,
        "complete": missing.is_empty(),
        "missing": missing,
        "next_question": next_question,
    })
}

fn invalid(message: impl Into<String>) -> ProviderError {
    provider_error(400, "invalid_request", message)
}

fn string_or_null(value: &Value, field: &str) -> Result<(), ProviderError> {
    if value.is_null() || value.is_string() {
        Ok(())
    } else {
        Err(invalid(format!("`{field}` must be a string or null")))
    }
}

fn string_array_or_null(value: &Value, field: &str) -> Result<(), ProviderError> {
    if value.is_null() {
        return Ok(());
    }
    let Some(items) = value.as_array() else {
        return Err(invalid(format!(
            "`{field}` must be an array of strings or null"
        )));
    };
    if items.iter().any(|item| !item.is_string()) {
        return Err(invalid(format!("`{field}` must contain strings only")));
    }
    Ok(())
}

fn object_array_or_null(value: &Value, field: &str) -> Result<(), ProviderError> {
    if value.is_null() {
        return Ok(());
    }
    let Some(items) = value.as_array() else {
        return Err(invalid(format!(
            "`{field}` must be an array of objects or null"
        )));
    };
    if items.iter().any(|item| !item.is_object()) {
        return Err(invalid(format!("`{field}` must contain objects only")));
    }
    Ok(())
}

fn canonical_seniority(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "entry" => Some("Entry"),
        "junior" => Some("Junior"),
        "mid" => Some("Mid"),
        "senior" => Some("Senior"),
        "executive" => Some("Executive"),
        _ => None,
    }
}

fn canonical_work_arrangement(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "remote" => Some("Remote"),
        "hybrid" => Some("Hybrid"),
        "in-person" => Some("In-Person"),
        _ => None,
    }
}

fn is_none_token(text: &str) -> bool {
    let trimmed = text.trim().to_ascii_lowercase();
    trimmed.is_empty() || trimmed == "none" || trimmed == "n/a"
}

/// Links are optional: `[]`, `null`, `""` or `"none"` all mean "no links" (D207).
fn validate_links(value: &Value, field: &str) -> Result<(), ProviderError> {
    if value.is_null() {
        return Ok(());
    }
    if let Some(text) = value.as_str() {
        if is_none_token(text) {
            return Ok(());
        }
        return Err(invalid(format!(
            "`{field}` must be an array of strings, \"none\" or null"
        )));
    }
    string_array_or_null(value, field)
}

fn normalize_links(value: &Value) -> Value {
    match value {
        Value::String(text) if is_none_token(text) => json!([]),
        Value::Null => json!([]),
        other => other.clone(),
    }
}

fn validate_preferences(value: &Value) -> Result<(), ProviderError> {
    if value.is_null() {
        return Ok(());
    }
    let Some(prefs) = value.as_object() else {
        return Err(invalid("`preferences` must be an object or null"));
    };
    for (key, found) in prefs {
        if !PREFERENCE_FIELDS.contains(&key.as_str()) {
            return Err(invalid(format!("unknown preferences field `{key}`")));
        }
        match key.as_str() {
            "target_titles" | "locations" => {
                string_array_or_null(found, &format!("preferences.{key}"))?
            }
            "work_arrangement" => {
                if !found.is_null() {
                    let Some(text) = found.as_str() else {
                        return Err(invalid(
                            "`preferences.work_arrangement` must be Remote, Hybrid or In-Person",
                        ));
                    };
                    if canonical_work_arrangement(text).is_none() {
                        return Err(invalid(
                            "`preferences.work_arrangement` must be Remote, Hybrid or In-Person",
                        ));
                    }
                }
            }
            "seniority" => {
                if !found.is_null() {
                    let Some(text) = found.as_str() else {
                        return Err(invalid(
                            "`preferences.seniority` must be Entry, Junior, Mid, Senior or Executive",
                        ));
                    };
                    if canonical_seniority(text).is_none() {
                        return Err(invalid(
                            "`preferences.seniority` must be Entry, Junior, Mid, Senior or Executive",
                        ));
                    }
                }
            }
            "salary_floor" => {
                if !found.is_null() {
                    let Some(number) = found.as_f64() else {
                        return Err(invalid(
                            "`preferences.salary_floor` must be a number >= 0 or null",
                        ));
                    };
                    if !number.is_finite() || number < 0.0 {
                        return Err(invalid(
                            "`preferences.salary_floor` must be a number >= 0 or null",
                        ));
                    }
                }
            }
            "visa" => match found {
                Value::Null | Value::String(_) | Value::Bool(_) => {}
                _ => {
                    return Err(invalid(
                        "`preferences.visa` must be a string, boolean or null",
                    ));
                }
            },
            _ => {}
        }
    }
    Ok(())
}

/// Type-checks a profile patch: known fields only, values of the expected shape.
pub(crate) fn validate_patch(patch: &Map<String, Value>) -> Result<(), ProviderError> {
    for (key, value) in patch {
        match key.as_str() {
            "full_name" | "email" | "phone" | "location" | "summary" => string_or_null(value, key)?,
            "links" => validate_links(value, key)?,
            "skills" => string_array_or_null(value, key)?,
            "experience" | "education" => object_array_or_null(value, key)?,
            "preferences" => validate_preferences(value)?,
            other => return Err(invalid(format!("unknown profile field `{other}`"))),
        }
    }
    Ok(())
}

/// Shallow merge of top-level fields; `preferences` merges its own keys (one extra level).
pub(crate) fn merge_profile(profile: &mut Value, patch: &Map<String, Value>) {
    let target = object_mut(profile);
    for (key, value) in patch {
        if key == "links" {
            target.insert(key.clone(), normalize_links(value));
            continue;
        }
        if key == "preferences"
            && let Some(patch_prefs) = value.as_object()
            && let Some(current) = target.get_mut("preferences").and_then(Value::as_object_mut)
        {
            for (pref_key, pref_value) in patch_prefs {
                let value = match pref_key.as_str() {
                    "seniority" => canonical_seniority(pref_value.as_str().unwrap_or_default())
                        .map(|text| json!(text))
                        .unwrap_or_else(|| pref_value.clone()),
                    "work_arrangement" => {
                        canonical_work_arrangement(pref_value.as_str().unwrap_or_default())
                            .map(|text| json!(text))
                            .unwrap_or_else(|| pref_value.clone())
                    }
                    _ => pref_value.clone(),
                };
                current.insert(pref_key.clone(), value);
            }
            continue;
        }
        target.insert(key.clone(), value.clone());
    }
}

fn first_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim().to_string()).filter(|text| !text.is_empty()),
        Value::Array(items) => items.iter().find_map(|item| match item {
            Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
            _ => None,
        }),
        _ => None,
    }
}

fn string_list(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
                Value::Object(map) => map
                    .get("name")
                    .or_else(|| map.get("title"))
                    .and_then(Value::as_str)
                    .map(|text| text.trim().to_string())
                    .filter(|text| !text.is_empty()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Maps a `hirebase_embed_resume` result (`{resume, embedding}`) to profile-shaped
/// suggestions (D151: parsed resume fields as suggestions).
pub(crate) fn suggestions_from_embed(response: &Value) -> Value {
    let resume = response.get("resume").unwrap_or(response);
    let personal = resume.get("personal_information");
    let pick = |keys: &[&str]| -> Option<String> {
        for key in keys {
            if let Some(found) = personal.and_then(|personal| personal.get(key))
                && let Some(text) = first_string(found)
            {
                return Some(text);
            }
            if let Some(found) = resume.get(*key)
                && let Some(text) = first_string(found)
            {
                return Some(text);
            }
        }
        None
    };
    let mut out = Map::new();
    if let Some(name) = pick(&["full_name", "name"]) {
        out.insert("full_name".to_string(), json!(name));
    }
    if let Some(email) = pick(&["email", "emails"]) {
        out.insert("email".to_string(), json!(email));
    }
    if let Some(phone) = pick(&["phone", "phone_number", "phones"]) {
        out.insert("phone".to_string(), json!(phone));
    }
    if let Some(location) = pick(&["location", "address"]) {
        out.insert("location".to_string(), json!(location));
    }
    let mut links: Vec<String> = Vec::new();
    if let Some(found) = personal
        .and_then(|personal| personal.get("links"))
        .or_else(|| resume.get("links"))
    {
        links.extend(string_list(found));
    }
    for key in ["linkedin_url", "linkedin", "portfolio_url", "website"] {
        if let Some(found) = personal
            .and_then(|personal| personal.get(key))
            .or_else(|| resume.get(key))
            && let Some(text) = first_string(found)
            && !links.contains(&text)
        {
            links.push(text);
        }
    }
    if !links.is_empty() {
        out.insert("links".to_string(), json!(links));
    }
    let summary = resume
        .get("summary_or_objective")
        .or_else(|| resume.get("summary"));
    if let Some(summary) = summary {
        let text = first_string(summary).or_else(|| {
            summary
                .as_object()
                .and_then(|map| {
                    map.get("summary")
                        .or_else(|| map.get("objective"))
                        .or_else(|| map.get("text"))
                })
                .and_then(first_string)
        });
        if let Some(text) = text {
            out.insert("summary".to_string(), json!(text));
        }
    }
    for (key, source) in [
        ("experience", "work_experience"),
        ("education", "education"),
    ] {
        if let Some(items) = resume.get(source).and_then(Value::as_array)
            && !items.is_empty()
        {
            out.insert(key.to_string(), Value::Array(items.clone()));
        }
    }
    if let Some(skills) = resume.get("skills") {
        let items = string_list(skills);
        if !items.is_empty() {
            out.insert("skills".to_string(), json!(items));
        }
    }
    Value::Object(out)
}

fn email_token(token: &str) -> Option<String> {
    let token = token
        .trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '<' | '>' | '"' | '\'' | '|'));
    let (local, domain) = token.split_once('@')?;
    if local.is_empty()
        || domain.is_empty()
        || !domain.contains('.')
        || domain.contains('@')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || token.chars().any(char::is_whitespace)
    {
        return None;
    }
    Some(token.to_string())
}

fn link_token(token: &str) -> Option<String> {
    let token = token
        .trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '<' | '>' | '"' | '\'' | '|'));
    let lower = token.to_ascii_lowercase();
    if token.contains("://")
        || lower.starts_with("www.")
        || lower.contains("linkedin.com/")
        || lower.contains("github.com/")
    {
        Some(token.to_string())
    } else {
        None
    }
}

fn phone_from_line(line: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for token in line.split(|c: char| c.is_whitespace() || c == '|') {
        let token = token.trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '|'));
        if token.is_empty()
            || token.contains('@')
            || token.contains("://")
            || token.to_ascii_lowercase().starts_with("www.")
        {
            continue;
        }
        parts.push(token);
    }
    let joined = parts.join(" ");
    let trimmed = joined
        .trim()
        .trim_matches(|c: char| matches!(c, '|' | ',' | ';' | '-'));
    let digits = trimmed.chars().filter(char::is_ascii_digit).count();
    if digits < 7 {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '(' | ')' | '.' | ' '))
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn section_heading(line: &str) -> Option<&'static str> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let is_markdown = trimmed.starts_with('#');
    let name = trimmed
        .trim_start_matches('#')
        .trim()
        .trim_end_matches(':')
        .trim()
        .to_ascii_lowercase();
    if name.is_empty() || (!is_markdown && name.split_whitespace().count() > 4) {
        return None;
    }
    if !is_markdown && name.ends_with('.') {
        return None;
    }
    if name.contains("summary") || name.contains("objective") || name == "profile" {
        Some("summary")
    } else if name.contains("skill") {
        Some("skills")
    } else if is_markdown
        || matches!(
            name.as_str(),
            "experience"
                | "work experience"
                | "professional experience"
                | "employment"
                | "education"
                | "projects"
                | "certifications"
                | "contact"
                | "awards"
                | "languages"
        )
    {
        Some("other")
    } else {
        None
    }
}

fn name_like(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 60 {
        return false;
    }
    if trimmed.contains('@')
        || trimmed.contains("://")
        || trimmed.chars().any(|c| c.is_ascii_digit())
        || trimmed.ends_with('.')
        || trimmed.contains(':')
        || trimmed.contains('|')
    {
        return false;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.is_empty() || words.len() > 5 {
        return false;
    }
    if !words.iter().all(|word| {
        word.chars()
            .all(|c| c.is_alphabetic() || matches!(c, '.' | '-' | '\'' | '’'))
    }) {
        return false;
    }
    !matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "resume"
            | "cv"
            | "curriculum vitae"
            | "summary"
            | "experience"
            | "skills"
            | "education"
            | "profile"
    )
}

/// Deterministic local fallback parser for plain-text resumes (D207): used when
/// `hirebase_embed_resume` is unavailable (for example the Free plan includes 0 resume
/// embeds). Extracts the contact fields plus the summary and skills sections only —
/// experience/education structure still needs `hirebase_embed_resume` or a manual `set`.
pub(crate) fn suggestions_from_text(text: &str) -> Value {
    let mut out = Map::new();
    let mut email: Option<String> = None;
    let mut phone: Option<String> = None;
    let mut links: Vec<String> = Vec::new();
    let mut full_name: Option<String> = None;
    let mut summary_lines: Vec<String> = Vec::new();
    let mut skills: Vec<String> = Vec::new();
    let mut section: Option<&str> = None;
    for line in text.lines() {
        if let Some(next) = section_heading(line) {
            section = Some(next);
            continue;
        }
        let trimmed = line.trim();
        for token in trimmed.split_whitespace() {
            if email.is_none()
                && let Some(found) = email_token(token)
            {
                email = Some(found);
                continue;
            }
            if let Some(found) = link_token(token)
                && !links.contains(&found)
            {
                links.push(found);
            }
        }
        if phone.is_none()
            && let Some(found) = phone_from_line(trimmed)
        {
            phone = Some(found);
        }
        if full_name.is_none() && name_like(trimmed) {
            full_name = Some(trimmed.to_string());
        }
        if trimmed.is_empty() {
            continue;
        }
        match section {
            Some("summary") => summary_lines.push(trimmed.to_string()),
            Some("skills") => {
                for item in trimmed
                    .trim_start_matches(['-', '*', '•', ' '])
                    .split([',', ';', '|'])
                {
                    let item = item.trim();
                    if !item.is_empty()
                        && item.chars().count() <= 60
                        && !skills.iter().any(|existing| existing == item)
                    {
                        skills.push(item.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(name) = full_name {
        out.insert("full_name".to_string(), json!(name));
    }
    if let Some(email) = email {
        out.insert("email".to_string(), json!(email));
    }
    if let Some(phone) = phone {
        out.insert("phone".to_string(), json!(phone));
    }
    if !links.is_empty() {
        out.insert("links".to_string(), json!(links));
    }
    let summary = summary_lines.join(" ");
    if !summary.is_empty() {
        out.insert("summary".to_string(), json!(summary));
    }
    if !skills.is_empty() {
        out.insert("skills".to_string(), json!(skills));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-jobs-profile-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn empty_profile_is_missing_every_field_with_templated_first_question() {
        let view = profile_view(&empty_profile());
        assert_eq!(view["complete"], false);
        // links is optional and never appears in the missing list (D207).
        assert_eq!(view["missing"].as_array().expect("missing").len(), 14);
        assert_eq!(view["missing"][0]["field"], "full_name");
        assert_eq!(view["next_question"], "What is your full name?");
        assert_eq!(view["missing"][1]["field"], "email");
        assert_eq!(view["missing"][8]["field"], "preferences.target_titles");
        assert!(
            view["missing"]
                .as_array()
                .expect("missing")
                .iter()
                .all(|item| item["field"] != "links")
        );
        assert_eq!(view["complete"], false);
    }

    #[test]
    fn merge_is_shallow_but_preferences_merge_by_key() {
        let mut profile = empty_profile();
        merge_profile(
            &mut profile,
            json!({"full_name": "Ada Lovelace", "preferences": {"target_titles": ["Engineer"], "seniority": "Senior"}})
                .as_object()
                .expect("object"),
        );
        merge_profile(
            &mut profile,
            json!({"preferences": {"work_arrangement": "Remote"}})
                .as_object()
                .expect("object"),
        );
        assert_eq!(profile["full_name"], "Ada Lovelace");
        assert_eq!(profile["preferences"]["target_titles"], json!(["Engineer"]));
        assert_eq!(profile["preferences"]["seniority"], "Senior");
        assert_eq!(profile["preferences"]["work_arrangement"], "Remote");
    }

    #[test]
    fn validate_patch_rejects_unknown_fields_and_bad_types() {
        assert!(
            validate_patch(
                json!({"full_name": "Ada", "links": [], "skills": ["Rust"], "experience": [{"title": "x"}], "preferences": {"visa": false, "seniority": "Senior", "work_arrangement": "Remote", "salary_floor": 65000}})
                    .as_object()
                    .expect("object")
            )
            .is_ok()
        );
        assert!(validate_patch(json!({"links": "none"}).as_object().expect("object")).is_ok());
        assert!(
            validate_patch(json!({"preferences": {"seniority": "mid", "work_arrangement": "remote", "salary_floor": 0}}).as_object().expect("object"))
                .is_ok()
        );
        for (patch, needle) in [
            (json!({"nickname": "Ada"}), "unknown profile field"),
            (json!({"full_name": 5}), "full_name"),
            (json!({"skills": "Rust"}), "skills"),
            (json!({"skills": [1]}), "skills"),
            (json!({"experience": ["x"]}), "experience"),
            (json!({"preferences": "Remote"}), "preferences"),
            (
                json!({"preferences": {"bogus": 1}}),
                "unknown preferences field",
            ),
            (
                json!({"preferences": {"target_titles": "x"}}),
                "target_titles",
            ),
            (
                json!({"preferences": {"salary_floor": true}}),
                "salary_floor",
            ),
            (
                json!({"preferences": {"salary_floor": "sixty five thousand"}}),
                "salary_floor",
            ),
            (json!({"preferences": {"salary_floor": -1}}), "salary_floor"),
            (
                json!({"preferences": {"seniority": "Entry-level"}}),
                "seniority",
            ),
            (
                json!({"preferences": {"seniority": "Principal"}}),
                "seniority",
            ),
            (
                json!({"preferences": {"work_arrangement": "Anywhere"}}),
                "work_arrangement",
            ),
            (json!({"links": "not-a-list"}), "links"),
            (json!({"preferences": {"visa": 3}}), "visa"),
        ] {
            let error = validate_patch(patch.as_object().expect("object")).expect_err("invalid");
            assert_eq!(
                (error.status, error.code.as_str()),
                (400, "invalid_request")
            );
            assert!(
                error.message.contains(needle),
                "message {:?} missing {needle:?}",
                error.message
            );
        }
    }

    #[test]
    fn missing_ignores_empty_strings_and_empty_arrays() {
        let mut profile = empty_profile();
        profile["full_name"] = json!("Ada");
        profile["email"] = json!("  ");
        profile["skills"] = json!([]);
        profile["preferences"]["visa"] = json!(false);
        let missing = missing_fields(&profile);
        let fields: Vec<&str> = missing
            .iter()
            .map(|item| item["field"].as_str().expect("field"))
            .collect();
        assert!(fields.contains(&"email"));
        assert!(fields.contains(&"skills"));
        assert!(!fields.contains(&"full_name"));
        assert!(!fields.contains(&"preferences.visa"));
    }

    #[test]
    fn profile_round_trips_atomically_and_tolerates_corruption() {
        let dir = temp_dir("roundtrip");
        assert_eq!(load_profile(&dir), empty_profile());
        std::fs::write(dir.join(PROFILE_FILE), b"not json").expect("seed");
        assert_eq!(load_profile(&dir), empty_profile());
        let mut profile = empty_profile();
        profile["full_name"] = json!("Ada Lovelace");
        save_profile(&dir, &profile).expect("save");
        assert_eq!(load_profile(&dir)["full_name"], "Ada Lovelace");
        assert!(!dir.join(format!("{PROFILE_FILE}.tmp")).exists());
        clear_profile(&dir).expect("clear");
        assert_eq!(load_profile(&dir), empty_profile());
    }

    #[test]
    fn suggestions_map_parsed_resume_fields_and_skip_missing() {
        let suggestions = suggestions_from_embed(&json!({
            "resume": {
                "personal_information": {
                    "full_name": "Ada Lovelace",
                    "email": "ada@example.com",
                    "linkedin_url": "https://linkedin.com/in/ada",
                    "location": "London, UK"
                },
                "summary_or_objective": "Mathematician and first programmer.",
                "skills": ["Rust", {"name": "Algorithms"}],
                "work_experience": [{"title": "Analyst"}],
                "education": [{"degree": "BA"}]
            },
            "embedding": [0.1, 0.2]
        }));
        assert_eq!(suggestions["full_name"], "Ada Lovelace");
        assert_eq!(suggestions["email"], "ada@example.com");
        assert_eq!(suggestions["location"], "London, UK");
        assert_eq!(suggestions["links"], json!(["https://linkedin.com/in/ada"]));
        assert_eq!(
            suggestions["summary"],
            "Mathematician and first programmer."
        );
        assert_eq!(suggestions["skills"], json!(["Rust", "Algorithms"]));
        assert_eq!(suggestions["experience"], json!([{"title": "Analyst"}]));
        assert_eq!(suggestions["education"], json!([{"degree": "BA"}]));
        assert!(suggestions.get("preferences").is_none());
        assert!(suggestions.get("phone").is_none());
        validate_patch(suggestions.as_object().expect("object")).expect("valid patch");
    }

    #[test]
    fn links_empty_or_none_completes_profile_and_enums_canonicalize() {
        let mut profile = empty_profile();
        for (field, value) in [
            ("full_name", json!("Ada Lovelace")),
            ("email", json!("ada@example.com")),
            ("phone", json!("+44 20 7946 0958")),
            ("location", json!("London, UK")),
            ("summary", json!("Mathematician.")),
            ("experience", json!([{"title": "Analyst"}])),
            ("education", json!([{"degree": "BA"}])),
            ("skills", json!(["Rust"])),
        ] {
            profile[field] = value;
        }
        profile["preferences"] = json!({
            "target_titles": ["Engineer"],
            "locations": ["Remote"],
            "work_arrangement": "Remote",
            "seniority": "Junior",
            "salary_floor": 65000,
            "visa": false
        });
        // links: [] is not missing and the profile is complete.
        assert!(missing_fields(&profile).is_empty());
        assert_eq!(profile_view(&profile)["complete"], true);
        let mut patch = profile.clone();
        patch["links"] = json!("none");
        let map = json!({"links": "none", "preferences": {"seniority": "mid", "work_arrangement": "remote", "salary_floor": 0}});
        validate_patch(map.as_object().expect("object")).expect("valid");
        merge_profile(&mut profile, map.as_object().expect("object"));
        assert_eq!(profile["links"], json!([]));
        assert_eq!(profile["preferences"]["seniority"], "Mid");
        assert_eq!(profile["preferences"]["work_arrangement"], "Remote");
        assert_eq!(profile["preferences"]["salary_floor"], 0);
    }

    #[test]
    fn local_text_parser_extracts_contact_summary_and_skills() {
        let text = "Ada Lovelace\nada@example.com | +44 20 7946 0958\nhttps://linkedin.com/in/ada\n\n## Summary\nMathematician building analytical engines.\n\n## Experience\n- Built a calculation pipeline.\n\n## Skills\nRust, Python, Algorithms\n\n## Education\nBA Mathematics, University of London\n";
        let suggestions = suggestions_from_text(text);
        assert_eq!(suggestions["full_name"], "Ada Lovelace");
        assert_eq!(suggestions["email"], "ada@example.com");
        assert_eq!(suggestions["phone"], "+44 20 7946 0958");
        assert_eq!(suggestions["links"], json!(["https://linkedin.com/in/ada"]));
        assert_eq!(
            suggestions["summary"],
            "Mathematician building analytical engines."
        );
        assert_eq!(
            suggestions["skills"],
            json!(["Rust", "Python", "Algorithms"])
        );
        assert!(suggestions.get("experience").is_none());
        validate_patch(suggestions.as_object().expect("object")).expect("valid patch");
        let empty = suggestions_from_text("1234");
        assert_eq!(empty, json!({}));
        validate_patch(empty.as_object().expect("object")).expect("valid empty patch");
    }
}
