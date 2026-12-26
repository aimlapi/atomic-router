//! Skills over MCP (SEP-2640 / `io.modelcontextprotocol/skills`): the four bundled router
//! skills (`atomic-router`, `atomic-router-plugins`, `atomic-router-security`,
//! `add-a-plugin`, embedded in the binary, owner `router`) plus plugin skills stored in
//! the `skills` table, owner = plugin slug (data-shapes §7, D41, D65, D104, D153).
//!
//! rmcp 3.17 validates the `skills/list` / `skills/get` results: a `Skill.uri` is the URI of
//! its `SKILL.md` (`skill://<owner>/<skill>/SKILL.md`), its frontmatter name must match the
//! last URI segment, and the file manifest must list that exact `SKILL.md` URI.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use atomic_router_shared::error::{ErrorKind, RouterError};
use rmcp::model::{
    GetSkillResult, ListResourcesResult, ListSkillsResult, ReadResourceResult, Resource,
    ResourceContents, Skill, SkillFrontmatter, SkillResource, SkillResources,
};

use crate::McpState;

fn internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("store: {error}"))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Percent-encodes a skill file path, keeping `/` separators and unreserved characters.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Percent-decodes `input` (invalid escapes kept literally).
fn decode_percent(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            out.push(high * 16 + low);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Canonicalizes a skill file path the way the manifest validator does: drops empty and
/// `.` segments; `None` when no file leaf remains.
fn normalize_skill_path(path: &str) -> Option<String> {
    let mut segments = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => continue,
            ".." => return None,
            other => segments.push(other),
        }
    }
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("/"))
    }
}

/// The bundled router skills (D65, D153): `atomic-router`, `atomic-router-plugins`,
/// `atomic-router-security` and `add-a-plugin`, embedded in the binary and served under
/// owner `router` (not rows in `skills`, D104).
const BUNDLED_SKILLS: &[(&str, &str)] = &[
    (
        "atomic-router",
        include_str!("../../../skills/atomic-router/SKILL.md"),
    ),
    (
        "atomic-router-plugins",
        include_str!("../../../skills/atomic-router-plugins/SKILL.md"),
    ),
    (
        "atomic-router-security",
        include_str!("../../../skills/atomic-router-security/SKILL.md"),
    ),
    (
        "add-a-plugin",
        include_str!("../../../skills/add-a-plugin/SKILL.md"),
    ),
];

/// Extracts `name` and `description` from a `SKILL.md` frontmatter block (`---` fenced,
/// one `key: value` per line).
fn parse_frontmatter(contents: &str) -> Option<(String, String)> {
    let rest = contents.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    let mut name = None;
    let mut description = None;
    for line in rest[..end].lines() {
        if let Some(value) = line.strip_prefix("name:") {
            name = Some(value.trim().to_string());
        } else if let Some(value) = line.strip_prefix("description:") {
            description = Some(value.trim().to_string());
        }
    }
    Some((name?, description?))
}

/// The bundled skills as `Skill` entries under owner `router`, ordered by URI.
pub fn bundled_skills() -> Vec<Skill> {
    let mut skills: Vec<Skill> = BUNDLED_SKILLS
        .iter()
        .filter_map(|(fallback_name, contents)| {
            let (name, description) = parse_frontmatter(contents)
                .unwrap_or_else(|| ((*fallback_name).to_string(), String::new()));
            build_skill(
                "router",
                &name,
                &description,
                &[("SKILL.md".to_string(), (*contents).to_string())],
            )
        })
        .collect();
    skills.sort_by(|a, b| a.uri.cmp(&b.uri));
    skills
}

fn mime_for(path: &str) -> &'static str {
    if path.ends_with(".md") {
        "text/markdown"
    } else if path.ends_with(".json") {
        "application/json"
    } else {
        "text/plain"
    }
}

/// One plugin skill row assembled into a SEP-2640 `Skill`, or `None` when rmcp's manifest
/// validation rejects it (logged; a single bad skill must not break the whole listing).
fn build_skill(
    owner: &str,
    name: &str,
    description: &str,
    files: &[(String, String)],
) -> Option<Skill> {
    let manifest_uri = format!("skill://{owner}/{name}/SKILL.md");
    let mut seen = HashSet::new();
    let mut resources = Vec::with_capacity(files.len());
    for (path, contents) in files {
        let Some(path) = normalize_skill_path(path) else {
            continue;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        let uri = if path == "SKILL.md" {
            manifest_uri.clone()
        } else {
            format!("skill://{owner}/{name}/{}", encode_path(&path))
        };
        resources.push(SkillResource::from_bytes(uri, contents.as_bytes()));
    }
    if !seen.contains("SKILL.md") {
        tracing::warn!(owner, name, "skipping skill without SKILL.md");
        return None;
    }
    let skill = Skill::new(
        manifest_uri,
        SkillFrontmatter::new(name.to_string(), description.to_string()),
        SkillResources::Files(resources),
    );
    match skill.validate() {
        Ok(()) => Some(skill),
        Err(error) => {
            tracing::warn!(owner, name, %error, "skipping skill rmcp's validation rejects");
            None
        }
    }
}

/// Every plugin skill as a SEP-2640 `Skill`, ordered by URI.
pub fn plugin_skills(state: &McpState) -> Result<Vec<Skill>, RouterError> {
    let db = state.catalog.db();
    let generation = {
        let cache = state
            .skills_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((cached_generation, skills)) = cache.as_ref()
            && *cached_generation == db.catalog_generation()
        {
            return Ok((**skills).clone());
        }
        db.catalog_generation()
    };
    let slugs: HashMap<String, String> = db
        .list_plugins()
        .map_err(internal)?
        .into_iter()
        .map(|plugin| (plugin.plugin_key, plugin.slug))
        .collect();
    let rows = db.list_skills().map_err(internal)?;
    let mut skills = Vec::new();
    for row in &rows {
        let Some(owner) = slugs.get(&row.plugin_key) else {
            continue;
        };
        let files: Vec<(String, String)> = row
            .files
            .iter()
            .map(|file| (file.path.clone(), file.contents.clone()))
            .collect();
        if let Some(skill) = build_skill(owner, &row.name, &row.description, &files) {
            skills.push(skill);
        }
    }
    skills.sort_by(|a, b| a.uri.cmp(&b.uri));
    let mut cache = state
        .skills_cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *cache = Some((generation, Arc::new(skills.clone())));
    Ok(skills)
}

/// Every skill the router serves: bundled `router` skills plus plugin skills, ordered
/// by URI.
pub fn all_skills(state: &McpState) -> Result<Vec<Skill>, RouterError> {
    let mut skills = bundled_skills();
    skills.extend(plugin_skills(state)?);
    skills.sort_by(|a, b| a.uri.cmp(&b.uri));
    Ok(skills)
}

/// `skills/list` (one page, every skill).
pub fn list_skills(state: &McpState) -> Result<ListSkillsResult, RouterError> {
    Ok(ListSkillsResult::with_all_items(all_skills(state)?))
}

/// The outcome of resolving a `skill://...` URI (D137): the canonical
/// `skill://<owner>/<skill>/<path>` form first, else the short `skill://<skill>/<path>`
/// form when exactly one owner has that skill. Ambiguous carries the candidate canonical
/// `SKILL.md` URIs; not-found carries the available canonical `SKILL.md` URIs (may be
/// empty).
pub enum SkillResolution {
    Found {
        owner: String,
        skill: Box<Skill>,
        path: String,
        contents: String,
    },
    Ambiguous(Vec<String>),
    NotFound(Vec<String>),
}

/// The outcome of `skills/get`.
pub enum SkillGet {
    Found(Box<GetSkillResult>),
    Ambiguous(Vec<String>),
    NotFound(Vec<String>),
}

/// The outcome of `resources/read`.
pub enum ResourceRead {
    Found(Box<ReadResourceResult>),
    Ambiguous(Vec<String>),
    NotFound(Vec<String>),
}

struct SkillSource {
    owner: String,
    skill: Skill,
    files: Vec<(String, String)>,
}

fn skill_file_uri(owner: &str, name: &str, path: &str) -> String {
    if path == "SKILL.md" {
        format!("skill://{owner}/{name}/SKILL.md")
    } else {
        format!("skill://{owner}/{name}/{}", encode_path(path))
    }
}

/// Every skill the router serves with its owner, canonical URI and normalized files.
fn skill_sources(state: &McpState) -> Result<Vec<SkillSource>, RouterError> {
    let mut sources = Vec::new();
    for (fallback_name, contents) in BUNDLED_SKILLS {
        let (name, description) = parse_frontmatter(contents)
            .unwrap_or_else(|| ((*fallback_name).to_string(), String::new()));
        let files = vec![("SKILL.md".to_string(), (*contents).to_string())];
        if let Some(skill) = build_skill("router", &name, &description, &files) {
            sources.push(SkillSource {
                owner: "router".to_string(),
                skill,
                files,
            });
        }
    }
    let db = state.catalog.db();
    let slugs: HashMap<String, String> = db
        .list_plugins()
        .map_err(internal)?
        .into_iter()
        .map(|plugin| (plugin.plugin_key, plugin.slug))
        .collect();
    for row in db.list_skills().map_err(internal)? {
        let Some(owner) = slugs.get(&row.plugin_key) else {
            continue;
        };
        let files: Vec<(String, String)> = row
            .files
            .iter()
            .map(|file| (file.path.clone(), file.contents.clone()))
            .collect();
        if let Some(skill) = build_skill(owner, &row.name, &row.description, &files) {
            sources.push(SkillSource {
                owner: owner.clone(),
                skill,
                files,
            });
        }
    }
    sources.sort_by(|a, b| a.skill.uri.cmp(&b.skill.uri));
    Ok(sources)
}

fn skill_uris(sources: &[SkillSource]) -> Vec<String> {
    let mut uris: Vec<String> = sources
        .iter()
        .map(|source| source.skill.uri.clone())
        .collect();
    uris.sort();
    uris.truncate(8);
    uris
}

fn skill_file_uris(source: &SkillSource) -> Vec<String> {
    let name = &source.skill.frontmatter.name;
    let mut uris: Vec<String> = source
        .files
        .iter()
        .filter_map(|(path, _)| normalize_skill_path(path))
        .map(|path| skill_file_uri(&source.owner, name, &path))
        .collect();
    uris.sort();
    uris.dedup();
    uris
}

fn found_file(source: SkillSource, path: String) -> SkillResolution {
    let contents = source
        .files
        .iter()
        .find(|(file_path, _)| normalize_skill_path(file_path).as_deref() == Some(path.as_str()))
        .map(|(_, contents)| contents.clone());
    match contents {
        Some(contents) => SkillResolution::Found {
            owner: source.owner,
            skill: Box::new(source.skill),
            path,
            contents,
        },
        None => SkillResolution::NotFound(skill_file_uris(&source)),
    }
}

/// Resolves a `skill://<owner>/<skill>/<path>` URI (canonical) or
/// `skill://<skill>/<path>` (short, unique skill name) against the served skills.
pub fn resolve_skill(state: &McpState, uri: &str) -> Result<SkillResolution, RouterError> {
    let Some(rest) = uri.strip_prefix("skill://") else {
        return Ok(SkillResolution::NotFound(Vec::new()));
    };
    let raw_segments: Vec<&str> = rest.split('/').collect();
    if raw_segments.len() < 2 {
        return Ok(SkillResolution::NotFound(skill_uris(&skill_sources(
            state,
        )?)));
    }
    let decoded: Vec<String> = raw_segments
        .iter()
        .map(|segment| decode_percent(segment))
        .collect();
    let sources = skill_sources(state)?;
    // Canonical form: skill://<owner>/<skill>/<path>. Only claimed by an exact owner +
    // skill match; otherwise the same URI is tried as the short form.
    if decoded.len() >= 3 {
        let owner = &decoded[0];
        let skill_name = &decoded[1];
        if let Some(source) = sources
            .iter()
            .find(|source| source.owner == *owner && source.skill.frontmatter.name == *skill_name)
        {
            let raw_path = decoded[2..].join("/");
            return Ok(match normalize_skill_path(&raw_path) {
                Some(path) => found_file(
                    SkillSource {
                        owner: source.owner.clone(),
                        skill: source.skill.clone(),
                        files: source.files.clone(),
                    },
                    path,
                ),
                None => SkillResolution::NotFound(skill_file_uris(source)),
            });
        }
    }
    // Short form: skill://<skill>/<path> — accepted when exactly one owner has the skill.
    let skill_name = &decoded[0];
    let raw_path = decoded[1..].join("/");
    let Some(path) = normalize_skill_path(&raw_path) else {
        return Ok(SkillResolution::NotFound(skill_uris(&sources)));
    };
    let mut matches: Vec<&SkillSource> = sources
        .iter()
        .filter(|source| source.skill.frontmatter.name == *skill_name)
        .collect();
    match matches.len() {
        0 => Ok(SkillResolution::NotFound(skill_uris(&sources))),
        1 => {
            let source = matches.remove(0);
            Ok(found_file(
                SkillSource {
                    owner: source.owner.clone(),
                    skill: source.skill.clone(),
                    files: source.files.clone(),
                },
                path,
            ))
        }
        _ => {
            let mut candidates: Vec<String> = matches
                .iter()
                .map(|source| source.skill.uri.clone())
                .collect();
            candidates.sort();
            Ok(SkillResolution::Ambiguous(candidates))
        }
    }
}

/// Re-roots a skill and its file resources onto the requested `SKILL.md` URI so rmcp's
/// `skills/get` result matches the request URI (D137). The short form returns the short
/// root (`skill://<skill>/...`) and the canonical form its canonical root.
fn rebind_skill_uri(mut skill: Skill, requested_uri: &str) -> Skill {
    let old_root = skill
        .uri
        .strip_suffix("SKILL.md")
        .unwrap_or(&skill.uri)
        .to_string();
    let new_root = requested_uri
        .strip_suffix("SKILL.md")
        .unwrap_or(requested_uri)
        .to_string();
    if let SkillResources::Files(files) = &mut skill.resources {
        for file in files {
            if let Some(rest) = file.uri.strip_prefix(&old_root) {
                file.uri = format!("{new_root}{rest}");
            }
        }
    }
    skill.uri = requested_uri.to_string();
    skill
}

/// `skills/get` by a `SKILL.md` URI (canonical or unique short form, percent-encoding
/// tolerant). The returned skill's URI is the requested URI (rmcp checks they match).
pub fn get_skill(state: &McpState, uri: &str) -> Result<SkillGet, RouterError> {
    Ok(match resolve_skill(state, uri)? {
        SkillResolution::Found { skill, path, .. } => {
            if path == "SKILL.md" {
                SkillGet::Found(Box::new(GetSkillResult::new(rebind_skill_uri(*skill, uri))))
            } else {
                SkillGet::NotFound(vec![skill.uri])
            }
        }
        SkillResolution::Ambiguous(candidates) => SkillGet::Ambiguous(candidates),
        SkillResolution::NotFound(suggestions) => SkillGet::NotFound(suggestions),
    })
}

/// `resources/list`: one `SKILL.md` resource per skill.
pub fn list_resources(state: &McpState) -> Result<ListResourcesResult, RouterError> {
    let resources = all_skills(state)?
        .into_iter()
        .map(|skill| {
            Resource::new(skill.uri.clone(), skill.frontmatter.name.clone())
                .with_description(skill.frontmatter.description.clone())
                .with_mime_type("text/markdown")
        })
        .collect();
    Ok(ListResourcesResult::with_all_items(resources))
}

/// `resources/read` on `skill://<owner>/<skill>/<path>` (owner = plugin slug, or `router`
/// for the bundled skills) or the short `skill://<skill>/<path>` form when the skill is
/// unique across owners.
pub fn read_resource(state: &McpState, uri: &str) -> Result<ResourceRead, RouterError> {
    Ok(match resolve_skill(state, uri)? {
        SkillResolution::Found {
            owner,
            skill,
            path,
            contents,
        } => {
            let canonical = skill_file_uri(&owner, &skill.frontmatter.name, &path);
            let resource =
                ResourceContents::text(contents, canonical).with_mime_type(mime_for(&path));
            ResourceRead::Found(Box::new(ReadResourceResult::new(vec![resource])))
        }
        SkillResolution::Ambiguous(candidates) => ResourceRead::Ambiguous(candidates),
        SkillResolution::NotFound(suggestions) => ResourceRead::NotFound(suggestions),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_normalize_dedupe_and_percent_encode() {
        assert_eq!(normalize_skill_path("a/./b.md").as_deref(), Some("a/b.md"));
        assert_eq!(normalize_skill_path("a/b/").as_deref(), Some("a/b"));
        assert_eq!(normalize_skill_path("./"), None);
        assert_eq!(normalize_skill_path("a/../b"), None);
        assert_eq!(encode_path("docs/a b.md"), "docs/a%20b.md");
        assert_eq!(decode_percent("docs/a%20b.md"), "docs/a b.md");

        let files = vec![
            (
                "SKILL.md".to_string(),
                "---\nname: my-skill\n---\n".to_string(),
            ),
            ("a/./b.md".to_string(), "one".to_string()),
            ("a/b.md".to_string(), "two".to_string()),
            ("docs/a b.md".to_string(), "three".to_string()),
        ];
        let skill = build_skill("owner", "my-skill", "desc", &files).expect("valid skill");
        let SkillResources::Files(resources) = &skill.resources else {
            panic!("expected files");
        };
        let uris: Vec<&str> = resources.iter().map(|r| r.uri.as_str()).collect();
        assert_eq!(
            uris,
            vec![
                "skill://owner/my-skill/SKILL.md",
                "skill://owner/my-skill/a/b.md",
                "skill://owner/my-skill/docs/a%20b.md",
            ]
        );

        // rmcp-invalid skill names are skipped instead of failing the listing.
        assert!(build_skill("owner", "My_Skill", "desc", &files).is_none());
        // Missing SKILL.md is skipped.
        assert!(
            build_skill(
                "owner",
                "my-skill",
                "desc",
                &[("README.md".to_string(), "x".to_string())]
            )
            .is_none()
        );
    }

    #[test]
    fn bundled_skills_are_embedded_under_router() {
        let skills = bundled_skills();
        assert_eq!(skills.len(), 4);
        let uris: Vec<&str> = skills.iter().map(|skill| skill.uri.as_str()).collect();
        assert_eq!(
            uris,
            vec![
                "skill://router/add-a-plugin/SKILL.md",
                "skill://router/atomic-router-plugins/SKILL.md",
                "skill://router/atomic-router-security/SKILL.md",
                "skill://router/atomic-router/SKILL.md",
            ]
        );
        let mut names = HashSet::new();
        for skill in &skills {
            assert_eq!(skill.frontmatter.name, skill.name());
            assert!(
                names.insert(skill.frontmatter.name.clone()),
                "duplicate skill name"
            );
            assert!(!skill.frontmatter.description.is_empty());
            let SkillResources::Files(files) = &skill.resources else {
                panic!("expected files");
            };
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].uri, skill.uri);
        }
        // D153/D212/D238 byte budget: the four embedded SKILL.md files total ≤ 64 KiB.
        const CAP: usize = 64 * 1024;
        let total: usize = BUNDLED_SKILLS
            .iter()
            .map(|(_, contents)| contents.len())
            .sum();
        let sizes: Vec<String> = BUNDLED_SKILLS
            .iter()
            .map(|(name, contents)| format!("{name}={}", contents.len()))
            .collect();
        assert!(
            total <= CAP,
            "bundled skills total {total} bytes > {} bytes ({}); breakdown: {}",
            CAP,
            "64 KiB",
            sizes.join(", ")
        );
        assert!(
            CAP - total >= 1024,
            "bundled skills headroom {} bytes < 1 KiB (total {total}, cap {CAP}); breakdown: {}",
            CAP - total,
            sizes.join(", ")
        );
        for (fallback_name, contents) in BUNDLED_SKILLS {
            let (name, _) = parse_frontmatter(contents).expect("frontmatter");
            assert_eq!(&name, fallback_name);
        }
        let (name, description) = parse_frontmatter(BUNDLED_SKILLS[0].1).expect("frontmatter");
        assert_eq!(name, "atomic-router");
        assert!(description.contains("atomic-router"));
        assert!(BUNDLED_SKILLS[3].1.contains("add-a-plugin"));
        assert!(BUNDLED_SKILLS[3].1.contains("install"));
    }
}
