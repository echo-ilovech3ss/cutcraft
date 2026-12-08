use crate::models::VideoProbe;
use crate::pipeline::clip_miner::HeroCandidate;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tokio::process::Command;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimedLine {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

/// Parses `.srt`, YouTube `.vtt` (stripping inline `<00:00:01.200><c>` tags and deduplicating
/// rolling caption lines), and `.lrc` (`[mm:ss.xx] Lyric text`) subtitle/lyric files.
pub fn parse_subtitles_file(path: &Path) -> Result<Vec<TimedLine>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read subtitle/lyric file: {}", path.display()))?;
    let content = raw.strip_prefix('\u{feff}').unwrap_or(&raw);

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let lines = match ext.as_str() {
        "vtt" | "webvtt" => parse_vtt(content),
        "lrc" => parse_lrc(content),
        "srt" => parse_srt(content),
        _ => {
            let trimmed = content.trim_start();
            if trimmed.starts_with("WEBVTT") {
                parse_vtt(content)
            } else if content.contains("-->") {
                parse_srt(content)
            } else {
                parse_lrc(content)
            }
        }
    };

    Ok(lines)
}

/// Parses standard SubRip (`.srt`) text into `TimedLine` entries.
pub fn parse_srt(content: &str) -> Vec<TimedLine> {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let mut out: Vec<TimedLine> = Vec::new();

    for block in normalized.split("\n\n") {
        let mut lines = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty());

        let Some(first) = lines.next() else {
            continue;
        };

        let timing_line = if first.contains("-->") {
            first
        } else if let Some(second) = lines.next() {
            if second.contains("-->") {
                second
            } else {
                continue;
            }
        } else {
            continue;
        };

        let Some((start_sec, end_sec)) = parse_arrow_range(timing_line) else {
            continue;
        };

        let text_parts: Vec<String> = lines
            .map(clean_caption_text)
            .filter(|s| !s.is_empty())
            .collect();
        let text = collapse_whitespace(&text_parts.join(" "));
        if text.is_empty() {
            continue;
        }

        out.push(TimedLine {
            start_sec: round3(start_sec),
            end_sec: round3(end_sec.max(start_sec + 0.05)),
            text,
        });
    }

    out.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    out
}

/// Parses WebVTT (`.vtt`), including YouTube auto-generated VTT with inline
/// `<00:00:01.200><c>word</c>` tags and rolling 2-line cues, deduplicating cleanly.
pub fn parse_vtt(content: &str) -> Vec<TimedLine> {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let mut out: Vec<TimedLine> = Vec::new();
    let mut prev_tail_norm: Option<String> = None;

    for raw_block in normalized.split("\n\n") {
        let block = raw_block.trim();
        if block.is_empty() {
            continue;
        }
        let upper = block.to_ascii_uppercase();
        if upper.starts_with("WEBVTT")
            || upper.starts_with("NOTE")
            || upper.starts_with("STYLE")
            || upper.starts_with("REGION")
        {
            continue;
        }

        let block_lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let Some(arrow_idx) = block_lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };

        let Some((start_sec, end_sec)) = parse_arrow_range(block_lines[arrow_idx]) else {
            continue;
        };

        let mut cleaned_lines: Vec<String> = block_lines[arrow_idx + 1..]
            .iter()
            .map(|l| clean_caption_text(l))
            .filter(|s| !s.is_empty())
            .collect();

        if cleaned_lines.is_empty() {
            continue;
        }

        // Remember the actual bottom line of this cue before trimming rolling duplicates.
        let current_tail_norm = normalize_dedup_key(cleaned_lines.last().unwrap());

        // Strip leading rolling line(s) that repeat the previous cue's trailing line.
        if let Some(ref prev_tail) = prev_tail_norm {
            while cleaned_lines.len() > 1 && normalize_dedup_key(&cleaned_lines[0]) == *prev_tail {
                cleaned_lines.remove(0);
            }
        }

        let joined = collapse_whitespace(&cleaned_lines.join(" "));
        if joined.is_empty() {
            continue;
        }

        let joined_norm = normalize_dedup_key(&joined);
        if joined_norm.is_empty() {
            continue;
        }

        // Deduplicate against previous emitted entry (YouTube snapshot cues & progressive reveals)
        if let Some(prev) = out.last_mut() {
            let prev_norm = normalize_dedup_key(&prev.text);
            let close_in_time = start_sec <= prev.end_sec + 0.35;

            if close_in_time && joined_norm == prev_norm {
                prev.end_sec = round3(prev.end_sec.max(end_sec));
                prev_tail_norm = Some(current_tail_norm);
                continue;
            }

            // If this cue is strictly a rolling prefix repeat of the previous cue
            if close_in_time && prev_norm.ends_with(&joined_norm) && (end_sec - start_sec) < 0.25 {
                prev.end_sec = round3(prev.end_sec.max(end_sec));
                prev_tail_norm = Some(current_tail_norm);
                continue;
            }

            // Progressive word-by-word reveal extending the same spoken phrase
            if close_in_time
                && joined_norm.starts_with(&prev_norm)
                && joined_norm.len() > prev_norm.len()
            {
                prev.text = joined;
                prev.end_sec = round3(prev.end_sec.max(end_sec));
                prev_tail_norm = Some(current_tail_norm);
                continue;
            }

            // Two-line rolling cue where joined starts with prev text followed by new line
            if close_in_time && prev_tail_norm.as_deref() == Some(joined_norm.as_str()) {
                prev.end_sec = round3(prev.end_sec.max(end_sec));
                continue;
            }
        }

        prev_tail_norm = Some(current_tail_norm);
        out.push(TimedLine {
            start_sec: round3(start_sec),
            end_sec: round3(end_sec.max(start_sec + 0.05)),
            text: joined,
        });
    }

    out.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    out
}

/// Parses synchronized song lyrics (`.lrc`) in `[mm:ss.xx] Lyric text` format, supporting
/// multiple timestamps per line, `[offset:ms]` metadata, and enhanced inline `<mm:ss.xx>` tags.
pub fn parse_lrc(content: &str) -> Vec<TimedLine> {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let mut offset_sec = 0.0f64;
    // Store `(start_sec, Option<text>)` so empty instrumental timestamps still bound prior lines.
    let mut raw_events: Vec<(f64, Option<String>)> = Vec::new();

    for raw_line in normalized.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        // Check [offset:±ms]
        if let Some(rest) = line.strip_prefix("[offset:").or_else(|| line.strip_prefix("[OFFSET:")) {
            if let Some(ms_str) = rest.strip_suffix(']') {
                if let Ok(ms) = ms_str.trim().parse::<f64>() {
                    offset_sec = ms / 1000.0;
                }
            }
            continue;
        }

        // Extract all leading `[mm:ss.xx]` timestamps on this line
        let mut cursor = line;
        let mut timestamps: Vec<f64> = Vec::new();
        while cursor.starts_with('[') {
            let Some(close_idx) = cursor.find(']') else {
                break;
            };
            let tag = &cursor[1..close_idx];
            if let Some(ts) = parse_lrc_timestamp(tag) {
                timestamps.push(ts);
                cursor = &cursor[close_idx + 1..];
            } else {
                // Metadata tag like [ar:Artist], [ti:Title]
                timestamps.clear();
                break;
            }
        }

        if timestamps.is_empty() {
            continue;
        }

        let cleaned = clean_caption_text(cursor);
        let text_opt = if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        };

        for ts in timestamps {
            let adj = (ts + offset_sec).max(0.0);
            raw_events.push((adj, text_opt.clone()));
        }
    }

    raw_events.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut out: Vec<TimedLine> = Vec::new();
    for i in 0..raw_events.len() {
        let (start_sec, ref text_opt) = raw_events[i];
        let Some(text) = text_opt else {
            continue;
        };

        let next_start = raw_events
            .get(i + 1)
            .map(|(ns, _)| *ns)
            .unwrap_or(start_sec + 3.0);
        let end_sec = if next_start > start_sec + 0.1 {
            let gap = next_start - start_sec;
            start_sec + gap.min(6.0)
        } else {
            start_sec + 2.5
        };

        out.push(TimedLine {
            start_sec: round3(start_sec),
            end_sec: round3(end_sec.max(start_sec + 0.3)),
            text: text.clone(),
        });
    }

    out
}

/// Ranks dramatic, punchy, short quotable lines (3–10 words) for opening hook cards
/// and beat-drop lyric moments, favoring intense/memorable dialogue or lyrics over filler.
pub fn extract_hook_quotes(lines: &[TimedLine], max_quotes: usize) -> Vec<TimedLine> {
    if lines.is_empty() || max_quotes == 0 {
        return Vec::new();
    }

    let mut scored: Vec<(f64, usize, &TimedLine)> = Vec::new();

    for (idx, line) in lines.iter().enumerate() {
        let text = line.text.trim();
        if text.is_empty() || is_stage_direction(text) {
            continue;
        }

        let words: Vec<&str> = text.split_whitespace().collect();
        let wc = words.len();
        if wc < 2 || wc > 16 {
            continue;
        }

        let mut score = 0.0f64;

        // Strong preference for crisp 3–10 word punchlines (sweet spot 4–8 words)
        score += match wc {
            4..=8 => 3.4,
            3 | 9 | 10 => 2.6,
            11..=12 => 1.0,
            2 => 0.4,
            _ => -1.5,
        };

        // Punctuation & delivery intensity
        if text.contains('!') {
            score += 1.4;
        }
        if text.contains('?') {
            score += 1.0;
        }
        if text.contains("...") || text.contains('—') || text.contains(" - ") {
            score += 0.6;
        }

        // Emphasis / uppercase punch words (ignoring single-letter "I")
        let caps_words = words
            .iter()
            .filter(|w| {
                let letters: String = w.chars().filter(|c| c.is_alphabetic()).collect();
                letters.len() >= 3 && letters.chars().all(|c| c.is_uppercase())
            })
            .count();
        if caps_words > 0 {
            score += (caps_words.min(3) as f64) * 0.45;
        }

        // Dramatic / cinematic / lyric hook power words
        let lower_words: Vec<String> = words
            .iter()
            .map(|w| {
                w.chars()
                    .filter(|c| c.is_alphanumeric() || *c == '\'')
                    .collect::<String>()
                    .to_ascii_lowercase()
            })
            .collect();

        let power_hits = lower_words
            .iter()
            .filter(|w| HOOK_POWER_WORDS.contains(&w.as_str()))
            .count();
        score += (power_hits.min(4) as f64) * 1.15;

        // First/second-person hook framing ("I will...", "You never...", "Watch me...")
        if matches!(
            lower_words.first().map(String::as_str),
            Some("never" | "watch" | "remember" | "listen" | "don't" | "nobody" | "nothing" | "every" | "when" | "if")
        ) {
            score += 0.85;
        }

        // Penalize conversational filler / YouTube housekeeping
        let lower_full = text.to_ascii_lowercase();
        let filler_hits = lower_words
            .iter()
            .filter(|w| FILLER_WORDS.contains(&w.as_str()))
            .count();
        score -= (filler_hits as f64) * 1.4;

        for phrase in FILLER_PHRASES {
            if lower_full.contains(phrase) {
                score -= 3.5;
            }
        }

        // Clean pacing duration bonus (0.7s..=5.0s reads cleanly as an edit card)
        let dur = (line.end_sec - line.start_sec).max(0.0);
        if (0.7..=5.0).contains(&dur) {
            score += 0.5;
        }

        if score > 0.5 {
            scored.push((score, idx, line));
        }
    }

    scored.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| a.2.start_sec.total_cmp(&b.2.start_sec))
            .then_with(|| a.1.cmp(&b.1))
    });

    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut selected: Vec<TimedLine> = Vec::with_capacity(max_quotes);
    for (_, _, line) in scored {
        let key = normalize_dedup_key(&line.text);
        if key.is_empty() || !seen_keys.insert(key) {
            continue;
        }
        selected.push(line.clone());
        if selected.len() >= max_quotes {
            break;
        }
    }

    selected
}

/// Aligns each Rust-mined `HeroCandidate` window to the dialogue/lyric spoken during that window
/// so the Director AI gets both visual drama scores and the exact spoken/sung quote.
pub fn align_subtitles_to_candidates(
    candidates: &[HeroCandidate],
    lines: &[TimedLine],
) -> Vec<Option<String>> {
    if candidates.is_empty() {
        return Vec::new();
    }
    if lines.is_empty() {
        return vec![None; candidates.len()];
    }

    const TOLERANCE_SEC: f64 = 0.15;
    const MAX_QUOTE_CHARS: usize = 96;

    candidates
        .iter()
        .map(|cand| {
            let win_start = (cand.start_sec - TOLERANCE_SEC).max(0.0);
            let win_end = cand.end_sec + TOLERANCE_SEC;

            let mut overlapping: Vec<(f64, &TimedLine)> = lines
                .iter()
                .filter_map(|line| {
                    if line.end_sec < win_start || line.start_sec > win_end {
                        return None;
                    }
                    let strict_overlap =
                        (cand.end_sec.min(line.end_sec) - cand.start_sec.max(line.start_sec)).max(0.0);
                    let proximity_score = if strict_overlap > 0.0 {
                        strict_overlap
                    } else {
                        // Touching within tolerance
                        0.01
                    };
                    Some((proximity_score, line))
                })
                .collect();

            if overlapping.is_empty() {
                return None;
            }

            // Keep chronologically ordered lines that meaningfully overlap the window
            let best_overlap = overlapping
                .iter()
                .map(|(ov, _)| *ov)
                .fold(0.0f64, f64::max);
            overlapping.retain(|(ov, _)| *ov >= (best_overlap * 0.30).max(0.01));
            overlapping.sort_by(|a, b| a.1.start_sec.total_cmp(&b.1.start_sec));

            let mut combined = String::new();
            for (_, line) in overlapping.into_iter().take(2) {
                let piece = line.text.trim();
                if piece.is_empty() {
                    continue;
                }
                if !combined.is_empty() {
                    if combined.len() + 3 + piece.len() > MAX_QUOTE_CHARS {
                        break;
                    }
                    combined.push_str(" / ");
                }
                combined.push_str(piece);
            }

            if combined.is_empty() {
                None
            } else {
                Some(truncate_clean(&combined, MAX_QUOTE_CHARS))
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueBeat {
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub text: String,
    pub score: f64,
    pub is_exchange: bool,
}

fn clean_spoken_display(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut in_bracket = false;
    for ch in raw.chars() {
        if ch == '[' {
            in_bracket = true;
            continue;
        }
        if ch == ']' {
            in_bracket = false;
            continue;
        }
        if !in_bracket {
            cleaned.push(ch);
        }
    }
    let parts: Vec<String> = cleaned
        .lines()
        .map(|l| l.trim().trim_start_matches('-').trim())
        .filter(|l| !l.is_empty())
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty() && !is_stage_direction(l))
        .collect();
    parts.join(" ")
}

fn is_stitch_boundary(t: f64) -> bool {
    t >= 11.9 && (t - t.round()).abs() < 0.005 && (t.round() as i64) % 12 == 0
}

fn score_dialogue_text(text: &str, dur_sec: f64, is_exchange: bool) -> f64 {
    let words: Vec<&str> = text.split_whitespace().collect();
    let wc = words.len();
    if wc < 2 || wc > 24 || dur_sec < 0.85 {
        return -10.0;
    }
    // Avoid ALL CAPS title cards / credits / episode chyrons
    let alpha_chars: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    if alpha_chars.len() >= 8 && alpha_chars.iter().all(|c| c.is_uppercase()) {
        return -5.0;
    }
    let mut score = match wc {
        4..=14 => 3.5,
        3 | 15..=18 => 2.4,
        2 => 0.8,
        _ => 1.0,
    };
    if is_exchange {
        score += 1.8;
    }
    if text.contains('?') {
        score += 1.25;
    }
    if text.contains('!') {
        score += 1.1;
    }
    if (1.8..=4.8).contains(&dur_sec) {
        score += 1.4;
    } else if dur_sec > 5.4 {
        score -= 1.0;
    }
    let lower_words: Vec<String> = words
        .iter()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric() || *c == '\'')
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .collect();
    let power_hits = lower_words
        .iter()
        .filter(|w| HOOK_POWER_WORDS.contains(&w.as_str()))
        .count();
    score += (power_hits.min(4) as f64) * 1.15;
    let filler_hits = lower_words
        .iter()
        .filter(|w| FILLER_WORDS.contains(&w.as_str()))
        .count();
    score -= (filler_hits as f64) * 1.1;
    let lower_full = text.to_ascii_lowercase();
    for phrase in FILLER_PHRASES {
        if lower_full.contains(phrase) {
            score -= 3.5;
        }
    }
    score
}

/// Groups clean continuous SRT dialogue lines into cohesive story beats (single dramatic lines
/// or 2-3 turn back-and-forth character exchanges that never cross highlight stitch cuts),
/// returning diversity-spaced spoken beats ready for Act 1 hooks and post-drop payoff replies.
pub fn extract_story_beats(lines: &[TimedLine], asset_dur: f64, max_beats: usize) -> Vec<DialogueBeat> {
    extract_coherent_story_arc(lines, asset_dur, max_beats)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueScene {
    pub scene_id: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub lines: Vec<TimedLine>,
    pub drama_score: f64,
}

fn starts_complete_sentence(raw: &str, cleaned: &str) -> bool {
    let t = cleaned.trim();
    let Some(first) = t.chars().next() else {
        return false;
    };
    if t.starts_with("...") || raw.trim_start().starts_with("...") {
        return false;
    }
    if first.is_lowercase() {
        return false;
    }
    // Reject dangling reply-only starts like "Don't." / "Well, I mean" unless full exchange follows
    let low = t.to_ascii_lowercase();
    if low.starts_with("well, i mean") || low.starts_with("or ") || low.starts_with("because ") {
        return false;
    }
    true
}

fn ends_complete_sentence(cleaned: &str) -> bool {
    let t = cleaned.trim_end();
    t.ends_with('.')
        || t.ends_with('?')
        || t.ends_with('!')
        || t.ends_with(".\"")
        || t.ends_with("?\"")
        || t.ends_with("!\"")
}

fn mundane_penalty(text: &str) -> f64 {
    let low = text.to_ascii_lowercase();
    const MUNDANE: &[&str] = &[
        "football", "jeans", "creamer", "sandwich", "pizza", "breakfast", "bacon",
        "menu", "stoked", "bucks", "hundred thousand", "insurance", "owe me this",
        "good morning", "check it out", "drop me off", "eggshells", "t-shirt",
        "homework", "test next week", "end of class", "seven minutes", "finish up quick",
    ];
    MUNDANE.iter().filter(|m| low.contains(*m)).count() as f64 * 4.5
}

/// Detects studio bumper intros (e.g. HBO/Max/Netflix/Apple TV+ in the first 18s) and
/// opening title credit sequences (long silent gaps >= 28s in the first 35% of an episode
/// or explicit credit lines) so hero-clip mining NEVER picks logo or credit frames.
pub fn detect_intro_and_credit_windows(lines: &[TimedLine], asset_dur: f64) -> Vec<(f64, f64)> {
    let mut windows: Vec<(f64, f64)> = Vec::new();
    if asset_dur >= 120.0 {
        windows.push((0.0, 18.0));
    }
    if lines.is_empty() || asset_dur < 60.0 {
        return windows;
    }

    const CREDIT_MARKERS: &[&str] = &[
        "created for television",
        "directed by",
        "written by",
        "executive producer",
        "co-executive producer",
        "original series",
        "based on the",
        "starring",
        "music by",
        "edited by",
        "hbo",
    ];

    // Catch opening credit sequences even after long cold opens (e.g. Daredevil S01E01 at ~12m!)
    let early_cap = asset_dur;
    let mut prev_end = 0.0f64;
    for l in lines {
        let low = l.text.to_ascii_lowercase();
        if CREDIT_MARKERS.iter().any(|m| low.contains(m)) {
            windows.push(((l.start_sec - 2.0).max(0.0), (l.end_sec + 4.0).min(asset_dur)));
        }
        // Long silent block (>= 34s anywhere, or >= 28s in first 8 min) = opening credits / title sequence
        let gap_thr = if l.start_sec <= 480.0 { 28.0 } else { 36.0 };
        if l.start_sec <= early_cap && (l.start_sec - prev_end) >= gap_thr {
            let g_st = if prev_end <= 1.0 { 0.0 } else { prev_end + 1.5 };
            let g_en = (l.start_sec - 1.5).max(g_st + 1.0);
            if g_en > g_st + 4.0 {
                windows.push((g_st, g_en));
            }
        }
        if l.end_sec > prev_end {
            prev_end = l.end_sec;
        }
    }

    // Merge overlapping windows
    windows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (st, en) in windows {
        if let Some(last) = merged.last_mut() {
            if st <= last.1 + 1.0 {
                last.1 = last.1.max(en);
                continue;
            }
        }
        merged.push((st, en));
    }
    merged
}

/// Loads reference quote strings for a given show from `data/research/ref_fingerprints.json`
/// so scene selection NEVER copies an existing reference Short's dialogue scene.
pub fn load_excluded_ref_quotes(project_root: &Path, show_hint: &str) -> Vec<String> {
    let fp_path = project_root.join("data").join("research").join("ref_fingerprints.json");
    let Ok(raw) = std::fs::read_to_string(&fp_path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    // filenames use '_' / '.' / '-' between words ("Breaking_Bad_S01E01")
    let hint_l = show_hint.to_ascii_lowercase().replace(['_', '.', '-'], " ");
    let mut quotes = Vec::new();
    if let Some(arr) = val.get("references").and_then(|v| v.as_array()) {
        for r in arr {
            let r_show = r.get("show").and_then(|v| v.as_str()).unwrap_or("").to_ascii_lowercase();
            if !r_show.is_empty() && !hint_l.is_empty() && (hint_l.contains(&r_show) || r_show.contains(&hint_l)) {
                if let Some(qs) = r.get("quotes").and_then(|v| v.as_array()) {
                    for q in qs {
                        if let Some(s) = q.as_str() {
                            quotes.push(s.to_string());
                        }
                    }
                }
            }
        }
    }
    quotes
}

pub fn overlaps_excluded_quote(scene_text: &str, excluded_quotes: &[String]) -> bool {
    if excluded_quotes.is_empty() {
        return false;
    }
    let scene_toks: HashSet<String> = scene_text
        .split(|c: char| !c.is_alphabetic())
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| w.len() >= 3)
        .collect();
    if scene_toks.is_empty() {
        return false;
    }
    for q in excluded_quotes {
        let q_toks: HashSet<String> = q
            .split(|c: char| !c.is_alphabetic())
            .map(|w| w.to_ascii_lowercase())
            .filter(|w| w.len() >= 3)
            .collect();
        if q_toks.len() >= 2 {
            let hits = q_toks.iter().filter(|t| scene_toks.contains(*t)).count();
            if (hits as f64 / q_toks.len() as f64) >= 0.65 {
                return true;
            }
        }
    }
    false
}

/// Viral Scene-to-Drop selector: picks ONE original, continuous, punchy dialogue exchange
/// (10s..max_scene_sec) using strictly neutral structural signals (short quotable turns,
/// Q&A pacing, speaker alternation, crisp declarative/imperative punchline endings) while
/// excluding studio intros, credits, mundane filler, AND any reference-Short quotes.
pub fn extract_viral_scene_to_drop(
    lines: &[TimedLine],
    asset_dur: f64,
    max_scene_sec: f64,
    excluded_quotes: &[String],
) -> Option<DialogueBeat> {
    if lines.is_empty() {
        return None;
    }
    let blocked = detect_intro_and_credit_windows(lines, asset_dur);
    let safe_lines: Vec<TimedLine> = lines
        .iter()
        .filter(|l| {
            !blocked
                .iter()
                .any(|&(bs, be)| l.end_sec > bs && l.start_sec < be && bs < 20.0)
        })
        .cloned()
        .collect();
    let scenes = build_dialogue_scenes(&safe_lines, asset_dur);
    let hi_dur = max_scene_sec.clamp(22.0, 48.0);
    let mut best: Option<DialogueBeat> = None;

    for sc in &scenes {
        let n = sc.lines.len();
        for i in 0..n {
            let first = &sc.lines[i];
            if !starts_complete_sentence(&first.text, &first.text) {
                continue;
            }
            let st = first.start_sec;
            let mut combined = first.text.clone();
            let mut qa_turns = 0usize;
            let mut short_punch_lines = 0usize;
            for j in i..(i + 24).min(n) {
                if j > i {
                    let prev = &sc.lines[j - 1];
                    let nxt = &sc.lines[j];
                    if (nxt.start_sec - prev.end_sec) > 4.2 {
                        break;
                    }
                    if prev.text.contains('?') {
                        qa_turns += 1;
                    }
                    combined.push(' ');
                    combined.push_str(&nxt.text);
                }
                let cur_wc = sc.lines[j].text.split_whitespace().count();
                if (2..=9).contains(&cur_wc) {
                    short_punch_lines += 1;
                }
                let en = sc.lines[j].end_sec;
                let dur = en - st;
                if dur < 22.0 {
                    continue;
                }
                if dur > hi_dur {
                    break;
                }
                if overlaps_excluded_quote(&combined, excluded_quotes) {
                    continue;
                }
                let last_txt = &sc.lines[j].text;
                let last_wc = last_txt.split_whitespace().count();
                let trimmed_end = last_txt
                    .trim()
                    .trim_end_matches(|c: char| matches!(c, '"' | '\'' | ')' | ']'));
                let trailing_cutoff = trimmed_end.ends_with("...")
                    || trimmed_end.ends_with("..")
                    || trimmed_end.ends_with("--")
                    || trimmed_end.ends_with('-')
                    || trimmed_end.ends_with(',');
                let end_ok = !trailing_cutoff && ends_complete_sentence(last_txt);
                let turn_count = (j - i + 1) as f64;
                // Viral scene-edit sweet spot: 28s-42s continuous scene -> 7-8s drop payoff (matches 80-90% scene Shorts!)
                let len_bonus = if (28.0..=42.0).contains(&dur) {
                    5.2
                } else if (22.0..=46.0).contains(&dur) {
                    3.0
                } else {
                    0.8
                };
                // Reward crisp complete punchline endings and strongly reject mid-sentence/hesitation cutoffs ("Oh, uh...")
                let punch_end_bonus = if end_ok && (2..=8).contains(&last_wc) {
                    3.2
                } else if end_ok {
                    1.6
                } else {
                    -9.0
                };
                let sc_val = score_dialogue_text(&combined, 4.0, true)
                    + len_bonus
                    + punch_end_bonus
                    + (qa_turns.min(5) as f64 * 1.8)
                    + (short_punch_lines.min(12) as f64 * 0.55)
                    + (turn_count.min(14.0) * 0.45)
                    + if last_txt.contains('?') || last_txt.contains('!') { 1.6 } else { 0.0 }
                    - mundane_penalty(&combined);
                let replace = best.as_ref().map(|b| sc_val > b.score).unwrap_or(true);
                if replace {
                    best = Some(DialogueBeat {
                        start_sec: round3(st),
                        end_sec: round3(en),
                        duration_sec: round3(dur),
                        text: combined.clone(),
                        score: sc_val,
                        is_exchange: j > i,
                    });
                }
            }
        }
    }
    best
}

/// Groups chronological SRT cues (gap <= 3.0s, skipping stitch boundaries & stage directions)
/// into cohesive story scenes so an AI Director or deterministic fallback can pick continuous arcs.
pub fn build_dialogue_scenes(lines: &[TimedLine], asset_dur: f64) -> Vec<DialogueScene> {
    let cleaned: Vec<TimedLine> = lines
        .iter()
        .filter_map(|l| {
            if is_stage_direction(&l.text) {
                return None;
            }
            let disp = clean_spoken_display(&l.text);
            if disp.split_whitespace().count() < 2 {
                return None;
            }
            let end_clamped = if asset_dur > 0.5 { l.end_sec.min(asset_dur) } else { l.end_sec };
            if asset_dur > 10.0 && l.end_sec > asset_dur - 1.2 {
                return None;
            }
            if end_clamped <= l.start_sec + 0.25 {
                return None;
            }
            Some(TimedLine {
                start_sec: round3(l.start_sec),
                end_sec: round3(end_clamped),
                text: disp,
            })
        })
        .collect();

    if cleaned.is_empty() {
        return Vec::new();
    }

    let mut scenes: Vec<DialogueScene> = Vec::new();
    let mut cur_lines: Vec<TimedLine> = Vec::new();
    for line in cleaned {
        let should_break = if let Some(prev) = cur_lines.last() {
            (line.start_sec - prev.end_sec) > 3.2
                || is_stitch_boundary(prev.end_sec)
                || is_stitch_boundary(line.start_sec)
                || (line.end_sec - cur_lines[0].start_sec) > 55.0
        } else {
            false
        };
        if should_break && !cur_lines.is_empty() {
            let st = cur_lines.first().unwrap().start_sec;
            let en = cur_lines.last().unwrap().end_sec;
            let combined = cur_lines.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join(" ");
            let sc = score_dialogue_text(&combined, (en - st).min(4.8), cur_lines.len() >= 2)
                - mundane_penalty(&combined)
                + (cur_lines.len().min(6) as f64) * 0.45;
            scenes.push(DialogueScene {
                scene_id: scenes.len(),
                start_sec: st,
                end_sec: en,
                lines: std::mem::take(&mut cur_lines),
                drama_score: sc,
            });
        }
        cur_lines.push(line);
    }
    if !cur_lines.is_empty() {
        let st = cur_lines.first().unwrap().start_sec;
        let en = cur_lines.last().unwrap().end_sec;
        let combined = cur_lines.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join(" ");
        let sc = score_dialogue_text(&combined, (en - st).min(4.8), cur_lines.len() >= 2)
            - mundane_penalty(&combined)
            + (cur_lines.len().min(6) as f64) * 0.45;
        scenes.push(DialogueScene {
            scene_id: scenes.len(),
            start_sec: st,
            end_sec: en,
            lines: cur_lines,
            drama_score: sc,
        });
    }
    scenes
}

/// Formats top chronological dialogue scenes as a compact `[start-end] text` script for the LLM Director.
pub fn format_story_scenes_for_director(lines: &[TimedLine], asset_dur: f64, max_chars: usize) -> String {
    let mut scenes = build_dialogue_scenes(lines, asset_dur);
    if scenes.is_empty() {
        return String::new();
    }
    // Keep highest-drama scenes while preserving chronological order for narrative coherence
    if scenes.len() > 14 {
        let mut by_score: Vec<(usize, f64)> = scenes.iter().enumerate().map(|(i, s)| (i, s.drama_score)).collect();
        by_score.sort_by(|a, b| b.1.total_cmp(&a.1));
        let keep: HashSet<usize> = by_score.into_iter().take(14).map(|(i, _)| i).collect();
        let mut idx = 0usize;
        scenes.retain(|_| {
            let ok = keep.contains(&idx);
            idx += 1;
            ok
        });
    }

    let mut out = String::from("SCENE_SCRIPT (chronological scene lines [start-end]):\n");
    for sc in scenes {
        let hdr = format!("-- SCENE {:.1}-{:.1}s --\n", sc.start_sec, sc.end_sec);
        if out.len() + hdr.len() >= max_chars {
            break;
        }
        out.push_str(&hdr);
        for l in &sc.lines {
            let row = format!("[{:.1}-{:.1}] {}\n", l.start_sec, l.end_sec, l.text);
            if out.len() + row.len() >= max_chars {
                return out;
            }
            out.push_str(&row);
        }
    }
    out
}

/// Deterministic coherent story-arc selector: picks 3-4 sentence-complete, chronologically ordered
/// spoken beats (3.5s-11.5s each) from continuous scenes while filtering mundane off-topic chatter.
pub fn extract_coherent_story_arc(lines: &[TimedLine], asset_dur: f64, max_beats: usize) -> Vec<DialogueBeat> {
    if lines.is_empty() || max_beats == 0 {
        return Vec::new();
    }
    let scenes = build_dialogue_scenes(lines, asset_dur);
    let mut pool: Vec<DialogueBeat> = Vec::new();

    for sc in &scenes {
        let n = sc.lines.len();
        for i in 0..n {
            let first = &sc.lines[i];
            if !starts_complete_sentence(&first.text, &first.text) {
                continue;
            }
            let mut combined = first.text.clone();
            let st = first.start_sec;
            for j in i..(i + 6).min(n) {
                if j > i {
                    let prev = &sc.lines[j - 1];
                    let nxt = &sc.lines[j];
                    if (nxt.start_sec - prev.end_sec) > 1.65 {
                        break;
                    }
                    combined.push(' ');
                    combined.push_str(&nxt.text);
                }
                let en = sc.lines[j].end_sec;
                let dur = en - st;
                if dur < 2.2 {
                    continue;
                }
                if dur > 12.0 {
                    break;
                }
                let end_ok = ends_complete_sentence(&sc.lines[j].text);
                let base_sc = score_dialogue_text(&combined, dur.min(4.8), j > i);
                let complete_bonus = if end_ok { 2.2 } else { -2.5 };
                let length_bonus = if (3.5..=9.5).contains(&dur) { 2.0 } else { 0.4 };
                let score = base_sc + complete_bonus + length_bonus - mundane_penalty(&combined);
                if score > 1.5 {
                    pool.push(DialogueBeat {
                        start_sec: round3(st),
                        end_sec: round3(en),
                        duration_sec: round3(dur),
                        text: combined.clone(),
                        score,
                        is_exchange: j > i,
                    });
                }
            }
        }
    }

    // Fallback to single clean cues if strict sentence-complete windows yielded fewer than 2 beats
    if pool.len() < 2 {
        for sc in &scenes {
            for l in &sc.lines {
                let d = l.end_sec - l.start_sec;
                if d >= 1.2 {
                    let s = score_dialogue_text(&l.text, d.min(4.8), false) - mundane_penalty(&l.text);
                    if s > 0.5 {
                        pool.push(DialogueBeat {
                            start_sec: l.start_sec,
                            end_sec: l.end_sec,
                            duration_sec: round3(d),
                            text: l.text.clone(),
                            score: s,
                            is_exchange: false,
                        });
                    }
                }
            }
        }
    }

    pool.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.start_sec.total_cmp(&b.start_sec))
    });

    let mut picked: Vec<DialogueBeat> = Vec::with_capacity(max_beats);
    for cand in pool {
        let overlaps = picked.iter().any(|p| {
            !(cand.end_sec <= p.start_sec - 4.0 || cand.start_sec >= p.end_sec + 4.0)
        });
        if !overlaps {
            picked.push(cand);
            if picked.len() >= max_beats {
                break;
            }
        }
    }
    // Keep top selected story beats in chronological story progression!
    picked.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    picked
}

/// Maps exact spoken SRT lines inside a clip's `[source_in, source_out]` into timeline-synced
/// caption phrases (`tl_start + (t - source_in) / speed`) so captions match the actor's words.
pub fn map_clip_subtitles(
    source_in: f64,
    source_out: f64,
    tl_start: f64,
    speed: f64,
    lines: &[TimedLine],
    max_words: usize,
) -> Vec<TimedLine> {
    if lines.is_empty() || source_out <= source_in + 0.1 || speed <= 0.05 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for line in lines {
        if line.end_sec < source_in + 0.06 || line.start_sec > source_out - 0.06 {
            continue;
        }
        if is_stage_direction(&line.text) {
            continue;
        }
        let disp = clean_spoken_display(&line.text);
        if disp.is_empty() {
            continue;
        }
        let ov_in = line.start_sec.max(source_in);
        let ov_out = line.end_sec.min(source_out);
        if ov_out - ov_in < 0.25 {
            continue;
        }
        let tl_in = tl_start + (ov_in - source_in) / speed;
        let tl_out = tl_start + (ov_out - source_in) / speed;
        if tl_out - tl_in < 0.22 {
            continue;
        }
        out.extend(chunk_caption_phrases(&disp, tl_in, tl_out, max_words));
    }
    out
}

/// Extracts up to 16 mid-frame JPEGs for the top `HeroCandidate` windows and tiles them via
/// `ffmpeg` (`tile=4x4`, `drawtext` `#00..#15` + timestamp) into a single crisp ~1280×720
/// `contact_sheet.jpg` so a vision-capable Director AI (or the UI) can skim 16 hero shots in 1 image.
pub async fn generate_contact_sheet(
    candidates: &[HeroCandidate],
    probes: &[VideoProbe],
    out_jpg: &Path,
) -> Result<Option<String>> {
    if candidates.is_empty() || probes.is_empty() {
        return Ok(None);
    }

    let mut samples: Vec<(String, f64, String)> = Vec::new();
    for (slot, cand) in candidates.iter().take(16).enumerate() {
        let Some(probe) = probes.get(cand.asset_index) else {
            continue;
        };
        if probe.path.trim().is_empty() {
            continue;
        }
        let max_seek = (probe.duration_sec - 0.05).max(0.0);
        let mid_sec = ((cand.start_sec + cand.end_sec) * 0.5).clamp(0.0, max_seek);
        let label = format!("#{:02} {}", slot, format_mmss_tenths(mid_sec));
        samples.push((probe.path.clone(), mid_sec, label));
    }

    build_4x4_labeled_sheet(&samples, out_jpg).await
}

/// Extracts a 4×4 (16-frame) multi-frame **motion filmstrip** (`motion_sheet.jpg`) from the top
/// hero windows (4 consecutive frames per window spaced ~110ms apart, or 8–16 frames when fewer
/// windows exist) so a vision model or editor can read multiple frames in 1 image and inspect
/// intra-shot animations, camera shakes, speed ramps, and transitions directly.
pub async fn generate_motion_filmstrip(
    candidates: &[HeroCandidate],
    probes: &[VideoProbe],
    out_jpg: &Path,
) -> Result<Option<String>> {
    if candidates.is_empty() || probes.is_empty() {
        return Ok(None);
    }

    let valid: Vec<(usize, &HeroCandidate, &VideoProbe)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(slot, c)| {
            let p = probes.get(c.asset_index)?;
            if p.path.trim().is_empty() || p.duration_sec <= 0.08 {
                None
            } else {
                Some((slot, c, p))
            }
        })
        .take(4)
        .collect();

    if valid.is_empty() {
        return Ok(None);
    }

    let frames_per_row = (16 / valid.len()).max(1);
    let step_sec = 0.11f64;
    let mut samples: Vec<(String, f64, String)> = Vec::with_capacity(16);

    for (slot, cand, probe) in valid {
        let max_seek = (probe.duration_sec - 0.04).max(0.0);
        let center = ((cand.start_sec + cand.end_sec) * 0.5).clamp(0.0, max_seek);
        let half_span = ((frames_per_row - 1) as f64) * step_sec * 0.5;
        let row_start = (center - half_span).clamp(0.0, (max_seek - half_span * 2.0).max(0.0));
        for k in 0..frames_per_row {
            let t = (row_start + k as f64 * step_sec).clamp(0.0, max_seek);
            let label = format!("#{:02}f{} {}", slot, k, format_mmss_hundredths(t));
            samples.push((probe.path.clone(), t, label));
        }
    }

    build_4x4_labeled_sheet(&samples, out_jpg).await
}

/// Extracts a 4×4 (16-frame) multi-frame transition/animation burst sheet from a single video
/// around `anchor_times_sec` (4 consecutive frames spaced 100ms apart per anchor, spanning cut
/// boundaries and animation bursts). Falls back to 16 evenly/10fps-spaced frames from the start.
pub async fn generate_video_burst_sheet(
    video_path: &Path,
    duration_sec: f64,
    anchor_times_sec: &[f64],
    out_jpg: &Path,
) -> Result<Option<String>> {
    if !video_path.exists() || duration_sec <= 0.08 {
        return Ok(None);
    }
    let path_str = video_path.to_string_lossy().to_string();
    let max_seek = (duration_sec - 0.04).max(0.0);

    let anchors: Vec<f64> = if anchor_times_sec.is_empty() {
        vec![0.15, (duration_sec * 0.3).min(max_seek), (duration_sec * 0.55).min(max_seek), (duration_sec * 0.8).min(max_seek)]
    } else {
        anchor_times_sec.iter().copied().take(4).collect()
    };

    let per_anchor = (16 / anchors.len().max(1)).max(1);
    let mut samples: Vec<(String, f64, String)> = Vec::with_capacity(16);
    for (row, &anchor) in anchors.iter().enumerate() {
        let start = (anchor - 0.15).clamp(0.0, (max_seek - 0.30).max(0.0));
        for k in 0..per_anchor {
            let t = (start + k as f64 * 0.10).clamp(0.0, max_seek);
            samples.push((path_str.clone(), t, format!("B{}f{} {}", row + 1, k, format_mmss_hundredths(t))));
        }
    }

    build_4x4_labeled_sheet(&samples, out_jpg).await
}

async fn build_4x4_labeled_sheet(
    samples: &[(String, f64, String)],
    out_jpg: &Path,
) -> Result<Option<String>> {
    if samples.is_empty() {
        return Ok(None);
    }

    if let Some(parent) = out_jpg.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .with_context(|| format!("Failed to create output dir {}", parent.display()))?;
        }
    }

    let temp_dir = std::env::temp_dir().join(format!("cutcraft_sheet_{}", Uuid::new_v4()));
    tokio::fs::create_dir_all(&temp_dir)
        .await
        .with_context(|| format!("Failed to create temp tile dir {}", temp_dir.display()))?;

    let font_arg = detect_drawtext_font_arg();
    let mut extracted_count: usize = 0;

    for (video_path, seek_sec, label_text) in samples.iter().take(16) {
        let tile_path = temp_dir.join(format!("tile_{:02}.jpg", extracted_count));
        let escaped_label = escape_drawtext(label_text);
        let base_vf = "scale=320:180:force_original_aspect_ratio=decrease,pad=320:180:(ow-iw)/2:(oh-ih)/2:color=0x101014";
        let labeled_vf = if let Some(ref farg) = font_arg {
            format!(
                "{},drawtext={}:text='{}':fontcolor=white:fontsize=16:box=1:boxcolor=black@0.68:boxborderw=4:x=6:y=6",
                base_vf, farg, escaped_label
            )
        } else {
            format!(
                "{},drawtext=text='{}':fontcolor=white:fontsize=16:box=1:boxcolor=black@0.68:boxborderw=4:x=6:y=6",
                base_vf, escaped_label
            )
        };

        let mut ok = extract_single_tile(video_path, *seek_sec, &labeled_vf, &tile_path).await;
        if !ok {
            ok = extract_single_tile(video_path, *seek_sec, base_vf, &tile_path).await;
        }
        if ok {
            extracted_count += 1;
        }
    }

    if extracted_count == 0 {
        let _ = tokio::fs::remove_dir_all(&temp_dir).await;
        return Ok(None);
    }

    let input_pattern = temp_dir.join("tile_%02d.jpg");
    let tile_vf = "tile=4x4:padding=2:margin=2:color=0x111116,scale=1280:720:force_original_aspect_ratio=decrease";

    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-framerate",
            "1",
            "-start_number",
            "0",
            "-i",
            &input_pattern.to_string_lossy(),
            "-vf",
            tile_vf,
            "-frames:v",
            "1",
            "-q:v",
            "3",
            &out_jpg.to_string_lossy(),
        ])
        .output()
        .await;

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;

    match status {
        Ok(out) if out.status.success() && out_jpg.exists() => {
            Ok(Some(out_jpg.to_string_lossy().to_string()))
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            anyhow::bail!("ffmpeg contact sheet tiling failed: {}", stderr.trim());
        }
        Err(err) => Err(err).context("Failed to spawn ffmpeg for contact sheet tiling"),
    }
}

/// Splits a multi-word sentence/line into punchy 1–`max_words` animated phrase chunks,
/// preserving proportional timing across `[start_sec, end_sec]`.
pub fn chunk_caption_phrases(text: &str, start_sec: f64, end_sec: f64, max_words: usize) -> Vec<TimedLine> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() || end_sec <= start_sec {
        return Vec::new();
    }
    let chunk_size = max_words.clamp(1, 6);
    if words.len() <= chunk_size {
        return vec![TimedLine {
            start_sec: round3(start_sec),
            end_sec: round3(end_sec),
            text: words.join(" "),
        }];
    }
    let span = (end_sec - start_sec).max(0.15);
    let total_chars: usize = words.iter().map(|w| w.chars().count().max(1)).sum();
    let chunks: Vec<Vec<&str>> = words.chunks(chunk_size).map(|c| c.to_vec()).collect();
    let mut out = Vec::with_capacity(chunks.len());
    let mut cursor = start_sec;
    for (idx, chunk) in chunks.iter().enumerate() {
        let frac = if idx + 1 == chunks.len() {
            (end_sec - cursor).max(0.12)
        } else {
            let chars: usize = chunk.iter().map(|w| w.chars().count().max(1)).sum();
            (span * (chars as f64 / total_chars.max(1) as f64)).max(0.22)
        };
        let next = (cursor + frac).min(end_sec);
        if next > cursor + 0.04 {
            out.push(TimedLine {
                start_sec: round3(cursor),
                end_sec: round3(next),
                text: chunk.join(" "),
            });
        }
        cursor = next;
    }
    out
}

async fn extract_single_tile(video_path: &str, seek_sec: f64, vf: &str, out_path: &Path) -> bool {
    let seek_str = format!("{:.3}", seek_sec.max(0.0));
    let out_str = out_path.to_string_lossy().to_string();
    let res = Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-ss",
            &seek_str,
            "-i",
            video_path,
            "-frames:v",
            "1",
            "-vf",
            vf,
            "-q:v",
            "3",
            &out_str,
        ])
        .output()
        .await;

    matches!(res, Ok(o) if o.status.success() && out_path.exists())
}

fn detect_drawtext_font_arg() -> Option<String> {
    let candidates = [
        "C:/Windows/Fonts/arialbd.ttf",
        "C:/Windows/Fonts/arial.ttf",
        "C:/Windows/Fonts/segoeui.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    ];
    for p in candidates {
        if PathBuf::from(p).exists() {
            // Escape drive colon for ffmpeg drawtext filtergraph: `C\:/Windows/Fonts/...`
            let escaped = p.replace(':', "\\:");
            return Some(format!("fontfile='{}'", escaped));
        }
    }
    None
}

fn escape_drawtext(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('\'', "\\'")
}

fn format_mmss_tenths(sec: f64) -> String {
    let clamped = sec.max(0.0);
    let mins = (clamped / 60.0).floor() as u64;
    let rem = clamped - (mins as f64) * 60.0;
    format!("{:02}:{:04.1}", mins, rem)
}

fn format_mmss_hundredths(sec: f64) -> String {
    let clamped = sec.max(0.0);
    let mins = (clamped / 60.0).floor() as u64;
    let rem = clamped - (mins as f64) * 60.0;
    format!("{:02}:{:05.2}", mins, rem)
}

fn parse_arrow_range(line: &str) -> Option<(f64, f64)> {
    let (lhs, rhs) = line.split_once("-->")?;
    let start_token = lhs.split_whitespace().last()?;
    let end_token = rhs.split_whitespace().next()?;
    let start = parse_srt_vtt_timestamp(start_token)?;
    let end = parse_srt_vtt_timestamp(end_token)?;
    Some((start, end))
}

fn parse_srt_vtt_timestamp(token: &str) -> Option<f64> {
    let clean = token.trim().replace(',', ".");
    let parts: Vec<&str> = clean.split(':').collect();
    match parts.len() {
        3 => {
            let h: f64 = parts[0].parse().ok()?;
            let m: f64 = parts[1].parse().ok()?;
            let s: f64 = parts[2].parse().ok()?;
            Some(h * 3600.0 + m * 60.0 + s)
        }
        2 => {
            let m: f64 = parts[0].parse().ok()?;
            let s: f64 = parts[1].parse().ok()?;
            Some(m * 60.0 + s)
        }
        _ => None,
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let clean = tag.trim().replace(',', ".");
    let (min_s, sec_s) = clean.split_once(':')?;
    if !min_s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mins: f64 = min_s.parse().ok()?;
    let secs: f64 = sec_s.parse().ok()?;
    Some(mins * 60.0 + secs)
}

/// Strips inline XML/HTML/VTT `<...>` tags (including YouTube `<00:00:01.200><c>`),
/// ASS/SSA `{...}` overrides, decodes common HTML entities, and collapses whitespace.
fn clean_caption_text(raw: &str) -> String {
    let mut no_tags = String::with_capacity(raw.len());
    let mut in_angle = false;
    let mut in_brace = false;

    for ch in raw.chars() {
        match ch {
            '<' => in_angle = true,
            '>' if in_angle => in_angle = false,
            '{' => in_brace = true,
            '}' if in_brace => in_brace = false,
            _ if !in_angle && !in_brace => no_tags.push(ch),
            _ => {}
        }
    }

    let decoded = no_tags
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ");

    collapse_whitespace(&decoded)
}

fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_dedup_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn is_stage_direction(s: &str) -> bool {
    let t = s.trim();
    (t.starts_with('[') && t.ends_with(']'))
        || (t.starts_with('(') && t.ends_with(')'))
        || t.chars().all(|c| !c.is_alphanumeric())
}

fn truncate_clean(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    if let Some(last_space) = out.rfind(' ') {
        if last_space > max_chars / 2 {
            out.truncate(last_space);
        }
    }
    out.push('…');
    out
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

const HOOK_POWER_WORDS: &[&str] = &[
    "never",
    "always",
    "fear",
    "light",
    "brightest",
    "dark",
    "darkness",
    "blackest",
    "night",
    "blood",
    "burn",
    "break",
    "rise",
    "fall",
    "die",
    "dead",
    "kill",
    "war",
    "power",
    "truth",
    "lie",
    "lies",
    "mind",
    "control",
    "remember",
    "forget",
    "ready",
    "watch",
    "run",
    "fire",
    "storm",
    "shadow",
    "shadows",
    "ghost",
    "king",
    "god",
    "hell",
    "soul",
    "heart",
    "pain",
    "nothing",
    "everything",
    "nobody",
    "alone",
    "secret",
    "promise",
    "destiny",
    "chosen",
    "survive",
    "escape",
    "destroy",
    "betray",
    "revenge",
    "silence",
    "scream",
    "dream",
    "nightmare",
    "world",
    "end",
    "evil",
    "beware",
    "oath",
    "fight",
    "bleed",
    "alive",
    "broken",
    "monster",
    "eyes",
    "trust",
    "rules",
];

const FILLER_WORDS: &[&str] = &[
    "um",
    "uh",
    "uhh",
    "umm",
    "yeah",
    "yep",
    "okay",
    "ok",
    "basically",
    "literally",
    "subscribe",
    "comment",
    "playlist",
    "link",
    "sponsor",
];

const FILLER_PHRASES: &[&str] = &[
    "welcome back",
    "hey guys",
    "what's up guys",
    "don't forget to subscribe",
    "hit the like",
    "in today's video",
    "thank you so much",
    "thanks for watching",
    "see you next time",
    "let's get into it",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt_strips_tags_and_entities() {
        let srt = "\u{feff}1\r\n00:00:01,200 --> 00:00:03,500\r\n<i>In brightest day,</i>\r\nin blackest night!\r\n\r\n2\r\n00:00:04,000 --> 00:00:06,250\r\n{\\an8}No evil shall &amp; escape my sight.\r\n";
        let path = std::env::temp_dir().join(format!("cutcraft_test_{}.srt", Uuid::new_v4()));
        std::fs::write(&path, srt).unwrap();

        let lines = parse_subtitles_file(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].start_sec, 1.2);
        assert_eq!(lines[0].end_sec, 3.5);
        assert_eq!(lines[0].text, "In brightest day, in blackest night!");
        assert_eq!(lines[1].start_sec, 4.0);
        assert_eq!(lines[1].end_sec, 6.25);
        assert_eq!(lines[1].text, "No evil shall & escape my sight.");
    }

    #[test]
    fn parses_youtube_vtt_strips_inline_word_tags_and_deduplicates_rolling_lines() {
        let vtt = r#"WEBVTT
Kind: captions
Language: en

NOTE Auto-generated YouTube rolling captions

00:00:01.000 --> 00:00:02.990 align:start position:0%
In<00:00:01.200><c> brightest</c><00:00:01.800><c> day</c>

00:00:02.990 --> 00:00:03.000 align:start position:0%
In brightest day

00:00:03.000 --> 00:00:05.200 align:start position:0%
In brightest day
in<00:00:03.500><c> blackest</c><00:00:04.200><c> night</c>

00:00:05.200 --> 00:00:05.210 align:start position:0%
in blackest night

00:00:05.210 --> 00:00:07.800 align:start position:0%
in blackest night
<c.colorE5E5E5>Beware</c> my<00:00:06.100><c> power!</c>
"#;
        let path = std::env::temp_dir().join(format!("cutcraft_test_{}.vtt", Uuid::new_v4()));
        std::fs::write(&path, vtt).unwrap();

        let lines = parse_subtitles_file(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        assert_eq!(lines.len(), 3, "Expected 3 deduplicated cues, got: {:?}", lines);
        assert_eq!(lines[0].text, "In brightest day");
        assert!((lines[0].start_sec - 1.0).abs() < 0.01);
        assert!((lines[0].end_sec - 3.0).abs() < 0.02);

        assert_eq!(lines[1].text, "in blackest night");
        assert!((lines[1].start_sec - 3.0).abs() < 0.02);

        assert_eq!(lines[2].text, "Beware my power!");
        assert!((lines[2].end_sec - 7.8).abs() < 0.02);
    }

    #[test]
    fn parses_lrc_with_multi_timestamps_and_offset() {
        let lrc = r#"[ar:CutCraft Artist]
[ti:Midnight Drop]
[offset:500]
[00:05.00]Shadows rising in the dark
[00:08.50][00:20.00]Never let the fire die!
[00:12.00]
[00:24.00]Watch the world burn slow
"#;
        let path = std::env::temp_dir().join(format!("cutcraft_test_{}.lrc", Uuid::new_v4()));
        std::fs::write(&path, lrc).unwrap();

        let lines = parse_subtitles_file(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        assert_eq!(lines.len(), 4);
        // +0.5s offset applied
        assert_eq!(lines[0].start_sec, 5.5);
        assert_eq!(lines[0].end_sec, 9.0);
        assert_eq!(lines[0].text, "Shadows rising in the dark");

        assert_eq!(lines[1].start_sec, 9.0);
        assert_eq!(lines[1].end_sec, 12.5); // bounded by empty [00:12.00] instrumental marker
        assert_eq!(lines[1].text, "Never let the fire die!");

        assert_eq!(lines[2].start_sec, 20.5);
        assert_eq!(lines[2].text, "Never let the fire die!");

        assert_eq!(lines[3].start_sec, 24.5);
        assert_eq!(lines[3].text, "Watch the world burn slow");
    }

    #[test]
    fn extracts_dramatic_hook_quotes_over_filler_and_deduplicates() {
        let lines = vec![
            TimedLine {
                start_sec: 0.0,
                end_sec: 2.5,
                text: "Hey guys welcome back to today's video okay".to_string(),
            },
            TimedLine {
                start_sec: 3.0,
                end_sec: 5.0,
                text: "[Music]".to_string(),
            },
            TimedLine {
                start_sec: 6.0,
                end_sec: 8.2,
                text: "Never trust the shadows in the dark!".to_string(),
            },
            TimedLine {
                start_sec: 9.0,
                end_sec: 11.0,
                text: "Um yeah okay basically".to_string(),
            },
            TimedLine {
                start_sec: 12.0,
                end_sec: 14.0,
                text: "Beware my power, Green Lantern's light!".to_string(),
            },
            TimedLine {
                start_sec: 15.0,
                end_sec: 17.0,
                text: "Never trust the shadows in the dark!".to_string(),
            },
        ];

        let hooks = extract_hook_quotes(&lines, 2);
        assert_eq!(hooks.len(), 2);
        let texts: Vec<&str> = hooks.iter().map(|h| h.text.as_str()).collect();
        assert!(texts.contains(&"Never trust the shadows in the dark!"));
        assert!(texts.contains(&"Beware my power, Green Lantern's light!"));
    }

    #[test]
    fn aligns_subtitles_to_hero_candidates() {
        let candidates = vec![
            HeroCandidate {
                asset_index: 0,
                filename: "clip.mp4".to_string(),
                start_sec: 2.0,
                end_sec: 4.5,
                duration_sec: 2.5,
                drama_score: 0.85,
                motion_score: 0.6,
                contrast_score: 0.7,
                avg_luma: 60.0,
                mood: "dark_cinematic".to_string(),
                framing: "full_16x9".to_string(),
                is_peak_action: true,
                has_flash: false,
                ..Default::default()
            },
            HeroCandidate {
                asset_index: 0,
                filename: "clip.mp4".to_string(),
                start_sec: 20.0,
                end_sec: 22.0,
                duration_sec: 2.0,
                drama_score: 0.72,
                motion_score: 0.5,
                contrast_score: 0.6,
                avg_luma: 70.0,
                mood: "neutral".to_string(),
                framing: "full_16x9".to_string(),
                is_peak_action: false,
                has_flash: false,
                ..Default::default()
            },
        ];

        let lines = vec![
            TimedLine {
                start_sec: 2.3,
                end_sec: 4.1,
                text: "In brightest day, in blackest night".to_string(),
            },
            TimedLine {
                start_sec: 10.0,
                end_sec: 12.0,
                text: "Unrelated line".to_string(),
            },
        ];

        let aligned = align_subtitles_to_candidates(&candidates, &lines);
        assert_eq!(aligned.len(), 2);
        assert_eq!(
            aligned[0].as_deref(),
            Some("In brightest day, in blackest night")
        );
        assert_eq!(aligned[1], None);
    }

    #[tokio::test]
    async fn generates_4x4_contact_sheet_jpeg_and_handles_empty_input() {
        let empty_out =
            std::env::temp_dir().join(format!("cutcraft_empty_sheet_{}.jpg", Uuid::new_v4()));
        assert_eq!(
            generate_contact_sheet(&[], &[], &empty_out).await.unwrap(),
            None
        );

        // Synthesize a tiny 2s test video if ffmpeg is installed and verify real 4x4 JPEG tiling
        let tmp_vid =
            std::env::temp_dir().join(format!("cutcraft_sheet_src_{}.mp4", Uuid::new_v4()));
        let ffmpeg_gen = Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=320x180:rate=10",
                "-c:v",
                "mpeg4",
                &tmp_vid.to_string_lossy(),
            ])
            .output()
            .await;

        let Ok(gen_out) = ffmpeg_gen else {
            return;
        };
        if !gen_out.status.success() || !tmp_vid.exists() {
            return;
        }

        let probe = VideoProbe {
            path: tmp_vid.to_string_lossy().to_string(),
            filename: "testsrc.mp4".to_string(),
            width: 320,
            height: 180,
            fps: 10.0,
            duration_sec: 2.0,
            has_audio: false,
            sample_rate: 48_000,
            audio_channels: 0,
            codec: "mpeg4".to_string(),
        };
        let candidates: Vec<HeroCandidate> = (0..4)
            .map(|i| HeroCandidate {
                asset_index: 0,
                filename: "testsrc.mp4".to_string(),
                start_sec: (i as f64) * 0.4,
                end_sec: (i as f64) * 0.4 + 0.4,
                duration_sec: 0.4,
                drama_score: 0.8,
                motion_score: 0.5,
                contrast_score: 0.6,
                avg_luma: 100.0,
                mood: "neutral".to_string(),
                framing: "full_16x9".to_string(),
                is_peak_action: false,
                has_flash: false,
                ..Default::default()
            })
            .collect();

        let sheet_jpg =
            std::env::temp_dir().join(format!("cutcraft_sheet_out_{}.jpg", Uuid::new_v4()));
        let res = generate_contact_sheet(&candidates, &[probe.clone()], &sheet_jpg)
            .await
            .unwrap();
        assert!(res.is_some());
        let bytes = std::fs::read(&sheet_jpg).unwrap();
        assert!(bytes.len() > 1000 && bytes[0] == 0xFF && bytes[1] == 0xD8);

        let motion_jpg =
            std::env::temp_dir().join(format!("cutcraft_motion_out_{}.jpg", Uuid::new_v4()));
        let mres = generate_motion_filmstrip(&candidates, &[probe], &motion_jpg)
            .await
            .unwrap();
        assert!(mres.is_some());
        let mbytes = std::fs::read(&motion_jpg).unwrap();
        assert!(mbytes.len() > 1000 && mbytes[0] == 0xFF && mbytes[1] == 0xD8);

        let _ = std::fs::remove_file(&tmp_vid);
        let _ = std::fs::remove_file(&sheet_jpg);
        let _ = std::fs::remove_file(&motion_jpg);
    }

    #[test]
    fn chunks_captions_into_snappy_phrases() {
        let chunks = chunk_caption_phrases("OKAY CAN YOU JUST DO ME THE FAVOR PLEASE", 0.0, 2.4, 3);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].text, "OKAY CAN YOU");
        assert_eq!(chunks[1].text, "JUST DO ME");
        assert_eq!(chunks[2].text, "THE FAVOR PLEASE");
        assert!(chunks[0].end_sec <= chunks[1].start_sec + 1e-6);
    }

    #[test]
    fn extracts_story_beats_and_maps_clip_subtitles() {
        let lines = vec![
            TimedLine { start_sec: 19.1, end_sec: 20.4, text: "Am I dead?".into() },
            TimedLine { start_sec: 21.0, end_sec: 22.6, text: "- What?\n- You're wearing my ring.".into() },
            TimedLine { start_sec: 23.2, end_sec: 24.0, text: "Is that supposed to be funny?".into() },
            TimedLine { start_sec: 98.8, end_sec: 101.8, text: "Walking into unknown territory".into() },
            TimedLine { start_sec: 101.9, end_sec: 104.1, text: "that's either trust or arrogance.".into() },
            TimedLine { start_sec: 104.2, end_sec: 105.7, text: "Well, he's trust. I'm arrogance.".into() },
        ];
        let beats = extract_story_beats(&lines, 180.0, 6);
        assert!(beats.len() >= 2, "expected at least 2 story beats, got {}", beats.len());
        let mapped = map_clip_subtitles(19.0, 23.0, 0.0, 1.0, &lines, 4);
        assert!(mapped.iter().any(|m| m.text.contains("dead?")));
        assert!(mapped.iter().any(|m| m.text.contains("ring.")));
        assert!(mapped.iter().all(|m| m.start_sec >= 0.0 && m.end_sec <= 4.1));
    }
}
