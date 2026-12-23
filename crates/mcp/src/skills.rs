//! Skills over MCP (SEP-2640 / `io.modelcontextprotocol/skills`): plugin skills stored in
//! the `skills` table, owner = plugin slug (data-shapes §7, D41, D65, D104).
//!
//! rmcp 3.17 validates the `skills/list` / `skills/get` results: a `Skill.uri` is the URI of
//! its `SKILL.md` (`skill://<owner>/<skill>/SKILL.md`), its frontmatter name must match the
//! last URI segment, and the file manifest must list that exact `SKILL.md` URI. Bundled
//! `router` skills (`atomic-router`, `add-a-plugin`) arrive with P6.

use std::collections::{HashMap, HashSet};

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
    Ok(skills)
}

/// `skills/list` (one page, every skill).
pub fn list_skills(state: &McpState) -> Result<ListSkillsResult, RouterError> {
    Ok(ListSkillsResult::with_all_items(plugin_skills(state)?))
}

/// `skills/get` by the skill's `SKILL.md` URI (percent-encoding tolerant).
pub fn get_skill(state: &McpState, uri: &str) -> Result<Option<GetSkillResult>, RouterError> {
    let requested = decode_percent(uri);
    Ok(plugin_skills(state)?
        .into_iter()
        .find(|skill| decode_percent(&skill.uri) == requested)
        .map(GetSkillResult::new))
}

/// `resources/list`: one `SKILL.md` resource per skill.
pub fn list_resources(state: &McpState) -> Result<ListResourcesResult, RouterError> {
    let resources = plugin_skills(state)?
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
/// for bundled skills once P6 embeds them).
pub fn read_resource(
    state: &McpState,
    uri: &str,
) -> Result<Option<ReadResourceResult>, RouterError> {
    let Some(rest) = uri.strip_prefix("skill://") else {
        return Ok(None);
    };
    let mut parts = rest.splitn(3, '/');
    let (Some(owner), Some(skill_name), Some(path)) = (parts.next(), parts.next(), parts.next())
    else {
        return Ok(None);
    };
    let owner = decode_percent(owner);
    let skill_name = decode_percent(skill_name);
    let Some(path) = normalize_skill_path(&decode_percent(path)) else {
        return Ok(None);
    };
    if owner.is_empty() || skill_name.is_empty() {
        return Ok(None);
    }
    let db = state.catalog.db();
    let Some(plugin) = db
        .list_plugins()
        .map_err(internal)?
        .into_iter()
        .find(|plugin| plugin.slug == owner)
    else {
        return Ok(None);
    };
    let rows = db.list_skills().map_err(internal)?;
    let Some(row) = rows
        .into_iter()
        .find(|row| row.plugin_key == plugin.plugin_key && row.name == skill_name)
    else {
        return Ok(None);
    };
    let Some(file) = row
        .files
        .iter()
        .find(|file| normalize_skill_path(&file.path).as_deref() == Some(path.as_str()))
    else {
        return Ok(None);
    };
    let contents = ResourceContents::text(file.contents.clone(), uri.to_string())
        .with_mime_type(mime_for(&path));
    Ok(Some(ReadResourceResult::new(vec![contents])))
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
}
