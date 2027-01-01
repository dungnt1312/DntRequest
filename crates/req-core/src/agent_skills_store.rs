//! Agent skills of the AI chat: reusable how-to notes the model follows for a kind of question
//! ("write a collection for an API", "test an endpoint", ...). One markdown file per skill in
//! `%APPDATA%\ReqStudio\agent-skills\<name>.md` with a `name` / `description` header. The
//! model sees every name + description in its system prompt, reads a skill with `read_skill` and
//! creates / improves one with `write_skill`.

use crate::app_paths::{app_data_dir as cache_dir, write_file_atomic};
use anyhow::{Context, Result, anyhow};
use std::path::PathBuf;

pub const MAX_SKILLS: usize = 50;
pub const MAX_SKILL_CHARS: usize = 6000;
pub const MAX_DESCRIPTION_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct Skill {
    /// Slug: `a-z`, `0-9`, `-` (also the file name).
    pub name: String,
    pub description: String,
    pub content: String,
}

fn skills_dir() -> PathBuf {
    cache_dir().join("agent-skills")
}

/// Normalized slug for a skill name ("Pick Augment" → "pick-augment"); `None` when nothing usable is left.
pub fn skill_slug(name: &str) -> Option<String> {
    let folded = crate::text_search::normalize(name);
    let slug: String = folded.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let slug: String = slug.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(60).collect();
    (!slug.is_empty()).then_some(slug)
}

fn to_file_text(skill: &Skill) -> String {
    format!("---\nname: {}\ndescription: {}\n---\n{}\n", skill.name, skill.description.replace('\n', " "), skill.content.trim())
}

fn parse_file_text(name: &str, text: &str) -> Skill {
    let text = text.replace("\r\n", "\n");
    let (header, body) = text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---\n")).unwrap_or(("", text.as_str()));
    let description = header.lines().find_map(|l| l.strip_prefix("description:")).unwrap_or("").trim().to_string();
    Skill { name: name.to_string(), description, content: body.trim().to_string() }
}

/// Every skill, by name.
pub fn list_skills() -> Vec<Skill> {
    let Ok(dir) = std::fs::read_dir(skills_dir()) else { return Vec::new() };
    let mut out: Vec<Skill> = dir
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_stem()?.to_str()?.to_string();
            if path.extension()? != "md" {
                return None;
            }
            Some(parse_file_text(&name, &std::fs::read_to_string(&path).ok()?))
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn read_skill(name: &str) -> Option<Skill> {
    let slug = skill_slug(name)?;
    let text = std::fs::read_to_string(skills_dir().join(format!("{slug}.md"))).ok()?;
    Some(parse_file_text(&slug, &text))
}

/// Creates or replaces a skill; returns the stored slug.
pub fn write_skill(name: &str, description: &str, content: &str) -> Result<String> {
    let slug = skill_slug(name).ok_or_else(|| anyhow!("Invalid skill name"))?;
    let description = description.trim();
    let content = content.trim();
    anyhow::ensure!(!description.is_empty() && description.chars().count() <= MAX_DESCRIPTION_CHARS, "A skill needs a description, at most {MAX_DESCRIPTION_CHARS} characters");
    anyhow::ensure!(!content.is_empty() && content.chars().count() <= MAX_SKILL_CHARS, "A skill needs content, at most {MAX_SKILL_CHARS} characters");
    let exists = read_skill(&slug).is_some();
    anyhow::ensure!(exists || list_skills().len() < MAX_SKILLS, "Already at {MAX_SKILLS} skills: edit or delete an old one");
    let skill = Skill { name: slug.clone(), description: description.into(), content: content.into() };
    write_file_atomic(&skills_dir().join(format!("{slug}.md")), to_file_text(&skill).as_bytes()).context("couldn't write the skill")?;
    Ok(slug)
}

pub fn delete_skill(name: &str) {
    if let Some(slug) = skill_slug(name) {
        let _ = std::fs::remove_file(skills_dir().join(format!("{slug}.md")));
    }
}
