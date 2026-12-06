use crate::models::SkillManifest;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Default, Deserialize)]
struct SkillFrontmatter {
    name: Option<String>,
    description: Option<String>,
    slash_command: Option<String>,
    category: Option<String>,
    builtin_pipeline: Option<String>,
    entry_script: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

/// Scans `./skills` plus any user-configured directories for `SKILL.md` skill packages.
/// Works seamlessly with standard Antigravity / Claude / OpenClaw `SKILL.md` folders!
pub fn discover_skills(project_root: &Path, extra_dirs: &[String]) -> Vec<SkillManifest> {
    let mut search_roots: Vec<PathBuf> = vec![project_root.join("skills")];
    for dir in extra_dirs {
        let p = PathBuf::from(dir);
        if p.exists() {
            search_roots.push(p);
        }
    }

    let mut seen_ids = HashSet::new();
    let mut skills = Vec::new();

    for root in search_roots {
        if !root.exists() {
            continue;
        }
        // Check if root itself contains SKILL.md, or subdirectories up to depth 3
        for entry in WalkDir::new(&root)
            .max_depth(3)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if entry.file_type().is_file()
                && entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("SKILL.md")
            {
                if let Some(skill_dir) = entry.path().parent() {
                    if let Some(manifest) = parse_skill_dir(skill_dir, entry.path()) {
                        if seen_ids.insert(manifest.id.clone()) {
                            skills.push(manifest);
                        }
                    }
                }
            }
        }
    }

    // Stable sort: builtin pipelines first, then alphabetical
    skills.sort_by(|a, b| {
        b.builtin_pipeline
            .is_some()
            .cmp(&a.builtin_pipeline.is_some())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    skills
}

fn parse_skill_dir(skill_dir: &Path, skill_md: &Path) -> Option<SkillManifest> {
    let raw = std::fs::read_to_string(skill_md).ok()?;
    let (fm, body) = split_frontmatter(&raw);

    let folder_name = skill_dir
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "custom-skill".to_string());

    let id = slugify(
        fm.slash_command
            .as_deref()
            .map(|s| s.trim_start_matches('/'))
            .filter(|s| !s.is_empty())
            .unwrap_or(&folder_name),
    );
    let name = fm.name.unwrap_or_else(|| title_case(&folder_name));
    let slash_command = fm
        .slash_command
        .unwrap_or_else(|| format!("/{}", id));
    let description = fm
        .description
        .unwrap_or_else(|| extract_first_sentence(&body));
    let category = fm.category.unwrap_or_else(|| "Custom Skill".to_string());

    // Auto-detect polyglot handler script if not explicitly specified in frontmatter
    let entry_script = fm
        .entry_script
        .map(|rel| skill_dir.join(rel))
        .filter(|p| p.exists())
        .or_else(|| detect_entry_script(skill_dir))
        .map(|p| p.to_string_lossy().to_string());

    // Auto-detect templates inside templates/
    let mut templates = Vec::new();
    let tmpl_dir = skill_dir.join("templates");
    if tmpl_dir.is_dir() {
        if let Ok(rd) = std::fs::read_dir(&tmpl_dir) {
            for e in rd.flatten() {
                if e.path().is_file() {
                    templates.push(e.path().to_string_lossy().to_string());
                }
            }
        }
    }

    Some(SkillManifest {
        id,
        name,
        slash_command,
        description,
        category,
        builtin_pipeline: fm.builtin_pipeline,
        entry_script,
        templates,
        tags: fm.tags,
        source_dir: skill_dir.to_string_lossy().to_string(),
        instructions_markdown: body.trim().to_string(),
    })
}

fn split_frontmatter(raw: &str) -> (SkillFrontmatter, String) {
    let trimmed = raw.trim_start_matches('\u{feff}');
    if let Some(rest) = trimmed.strip_prefix("---") {
        if let Some(end_idx) = rest.find("\n---") {
            let yaml_part = &rest[..end_idx];
            let body_part = &rest[end_idx + 4..];
            let fm: SkillFrontmatter = serde_yaml::from_str(yaml_part).unwrap_or_default();
            return (fm, body_part.to_string());
        }
    }
    (SkillFrontmatter::default(), raw.to_string())
}

fn detect_entry_script(dir: &Path) -> Option<PathBuf> {
    let candidates = [
        "handler.py",
        "handler.ts",
        "handler.js",
        "handler.ps1",
        "scripts/handler.py",
        "scripts/run.py",
    ];
    for c in candidates {
        let p = dir.join(c);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in s.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_string()
}

fn title_case(s: &str) -> String {
    s.split(|c: char| c == '-' || c == '_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_first_sentence(md: &str) -> String {
    for line in md.lines() {
        let l = line.trim();
        if !l.is_empty() && !l.starts_with('#') {
            return l.chars().take(140).collect();
        }
    }
    "Drop-in video editing skill".to_string()
}
