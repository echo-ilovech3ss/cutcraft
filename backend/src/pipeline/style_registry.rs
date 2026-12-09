//! Style registry.
//!
//! Edit styles live in `styles/*.dna.json` at the project root. Each file is a style prior: the
//! planner parameters, UI strings, aliases and slash commands for one look. The built-in set is
//! embedded in the binary so tests and fresh installs work without any files on disk. At startup
//! `init` reads `<project root>/styles/` and lets those files replace a built-in style with the
//! same id or add a new style. A broken file is logged and skipped.
//!
//! The same file shape carries over to the Edit DNA of a reference video. A style prior is the
//! hand-written starting point. A measured reference replaces its numbers.

use crate::pipeline::edit_planner::EditStyle;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

const BUILTIN: &[(&str, &str)] = &[
    ("edit_velocity", include_str!("../../../styles/edit_velocity.dna.json")),
    ("edit_badass", include_str!("../../../styles/edit_badass.dna.json")),
    ("edit_emotional", include_str!("../../../styles/edit_emotional.dna.json")),
    ("edit_flow", include_str!("../../../styles/edit_flow.dna.json")),
    ("velocity", include_str!("../../../styles/velocity.dna.json")),
    ("cinematic", include_str!("../../../styles/cinematic.dna.json")),
    ("dark_psych", include_str!("../../../styles/dark_psych.dna.json")),
    ("anime", include_str!("../../../styles/anime.dna.json")),
    ("smooth", include_str!("../../../styles/smooth.dna.json")),
    ("aesthetic", include_str!("../../../styles/aesthetic.dna.json")),
    ("hype", include_str!("../../../styles/hype.dna.json")),
    ("horror", include_str!("../../../styles/horror.dna.json")),
    ("story", include_str!("../../../styles/story.dna.json")),
    ("meme", include_str!("../../../styles/meme.dna.json")),
];

const FALLBACK_ID: &str = "velocity";

#[derive(Debug, Clone, Deserialize)]
struct StylePrior {
    #[serde(default)]
    order: i64,
    id: String,
    label: String,
    tagline: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    editorial_notes: Option<String>,
    #[serde(default)]
    channel_archetype: Option<String>,
    #[serde(default)]
    select: Select,
    ui: Ui,
    planner: Planner,
    audio: Audio,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Select {
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    legacy_slash: Vec<String>,
    #[serde(default = "default_priority")]
    infer_priority: i64,
    #[serde(default)]
    infer_keywords: Vec<String>,
}

fn default_priority() -> i64 {
    1000
}

#[derive(Debug, Clone, Deserialize)]
struct Ui {
    swatch: [String; 3],
    framing_label: String,
    grade_summary: String,
    pace_summary: String,
    caption_style_label: String,
}

#[derive(Debug, Clone, Deserialize)]
struct Planner {
    framing: String,
    pre_shot_sec: f64,
    post_shot_sec: f64,
    drop_ratio: f64,
    target_sec: f64,
    pre: Vec<String>,
    drop: String,
    post: Vec<String>,
    ramps: bool,
    phrase_bursts: bool,
    legacy_preset: String,
}

#[derive(Debug, Clone, Deserialize)]
struct Audio {
    whoosh_db: f64,
    sting_on_drop: bool,
}

/// Registry data that is not part of the planner struct.
#[derive(Debug, Clone)]
pub struct StyleMeta {
    pub summary: String,
    pub editorial_notes: Option<String>,
    pub channel_archetype: Option<String>,
}

pub struct StyleRegistry {
    styles: Vec<EditStyle>,
    meta: Vec<StyleMeta>,
    by_key: HashMap<String, usize>,
    by_slash: HashMap<String, usize>,
    /// (priority, style index, keywords), sorted by priority.
    infer: Vec<(i64, usize, Vec<String>)>,
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn leak_list(items: Vec<String>) -> &'static [&'static str] {
    Box::leak(items.into_iter().map(leak).collect::<Vec<_>>().into_boxed_slice())
}

fn to_edit_style(p: &StylePrior) -> EditStyle {
    let [a, b, c] = p.ui.swatch.clone();
    EditStyle {
        id: leak(p.id.clone()),
        label: leak(p.label.clone()),
        tagline: leak(p.tagline.clone()),
        framing: leak(p.planner.framing.clone()),
        framing_label: leak(p.ui.framing_label.clone()),
        grade_summary: leak(p.ui.grade_summary.clone()),
        pace_summary: leak(p.ui.pace_summary.clone()),
        caption_style_label: leak(p.ui.caption_style_label.clone()),
        swatch: [leak(a), leak(b), leak(c)],
        pre_shot_sec: p.planner.pre_shot_sec,
        post_shot_sec: p.planner.post_shot_sec,
        drop_ratio: p.planner.drop_ratio,
        target_sec: p.planner.target_sec,
        pre: leak_list(p.planner.pre.clone()),
        drop: leak(p.planner.drop.clone()),
        post: leak_list(p.planner.post.clone()),
        ramps: p.planner.ramps,
        phrase_bursts: p.planner.phrase_bursts,
        legacy_preset: leak(p.planner.legacy_preset.clone()),
        whoosh_db: p.audio.whoosh_db,
        sting_on_drop: p.audio.sting_on_drop,
    }
}

fn parse_prior(raw: &str) -> Result<StylePrior, String> {
    let prior: StylePrior = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if prior.id.trim().is_empty() {
        return Err("style id is empty".into());
    }
    Ok(prior)
}

impl StyleRegistry {
    fn build(builtin: Vec<StylePrior>, overrides: Vec<StylePrior>) -> Self {
        let mut priors: Vec<StylePrior> = builtin;
        for o in overrides {
            match priors.iter_mut().find(|p| p.id == o.id) {
                Some(slot) => *slot = o,
                None => priors.push(o),
            }
        }
        priors.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));

        let mut reg = StyleRegistry {
            styles: Vec::new(),
            meta: Vec::new(),
            by_key: HashMap::new(),
            by_slash: HashMap::new(),
            infer: Vec::new(),
        };
        for p in &priors {
            reg.styles.push(to_edit_style(p));
            reg.meta.push(StyleMeta {
                summary: p.summary.clone(),
                editorial_notes: p.editorial_notes.clone(),
                channel_archetype: p.channel_archetype.clone(),
            });
        }
        // Ids first, so an alias can never shadow a real style id.
        for (i, p) in priors.iter().enumerate() {
            reg.by_key.insert(p.id.to_lowercase(), i);
        }
        for (i, p) in priors.iter().enumerate() {
            for alias in &p.select.aliases {
                reg.by_key.entry(alias.trim().to_lowercase()).or_insert(i);
            }
            for slash in &p.select.legacy_slash {
                reg.by_slash.insert(slash.trim().to_lowercase(), i);
            }
            if !p.select.infer_keywords.is_empty() {
                let kws = p.select.infer_keywords.iter().map(|k| k.to_lowercase()).collect();
                reg.infer.push((p.select.infer_priority, i, kws));
            }
        }
        reg.infer.sort_by_key(|(prio, i, _)| (*prio, *i));
        reg
    }

    pub fn styles(&self) -> &[EditStyle] {
        &self.styles
    }

    pub fn meta_for(&self, id: &str) -> Option<&StyleMeta> {
        self.by_key.get(&id.trim().to_lowercase()).map(|&i| &self.meta[i])
    }

    /// Resolves an id or alias. Unknown names fall back to the velocity style.
    pub fn style_by_id(&self, id: &str) -> &EditStyle {
        let key = id.trim().to_lowercase();
        let idx = self
            .by_key
            .get(&key)
            .or_else(|| self.by_key.get(FALLBACK_ID))
            .copied()
            .unwrap_or(0);
        &self.styles[idx]
    }

    /// True when `id` is a known style id or alias (no fallback).
    pub fn knows(&self, id: &str) -> bool {
        self.by_key.contains_key(&id.trim().to_lowercase())
    }

    /// Style a retired slash command (for example `/horror-edit`) now maps to.
    pub fn style_for_slash(&self, slash: &str) -> Option<&EditStyle> {
        self.by_slash.get(&slash.trim().to_lowercase()).map(|&i| &self.styles[i])
    }

    /// Picks a style from free text using each style's keywords, lowest priority number first.
    pub fn infer_style(&self, text: &str) -> Option<&str> {
        let lower = text.to_lowercase();
        self.infer
            .iter()
            .find(|(_, _, kws)| kws.iter().any(|k| lower.contains(k.as_str())))
            .map(|(_, i, _)| self.styles[*i].id)
    }

    pub fn slash_commands(&self) -> Vec<&str> {
        let mut all: Vec<&str> = self.by_slash.keys().map(String::as_str).collect();
        all.sort_unstable();
        all
    }
}

fn builtin_priors() -> Vec<StylePrior> {
    BUILTIN
        .iter()
        .map(|(name, raw)| {
            parse_prior(raw).unwrap_or_else(|e| panic!("built-in style '{name}' is invalid: {e}"))
        })
        .collect()
}

fn disk_priors(dir: &Path) -> Vec<StylePrior> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".dna.json")))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| parse_prior(&raw));
        match parsed {
            Ok(p) => out.push(p),
            Err(e) => tracing::warn!("skipping style file {}: {}", path.display(), e),
        }
    }
    out
}

static REGISTRY: OnceLock<StyleRegistry> = OnceLock::new();

pub fn registry() -> &'static StyleRegistry {
    REGISTRY.get_or_init(|| StyleRegistry::build(builtin_priors(), Vec::new()))
}

/// Loads `<project root>/styles/*.dna.json` over the built-in set. Call once at startup,
/// before anything asks for a style.
pub fn init(project_root: &Path) {
    let overrides = disk_priors(&project_root.join("styles"));
    let count = overrides.len();
    if REGISTRY.set(StyleRegistry::build(builtin_priors(), overrides)).is_ok() {
        tracing::info!("style registry ready ({} style files on disk)", count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_style_file_parses_and_ids_match_their_names() {
        let priors = builtin_priors();
        assert_eq!(priors.len(), 14);
        for ((name, _), prior) in BUILTIN.iter().zip(&priors) {
            assert_eq!(*name, prior.id);
        }
    }

    #[test]
    fn registry_lists_styles_in_gallery_order() {
        let ids: Vec<&str> = registry().styles().iter().map(|s| s.id).collect();
        assert_eq!(
            ids,
            [
                "edit_velocity", "edit_badass", "edit_emotional", "edit_flow", "velocity", "cinematic",
                "dark_psych", "anime", "smooth", "aesthetic", "hype", "horror", "story", "meme"
            ]
        );
    }

    #[test]
    fn aliases_resolve_and_unknown_names_fall_back_to_velocity() {
        let r = registry();
        assert_eq!(r.style_by_id("amv").id, "anime");
        assert_eq!(r.style_by_id("  Sigma ").id, "dark_psych");
        assert_eq!(r.style_by_id("edit").id, "edit_velocity");
        assert_eq!(r.style_by_id("lofi").id, "aesthetic");
        assert_eq!(r.style_by_id("nope").id, "velocity");
        assert!(r.knows("amv"));
        assert!(!r.knows("nope"));
    }

    #[test]
    fn retired_slash_commands_map_to_styles() {
        let r = registry();
        let expect = [
            ("/velocity", "velocity"), ("/smooth", "smooth"), ("/cinematic", "cinematic"),
            ("/hype", "hype"), ("/aesthetic", "aesthetic"), ("/amv", "anime"), ("/meme-edit", "meme"),
            ("/story-edit", "story"), ("/dark-psych", "dark_psych"), ("/horror-edit", "horror"),
            ("/movie-edit", "cinematic"), ("/dark-psychology", "dark_psych"),
            ("/ai-pov-story", "story"), ("/edit-velocity", "edit_velocity"),
            ("/edit-badass", "edit_badass"), ("/edit-emotional", "edit_emotional"),
            ("/edit-flow", "edit_flow"),
        ];
        for (slash, id) in expect {
            assert_eq!(r.style_for_slash(slash).map(|s| s.id), Some(id), "{slash}");
        }
        assert_eq!(r.slash_commands().len(), 17, "one per retired skill");
    }

    #[test]
    fn inference_keeps_the_original_priority_order() {
        let r = registry();
        assert_eq!(r.infer_style("make a badass villain edit"), Some("edit_badass"));
        assert_eq!(r.infer_style("sigma stoic quotes"), Some("dark_psych"));
        assert_eq!(r.infer_style("phonk speed ramp"), Some("velocity"));
        assert_eq!(r.infer_style("anime amv"), Some("anime"));
        assert_eq!(r.infer_style("scary dread"), Some("horror"));
        assert_eq!(r.infer_style("a plain video"), None);
    }

    #[test]
    fn disk_files_override_and_extend_the_builtin_set() {
        let dir = crate::pipeline::originality::tests::scratch_dir("styles");
        let mut custom: serde_json::Value = serde_json::from_str(BUILTIN[4].1).unwrap();
        custom["id"] = serde_json::json!("my_look");
        custom["label"] = serde_json::json!("My Look");
        custom["order"] = serde_json::json!(99);
        custom["select"]["aliases"] = serde_json::json!(["mine"]);
        std::fs::write(dir.join("my_look.dna.json"), custom.to_string()).unwrap();

        let mut tweaked: serde_json::Value = serde_json::from_str(BUILTIN[4].1).unwrap();
        tweaked["label"] = serde_json::json!("Velocity Reworked");
        std::fs::write(dir.join("velocity.dna.json"), tweaked.to_string()).unwrap();
        std::fs::write(dir.join("broken.dna.json"), "{ not json").unwrap();

        let reg = StyleRegistry::build(builtin_priors(), disk_priors(&dir));
        assert_eq!(reg.styles().len(), 15);
        assert_eq!(reg.style_by_id("mine").label, "My Look");
        assert_eq!(reg.style_by_id("velocity").label, "Velocity Reworked");
        assert_eq!(reg.styles().last().unwrap().id, "my_look");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn migrated_styles_match_the_pre_migration_table() {
        // Values copied from the former `EDIT_STYLES` static for two representative styles.
        let v = registry().style_by_id("velocity");
        assert_eq!(v.label, "Phonk Velocity");
        assert_eq!((v.pre_shot_sec, v.post_shot_sec, v.drop_ratio, v.target_sec), (2.2, 0.56, 0.42, 42.0));
        assert_eq!(v.pre, ["cut"]);
        assert_eq!(v.drop, "flash");
        assert_eq!(v.post, ["cut", "cut", "punch", "cut", "zoom_blur", "cut"]);
        assert!(v.ramps && v.phrase_bursts);
        assert_eq!(v.legacy_preset, "movie_edit");
        assert_eq!(v.swatch, ["#0d1620", "#274056", "#ff453a"]);
        assert_eq!(v.whoosh_db, -8.0);
        let c = registry().style_by_id("edit_velocity");
        assert_eq!(c.legacy_preset, "movie_edit");
        assert_eq!(c.target_sec, 24.0);
    }
}
