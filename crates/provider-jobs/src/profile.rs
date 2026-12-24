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
const QUESTIONS: [(&str, &str); 15] = [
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
        "links",
        "Which LinkedIn, portfolio or GitHub links should the resume include?",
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
    std::fs::create_dir_all(dir).map_err(|error| {
        provider_error(500, "internal", format!("create data directory: {error}"))
    })?;
    let bytes = serde_json::to_vec(value)
        .map_err(|error| provider_error(500, "internal", format!("serialize {file}: {error}")))?;
    let tmp = dir.join(format!("{file}.tmp"));
    std::fs::write(&tmp, &bytes)
        .map_err(|error| provider_error(500, "internal", format!("write {file}: {error}")))?;
    if let Err(error) = std::fs::rename(&tmp, dir.join(file)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(provider_error(
            500,
            "internal",
            format!("replace {file}: {error}"),
        ));
    }
    Ok(())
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
            "work_arrangement" | "seniority" => {
                string_or_null(found, &format!("preferences.{key}"))?
            }
            "salary_floor" => {
                if !(found.is_null() || found.is_string() || found.is_number()) {
                    return Err(invalid(
                        "`preferences.salary_floor` must be a string, number or null",
                    ));
                }
            }
            "visa" => {
                if !(found.is_null() || found.is_string() || found.is_boolean()) {
                    return Err(invalid(
                        "`preferences.visa` must be a string, boolean or null",
                    ));
                }
            }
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
            "links" | "skills" => string_array_or_null(value, key)?,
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
        if key == "preferences"
            && let Some(patch_prefs) = value.as_object()
            && let Some(current) = target.get_mut("preferences").and_then(Value::as_object_mut)
        {
            for (pref_key, pref_value) in patch_prefs {
                current.insert(pref_key.clone(), pref_value.clone());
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
            if let Some(found) = personal.and_then(|personal| personal.get(key)) {
                if let Some(text) = first_string(found) {
                    return Some(text);
                }
            }
            if let Some(found) = resume.get(*key) {
                if let Some(text) = first_string(found) {
                    return Some(text);
                }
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
        assert_eq!(view["missing"].as_array().expect("missing").len(), 15);
        assert_eq!(view["missing"][0]["field"], "full_name");
        assert_eq!(view["next_question"], "What is your full name?");
        assert_eq!(view["missing"][1]["field"], "email");
        assert_eq!(view["missing"][9]["field"], "preferences.target_titles");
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
                json!({"full_name": "Ada", "skills": ["Rust"], "experience": [{"title": "x"}], "preferences": {"visa": false}})
                    .as_object()
                    .expect("object")
            )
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
}
