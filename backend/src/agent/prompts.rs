//! Prompt knowledge.
//!
//! Skills and the director bible are markdown files. This module turns them into the blocks of
//! text that go into agent system prompts, so editing a `SKILL.md` or `skills/_director.md`
//! changes what the agents are told. Each prompt asks for the bible sections and skill rules it
//! needs and a character budget, so small local models are not flooded.
//!
//! A skill document can have a `## Agent rules` section. That section is the part written for the
//! model. Without it, the whole body is used.

use crate::models::SkillManifest;
use crate::skills::loader::BIBLE_ID;
use std::collections::HashMap;

const RULES_HEADING: &str = "agent rules";

#[derive(Debug, Clone, Default)]
pub struct PromptKnowledge {
    bible: String,
    skills: HashMap<String, String>,
}

/// Returns the text under each requested `## Heading` (case-insensitive), headings included,
/// in the order requested. A section ends at the next `#` or `##` heading.
fn sections(markdown: &str, headings: &[&str]) -> String {
    let mut parsed: Vec<(String, Vec<&str>)> = Vec::new();
    for line in markdown.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            parsed.push((title.trim().to_lowercase(), vec![line]));
        } else if line.starts_with("# ") {
            parsed.push((String::new(), Vec::new()));
        } else if let Some((_, body)) = parsed.last_mut() {
            body.push(line);
        }
    }
    let mut out: Vec<String> = Vec::new();
    for wanted in headings {
        let key = wanted.trim().to_lowercase();
        if let Some((_, body)) = parsed.iter().find(|(title, body)| *title == key && !body.is_empty()) {
            out.push(body.join("\n").trim_end().to_string());
        }
    }
    out.join("\n\n")
}

/// Cuts at a character budget on a line boundary where possible.
fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let cut: String = text.chars().take(max_chars).collect();
    match cut.rfind('\n') {
        Some(i) if i > max_chars / 2 => cut[..i].trim_end().to_string(),
        _ => cut.trim_end().to_string(),
    }
}

impl PromptKnowledge {
    pub fn from_skills(skills: &[SkillManifest]) -> Self {
        let mut bible = String::new();
        let mut map = HashMap::new();
        for s in skills {
            if s.id == BIBLE_ID {
                bible = s.instructions_markdown.clone();
            } else {
                map.insert(s.id.clone(), s.instructions_markdown.clone());
            }
        }
        Self { bible, skills: map }
    }

    pub fn has_bible(&self) -> bool {
        !self.bible.trim().is_empty()
    }

    /// Text of the requested bible sections.
    pub fn bible_sections(&self, headings: &[&str]) -> String {
        sections(&self.bible, headings)
    }

    /// The model-facing part of a skill: its `## Agent rules` section, or the whole body.
    pub fn skill_rules(&self, id: &str) -> Option<String> {
        let body = self.skills.get(id)?;
        let rules = sections(body, &[RULES_HEADING]);
        Some(if rules.is_empty() { body.trim().to_string() } else { rules })
    }

    /// A block to append to a system prompt: the requested bible sections, then the rules of the
    /// requested skills, cut to `max_chars`. Empty when nothing is available.
    pub fn block(&self, bible_headings: &[&str], skill_ids: &[&str], max_chars: usize) -> String {
        let mut parts: Vec<String> = Vec::new();
        let bible = self.bible_sections(bible_headings);
        if !bible.is_empty() {
            parts.push(bible);
        }
        for id in skill_ids {
            if let Some(rules) = self.skill_rules(id) {
                parts.push(format!("SKILL {id}\n{rules}"));
            }
        }
        if parts.is_empty() {
            return String::new();
        }
        let body = clip(&parts.join("\n\n"), max_chars);
        format!("\nHOUSE RULES (from the CutCraft director bible and skills, follow them):\n{body}\n")
    }

    /// Instructions of one explicit skill for the planner. Falls back to the whole body.
    pub fn active_skill_notes(&self, skill: &SkillManifest, max_chars: usize) -> String {
        let text = self.skill_rules(&skill.id).unwrap_or_else(|| skill.instructions_markdown.clone());
        format!("\nActive skill instructions ({}):\n{}\n", skill.name, clip(&text, max_chars))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str, body: &str) -> SkillManifest {
        SkillManifest {
            id: id.to_string(),
            name: id.to_string(),
            slash_command: format!("/{id}"),
            description: String::new(),
            category: String::new(),
            builtin_pipeline: None,
            entry_script: None,
            templates: vec![],
            tags: vec![],
            source_dir: String::new(),
            instructions_markdown: body.to_string(),
            role: if id == BIBLE_ID { "bible" } else { "specialist" }.to_string(),
            specialists: vec![],
        }
    }

    fn knowledge() -> PromptKnowledge {
        PromptKnowledge::from_skills(&[
            manifest(
                BIBLE_ID,
                "# Bible\n\n## Mission\nCopy craft, not footage.\n\n## Taste\nHold on faces.\nOne hit per shot.\n\n## Sound\nMusic leads.",
            ),
            manifest(
                "brief",
                "# Brief\n\nIntro text.\n\n## Contract\nlong contract\n\n## Agent rules\n- Ask at most 3 questions.\n\n## Implementation\ncode paths",
            ),
            manifest("plain", "# Plain\n\nNo rules section, just text."),
        ])
    }

    #[test]
    fn bible_sections_come_back_in_the_requested_order() {
        let k = knowledge();
        let text = k.bible_sections(&["Sound", "mission"]);
        assert!(text.starts_with("## Sound\nMusic leads."));
        assert!(text.contains("## Mission\nCopy craft, not footage."));
        assert!(!text.contains("Taste"));
        assert_eq!(k.bible_sections(&["Missing"]), "");
    }

    #[test]
    fn a_section_stops_at_the_next_heading() {
        let k = knowledge();
        let taste = k.bible_sections(&["Taste"]);
        assert_eq!(taste, "## Taste\nHold on faces.\nOne hit per shot.");
    }

    #[test]
    fn skill_rules_use_the_agent_rules_section_when_present() {
        let k = knowledge();
        let rules = k.skill_rules("brief").unwrap();
        assert!(rules.contains("Ask at most 3 questions."));
        assert!(!rules.contains("long contract"));
        assert!(!rules.contains("code paths"));
        assert!(k.skill_rules("plain").unwrap().contains("just text"));
        assert!(k.skill_rules("nope").is_none());
    }

    #[test]
    fn block_joins_bible_and_skills_and_respects_the_budget() {
        let k = knowledge();
        let full = k.block(&["Mission"], &["brief"], 2000);
        assert!(full.contains("HOUSE RULES"));
        assert!(full.contains("Copy craft, not footage."));
        assert!(full.contains("SKILL brief"));
        let short = k.block(&["Mission"], &["brief"], 30);
        assert!(short.contains("Copy craft"));
        assert!(!short.contains("SKILL brief"));
        assert_eq!(PromptKnowledge::default().block(&["Mission"], &["brief"], 500), "");
    }

    #[test]
    fn the_shipped_skills_provide_the_sections_the_prompts_ask_for() {
        let root = crate::resolve_project_root();
        let skills = crate::skills::loader::discover_skills(&root, &[]);
        let k = PromptKnowledge::from_skills(&skills);
        assert!(k.has_bible());
        for heading in [
            "Mission", "Originality", "Taste", "Pacing and cuts", "Effects vocabulary",
            "Text and captions", "Sound", "Perception rules", "Interview rules",
        ] {
            assert!(!k.bible_sections(&[heading]).is_empty(), "bible is missing '{heading}'");
        }
        for id in ["reference-edit", "deconstruct", "audio-id", "brief", "source-clips", "cast-compile", "verify"] {
            let rules = k.skill_rules(id).unwrap_or_default();
            assert!(rules.starts_with("## Agent rules"), "{id} needs an Agent rules section");
        }
    }

    #[test]
    fn layer_breakdown_rules_and_18_fx_are_not_clipped_by_prompt_budget() {
        let root = crate::resolve_project_root();
        let skills = crate::skills::loader::discover_skills(&root, &[]);
        let k = PromptKnowledge::from_skills(&skills);
        let block = k.block(&["Perception rules", "Effects vocabulary", "Originality"], &["deconstruct", "reference-edit"], 9000);
        for required in [
            "background_compositing",
            "color_grade",
            "camera_motion",
            "typography_strokes",
            "overlays_bursts_tracking",
            "transitions_beat_sfx",
            "beat_sfx_anchor",
            "shape_layer_burst",
            "text_3d_plane_burst",
            "fast-paced edit with zoom",
        ] {
            assert!(block.contains(required), "prompt block clipped or missing '{required}'");
        }
    }
}
