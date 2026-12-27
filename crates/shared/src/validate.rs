//! Descriptor validation (D84, D99, D108) over the descriptor JSON view
//! (provider-contract.md "Descriptor JSON view" / "Validation at install and refresh").

use std::collections::HashSet;
use std::str::FromStr;

use serde_json::Value;

use crate::error::ErrorKind;
use crate::naming;
use crate::surface::{SettingKind, Surface, is_capability};

pub const MAX_MODELS: usize = 8192;
pub const MAX_ENTRIES: usize = 8192;
pub const MAX_SETTINGS: usize = 64;
pub const MAX_HOSTS: usize = 64;
pub const MAX_SKILLS: usize = 16;
pub const MAX_DEPENDENCIES: usize = 16;
pub const MAX_DESCRIPTOR_BYTES: usize = 64 * 1024 * 1024;
/// Cap on one entry's compact `input_schema` JSON (D297).
pub const MAX_ENTRY_INPUT_SCHEMA_BYTES: usize = 16 * 1024;
/// Cap on an entry's `tags` count (D297).
pub const MAX_TAGS: usize = 16;
/// Cap on one tag's length in characters (D297).
pub const MAX_TAG_CHARS: usize = 64;
pub const MAX_CATALOG_TTL_S: u64 = 2_592_000;
pub const MAX_SKILL_FILES: usize = 32;
pub const MAX_SKILL_BYTES: usize = 128 * 1024;
pub const MAX_NAME_CHARS: usize = 128;
pub const MAX_PRICE_RULES: usize = 64;
/// Per-entry `timeout_ms` ceiling: 30 days (D248).
pub const MAX_TIMEOUT_MS: u64 = 2_592_000_000;

/// Validation outcome: descriptor rules, skill rules and `mcp_name` conflicts (D108).
///
/// `descriptor` and `skill` violations map to `invalid_descriptor` / `invalid_skill` 400 with
/// `details.errors`; `conflicts` map to `conflict` 409 with `details.mcp_name`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValidationErrors {
    pub descriptor: Vec<String>,
    pub skill: Vec<String>,
    pub conflicts: Vec<String>,
}

impl ValidationErrors {
    pub fn is_empty(&self) -> bool {
        self.descriptor.is_empty() && self.skill.is_empty() && self.conflicts.is_empty()
    }

    /// The error kind to report: `conflict` beats `invalid_descriptor` beats `invalid_skill`.
    pub fn kind(&self) -> Option<ErrorKind> {
        if !self.conflicts.is_empty() {
            Some(ErrorKind::Conflict)
        } else if !self.descriptor.is_empty() {
            Some(ErrorKind::InvalidDescriptor)
        } else if !self.skill.is_empty() {
            Some(ErrorKind::InvalidSkill)
        } else {
            None
        }
    }

    /// All violations as text (for `status_error`).
    pub fn messages(&self) -> Vec<String> {
        let mut all = self.descriptor.clone();
        all.extend(self.skill.iter().cloned());
        all.extend(
            self.conflicts
                .iter()
                .map(|name| format!("mcp_name conflict: {name}")),
        );
        all
    }
}

impl std::fmt::Display for ValidationErrors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.messages().join("; "))
    }
}

/// Validates the descriptor JSON view for the plugin identified by `plugin_key`.
///
/// Pure checks only: no I/O. Returns `Ok(())` when every D84/D108 rule holds.
pub fn validate(plugin_key: &str, descriptor: &Value) -> Result<(), ValidationErrors> {
    let mut errors = ValidationErrors::default();
    let Some(root) = descriptor.as_object() else {
        errors
            .descriptor
            .push("descriptor must be a JSON object".to_string());
        return Err(errors);
    };

    validate_models(root.get("models"), &mut errors);
    validate_entries(plugin_key, root.get("entries"), &mut errors);
    validate_settings(root.get("settings"), &mut errors);
    validate_oauth(root.get("settings"), root.get("oauth"), &mut errors);
    validate_hosts(root.get("hosts"), &mut errors);
    validate_skills(root.get("skills"), &mut errors);
    validate_dependencies(plugin_key, root.get("dependencies"), &mut errors);
    validate_catalog_ttl_s(root.get("catalog_ttl_s"), &mut errors);
    if let Ok(bytes) = serde_json::to_vec(descriptor)
        && bytes.len() > MAX_DESCRIPTOR_BYTES
    {
        errors.descriptor.push(format!(
            "descriptor: serialized size {} bytes exceeds {MAX_DESCRIPTOR_BYTES}",
            bytes.len()
        ));
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn array_field<'a>(value: Option<&'a Value>, name: &str, errs: &mut Vec<String>) -> &'a [Value] {
    match value {
        None | Some(Value::Null) => &[],
        Some(Value::Array(items)) => items.as_slice(),
        Some(_) => {
            errs.push(format!("{name}: must be an array"));
            &[]
        }
    }
}

fn check_name(value: Option<&Value>, path: &str, errs: &mut Vec<String>) -> Option<String> {
    let Some(name) = value.and_then(Value::as_str) else {
        errs.push(format!("{path}: must be a string"));
        return None;
    };
    if name.is_empty() {
        errs.push(format!("{path}: must be non-empty"));
        return None;
    }
    if name.chars().count() > MAX_NAME_CHARS {
        errs.push(format!("{path}: at most {MAX_NAME_CHARS} characters"));
    }
    Some(name.to_string())
}

fn validate_models(value: Option<&Value>, errors: &mut ValidationErrors) {
    let models = array_field(value, "models", &mut errors.descriptor);
    if models.len() > MAX_MODELS {
        errors.descriptor.push(format!(
            "models: at most {MAX_MODELS} allowed, got {}",
            models.len()
        ));
    }
    let mut seen: HashSet<(Surface, String)> = HashSet::new();
    for (i, model) in models.iter().enumerate() {
        let path = format!("models[{i}]");
        let Some(model) = model.as_object() else {
            errors.descriptor.push(format!("{path}: must be an object"));
            continue;
        };
        let declared_name = check_name(
            model.get("declared_name"),
            &format!("{path}.declared_name"),
            &mut errors.descriptor,
        );
        let surface = match model.get("surface").and_then(Value::as_str) {
            Some(token) => match Surface::from_str(token) {
                Ok(surface) if surface.is_standardized() => Some(surface),
                Ok(_) => {
                    errors
                        .descriptor
                        .push(format!("{path}.surface: {token} is not a model surface"));
                    None
                }
                Err(_) => {
                    errors
                        .descriptor
                        .push(format!("{path}.surface: unknown surface {token}"));
                    None
                }
            },
            None => {
                errors
                    .descriptor
                    .push(format!("{path}.surface: must be a surface string"));
                None
            }
        };
        if let (Some(surface), Some(declared_name)) = (surface, &declared_name)
            && !seen.insert((surface, declared_name.clone()))
        {
            errors.descriptor.push(format!(
                "{path}: duplicate model ({surface}, {declared_name})"
            ));
        }
        validate_capabilities(model.get("capabilities"), &path, &mut errors.descriptor);
        validate_price(
            model.get("price"),
            &format!("{path}.price"),
            &mut errors.descriptor,
        );
        validate_timeout_ms(
            model.get("timeout_ms"),
            &format!("{path}.timeout_ms"),
            &mut errors.descriptor,
        );
    }
}

fn validate_timeout_ms(value: Option<&Value>, path: &str, errs: &mut Vec<String>) {
    match value {
        None | Some(Value::Null) => {}
        Some(value) if value.as_u64().is_some() => {}
        Some(_) => errs.push(format!("{path}: must be a non-negative integer (u64)")),
    }
}

fn validate_capabilities(value: Option<&Value>, path: &str, errs: &mut Vec<String>) {
    match value {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for (i, item) in items.iter().enumerate() {
                match item.as_str() {
                    Some(cap) if is_capability(cap) => {}
                    Some(cap) => errs.push(format!(
                        "{path}.capabilities[{i}]: unknown capability {cap}"
                    )),
                    None => errs.push(format!("{path}.capabilities[{i}]: must be a string")),
                }
            }
        }
        Some(_) => errs.push(format!("{path}.capabilities: must be an array")),
    }
}

fn validate_entries(plugin_key: &str, value: Option<&Value>, errors: &mut ValidationErrors) {
    let entries = array_field(value, "entries", &mut errors.descriptor);
    if entries.len() > MAX_ENTRIES {
        errors.descriptor.push(format!(
            "entries: at most {MAX_ENTRIES} allowed, got {}",
            entries.len()
        ));
    }
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut mcp_names: HashSet<String> = HashSet::new();
    for (i, entry) in entries.iter().enumerate() {
        let path = format!("entries[{i}]");
        let Some(entry) = entry.as_object() else {
            errors.descriptor.push(format!("{path}: must be an object"));
            continue;
        };
        let kind = match entry.get("kind").and_then(Value::as_str) {
            Some("tool") => Some("tool"),
            Some("media") => Some("media"),
            Some(other) => {
                errors
                    .descriptor
                    .push(format!("{path}.kind: unknown entry kind {other}"));
                None
            }
            None => {
                errors
                    .descriptor
                    .push(format!("{path}.kind: must be \"tool\" or \"media\""));
                None
            }
        };
        let Some(manifest) = entry.get("manifest").and_then(Value::as_object) else {
            errors
                .descriptor
                .push(format!("{path}.manifest: must be an object"));
            continue;
        };
        let name = check_name(
            manifest.get("name"),
            &format!("{path}.manifest.name"),
            &mut errors.descriptor,
        );
        if let (Some(kind), Some(name)) = (kind, &name) {
            if !seen.insert((kind.to_string(), name.clone())) {
                errors
                    .descriptor
                    .push(format!("{path}: duplicate entry ({kind}, {name})"));
            }
            let mcp = naming::mcp_name(plugin_key, name);
            let normalized_tool_name = naming::normalize_mcp_name(name);
            if naming::is_reserved_mcp_name(&mcp)
                || naming::is_reserved_mcp_name(&normalized_tool_name)
            {
                let reserved = if naming::is_reserved_mcp_name(&mcp) {
                    mcp
                } else {
                    normalized_tool_name
                };
                errors.conflicts.push(reserved);
            } else if !mcp_names.insert(mcp.clone()) {
                errors.conflicts.push(mcp);
            }
        }
        let entry_label = match &name {
            Some(name) => format!("{path} ({name})"),
            None => path.clone(),
        };
        match manifest.get("input_schema") {
            Some(Value::Object(schema)) => {
                let bytes = serde_json::to_vec(schema).map(|value| value.len());
                match bytes {
                    Ok(bytes) if bytes > MAX_ENTRY_INPUT_SCHEMA_BYTES => errors.descriptor.push(
                        format!(
                            "{entry_label}.manifest.input_schema: at most {MAX_ENTRY_INPUT_SCHEMA_BYTES} bytes, got {bytes}"
                        ),
                    ),
                    _ => {}
                }
            }
            _ => errors.descriptor.push(format!(
                "{path}.manifest.input_schema: must be a JSON object"
            )),
        }
        match manifest.get("output_schema") {
            None | Some(Value::Null) | Some(Value::Object(_)) => {}
            Some(_) => errors.descriptor.push(format!(
                "{path}.manifest.output_schema: must be a JSON object or null"
            )),
        }
        match manifest.get("tags") {
            None | Some(Value::Null) => {}
            Some(Value::Array(tags)) => {
                if tags.len() > MAX_TAGS {
                    errors.descriptor.push(format!(
                        "{entry_label}.manifest.tags: at most {MAX_TAGS} tags, got {}",
                        tags.len()
                    ));
                }
                for (j, tag) in tags.iter().enumerate() {
                    match tag.as_str() {
                        Some(text) if text.chars().count() > MAX_TAG_CHARS => {
                            errors.descriptor.push(format!(
                                "{entry_label}.manifest.tags[{j}]: at most {MAX_TAG_CHARS} characters"
                            ));
                        }
                        Some(_) => {}
                        None => errors
                            .descriptor
                            .push(format!("{path}.manifest.tags[{j}]: must be a string")),
                    }
                }
            }
            Some(_) => errors
                .descriptor
                .push(format!("{path}.manifest.tags: must be an array")),
        }
        validate_price(
            manifest.get("price"),
            &format!("{path}.manifest.price"),
            &mut errors.descriptor,
        );
        validate_timeout_ms(
            manifest.get("timeout_ms"),
            &format!("{path}.manifest.timeout_ms"),
            &mut errors.descriptor,
        );
    }
}

fn validate_price(value: Option<&Value>, path: &str, errs: &mut Vec<String>) {
    let Some(price) = value else {
        errs.push(format!("{path}: missing"));
        return;
    };
    let Some(price) = price.as_object() else {
        errs.push(format!("{path}: must be an object"));
        return;
    };
    match price.get("currency").and_then(Value::as_str) {
        Some("USD") => {}
        Some(other) => errs.push(format!("{path}.currency: must be \"USD\", got {other:?}")),
        None => errs.push(format!("{path}.currency: must be \"USD\"")),
    }
    let rules = match price.get("rules") {
        Some(Value::Array(rules)) => rules,
        Some(_) => {
            errs.push(format!("{path}.rules: must be an array"));
            return;
        }
        None => {
            errs.push(format!("{path}.rules: missing"));
            return;
        }
    };
    if rules.len() > MAX_PRICE_RULES {
        errs.push(format!(
            "{path}.rules: at most {MAX_PRICE_RULES} allowed, got {}",
            rules.len()
        ));
    }
    for (i, rule) in rules.iter().enumerate() {
        let rule_path = format!("{path}.rules[{i}]");
        let Some(rule) = rule.as_object() else {
            errs.push(format!("{rule_path}: must be an object"));
            continue;
        };
        match rule.get("measure").and_then(Value::as_str) {
            Some(measure) if !measure.is_empty() => {}
            _ => errs.push(format!("{rule_path}.measure: must be a non-empty string")),
        }
        match rule.get("rate").and_then(Value::as_f64) {
            Some(rate) if rate.is_finite() && rate >= 0.0 => {}
            _ => errs.push(format!("{rule_path}.rate: must be a finite number >= 0")),
        }
        match rule.get("per").and_then(Value::as_f64) {
            Some(per) if per.is_finite() && per > 0.0 => {}
            _ => errs.push(format!("{rule_path}.per: must be a finite number > 0")),
        }
    }
}

fn validate_settings(value: Option<&Value>, errors: &mut ValidationErrors) {
    let settings = array_field(value, "settings", &mut errors.descriptor);
    if settings.len() > MAX_SETTINGS {
        errors.descriptor.push(format!(
            "settings: at most {MAX_SETTINGS} allowed, got {}",
            settings.len()
        ));
    }
    let mut seen: HashSet<String> = HashSet::new();
    for (i, setting) in settings.iter().enumerate() {
        let path = format!("settings[{i}]");
        let Some(setting) = setting.as_object() else {
            errors.descriptor.push(format!("{path}: must be an object"));
            continue;
        };
        if let Some(name) = check_name(
            setting.get("name"),
            &format!("{path}.name"),
            &mut errors.descriptor,
        ) && !seen.insert(name.clone())
        {
            errors
                .descriptor
                .push(format!("{path}: duplicate setting {name}"));
        }
        let kind = match setting.get("kind").and_then(Value::as_str) {
            Some(token) => match SettingKind::from_str(token) {
                Ok(kind) => Some(kind),
                Err(_) => {
                    errors
                        .descriptor
                        .push(format!("{path}.kind: unknown setting kind {token}"));
                    None
                }
            },
            None => {
                errors
                    .descriptor
                    .push(format!("{path}.kind: must be a setting kind"));
                None
            }
        };
        if let Some(default) = setting.get("default").filter(|value| !value.is_null()) {
            match (default.as_str(), kind) {
                (Some(text), Some(kind)) => {
                    if validate_setting_value(kind, text).is_err() {
                        errors.descriptor.push(format!(
                            "{path}.default: {text:?} is not a valid {kind} value"
                        ));
                    }
                }
                (None, _) => errors
                    .descriptor
                    .push(format!("{path}.default: must be a string or null")),
                (_, None) => {}
            }
        }
    }
}

fn validate_hosts(value: Option<&Value>, errors: &mut ValidationErrors) {
    let hosts = array_field(value, "hosts", &mut errors.descriptor);
    if hosts.len() > MAX_HOSTS {
        errors.descriptor.push(format!(
            "hosts: at most {MAX_HOSTS} allowed, got {}",
            hosts.len()
        ));
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut bare: HashSet<String> = HashSet::new();
    let mut ported: HashSet<String> = HashSet::new();
    for (i, host) in hosts.iter().enumerate() {
        let path = format!("hosts[{i}]");
        let Some(text) = host.as_str() else {
            errors.descriptor.push(format!("{path}: must be a string"));
            continue;
        };
        let parsed = match parse_host_entry(text) {
            Ok(parsed) => parsed,
            Err(reason) => {
                errors.descriptor.push(format!("{path}: {reason}"));
                continue;
            }
        };
        if !seen.insert(text.to_string()) {
            errors
                .descriptor
                .push(format!("{path}: duplicate host {text:?}"));
            continue;
        }
        match parsed.port {
            Some(_) => {
                ported.insert(parsed.hostname.to_string());
            }
            None => {
                bare.insert(parsed.hostname.to_string());
            }
        }
    }
    for hostname in bare.intersection(&ported) {
        errors.descriptor.push(format!(
            "hosts: {hostname:?} appears both bare and with a port"
        ));
    }
}

/// One parsed `hosts` entry: optional scheme (`http`/`https`/`ws`/`wss`), hostname and
/// optional port (S-05).
struct HostEntry<'a> {
    hostname: &'a str,
    port: Option<u16>,
}

/// Parses `[scheme://]hostname[:port]` (S-05): an optional `http://`, `https://`,
/// `ws://` or `wss://` scheme, then an ASCII `[a-z0-9.-]` hostname and optional port
/// 1..=65535. A bare entry keeps the any-scheme/any-port behaviour; a scheme-qualified
/// entry requires that scheme (and the given port when present).
fn parse_host_entry(text: &str) -> Result<HostEntry<'_>, String> {
    if text.is_empty() {
        return Err("must not be empty".to_string());
    }
    let (scheme, rest) = match text.split_once("://") {
        Some((scheme, rest)) => {
            if !matches!(scheme, "http" | "https" | "ws" | "wss") {
                return Err(format!("{text:?}: scheme must be http, https, ws or wss"));
            }
            (Some(scheme), rest)
        }
        None => (None, text),
    };
    let (hostname, port) = parse_host(rest)?;
    let _ = scheme;
    Ok(HostEntry { hostname, port })
}

/// Parses `hostname[:port]`: ASCII `[a-z0-9.-]` hostname, port 1..=65535.
fn parse_host(text: &str) -> Result<(&str, Option<u16>), String> {
    if text.is_empty() {
        return Err("must not be empty".to_string());
    }
    let mut parts = text.split(':');
    let hostname = parts.next().unwrap_or_default();
    let port = parts.next();
    if parts.next().is_some() {
        return Err(format!("{text:?} must be hostname[:port]"));
    }
    if hostname.is_empty()
        || !hostname
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
    {
        return Err(format!(
            "{text:?}: hostname must be ASCII [a-z0-9.-] without path"
        ));
    }
    let port = match port {
        None => None,
        Some(port) => {
            if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
                return Err(format!("{text:?}: port must be 1..=65535"));
            }
            let parsed: u32 = port
                .parse()
                .map_err(|_| format!("{text:?}: port must be 1..=65535"))?;
            if !(1..=65535).contains(&parsed) {
                return Err(format!("{text:?}: port must be 1..=65535"));
            }
            Some(parsed as u16)
        }
    };
    Ok((hostname, port))
}

/// Finds a dependency cycle in a graph given as `(plugin_key, dependency_plugin_keys)`
/// edges (D148). Returns the cycle path including the repeated start key, e.g.
/// `["local:a", "local:b", "local:a"]`; `None` when the graph is acyclic.
pub fn dependency_cycle(edges: &[(String, Vec<String>)]) -> Option<Vec<String>> {
    use std::collections::BTreeMap;
    let graph: BTreeMap<&str, &[String]> = edges
        .iter()
        .map(|(key, deps)| (key.as_str(), deps.as_slice()))
        .collect();
    // 0 = unvisited, 1 = on the current path, 2 = done.
    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    fn visit<'a>(
        node: &'a str,
        graph: &BTreeMap<&'a str, &'a [String]>,
        state: &mut BTreeMap<&'a str, u8>,
        path: &mut Vec<&'a str>,
    ) -> Option<Vec<String>> {
        match state.get(node).copied().unwrap_or(0) {
            1 => {
                let start = path.iter().position(|entry| *entry == node).unwrap_or(0);
                let mut cycle: Vec<String> =
                    path[start..].iter().map(|key| key.to_string()).collect();
                cycle.push(node.to_string());
                return Some(cycle);
            }
            2 => return None,
            _ => {}
        }
        state.insert(node, 1);
        path.push(node);
        if let Some(neighbors) = graph.get(node) {
            for next in neighbors.iter() {
                let next: &'a str = next.as_str();
                // Edges to keys that are not nodes in the graph are leaves.
                if let Some(cycle) = visit(next, graph, state, path) {
                    return Some(cycle);
                }
            }
        }
        path.pop();
        state.insert(node, 2);
        None
    }
    let mut path = Vec::new();
    for node in graph.keys() {
        if state.get(node).copied().unwrap_or(0) == 0
            && let Some(cycle) = visit(node, &graph, &mut state, &mut path)
        {
            return Some(cycle);
        }
    }
    None
}

/// The plugin key of a dependency id: `github:<org>/<repo>:<asset>` for both GitHub
/// forms, the `local:<stem>` string itself for a local dependency (D148).
pub fn dependency_plugin_key(id: &str) -> Option<String> {
    if id.starts_with("github:") {
        if let Some((org, repo, _, asset)) = naming::parse_github_id(id) {
            return Some(format!("github:{org}/{repo}:{asset}"));
        }
        if let Some((org, repo, asset)) = naming::parse_github_key(id) {
            return Some(format!("github:{org}/{repo}:{asset}"));
        }
        None
    } else {
        naming::local_stem(id).map(|_| id.to_string())
    }
}

fn validate_dependencies(plugin_key: &str, value: Option<&Value>, errors: &mut ValidationErrors) {
    let dependencies = array_field(value, "dependencies", &mut errors.descriptor);
    if dependencies.len() > MAX_DEPENDENCIES {
        errors.descriptor.push(format!(
            "dependencies: at most {MAX_DEPENDENCIES} allowed, got {}",
            dependencies.len()
        ));
    }
    let mut seen: HashSet<String> = HashSet::new();
    for (i, dependency) in dependencies.iter().enumerate() {
        let path = format!("dependencies[{i}]");
        let Some(text) = dependency.as_str() else {
            errors.descriptor.push(format!("{path}: must be a string"));
            continue;
        };
        let Some(key) = dependency_plugin_key(text) else {
            errors.descriptor.push(format!(
                "{path}: {text:?} must be github:<org>/<repo>:<tag>:<asset>, github:<org>/<repo>:<asset> or local:<stem>"
            ));
            continue;
        };
        if !seen.insert(text.to_string()) {
            errors
                .descriptor
                .push(format!("{path}: duplicate dependency {text:?}"));
        }
        if key == plugin_key {
            errors
                .descriptor
                .push(format!("{path}: {text:?} is the plugin's own key"));
        }
    }
}

fn validate_catalog_ttl_s(value: Option<&Value>, errors: &mut ValidationErrors) {
    match value {
        None => errors.descriptor.push("catalog_ttl_s: missing".to_string()),
        Some(value) => match value.as_u64() {
            Some(ttl) if ttl <= MAX_CATALOG_TTL_S => {}
            Some(ttl) => errors.descriptor.push(format!(
                "catalog_ttl_s: must be 0..={MAX_CATALOG_TTL_S} seconds, got {ttl}"
            )),
            None => errors
                .descriptor
                .push("catalog_ttl_s: must be an integer 0..=2592000 seconds".to_string()),
        },
    }
}

fn validate_skills(value: Option<&Value>, errors: &mut ValidationErrors) {
    let skills = array_field(value, "skills", &mut errors.skill);
    if skills.len() > MAX_SKILLS {
        errors.skill.push(format!(
            "skills: at most {MAX_SKILLS} allowed, got {}",
            skills.len()
        ));
    }
    let mut seen: HashSet<String> = HashSet::new();
    for (i, skill) in skills.iter().enumerate() {
        let path = format!("skills[{i}]");
        let Some(skill) = skill.as_object() else {
            errors.skill.push(format!("{path}: must be an object"));
            continue;
        };
        if let Some(name) = check_name(
            skill.get("name"),
            &format!("{path}.name"),
            &mut errors.skill,
        ) && !seen.insert(name.clone())
        {
            errors.skill.push(format!("{path}: duplicate skill {name}"));
        }
        let Some(files) = skill.get("files").and_then(Value::as_array) else {
            errors.skill.push(format!("{path}.files: must be an array"));
            continue;
        };
        if files.len() > MAX_SKILL_FILES {
            errors.skill.push(format!(
                "{path}.files: at most {MAX_SKILL_FILES} allowed, got {}",
                files.len()
            ));
        }
        let mut total_bytes = 0usize;
        let mut skill_md: Option<String> = None;
        for (j, file) in files.iter().enumerate() {
            let file_path = format!("{path}.files[{j}]");
            let Some(file) = file.as_object() else {
                errors.skill.push(format!("{file_path}: must be an object"));
                continue;
            };
            let Some(rel) = file.get("path").and_then(Value::as_str) else {
                errors
                    .skill
                    .push(format!("{file_path}.path: must be a string"));
                continue;
            };
            if let Err(reason) = check_skill_path(rel) {
                errors.skill.push(format!("{file_path}.path: {reason}"));
            }
            let Some(contents) = file.get("contents").and_then(Value::as_str) else {
                errors
                    .skill
                    .push(format!("{file_path}.contents: must be a string"));
                continue;
            };
            total_bytes += contents.len();
            if rel == "SKILL.md" {
                skill_md = Some(contents.to_string());
            }
        }
        if total_bytes > MAX_SKILL_BYTES {
            errors.skill.push(format!(
                "{path}: files exceed {MAX_SKILL_BYTES} bytes (got {total_bytes})"
            ));
        }
        match skill_md {
            None => errors.skill.push(format!("{path}: SKILL.md is missing")),
            Some(contents) if !skill_frontmatter_valid(&contents) => errors.skill.push(format!(
                "{path}: SKILL.md needs name and description frontmatter"
            )),
            Some(_) => {}
        }
    }
}

fn check_skill_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("must not be empty".to_string());
    }
    if path.starts_with('/') {
        return Err("must be relative (no leading /)".to_string());
    }
    if path.split('/').any(|part| part == "..") {
        return Err("must not contain ..".to_string());
    }
    Ok(())
}

/// True when `contents` starts with a `---` frontmatter block that carries non-empty
/// `name` and `description` keys (D65, D84).
pub fn skill_frontmatter_valid(contents: &str) -> bool {
    let mut lines = contents.lines();
    match lines.next() {
        Some(line) if line.trim_end() == "---" => {}
        _ => return false,
    }
    let mut has_name = false;
    let mut has_description = false;
    for line in lines {
        let line = line.trim_end();
        if line == "---" {
            return has_name && has_description;
        }
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim().trim_matches('"').trim_matches('\'');
            if value.is_empty() {
                continue;
            }
            match key.trim() {
                "name" => has_name = true,
                "description" => has_description = true,
                _ => {}
            }
        }
    }
    false
}

/// Validates an operator value (or setting default) for `kind` (D73).
pub fn validate_setting_value(kind: SettingKind, value: &str) -> Result<(), &'static str> {
    match kind {
        SettingKind::String => Ok(()),
        SettingKind::Secret => {
            if value.is_empty() {
                Err("a non-empty string")
            } else {
                Ok(())
            }
        }
        SettingKind::Bool => {
            if value == "true" || value == "false" {
                Ok(())
            } else {
                Err("true or false")
            }
        }
        SettingKind::Number => {
            if value.parse::<f64>().is_ok_and(f64::is_finite) {
                Ok(())
            } else {
                Err("a number")
            }
        }
        SettingKind::Url => {
            if is_absolute_url(value) {
                Ok(())
            } else {
                Err("a URL (http:// or https://)")
            }
        }
        SettingKind::Oauth => Err("an OAuth connection (value is set by connecting an account)"),
    }
}

/// The human expectation string for a setting kind (D264 error messages).
pub fn setting_expectation(kind: SettingKind) -> &'static str {
    match kind {
        SettingKind::String => "a string",
        SettingKind::Secret => "a non-empty string",
        SettingKind::Bool => "true or false",
        SettingKind::Number => "a number",
        SettingKind::Url => "a URL (http:// or https://)",
        SettingKind::Oauth => "an OAuth connection (value is set by connecting an account)",
    }
}

/// OAuth descriptor validation (D270, provider-contract.md "Validation"): `oauth.name`
/// names exactly one `oauth` setting (required, no default); scopes ≤ 32 non-empty without
/// whitespace; `resource` HTTPS without fragment/trailing slash (loopback http allowed);
/// endpoints/issuer absolute HTTPS (loopback http allowed); `client_auth != none` requires
/// a declared `secret` setting; `client_credentials` requires `client_id` and a client
/// auth/secret; static `device_code` requires a device authorization endpoint.
fn validate_oauth(settings: Option<&Value>, value: Option<&Value>, errors: &mut ValidationErrors) {
    let Some(oauth) = value.filter(|value| !value.is_null()) else {
        return;
    };
    let Some(oauth) = oauth.as_object() else {
        errors
            .descriptor
            .push("oauth: must be an object or null".to_string());
        return;
    };
    let settings = settings
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let oauth_settings: Vec<&serde_json::Map<String, Value>> = settings
        .iter()
        .filter_map(Value::as_object)
        .filter(|setting| setting.get("kind").and_then(Value::as_str) == Some("oauth"))
        .collect();
    let name = oauth.get("name").and_then(Value::as_str).unwrap_or("");
    if name.is_empty() {
        errors
            .descriptor
            .push("oauth.name: must be a string".to_string());
    } else {
        let matching: Vec<&&serde_json::Map<String, Value>> = oauth_settings
            .iter()
            .filter(|setting| setting.get("name").and_then(Value::as_str) == Some(name))
            .collect();
        if matching.len() != 1 {
            errors.descriptor.push(format!(
                "oauth.name: must name exactly one setting of kind oauth, got {} matching",
                matching.len()
            ));
        } else {
            let setting = matching[0];
            let path = format!("settings[oauth.name={name}]");
            if setting.get("required").and_then(Value::as_bool) != Some(true) {
                errors
                    .descriptor
                    .push(format!("{path}: an oauth setting must be required: true"));
            }
            if setting
                .get("default")
                .is_some_and(|default| !default.is_null())
            {
                errors
                    .descriptor
                    .push(format!("{path}: an oauth setting must have default: null"));
            }
        }
    }
    let flow = oauth.get("flow").and_then(Value::as_str);
    let flow = match flow {
        Some(flow @ ("authorization_code" | "device_code" | "client_credentials")) => Some(flow),
        Some(other) => {
            errors
                .descriptor
                .push(format!("oauth.flow: unknown flow {other:?}"));
            None
        }
        None => {
            errors
                .descriptor
                .push("oauth.flow: must be a flow token".to_string());
            None
        }
    };
    let client_auth = oauth.get("client_auth").and_then(Value::as_str);
    let client_auth = match client_auth {
        Some(auth @ ("none" | "client_secret_post" | "client_secret_basic")) => Some(auth),
        Some(other) => {
            errors
                .descriptor
                .push(format!("oauth.client_auth: unknown client auth {other:?}"));
            None
        }
        None => {
            errors
                .descriptor
                .push("oauth.client_auth: must be a client auth token".to_string());
            None
        }
    };
    match oauth.get("scopes") {
        Some(Value::Array(scopes)) => {
            if scopes.len() > 32 {
                errors.descriptor.push(format!(
                    "oauth.scopes: at most 32 allowed, got {}",
                    scopes.len()
                ));
            }
            for (i, scope) in scopes.iter().enumerate() {
                match scope.as_str() {
                    Some(text) if !text.is_empty() && !text.chars().any(char::is_whitespace) => {}
                    _ => errors.descriptor.push(format!(
                        "oauth.scopes[{i}]: must be a non-empty string without whitespace"
                    )),
                }
            }
        }
        Some(_) => errors
            .descriptor
            .push("oauth.scopes: must be an array of strings".to_string()),
        None => errors
            .descriptor
            .push("oauth.scopes: must be an array of strings".to_string()),
    }
    if let Some(resource) = oauth.get("resource").filter(|value| !value.is_null()) {
        match resource.as_str() {
            Some(url) => {
                if let Err(reason) = check_oauth_url(url, true) {
                    errors.descriptor.push(format!("oauth.resource: {reason}"));
                } else if url.ends_with('/') {
                    errors
                        .descriptor
                        .push("oauth.resource: must not end with `/`".to_string());
                }
            }
            None => errors
                .descriptor
                .push("oauth.resource: must be a string or null".to_string()),
        }
    }
    for key in [
        "issuer",
        "authorization_endpoint",
        "token_endpoint",
        "device_authorization_endpoint",
        "revocation_endpoint",
        "registration_endpoint",
    ] {
        if let Some(url) = oauth.get(key).filter(|value| !value.is_null()) {
            match url.as_str() {
                Some(url) => {
                    if let Err(reason) = check_oauth_url(url, true) {
                        errors.descriptor.push(format!("oauth.{key}: {reason}"));
                    }
                }
                None => errors
                    .descriptor
                    .push(format!("oauth.{key}: must be a string or null")),
            }
        }
    }
    if let Some(redirect) = oauth.get("redirect_uri").filter(|value| !value.is_null()) {
        match redirect.as_str() {
            Some(url) => {
                if let Err(reason) = check_oauth_url(url, true) {
                    errors
                        .descriptor
                        .push(format!("oauth.redirect_uri: {reason}"));
                }
            }
            None => errors
                .descriptor
                .push("oauth.redirect_uri: must be a string or null".to_string()),
        }
    }
    if let Some(params) = oauth
        .get("extra_authorize_params")
        .filter(|value| !value.is_null())
    {
        match params.as_array() {
            Some(items) => {
                for (i, item) in items.iter().enumerate() {
                    let pair = item.as_array().filter(|pair| {
                        pair.len() == 2 && pair.iter().all(|part| part.as_str().is_some())
                    });
                    let Some(pair) = pair else {
                        errors.descriptor.push(format!(
                            "oauth.extra_authorize_params[{i}]: must be a [name, value] string pair"
                        ));
                        continue;
                    };
                    if let Some(name) = pair[0].as_str()
                        && matches!(
                            name,
                            "response_type"
                                | "client_id"
                                | "redirect_uri"
                                | "state"
                                | "code_challenge"
                                | "code_challenge_method"
                                | "resource"
                        )
                    {
                        errors.descriptor.push(format!(
                            "oauth.extra_authorize_params[{i}]: {name:?} is set by the router and cannot be overridden"
                        ));
                    }
                }
            }
            None => errors
                .descriptor
                .push("oauth.extra_authorize_params: must be an array of string pairs".to_string()),
        }
    }
    let secret_setting = oauth.get("client_secret_setting").and_then(Value::as_str);
    if let Some(auth) = client_auth
        && auth != "none"
    {
        match secret_setting {
            Some(secret_name) => {
                let declared = settings.iter().filter_map(Value::as_object).any(|setting| {
                    setting.get("name").and_then(Value::as_str) == Some(secret_name)
                        && setting.get("kind").and_then(Value::as_str) == Some("secret")
                });
                if !declared {
                    errors.descriptor.push(format!(
                        "oauth.client_secret_setting: must name a declared secret setting, got {secret_name:?}"
                    ));
                }
            }
            None => errors.descriptor.push(
                "oauth.client_secret_setting: required when client_auth is not none".to_string(),
            ),
        }
    }
    if flow == Some("client_credentials") {
        if oauth
            .get("client_id")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            errors
                .descriptor
                .push("oauth.client_id: client_credentials requires client_id".to_string());
        }
        if client_auth == Some("none") && secret_setting.is_none() {
            errors.descriptor.push(
                "oauth.client_auth: client_credentials requires a client auth and client_secret_setting"
                    .to_string(),
            );
        }
    }
    if flow == Some("device_code")
        && oauth
            .get("device_authorization_endpoint")
            .is_none_or(Value::is_null)
        && oauth
            .get("token_endpoint")
            .is_some_and(|value| !value.is_null())
    {
        errors.descriptor.push(
            "oauth.device_authorization_endpoint: device_code requires the device authorization endpoint or AS discovery"
                .to_string(),
        );
    }
}

/// Checks an OAuth URL: absolute `https` URL without a fragment; loopback `http`
/// (`127.0.0.1`, `[::1]`, `localhost`) is allowed (tests/dev) when `allow_loopback_http`.
fn check_oauth_url(text: &str, allow_loopback_http: bool) -> Result<(), String> {
    let Some((scheme, rest)) = text.split_once("://") else {
        return Err(format!("{text:?} must be an absolute URL"));
    };
    if rest.is_empty() {
        return Err(format!("{text:?} must be an absolute URL"));
    }
    if text.contains('#') {
        return Err(format!("{text:?} must not contain a fragment"));
    }
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    if authority.is_empty() {
        return Err(format!("{text:?} has no host"));
    }
    let host = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority);
    let host = if host.starts_with('[') {
        host.split(']')
            .next()
            .map(|h| format!("{h}]"))
            .unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    let loopback = matches!(host.as_str(), "127.0.0.1" | "[::1]" | "localhost");
    match scheme {
        "https" => Ok(()),
        "http" if allow_loopback_http && loopback => Ok(()),
        _ if scheme.eq_ignore_ascii_case("http") && !allow_loopback_http => {
            Err(format!("{text:?} must use https"))
        }
        other => Err(format!(
            "{text:?} must be an https URL, got scheme {other:?}"
        )),
    }
}

fn is_absolute_url(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once(':') else {
        return false;
    };
    if scheme.is_empty() || rest.is_empty() {
        return false;
    }
    let mut chars = scheme.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() => {
            chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn valid_descriptor() -> Value {
        json!({
            "contract": "atomic-router:provider@0.4.0",
            "models": [{
                "declared_name": "claude-sonnet-5.5",
                "surface": "chat",
                "capabilities": ["streaming", "tools"],
                "price": {"currency": "USD", "rules": [{"measure": "input_tokens", "rate": 3.0, "per": 1000000}]}
            }],
            "entries": [{
                "kind": "tool",
                "manifest": {
                    "name": "echo",
                    "description": "echo",
                    "input_schema": {"type": "object"},
                    "output_schema": null,
                    "tags": ["echo"],
                    "price": {"currency": "USD", "rules": [{"measure": "calls", "rate": 0.01, "per": 1}]}
                }
            }],
            "skills": [{
                "name": "test-skill",
                "description": "skill",
                "files": [{"path": "SKILL.md", "contents": "---\nname: test-skill\ndescription: s\n---\nbody"}]
            }],
            "settings": [{
                "name": "api_key",
                "kind": "secret",
                "required": true,
                "default": null,
                "description": "key"
            }],
            "hosts": ["127.0.0.1"],
            "dependencies": [],
            "catalog_ttl_s": 0
        })
    }

    #[test]
    fn a_valid_descriptor_passes() {
        assert_eq!(validate("local:demo", &valid_descriptor()), Ok(()));
    }

    #[test]
    fn model_rules() {
        let mut d = valid_descriptor();
        d["models"][0]["surface"] = json!("tool");
        let err = validate("local:demo", &d).unwrap_err();
        assert_eq!(err.kind(), Some(ErrorKind::InvalidDescriptor));
        assert!(err.descriptor[0].contains("surface"));

        let mut d = valid_descriptor();
        d["models"][0]["capabilities"] = json!(["streaming", "telepathy"]);
        assert_eq!(
            validate("local:demo", &d).unwrap_err().kind(),
            Some(ErrorKind::InvalidDescriptor)
        );

        let mut d = valid_descriptor();
        let dup = d["models"][0].clone();
        d["models"].as_array_mut().unwrap().push(dup);
        assert!(validate("local:demo", &d).unwrap_err().descriptor[0].contains("duplicate"));
    }

    #[test]
    fn entry_rules_and_mcp_name_conflicts() {
        let mut d = valid_descriptor();
        d["entries"][0]["manifest"]["input_schema"] = json!("not an object");
        assert_eq!(
            validate("local:demo", &d).unwrap_err().kind(),
            Some(ErrorKind::InvalidDescriptor)
        );

        // two entries normalizing to the same mcp_name -> conflict
        let mut d = valid_descriptor();
        let mut second = d["entries"][0].clone();
        second["manifest"]["name"] = json!("Echo");
        d["entries"].as_array_mut().unwrap().push(second);
        let err = validate("local:demo", &d).unwrap_err();
        assert_eq!(err.kind(), Some(ErrorKind::Conflict));
        assert_eq!(err.conflicts, vec!["local_demo__echo".to_string()]);

        // reserved router name (the entry name normalizes to one) -> conflict
        let mut d = valid_descriptor();
        d["entries"][0]["manifest"]["name"] = json!("Search_Tool");
        let err = validate("local:demo", &d).unwrap_err();
        assert_eq!(err.kind(), Some(ErrorKind::Conflict));
        assert_eq!(err.conflicts, vec!["search_tool".to_string()]);

        let mut d = valid_descriptor();
        d["entries"][0]["manifest"]["name"] = json!("admin_plugins_list");
        assert_eq!(
            validate("local:demo", &d).unwrap_err().kind(),
            Some(ErrorKind::Conflict)
        );
    }

    #[test]
    fn price_rules() {
        for bad in [
            json!({"currency": "EUR", "rules": []}),
            json!({"currency": "USD", "rules": [{"measure": "x", "rate": -1.0, "per": 1.0}]}),
            json!({"currency": "USD", "rules": [{"measure": "x", "rate": 1.0, "per": 0.0}]}),
            json!({"currency": "USD", "rules": [{"measure": "", "rate": 1.0, "per": 1.0}]}),
        ] {
            let mut d = valid_descriptor();
            d["models"][0]["price"] = bad;
            assert_eq!(
                validate("local:demo", &d).unwrap_err().kind(),
                Some(ErrorKind::InvalidDescriptor)
            );
        }
    }

    #[test]
    fn setting_rules() {
        let mut d = valid_descriptor();
        d["settings"][0]["kind"] = json!("color");
        assert_eq!(
            validate("local:demo", &d).unwrap_err().kind(),
            Some(ErrorKind::InvalidDescriptor)
        );

        let mut d = valid_descriptor();
        d["settings"][0] =
            json!({"name": "n", "kind": "number", "required": false, "default": "abc"});
        assert_eq!(
            validate("local:demo", &d).unwrap_err().kind(),
            Some(ErrorKind::InvalidDescriptor)
        );
    }

    #[test]
    fn skill_rules_are_invalid_skill() {
        let mut d = valid_descriptor();
        d["skills"][0]["files"][0]["contents"] = json!("no frontmatter");
        let err = validate("local:demo", &d).unwrap_err();
        assert_eq!(err.kind(), Some(ErrorKind::InvalidSkill));
        assert!(err.skill[0].contains("SKILL.md"));

        let mut d = valid_descriptor();
        d["skills"][0]["files"][0]["path"] = json!("/abs/SKILL.md");
        assert_eq!(
            validate("local:demo", &d).unwrap_err().kind(),
            Some(ErrorKind::InvalidSkill)
        );

        let mut d = valid_descriptor();
        d["skills"][0]["files"][0]["path"] = json!("../SKILL.md");
        assert_eq!(
            validate("local:demo", &d).unwrap_err().kind(),
            Some(ErrorKind::InvalidSkill)
        );
    }

    #[test]
    fn host_rules() {
        for bad in [
            json!(["ftp://example.com"]),
            json!(["https://EXAMPLE.com"]),
            json!(["example.com/path"]),
            json!(["https://example.com/path"]),
            json!(["example.com:0"]),
            json!(["example.com:70000"]),
            json!(["example.com", "example.com:443"]),
            json!(["example.com", "example.com"]),
            json!(["https://example.com", "https://example.com"]),
        ] {
            let mut d = valid_descriptor();
            d["hosts"] = bad;
            assert_eq!(
                validate("local:demo", &d).unwrap_err().kind(),
                Some(ErrorKind::InvalidDescriptor)
            );
        }
        let mut d = valid_descriptor();
        d["hosts"] = json!(["example.com:443", "example.com:8443"]);
        assert_eq!(validate("local:demo", &d), Ok(()));
        // S-05: scheme-qualified entries are accepted; the scheme must match the host.
        let mut d = valid_descriptor();
        d["hosts"] = json!([
            "https://example.com",
            "wss://ws.example.com:443",
            "http://localhost:8080"
        ]);
        assert_eq!(validate("local:demo", &d), Ok(()));
    }

    #[test]
    fn setting_values_validate_by_kind() {
        assert_eq!(
            validate_setting_value(SettingKind::Secret, ""),
            Err("a non-empty string")
        );
        assert_eq!(validate_setting_value(SettingKind::Secret, "s"), Ok(()));
        assert_eq!(validate_setting_value(SettingKind::String, ""), Ok(()));
        assert_eq!(validate_setting_value(SettingKind::Bool, "true"), Ok(()));
        assert_eq!(
            validate_setting_value(SettingKind::Bool, "yes"),
            Err("true or false")
        );
        assert_eq!(validate_setting_value(SettingKind::Number, "1.5"), Ok(()));
        assert_eq!(
            validate_setting_value(SettingKind::Number, "NaN"),
            Err("a number")
        );
        assert_eq!(
            validate_setting_value(SettingKind::Url, "https://example.com"),
            Ok(())
        );
        assert_eq!(
            validate_setting_value(SettingKind::Url, "/relative"),
            Err("a URL (http:// or https://)")
        );
        assert_eq!(setting_expectation(SettingKind::String), "a string");
    }

    #[test]
    fn dependency_and_ttl_rules() {
        // Valid forms: pinned GitHub id, GitHub key, local stem.
        let mut d = valid_descriptor();
        d["dependencies"] = json!([
            "github:org/repo:v1:asset.wasm",
            "github:org/repo:other.wasm",
            "local:dep"
        ]);
        assert_eq!(validate("local:demo", &d), Ok(()));

        for bad in [
            json!("local:dep"),
            json!(["nope"]),
            json!(["github:org/repo"]),
            json!(["github:org/repo:"]),
            json!(["github:org/repo:v1:"]),
            json!(["github:/repo:v1:asset.wasm"]),
            json!(["local:"]),
            json!(["local:dep", "local:dep"]),
        ] {
            let mut d = valid_descriptor();
            d["dependencies"] = bad;
            assert_eq!(
                validate("local:demo", &d).unwrap_err().kind(),
                Some(ErrorKind::InvalidDescriptor)
            );
        }

        // Self dependency by key (pinned id and key form) is invalid.
        let mut d = valid_descriptor();
        d["dependencies"] = json!(["local:demo"]);
        assert!(validate("local:demo", &d).unwrap_err().descriptor[0].contains("own key"));
        let mut d = valid_descriptor();
        d["dependencies"] = json!(["github:org/repo:v1:asset.wasm"]);
        assert!(
            validate("github:org/repo:asset.wasm", &d)
                .unwrap_err()
                .descriptor[0]
                .contains("own key")
        );

        // Cycles across the installed graph are reported with the path.
        assert_eq!(
            dependency_cycle(&[
                ("local:a".to_string(), vec!["local:b".to_string()]),
                ("local:b".to_string(), vec!["local:a".to_string()]),
            ]),
            Some(vec![
                "local:a".to_string(),
                "local:b".to_string(),
                "local:a".to_string()
            ])
        );
        assert_eq!(
            dependency_cycle(&[
                ("local:a".to_string(), vec!["local:b".to_string()]),
                ("local:b".to_string(), vec![]),
            ]),
            None
        );

        // > 16 dependencies fails.
        let mut d = valid_descriptor();
        d["dependencies"] = json!((0..17).map(|i| format!("local:dep{i}")).collect::<Vec<_>>());
        assert_eq!(
            validate("local:demo", &d).unwrap_err().kind(),
            Some(ErrorKind::InvalidDescriptor)
        );

        // catalog_ttl_s range 0..=2_592_000.
        let mut d = valid_descriptor();
        d["catalog_ttl_s"] = json!(2_592_000);
        assert_eq!(validate("local:demo", &d), Ok(()));
        for bad in [json!(-1), json!(2_592_001), json!("60"), json!(null)] {
            let mut d = valid_descriptor();
            d["catalog_ttl_s"] = bad;
            assert_eq!(
                validate("local:demo", &d).unwrap_err().kind(),
                Some(ErrorKind::InvalidDescriptor)
            );
        }
    }

    #[test]
    fn timeout_ms_accepts_u64_null_or_absent_and_rejects_non_u64() {
        let mut d = valid_descriptor();
        d["models"][0]["timeout_ms"] = json!(null);
        d["entries"][0]["manifest"]["timeout_ms"] = json!(0);
        assert_eq!(validate("local:demo", &d), Ok(()));
        d["models"][0]["timeout_ms"] = json!(604_800_000u64);
        d["entries"][0]["manifest"]["timeout_ms"] = json!(u64::MAX);
        assert_eq!(validate("local:demo", &d), Ok(()));
        for bad in [json!(-1), json!(1.5), json!("5"), json!(true)] {
            let mut d = valid_descriptor();
            d["models"][0]["timeout_ms"] = bad.clone();
            let errors = validate("local:demo", &d).unwrap_err();
            assert_eq!(errors.kind(), Some(ErrorKind::InvalidDescriptor));
            assert!(
                errors
                    .descriptor
                    .iter()
                    .any(|e| e.contains("models[0].timeout_ms")),
                "{errors:?}"
            );
            let mut d = valid_descriptor();
            d["entries"][0]["manifest"]["timeout_ms"] = bad;
            let errors = validate("local:demo", &d).unwrap_err();
            assert!(
                errors
                    .descriptor
                    .iter()
                    .any(|e| e.contains("entries[0].manifest.timeout_ms")),
                "{errors:?}"
            );
        }
    }

    #[test]
    fn descriptor_caps_and_empty_price_rules() {
        let mut d = valid_descriptor();
        d["models"] = json!(
            (0..=8192)
                .map(|i| json!({
                    "declared_name": format!("m{i}"),
                    "surface": "chat",
                    "capabilities": [],
                    "price": {"currency": "USD", "rules": []}
                }))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            validate("local:demo", &d).unwrap_err().kind(),
            Some(ErrorKind::InvalidDescriptor)
        );

        // Empty price rules are valid (unknown/unavailable price, D147).
        let mut d = valid_descriptor();
        d["models"][0]["price"]["rules"] = json!([]);
        d["entries"][0]["manifest"]["price"]["rules"] = json!([]);
        assert_eq!(validate("local:demo", &d), Ok(()));

        // Serialized descriptor size cap (64 MiB, D297): an oversize entry description
        // crosses the cap and is reported.
        let mut d = valid_descriptor();
        d["entries"][0]["manifest"]["description"] = json!("x".repeat(MAX_DESCRIPTOR_BYTES));
        let err = validate("local:demo", &d).unwrap_err();
        assert!(
            err.descriptor
                .iter()
                .any(|message| message.contains("serialized size")),
            "{err:?}"
        );
        assert_eq!(MAX_DESCRIPTOR_BYTES, 64 * 1024 * 1024);
    }

    fn schema_of_exact_bytes(bytes: usize) -> Value {
        let empty = json!({"description": ""});
        let overhead = serde_json::to_vec(&empty).unwrap().len();
        assert!(bytes >= overhead);
        json!({"description": "x".repeat(bytes - overhead)})
    }

    #[test]
    fn entry_schema_size_cap_reports_the_entry_name() {
        assert_eq!(MAX_ENTRY_INPUT_SCHEMA_BYTES, 16 * 1024);
        let mut d = valid_descriptor();
        let schema = schema_of_exact_bytes(MAX_ENTRY_INPUT_SCHEMA_BYTES);
        assert_eq!(
            serde_json::to_vec(&schema).unwrap().len(),
            MAX_ENTRY_INPUT_SCHEMA_BYTES
        );
        d["entries"][0]["manifest"]["input_schema"] = schema;
        assert_eq!(validate("local:demo", &d), Ok(()));

        let mut d = valid_descriptor();
        let schema = schema_of_exact_bytes(MAX_ENTRY_INPUT_SCHEMA_BYTES + 1);
        d["entries"][0]["manifest"]["input_schema"] = schema;
        let err = validate("local:demo", &d).unwrap_err();
        assert_eq!(err.kind(), Some(ErrorKind::InvalidDescriptor));
        assert!(
            err.descriptor.iter().any(|message| message.contains(
                "entries[0] (echo).manifest.input_schema: at most 16384 bytes, got 16385"
            )),
            "{err:?}"
        );
    }

    #[test]
    fn tag_count_and_length_caps_report_the_entry_name() {
        assert_eq!(MAX_TAGS, 16);
        assert_eq!(MAX_TAG_CHARS, 64);
        let mut d = valid_descriptor();
        d["entries"][0]["manifest"]["tags"] = json!(
            (0..MAX_TAGS)
                .map(|i| {
                    let prefix = format!("{i}-");
                    format!("{prefix}{}", "x".repeat(MAX_TAG_CHARS - prefix.len()))
                })
                .collect::<Vec<_>>()
        );
        assert_eq!(validate("local:demo", &d), Ok(()));

        let mut d = valid_descriptor();
        d["entries"][0]["manifest"]["tags"] = json!(
            (0..=MAX_TAGS)
                .map(|i| format!("tag{i}"))
                .collect::<Vec<_>>()
        );
        let err = validate("local:demo", &d).unwrap_err();
        assert!(
            err.descriptor.iter().any(|message| message
                .contains("entries[0] (echo).manifest.tags: at most 16 tags, got 17")),
            "{err:?}"
        );

        let mut d = valid_descriptor();
        d["entries"][0]["manifest"]["tags"] = json!(["x".repeat(MAX_TAG_CHARS + 1)]);
        let err = validate("local:demo", &d).unwrap_err();
        assert!(
            err.descriptor.iter().any(|message| message
                .contains("entries[0] (echo).manifest.tags[0]: at most 64 characters")),
            "{err:?}"
        );
    }

    fn oauth_descriptor(oauth: Value) -> Value {
        json!({
            "contract": "atomic-router:provider@0.4.0",
            "models": [],
            "entries": [],
            "skills": [],
            "settings": [
                {"name": "oauth", "kind": "oauth", "required": true, "default": null, "description": "OAuth"},
                {"name": "client_secret", "kind": "secret", "required": false, "default": null, "description": null}
            ],
            "hosts": [],
            "dependencies": [],
            "catalog_ttl_s": 0,
            "oauth": oauth
        })
    }

    fn oauth_block() -> Value {
        json!({
            "name": "oauth",
            "flow": "authorization_code",
            "scopes": ["mail.read", "mail.send"],
            "resource": "https://mcp.example.test/mcp",
            "issuer": null,
            "authorization_endpoint": null,
            "token_endpoint": null,
            "device_authorization_endpoint": null,
            "revocation_endpoint": null,
            "registration_endpoint": null,
            "client_id": null,
            "client_auth": "none",
            "client_secret_setting": null,
            "redirect_uri": null,
            "extra_authorize_params": []
        })
    }

    fn oauth_errors(descriptor: &Value) -> Vec<String> {
        match validate("local:demo", descriptor) {
            Ok(()) => Vec::new(),
            Err(errors) => errors.descriptor,
        }
    }

    #[test]
    fn oauth_descriptor_validation_rules() {
        // Absent/null oauth block is valid (contract 0.4.0).
        let mut d = valid_descriptor();
        d["contract"] = json!("atomic-router:provider@0.4.0");
        assert_eq!(validate("local:demo", &d), Ok(()));
        assert!(oauth_errors(&oauth_descriptor(Value::Null)).is_empty());

        // The exact descriptor JSON view from the plan validates.
        assert!(oauth_errors(&oauth_descriptor(oauth_block())).is_empty());
        // Loopback http resource/endpoints are allowed (tests/dev).
        let mut block = oauth_block();
        block["resource"] = json!("http://127.0.0.1:18080/mcp");
        block["token_endpoint"] = json!("http://127.0.0.1:18080/token");
        assert!(oauth_errors(&oauth_descriptor(block)).is_empty());

        // oauth.name must name exactly one kind-oauth setting.
        let mut block = oauth_block();
        block["name"] = json!("other");
        assert!(
            oauth_errors(&oauth_descriptor(block))
                .iter()
                .any(|e| e.contains("oauth.name"))
        );
        let mut d = oauth_descriptor(oauth_block());
        d["settings"][0]["kind"] = json!("string");
        assert!(oauth_errors(&d).iter().any(|e| e.contains("oauth.name")));
        let mut d = oauth_descriptor(oauth_block());
        d["settings"][0]["required"] = json!(false);
        d["settings"][0]["default"] = json!("x");
        let errors = oauth_errors(&d);
        assert!(
            errors.iter().any(|e| e.contains("required: true")),
            "{errors:?}"
        );
        assert!(
            errors.iter().any(|e| e.contains("default: null")),
            "{errors:?}"
        );

        // Scopes: <= 32, non-empty, no whitespace.
        let mut block = oauth_block();
        block["scopes"] = json!(vec!["s".to_string(); 33]);
        assert!(
            oauth_errors(&oauth_descriptor(block))
                .iter()
                .any(|e| e.contains("scopes"))
        );
        for bad in [json!(""), json!("a b")] {
            let mut block = oauth_block();
            block["scopes"] = json!([bad]);
            assert!(
                oauth_errors(&oauth_descriptor(block))
                    .iter()
                    .any(|e| e.contains("scopes"))
            );
        }

        // Resource: https, no fragment, no trailing slash.
        for bad in [
            "http://mcp.example.test/mcp",
            "https://mcp.example.test/mcp/",
            "https://mcp.example.test/mcp#frag",
            "not-a-url",
        ] {
            let mut block = oauth_block();
            block["resource"] = json!(bad);
            let errors = oauth_errors(&oauth_descriptor(block));
            assert!(
                errors.iter().any(|e| e.contains("oauth.resource")),
                "{bad}: {errors:?}"
            );
        }

        // Endpoints/issuer: https (loopback http allowed) and flow tokens.
        for key in [
            "issuer",
            "authorization_endpoint",
            "token_endpoint",
            "device_authorization_endpoint",
            "revocation_endpoint",
            "registration_endpoint",
        ] {
            let mut block = oauth_block();
            block[key] = json!("http://auth.example.test/x");
            let errors = oauth_errors(&oauth_descriptor(block));
            assert!(errors.iter().any(|e| e.contains(key)), "{key}: {errors:?}");
        }
        let mut block = oauth_block();
        block["flow"] = json!("implicit");
        block["client_auth"] = json!("private_key_jwt");
        let errors = oauth_errors(&oauth_descriptor(block));
        assert!(
            errors.iter().any(|e| e.contains("oauth.flow")),
            "{errors:?}"
        );
        assert!(
            errors.iter().any(|e| e.contains("oauth.client_auth")),
            "{errors:?}"
        );

        // client_auth != none requires a declared secret setting.
        let mut block = oauth_block();
        block["client_auth"] = json!("client_secret_post");
        assert!(
            oauth_errors(&oauth_descriptor(block))
                .iter()
                .any(|e| e.contains("client_secret_setting"))
        );
        let mut block = oauth_block();
        block["client_auth"] = json!("client_secret_basic");
        block["client_secret_setting"] = json!("missing");
        assert!(
            oauth_errors(&oauth_descriptor(block))
                .iter()
                .any(|e| e.contains("client_secret_setting"))
        );
        let mut block = oauth_block();
        block["client_auth"] = json!("client_secret_basic");
        block["client_secret_setting"] = json!("client_secret");
        assert!(oauth_errors(&oauth_descriptor(block)).is_empty());

        // client_credentials requires client_id (and a client auth/secret).
        let mut block = oauth_block();
        block["flow"] = json!("client_credentials");
        let errors = oauth_errors(&oauth_descriptor(block));
        assert!(errors.iter().any(|e| e.contains("client_id")), "{errors:?}");
        let mut block = oauth_block();
        block["flow"] = json!("client_credentials");
        block["client_id"] = json!("cc-client");
        block["client_auth"] = json!("client_secret_post");
        block["client_secret_setting"] = json!("client_secret");
        assert!(oauth_errors(&oauth_descriptor(block)).is_empty());

        // Static device_code without a device endpoint is rejected.
        let mut block = oauth_block();
        block["flow"] = json!("device_code");
        block["token_endpoint"] = json!("https://auth.example.test/token");
        let errors = oauth_errors(&oauth_descriptor(block.clone()));
        assert!(
            errors
                .iter()
                .any(|e| e.contains("device_authorization_endpoint")),
            "{errors:?}"
        );
        block["device_authorization_endpoint"] = json!("https://auth.example.test/device");
        assert!(oauth_errors(&oauth_descriptor(block)).is_empty());

        // Setting value validation: an oauth setting never accepts an operator value.
        assert_eq!(
            validate_setting_value(SettingKind::Oauth, "anything"),
            Err("an OAuth connection (value is set by connecting an account)")
        );
        let mut d = valid_descriptor();
        d["settings"][0]["kind"] = json!("oauth");
        d["settings"][0]["default"] = json!("x");
        assert!(
            validate("local:demo", &d)
                .unwrap_err()
                .descriptor
                .iter()
                .any(|e| e.contains("default"))
        );
    }
}
