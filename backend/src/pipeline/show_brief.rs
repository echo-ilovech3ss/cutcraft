//! Show understanding: before any cut is planned, build a brief of *what* the source is
//! (show / film, episode, synopsis), *who* is in it (cast from subtitles cross-checked with the
//! synopsis), which character the edit should be about, and which lines/moments matter to that
//! character. The brief feeds the perception Director prompt and the deterministic edit grammar.
//!
//! Originality: the brief only ever describes the *source* footage. Reference edits' quotes are
//! excluded via `subtitles::overlaps_excluded_quote`.

use crate::pipeline::subtitles::{self, TimedLine};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CharacterInfo {
    pub name: String,
    /// Weighted mention count (vocatives count double).
    pub mentions: f64,
    pub first_sec: f64,
    /// Mentioned in the encyclopedia synopsis (strong evidence of being a lead).
    pub in_synopsis: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IconicLine {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShowBrief {
    pub title: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub synopsis: Option<String>,
    pub synopsis_source: Option<String>,
    pub characters: Vec<CharacterInfo>,
    pub focus_character: Option<String>,
    pub iconic_lines: Vec<IconicLine>,
    /// Subtitle-free stretches (start, end) long enough to hold action / visual storytelling.
    pub quiet_windows: Vec<(f64, f64)>,
}

/// "Daredevil_Born_Again_S01E01_809f0703.mp4" -> ("Daredevil Born Again", Some(1), Some(1)).
pub fn parse_title(filename: &str) -> (String, Option<u32>, Option<u32>) {
    let stem = Path::new(filename)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| filename.to_string());
    let toks: Vec<&str> = stem.split(|c: char| c == '_' || c == ' ' || c == '.' || c == '-').filter(|t| !t.is_empty()).collect();
    let mut words: Vec<String> = Vec::new();
    let (mut season, mut episode) = (None, None);
    for t in toks {
        let up = t.to_ascii_uppercase();
        if up.len() >= 4 && up.starts_with('S') && up.contains('E') {
            let rest = &up[1..];
            if let Some(ep) = rest.find('E') {
                if let (Ok(s), Ok(e)) = (rest[..ep].parse::<u32>(), rest[ep + 1..].parse::<u32>()) {
                    season = Some(s);
                    episode = Some(e);
                    break;
                }
            }
        }
        // trailing hash ids (8 hex chars) and resolution tags end the title
        let is_hash = t.len() == 8 && t.chars().all(|c| c.is_ascii_hexdigit()) && t.chars().any(|c| c.is_ascii_digit());
        if is_hash || matches!(up.as_str(), "1080P" | "720P" | "2160P" | "WEB" | "WEBRIP" | "BLURAY" | "TRAILER") {
            if up == "TRAILER" {
                words.push(t.to_string());
            }
            break;
        }
        words.push(t.to_string());
    }
    (words.join(" ").trim().to_string(), season, episode)
}

const STOP_NAMES: &[&str] = &[
    "I", "I'm", "I'll", "I've", "I'd", "The", "A", "An", "And", "But", "Or", "So", "Oh", "Hey", "Yes", "Yeah", "No", "Nope",
    "Okay", "OK", "Ok", "Well", "What", "Why", "How", "Who", "Where", "When", "Is", "Are", "Was", "It", "It's", "That", "This",
    "You", "You're", "We", "They", "He", "She", "His", "Her", "My", "Your", "Our", "Their", "God", "Jesus", "Christ", "Mr", "Mrs",
    "Ms", "Dr", "Sir", "Ma'am", "Mom", "Dad", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday",
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
    "Please", "Thank", "Thanks", "Sorry", "Come", "Look", "Listen", "Wait", "Stop", "Go", "Let", "Let's", "Just", "Now", "Here",
    "There", "Then", "Not", "Don't", "Can't", "Won't", "Do", "Did", "If", "All", "Good", "Great", "Right", "Sure", "Uh", "Um",
    "Hmm", "Huh", "Ah", "Whoa", "Wow", "Hello", "Hi", "Bye", "One", "Two", "Three", "New", "York", "America", "American", "English",
    "Christmas", "Mister", "Officer", "Detective", "Captain", "Doctor", "Agent", "Honey", "Baby", "Man", "Dude", "Guys", "Everyone",
    "Hell", "Kitchen", "Tonight", "Today", "Tomorrow", "Yesterday", "Street", "Avenue", "City", "Police", "Court", "Lord", "Heaven",
    "Get", "Got", "Give", "Take", "Make", "Tell", "Keep", "Put", "Call", "Move", "Run", "Help", "Wake", "Hold", "Watch",
    "Brother", "Sister", "Son", "Daddy", "Mommy", "Boss", "Chief", "Sergeant", "Lieutenant", "Judge", "Mayor", "Madam",
];

fn clean_token(t: &str) -> String {
    t.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'').trim_end_matches("'s").to_string()
}

fn looks_like_name(tok: &str) -> bool {
    let mut ch = tok.chars();
    let Some(first) = ch.next() else { return false };
    tok.len() >= 3
        && first.is_ascii_uppercase()
        && ch.clone().all(|c| c.is_ascii_lowercase())
        && !STOP_NAMES.iter().any(|s| s.eq_ignore_ascii_case(tok))
}

/// Extracts character names from dialogue: proper nouns that appear mid-sentence, plus
/// vocatives ("..., Matt." / "Walt, ...") which count double.
pub fn extract_characters(lines: &[TimedLine]) -> Vec<CharacterInfo> {
    let mut map: HashMap<String, CharacterInfo> = HashMap::new();
    for l in lines {
        let text = l.text.replace(['\n', '\r'], " ");
        let raw: Vec<&str> = text.split_whitespace().collect();
        for (i, w) in raw.iter().enumerate() {
            let tok = clean_token(w);
            if !looks_like_name(&tok) {
                continue;
            }
            let prev = if i > 0 { raw[i - 1] } else { "" };
            let sentence_start = i == 0 || prev.ends_with(['.', '?', '!', '-', ':', '"']);
            let vocative = w.ends_with(',') && i == 0 || (prev.ends_with(',') && w.ends_with(['.', '?', '!']));
            if sentence_start && !vocative {
                continue;
            }
            let e = map.entry(tok.clone()).or_insert(CharacterInfo { name: tok.clone(), mentions: 0.0, first_sec: l.start_sec, in_synopsis: false });
            e.mentions += if vocative { 2.0 } else { 1.0 };
        }
    }
    let mut v: Vec<CharacterInfo> = map.into_values().filter(|c| c.mentions >= 2.0).collect();
    v.sort_by(|a, b| b.mentions.total_cmp(&a.mentions));
    v.truncate(12);
    v
}

/// Merges first/last-name pairs spoken together ("Matt" + "Murdock" -> "Matt Murdock").
pub fn merge_full_names(mut chars: Vec<CharacterInfo>, lines: &[TimedLine]) -> Vec<CharacterInfo> {
    let text: String = lines.iter().map(|l| l.text.replace('\n', " ")).collect::<Vec<_>>().join(" ");
    let names: Vec<String> = chars.iter().map(|c| c.name.clone()).collect();
    for a in &names {
        for b in &names {
            if a == b || !chars.iter().any(|c| &c.name == a) || !chars.iter().any(|c| &c.name == b) {
                continue;
            }
            let pair = format!("{} {}", a, b);
            if text.contains(&pair) {
                let mb = chars.iter().find(|c| &c.name == b).map(|c| c.mentions).unwrap_or(0.0);
                chars.retain(|c| &c.name != b);
                if let Some(ca) = chars.iter_mut().find(|c| &c.name == a) {
                    ca.name = pair.clone();
                    ca.mentions += mb;
                }
            }
        }
    }
    chars.sort_by(|a, b| b.mentions.total_cmp(&a.mentions));
    chars
}

/// Generic (not reference-derived) weight words that mark a line as character-defining.
const WEIGHT_PHRASES: &[&str] = &[
    "i am ", "i'm the", "i will", "i'll ", "i won't", "i never", "you will", "you're going to", "never ", "always ", "nobody ",
    "no one", "everything", "nothing", "promise", "swear", "believe", "kill", "die", "dead", "fight", "protect", "the truth",
    "my family", "who i am", "what i am", "choice", "enough", "remember", "forgive", "lose", "afraid", "power", "end this",
];
const MUNDANE: &[&str] = &["breakfast", "homework", "coffee", "bathroom", "parking", "lunch", "dinner", "wifi", "password", "excuse me"];

/// Scores lines that could open an edit as its hook (the character's defining line).
pub fn score_iconic_lines(lines: &[TimedLine], excluded: &[(f64, f64)], ref_quotes: &[String], focus: Option<&str>, max: usize) -> Vec<IconicLine> {
    let mut out: Vec<IconicLine> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if excluded.iter().any(|(a, b)| l.start_sec < *b && l.end_sec > *a) {
            continue;
        }
        let text = l.text.replace(['\n', '\r'], " ").trim().to_string();
        let words = text.split_whitespace().count();
        if !(3..=16).contains(&words) {
            continue;
        }
        let first = text.chars().next().unwrap_or('a');
        if first.is_lowercase() || text.starts_with("...") || text.starts_with('-') && text.matches('-').count() > 1 {
            continue;
        }
        if text.ends_with("...") || text.ends_with("--") || text.ends_with(',') || !text.ends_with(['.', '!', '?']) {
            continue;
        }
        if text.starts_with('[') || text.starts_with('(') || text.contains('♪') {
            continue;
        }
        if subtitles::overlaps_excluded_quote(&text, ref_quotes) {
            continue;
        }
        let low = format!(" {} ", text.to_lowercase());
        if MUNDANE.iter().any(|m| low.contains(m)) {
            continue;
        }
        let mut s = 0.0;
        s += WEIGHT_PHRASES.iter().filter(|p| low.contains(*p)).count() as f64 * 0.8;
        if text.ends_with('!') {
            s += 0.4;
        }
        if (5..=11).contains(&words) {
            s += 0.6;
        }
        // dramatic pause after the line (nobody answers straight away)
        let gap = lines.get(i + 1).map(|n| n.start_sec - l.end_sec).unwrap_or(3.0);
        if gap >= 1.2 {
            s += 0.5 + (gap.min(4.0) - 1.2) * 0.15;
        }
        if let Some(f) = focus {
            if low.contains(&f.to_lowercase()) {
                s += 0.3;
            }
        }
        let dur = l.end_sec - l.start_sec;
        if !(0.8..=6.5).contains(&dur) {
            s -= 0.6;
        }
        if s >= 0.9 {
            out.push(IconicLine { start_sec: l.start_sec, end_sec: l.end_sec, text, score: (s * 100.0).round() / 100.0 });
        }
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out.truncate(max);
    out
}

/// Subtitle-free windows (>= 4 s) outside intros/credits: where fights, chases and
/// purely visual storytelling usually live.
pub fn quiet_windows(lines: &[TimedLine], dur: f64, excluded: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut v = Vec::new();
    let mut prev_end = 0.0;
    for l in lines.iter().chain(std::iter::once(&TimedLine { start_sec: dur, end_sec: dur, text: String::new() })) {
        if l.start_sec - prev_end >= 4.0 {
            let (a, b) = (prev_end + 0.3, l.start_sec - 0.3);
            if !excluded.iter().any(|(x, y)| a < *y && b > *x) {
                v.push(((a * 10.0).round() / 10.0, (b * 10.0).round() / 10.0));
            }
        }
        prev_end = prev_end.max(l.end_sec);
    }
    v
}

fn slug(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

/// Looks the title up on Wikipedia (search -> REST summary). Cached on disk; 6 s budget; any
/// failure just returns None (the brief then relies on subtitles alone).
pub async fn fetch_synopsis(project_root: &Path, title: &str) -> Option<(String, String)> {
    if title.trim().len() < 3 {
        return None;
    }
    let cache_dir = project_root.join("data").join("research").join("show_briefs");
    let cache = cache_dir.join(format!("{}.json", slug(title)));
    if let Ok(raw) = tokio::fs::read_to_string(&cache).await {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let (Some(t), Some(s)) = (v["page"].as_str(), v["extract"].as_str()) {
                return Some((s.to_string(), format!("wikipedia:{}", t)));
            }
        }
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .user_agent("CutCraft/0.9 (local video editor; show brief lookup)")
        .build()
        .ok()?;
    let is_trailer = title.to_lowercase().contains("trailer");
    let q = title.replace("Trailer", "").replace("trailer", "");
    let q = format!("{} {}", q.trim(), if is_trailer { "film" } else { "television series" });
    let search: serde_json::Value = client
        .get("https://en.wikipedia.org/w/api.php")
        .query(&[("action", "query"), ("list", "search"), ("srsearch", q.as_str()), ("format", "json"), ("srlimit", "1")])
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let page = search["query"]["search"][0]["title"].as_str()?.to_string();
    let url = format!("https://en.wikipedia.org/api/rest_v1/page/summary/{}", urlencoding::encode(&page.replace(' ', "_")));
    let summary: serde_json::Value = client.get(url).send().await.ok()?.json().await.ok()?;
    let extract = summary["extract"].as_str()?.to_string();
    let _ = tokio::fs::create_dir_all(&cache_dir).await;
    let _ = tokio::fs::write(&cache, serde_json::json!({ "page": page, "extract": extract }).to_string()).await;
    Some((extract, format!("wikipedia:{}", page)))
}

/// Builds the full brief for the primary source.
pub async fn build_show_brief(
    project_root: &Path,
    filename: &str,
    lines: &[TimedLine],
    dur: f64,
    ref_quotes: &[String],
    focus_override: Option<&str>,
    allow_web: bool,
) -> ShowBrief {
    let (title, season, episode) = parse_title(filename);
    // subtitle files often cover the whole episode while the grab is shorter
    let in_clip: Vec<TimedLine> =
        if dur > 10.0 { lines.iter().filter(|l| l.end_sec <= dur + 0.5).cloned().collect() } else { lines.to_vec() };
    let lines = &in_clip[..];
    let synopsis = if allow_web { fetch_synopsis(project_root, &title).await } else { None };
    let mut characters = merge_full_names(extract_characters(lines), lines);
    let sub_text: String = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
    if let Some((syn, _)) = &synopsis {
        for c in &mut characters {
            let first = c.name.split_whitespace().next().unwrap_or(&c.name).to_string();
            let last = c.name.split_whitespace().last().unwrap_or(&c.name).to_string();
            if syn.contains(&first) || syn.contains(&last) {
                c.in_synopsis = true;
            }
            if c.name.contains(' ') {
                continue;
            }
            // expand to the synopsis' full name ("Matt" -> "Matt Murdock") only when it is clearly a
            // character: the surname is spoken in the dialogue or the synopsis says "<actor> as <name>".
            let words: Vec<&str> = syn.split(|ch: char| !ch.is_alphanumeric() && ch != '\'').filter(|w| !w.is_empty()).collect();
            for w in words.windows(2) {
                if w[0] == c.name && looks_like_name(w[1]) {
                    let full = format!("{} {}", w[0], w[1]);
                    if sub_text.contains(w[1]) || syn.contains(&format!(" as {}", full)) {
                        c.name = full;
                        break;
                    }
                }
            }
        }
        characters.sort_by(|a, b| {
            let ka = a.mentions * if a.in_synopsis { 3.0 } else { 1.0 };
            let kb = b.mentions * if b.in_synopsis { 3.0 } else { 1.0 };
            kb.total_cmp(&ka)
        });
    }
    let focus = focus_override
        .map(|s| s.to_string())
        .or_else(|| characters.first().map(|c| c.name.clone()));
    let excluded = subtitles::detect_intro_and_credit_windows(lines, dur);
    let focus_first = focus.as_deref().map(|f| f.split_whitespace().next().unwrap_or(f).to_string());
    let iconic_lines = score_iconic_lines(lines, &excluded, ref_quotes, focus_first.as_deref(), 10);
    let quiet = quiet_windows(lines, dur, &excluded);
    ShowBrief {
        title,
        season,
        episode,
        synopsis_source: synopsis.as_ref().map(|(_, s)| s.clone()),
        synopsis: synopsis.map(|(s, _)| s),
        characters,
        focus_character: focus,
        iconic_lines,
        quiet_windows: quiet,
    }
}

impl ShowBrief {
    /// Compact text block for the perception Director prompt (~250-500 tokens).
    pub fn to_prompt_block(&self) -> String {
        let mut s = String::from("SHOW BRIEF:\n");
        s.push_str(&format!(
            "Title: {}{}\n",
            self.title,
            match (self.season, self.episode) {
                (Some(a), Some(b)) => format!(" (S{:02}E{:02})", a, b),
                _ => String::new(),
            }
        ));
        if let Some(syn) = &self.synopsis {
            let short: String = syn.chars().take(700).collect();
            s.push_str(&format!("Synopsis: {}\n", short));
        }
        if !self.characters.is_empty() {
            let cast: Vec<String> = self
                .characters
                .iter()
                .take(8)
                .map(|c| format!("{}{} (x{:.0}, first {:.0}s)", c.name, if c.in_synopsis { "*" } else { "" }, c.mentions, c.first_sec))
                .collect();
            s.push_str(&format!("Cast from dialogue (* = in synopsis): {}\n", cast.join(", ")));
        }
        if let Some(f) = &self.focus_character {
            s.push_str(&format!("Proposed focus character: {}\n", f));
        }
        if !self.iconic_lines.is_empty() {
            s.push_str("Candidate defining lines:\n");
            for l in self.iconic_lines.iter().take(8) {
                s.push_str(&format!("  [{:.1}-{:.1}] \"{}\"\n", l.start_sec, l.end_sec, l.text));
            }
        }
        if !self.quiet_windows.is_empty() {
            let q: Vec<String> = self.quiet_windows.iter().take(14).map(|(a, b)| format!("{:.0}-{:.0}s", a, b)).collect();
            s.push_str(&format!("No-dialogue stretches (likely action/visual beats): {}\n", q.join(", ")));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tl(a: f64, b: f64, t: &str) -> TimedLine {
        TimedLine { start_sec: a, end_sec: b, text: t.to_string() }
    }

    #[test]
    fn parses_episode_titles() {
        let (t, s, e) = parse_title("Daredevil_Born_Again_S01E01_809f0703.mp4");
        assert_eq!(t, "Daredevil Born Again");
        assert_eq!((s, e), (Some(1), Some(1)));
        let (t, s, _) = parse_title("Drishyam_Trailer_3ccebab7.mp4");
        assert_eq!(t, "Drishyam Trailer");
        assert_eq!(s, None);
    }

    #[test]
    fn extracts_vocative_names_and_skips_sentence_starts() {
        let lines = vec![
            tl(1.0, 2.0, "Listen to me, Walter."),
            tl(3.0, 4.0, "Walter, you can't do this."),
            tl(5.0, 6.0, "I told Skyler everything."),
            tl(7.0, 8.0, "Did you call Skyler?"),
            tl(9.0, 10.0, "Monday is fine."),
        ];
        let c = extract_characters(&lines);
        assert_eq!(c[0].name, "Walter");
        assert!(c.iter().any(|x| x.name == "Skyler"));
        assert!(!c.iter().any(|x| x.name == "Monday"));
    }

    #[test]
    fn iconic_lines_prefer_complete_weighty_sentences() {
        let lines = vec![
            tl(10.0, 12.0, "Pass the coffee, please."),
            tl(20.0, 22.5, "I will protect this city, no matter what."),
            tl(26.0, 27.0, "and then we..."),
        ];
        let out = score_iconic_lines(&lines, &[], &[], None, 5);
        assert_eq!(out.len(), 1);
        assert!(out[0].text.starts_with("I will protect"));
    }
}
