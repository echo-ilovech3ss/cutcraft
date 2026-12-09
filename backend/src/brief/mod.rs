//! The brief: the few questions a reference cannot answer, asked at most three times in total.
//!
//! The reference sets the aspect ratio, length, cut rhythm, effects, grade, music and sound effects. The
//! brief asks only about what code cannot know:
//!
//! - where the footage comes from, when the user's own clips are not enough,
//! - what the stock or MovieBox clips should show,
//! - the words for the on-screen text, when the reference has text,
//! - the user's own watermark, when the reference carries someone else's,
//! - the music, but only when the reference's full track could not be found.
//!
//! The music question is not a menu of soundtracks. The default is the reference's own track, and a user who
//! wants another track says so or links it.
//!
//! `advance` is a pure function of the context, the state and the user's answers, so a client holds the state
//! between turns and the same inputs always give the same step. A question is skipped when an attachment, an
//! earlier answer or the message already settles it. "Just build it" fills every open question with its
//! recommended option.

use crate::cast::slots_from_dna;
use crate::dna::EditDna;
use crate::sourcing::SourceKind;
use crate::threads::{DirectorQuestion, QuestionOption};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The most questions the brief ever asks, across all turns.
pub const MAX_QUESTIONS: usize = 3;

/// What the deconstructor found that decides which questions apply.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DnaFacts {
    pub duration_sec: f64,
    pub slot_count: usize,
    /// Text layers that are the reference's own words, not its watermark.
    pub text_layers: usize,
    /// Share of the reel's length that has a text layer on screen, 0 to 1.
    pub text_coverage: f64,
    /// The reference carries a watermark or handle of its creator.
    pub has_watermark: bool,
    pub has_audio: bool,
}

impl DnaFacts {
    pub fn from_dna(dna: &EditDna) -> Self {
        let duration = dna.source.duration_sec.max(0.0);
        let words: Vec<_> = dna.text_layers.iter().filter(|t| !t.branding).collect();
        let covered = if duration > 0.0 { words.iter().map(|t| (t.end_sec - t.start_sec).max(0.0)).sum::<f64>() / duration } else { 0.0 };
        DnaFacts {
            duration_sec: duration,
            slot_count: slots_from_dna(dna).len(),
            text_layers: words.len(),
            text_coverage: covered.clamp(0.0, 1.0),
            has_watermark: !dna.branding.is_empty() || dna.overlays.iter().any(|o| o.kind == "watermark"),
            has_audio: dna.source.has_audio,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BriefContext {
    pub dna: DnaFacts,
    /// Seconds of footage the user attached or has in the library.
    pub user_footage_sec: f64,
    pub user_music_path: Option<String>,
    pub user_music_url: Option<String>,
    /// `Some(true)` when the reference's full track matched, `Some(false)` when it was looked for and not found.
    pub reference_track_found: Option<bool>,
    /// The user has a `brand.json` that supplies the watermark.
    pub brand_configured: bool,
    pub stock_available: bool,
    pub moviebox_available: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BriefState {
    /// Answers by question id, as the question cards return them.
    pub answers: BTreeMap<String, Vec<String>>,
    /// Questions already asked. The budget is `MAX_QUESTIONS` across all of them.
    pub asked: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    /// More answers are needed.
    Ask { reply: String, questions: Vec<DirectorQuestion> },
    /// The brief is locked.
    Ready { brief: Brief },
    /// The edit cannot start. The reply says what to add.
    Blocked { reply: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FootageBrief {
    /// Sources to use besides the user's own footage, which is always first.
    pub extra_sources: Vec<SourceKind>,
    pub query: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextMode {
    /// The user's words, in the reference's text style.
    Own,
    /// No text layers.
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextBrief {
    pub mode: TextMode,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum BrandBrief {
    /// No watermark of the user's.
    None,
    /// The watermark from `brand.json`.
    BrandFile,
    /// A handle the user gave in the chat.
    Handle { handle: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum MusicBrief {
    /// The reference's own track and effects. The default.
    SameAsReference,
    /// The full track was not found, so the reel's own audio carries the music.
    ReelAudio,
    Link { url: String },
    File { path: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Brief {
    pub footage: FootageBrief,
    pub text: TextBrief,
    pub brand: BrandBrief,
    pub music: MusicBrief,
    /// What was decided without asking, and why. Shown to the user so nothing is silent.
    pub notes: Vec<String>,
    pub questions_asked: usize,
}

/// The user's own watermark settings. Phase 5 reads the file; the brief only needs to know it exists.
pub fn brand_path(project_root: &std::path::Path) -> std::path::PathBuf {
    project_root.join("data").join("brand.json")
}

/// Stock footage needs a free key from Pexels or Pixabay.
pub fn stock_available() -> bool {
    ["PEXELS_API_KEY", "PIXABAY_API_KEY"].iter().any(|k| std::env::var(k).map(|v| !v.trim().is_empty()).unwrap_or(false))
}

/// How many clips the reference needs in the pool: about one per five seconds, and at least three. A clip
/// yields several windows, so this is a floor for variety and not a count of slots.
pub fn needed_clips(duration_sec: f64) -> usize {
    ((duration_sec / 5.0).ceil() as usize).max(3)
}

// -------------------------------------------------------------------------------------------------------
// reading the message
// -------------------------------------------------------------------------------------------------------

/// True when the user says to stop asking and build.
pub fn wants_just_build(message: &str) -> bool {
    let m = message.to_lowercase();
    ["just build", "build it", "go ahead", "surprise me", "you decide", "use the defaults", "no questions", "skip the questions"].iter().any(|p| m.contains(p))
}

/// Text in quotation marks, straight or curly. Those are the words the user wants on screen.
pub fn quoted_text(message: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut open: Option<char> = None;
    let mut cur = String::new();
    for c in message.chars() {
        match (open, c) {
            (None, '"') => open = Some('"'),
            (None, '\u{201C}') => open = Some('\u{201D}'),
            (Some(close), c) if c == close => {
                let t = cur.trim().to_string();
                if !t.is_empty() {
                    out.push(t);
                }
                cur.clear();
                open = None;
            }
            (Some(_), c) => cur.push(c),
            _ => {}
        }
    }
    out
}

pub fn urls(message: &str) -> Vec<String> {
    message
        .split_whitespace()
        .map(|w| w.trim_start_matches(|c: char| "([<\"'".contains(c)))
        .filter(|w| w.starts_with("http://") || w.starts_with("https://"))
        .map(|w| w.trim_end_matches(|c: char| ",.;)]>\"'".contains(c)).to_string())
        .collect()
}

/// What stock or MovieBox clips should show, taken from phrases such as "clips of city streets at night".
pub fn subject_query(message: &str) -> Option<String> {
    let lower = message.to_lowercase();
    for marker in ["clips of ", "footage of ", "videos of ", "shots of ", "showing ", "about ", "of "] {
        if let Some(i) = lower.find(marker) {
            let rest = &lower[i + marker.len()..];
            let words: Vec<&str> = rest
                .split(|c: char| ",.;:!?\n".contains(c))
                .next()
                .unwrap_or("")
                .split_whitespace()
                .take_while(|w| !["and", "with", "then", "for", "that", "using"].contains(w))
                .take(5)
                .collect();
            if !words.is_empty() && words.iter().any(|w| w.len() > 2) {
                return Some(words.join(" "));
            }
        }
    }
    None
}

// -------------------------------------------------------------------------------------------------------
// the questions
// -------------------------------------------------------------------------------------------------------

fn opt(label: &str, value: &str, description: &str, recommended: bool) -> QuestionOption {
    QuestionOption { label: label.into(), description: Some(description.into()), value: value.into(), recommended }
}

fn footage_enough(ctx: &BriefContext) -> bool {
    ctx.dna.duration_sec <= 0.0 || ctx.user_footage_sec >= ctx.dna.duration_sec * 1.5
}

fn q_footage(ctx: &BriefContext) -> DirectorQuestion {
    let mut options = Vec::new();
    let has_own = ctx.user_footage_sec > 0.0;
    if has_own {
        options.push(opt("Use only my clips", "user", "Repeat shots from your footage where it runs short.", !ctx.stock_available));
    }
    if ctx.stock_available {
        options.push(opt(if has_own { "Fill the gaps with stock" } else { "Stock footage" }, "user+stock", "Pexels and Pixabay clips, free to use. Your clips come first.", true));
    }
    if ctx.moviebox_available {
        options.push(opt("Add a MovieBox scene", "user+moviebox", "Windows from a film or show you name. You own the rights question.", false));
    }
    if options.is_empty() {
        options.push(opt("Use only my clips", "user", "", true));
    }
    // the first option marked recommended is the one the UI puts first
    options.sort_by_key(|o| !o.recommended);
    DirectorQuestion {
        id: "footage".into(),
        header: "Footage".into(),
        question: if has_own {
            format!("Your clips total {:.0} s and the reference is {:.0} s. Where should the rest come from?", ctx.user_footage_sec, ctx.dna.duration_sec)
        } else {
            "Where should the footage come from?".into()
        },
        multi_select: false,
        options,
    }
}

fn q_subject(ctx: &BriefContext) -> DirectorQuestion {
    let _ = ctx;
    DirectorQuestion {
        id: "subject".into(),
        header: "Clip subject".into(),
        question: "What should the extra clips show?".into(),
        multi_select: false,
        options: vec![
            opt("People and faces", "people close up", "Matches close-up slots.", true),
            opt("City and travel", "city street night", "Streets, skylines, transit.", false),
            opt("Nature", "nature landscape", "Water, forest, sky.", false),
            opt("Sport and movement", "sport action", "Fast motion for high-energy cuts.", false),
        ],
    }
}

fn q_music(_ctx: &BriefContext) -> DirectorQuestion {
    DirectorQuestion {
        id: "music".into(),
        header: "Music".into(),
        question: "I could not find the full track the reference uses. The reel's own audio carries the same music. Do you have a link to the track?".into(),
        multi_select: false,
        options: vec![
            opt("Use the reel's audio", "reel_audio", "Same music and the same effects, as heard in the reference.", true),
            opt("I will paste a link", "link", "Send the track link in your next message and I will use that section.", false),
        ],
    }
}

fn q_text(ctx: &BriefContext) -> DirectorQuestion {
    let heavy = ctx.dna.text_coverage >= 0.5;
    let mut options = vec![
        opt("I will write it", "own", "Put your words in quotation marks in your next message.", heavy),
        opt("Leave text out", "none", "No text layers.", !heavy),
    ];
    options.sort_by_key(|o| !o.recommended);
    DirectorQuestion {
        id: "text".into(),
        header: "On-screen text".into(),
        question: format!("The reference has {} text layer{}. I copy their look, not their words. What should yours say?", ctx.dna.text_layers, if ctx.dna.text_layers == 1 { "" } else { "s" }),
        multi_select: false,
        options,
    }
}

fn q_brand(_ctx: &BriefContext) -> DirectorQuestion {
    DirectorQuestion {
        id: "brand".into(),
        header: "Watermark".into(),
        question: "The reference carries its creator's watermark. I will not copy it. Do you want your own?".into(),
        multi_select: false,
        options: vec![
            opt("No watermark", "none", "", true),
            opt("Add my handle", "handle", "Tell me the handle in your next message.", false),
        ],
    }
}

/// The questions that apply now, most important first. Each comes with its default for "just build it".
fn applicable(ctx: &BriefContext, state: &BriefState, message: &str) -> Vec<(DirectorQuestion, &'static str)> {
    let answered = |id: &str| state.answers.contains_key(id) || state.asked.iter().any(|a| a == id);
    let mut out: Vec<(DirectorQuestion, &'static str)> = Vec::new();

    if !answered("footage") && !footage_enough(ctx) {
        let q = q_footage(ctx);
        let default = if ctx.stock_available { "user+stock" } else { "user" };
        out.push((q, default));
    }
    if !answered("subject") {
        let wants_extra = state.answers.get("footage").and_then(|v| v.first()).is_some_and(|v| v.contains("stock") || v.contains("moviebox"));
        if wants_extra && subject_query(message).is_none() {
            out.push((q_subject(ctx), "people close up"));
        }
    }
    if !answered("music") && ctx.dna.has_audio && ctx.reference_track_found == Some(false) && ctx.user_music_path.is_none() && ctx.user_music_url.is_none() && urls(message).is_empty() {
        out.push((q_music(ctx), "reel_audio"));
    }
    if !answered("text") && ctx.dna.text_layers > 0 && quoted_text(message).is_empty() {
        out.push((q_text(ctx), if ctx.dna.text_coverage >= 0.5 { "own" } else { "none" }));
    }
    if !answered("brand") && ctx.dna.has_watermark && !ctx.brand_configured {
        out.push((q_brand(ctx), "none"));
    }
    out
}

fn first(state: &BriefState, id: &str) -> Option<String> {
    state.answers.get(id).and_then(|v| v.first()).cloned()
}

/// Locks the brief from the context, the answers and the message. A question that was never answered takes the
/// recommended option, and the note says so.
fn build_brief(ctx: &BriefContext, state: &BriefState, message: &str) -> Brief {
    let mut notes = Vec::new();

    // footage
    let choice = first(state, "footage");
    let mut extra = Vec::new();
    let mut footage_note: Option<String> = None;
    match choice.as_deref() {
        Some(c) => {
            if c.contains("stock") {
                extra.push(SourceKind::Pexels);
                extra.push(SourceKind::Pixabay);
            }
            if c.contains("moviebox") {
                extra.push(SourceKind::MovieBox);
            }
        }
        None if footage_enough(ctx) => footage_note = Some("Your own footage is enough, so no other source is used.".into()),
        None => {
            if ctx.stock_available {
                extra.push(SourceKind::Pexels);
                extra.push(SourceKind::Pixabay);
                footage_note = Some("Your clips are short of the reference, so stock fills the gaps.".into());
            } else {
                footage_note = Some("Your clips are short of the reference. Shots repeat where they run out.".into());
            }
        }
    }
    notes.extend(footage_note);
    if extra.is_empty() && !footage_enough(ctx) && choice.is_some() {
        notes.push("Your clips are short of the reference. Shots repeat where they run out.".into());
    }
    let query = first(state, "subject").or_else(|| subject_query(message));

    // text
    let quoted = quoted_text(message);
    let text = match first(state, "text").as_deref() {
        Some("none") => TextBrief { mode: TextMode::None, lines: vec![] },
        Some("own") => TextBrief { mode: TextMode::Own, lines: quoted.clone() },
        _ if !quoted.is_empty() => TextBrief { mode: TextMode::Own, lines: quoted.clone() },
        _ if ctx.dna.text_layers == 0 => TextBrief { mode: TextMode::None, lines: vec![] },
        _ => {
            notes.push("No words were given, so the reference's text layers are left out.".into());
            TextBrief { mode: TextMode::None, lines: vec![] }
        }
    };
    if text.mode == TextMode::Own && text.lines.is_empty() {
        notes.push("You chose your own text but gave no words yet. Put them in quotation marks.".into());
    }

    // brand
    let handle = message.split_whitespace().find(|w| w.starts_with('@') && w.len() > 2).map(|w| w.trim_end_matches(|c: char| ",.;)".contains(c)).to_string());
    let brand = if ctx.brand_configured {
        BrandBrief::BrandFile
    } else {
        match (first(state, "brand").as_deref(), handle) {
            (Some("handle"), Some(h)) => BrandBrief::Handle { handle: h },
            (Some("handle"), None) => {
                notes.push("You chose your own handle but did not give one, so no watermark is added.".into());
                BrandBrief::None
            }
            _ => BrandBrief::None,
        }
    };

    // music: the reference's own, unless the user supplied another
    let music = if let Some(p) = &ctx.user_music_path {
        MusicBrief::File { path: p.clone() }
    } else if let Some(u) = &ctx.user_music_url {
        MusicBrief::Link { url: u.clone() }
    } else if first(state, "music").as_deref() == Some("link") {
        match urls(message).into_iter().next() {
            Some(url) => MusicBrief::Link { url },
            None => {
                notes.push("You chose to paste a track link but none came, so the reel's audio is used.".into());
                MusicBrief::ReelAudio
            }
        }
    } else if ctx.reference_track_found == Some(false) {
        MusicBrief::ReelAudio
    } else {
        MusicBrief::SameAsReference
    };

    Brief { footage: FootageBrief { extra_sources: extra, query }, text, brand, music, notes, questions_asked: state.asked.len() }
}

/// The reply that starts a build: what was locked, in plain sentences, and what was decided without asking.
pub fn reply_for(brief: &Brief) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut footage = "your clips".to_string();
    if !brief.footage.extra_sources.is_empty() {
        let names: Vec<&str> = brief.footage.extra_sources.iter().map(|k| k.label()).collect();
        footage = format!("your clips, plus {}", names.join(" and "));
    }
    parts.push(format!("Footage comes from {footage}."));
    parts.push(match (&brief.text.mode, brief.text.lines.len()) {
        (TextMode::None, _) => "No on-screen text.".to_string(),
        (TextMode::Own, 0) => "On-screen text is on, with no words yet.".to_string(),
        (TextMode::Own, n) => format!("On-screen text uses your {n} line{} in the reference's style.", if n == 1 { "" } else { "s" }),
    });
    parts.push(match &brief.brand {
        BrandBrief::None => "No watermark.".to_string(),
        BrandBrief::BrandFile => "Your watermark from brand.json goes on last.".to_string(),
        BrandBrief::Handle { handle } => format!("Your handle {handle} goes on last."),
    });
    parts.push(match &brief.music {
        MusicBrief::SameAsReference => "Music and sound effects match the reference.".to_string(),
        MusicBrief::ReelAudio => "The reference's full track was not found, so the reel's own audio carries the music.".to_string(),
        MusicBrief::Link { .. } => "Music is the track you linked.".to_string(),
        MusicBrief::File { .. } => "Music is the file you attached.".to_string(),
    });
    let mut s = format!("Building your edit now. {}", parts.join(" "));
    for n in &brief.notes {
        s.push(' ');
        s.push_str(n);
    }
    s
}

/// One turn of the brief. `answers` are the question card answers from this turn. `message` is the user's text.
pub fn advance(ctx: &BriefContext, state: &BriefState, answers: &BTreeMap<String, Vec<String>>, message: &str, auto_build: bool) -> (BriefState, Step) {
    let mut st = state.clone();
    for (k, v) in answers {
        if !v.is_empty() {
            st.answers.insert(k.clone(), v.clone());
        }
    }

    // nothing to build from
    if ctx.user_footage_sec <= 0.0 && !ctx.stock_available && !ctx.moviebox_available {
        return (st, Step::Blocked { reply: "I need footage first. Attach your own clips, pick a MovieBox title, or set a Pexels or Pixabay key for stock.".into() });
    }

    let stop = auto_build || wants_just_build(message);
    let open = applicable(ctx, &st, message);
    let budget = MAX_QUESTIONS.saturating_sub(st.asked.len());
    if stop || open.is_empty() || budget == 0 {
        // fill what is open with its default so the brief says what was chosen
        for (q, default) in &open {
            st.answers.entry(q.id.clone()).or_insert_with(|| vec![(*default).to_string()]);
        }
        let brief = build_brief(ctx, &st, message);
        return (st, Step::Ready { brief });
    }

    // Keep one question in reserve for the clip subject when the footage question offers stock or MovieBox.
    let mut take = budget;
    if open.iter().any(|(q, _)| q.id == "footage") && budget >= 2 {
        take = budget - 1;
    }
    let (asked_now, rest): (Vec<_>, Vec<_>) = open.into_iter().enumerate().partition(|(i, _)| *i < take);
    let questions: Vec<DirectorQuestion> = asked_now.into_iter().map(|(_, (q, _))| q).collect();
    for q in &questions {
        st.asked.push(q.id.clone());
    }
    // what did not fit the budget takes its default now
    for (_, (q, default)) in rest {
        st.answers.entry(q.id.clone()).or_insert_with(|| vec![default.to_string()]);
    }
    let reply = if questions.len() == 1 { "One thing I cannot read from the reference.".to_string() } else { format!("{} things I cannot read from the reference.", questions.len()) };
    (st, Step::Ask { reply, questions })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dna(duration: f64, text_layers: usize, coverage: f64, watermark: bool) -> DnaFacts {
        DnaFacts { duration_sec: duration, slot_count: 12, text_layers, text_coverage: coverage, has_watermark: watermark, has_audio: true }
    }

    fn ctx() -> BriefContext {
        BriefContext { dna: dna(20.0, 0, 0.0, false), user_footage_sec: 120.0, reference_track_found: Some(true), stock_available: true, moviebox_available: true, ..Default::default() }
    }

    fn run(c: &BriefContext, st: &BriefState, answers: &[(&str, &str)], msg: &str) -> (BriefState, Step) {
        let a: BTreeMap<String, Vec<String>> = answers.iter().map(|(k, v)| (k.to_string(), vec![v.to_string()])).collect();
        advance(c, st, &a, msg, false)
    }

    fn ids(step: &Step) -> Vec<String> {
        match step {
            Step::Ask { questions, .. } => questions.iter().map(|q| q.id.clone()).collect(),
            _ => vec![],
        }
    }

    fn locked(c: &BriefContext, msg: &str) -> Brief {
        match advance(c, &BriefState::default(), &BTreeMap::new(), msg, true).1 {
            Step::Ready { brief } => brief,
            other => panic!("expected a ready brief, got {other:?}"),
        }
    }

    #[test]
    fn the_build_reply_says_what_was_locked_without_dashes() {
        let mut c = ctx();
        c.dna = dna(20.0, 3, 0.8, true);
        let reply = reply_for(&locked(&c, "use \"NEVER AGAIN\" and @maya.cuts"));
        assert!(reply.starts_with("Building your edit now."), "{reply}");
        assert!(reply.contains("1 line"), "the quoted words are counted: {reply}");
        assert!(reply.contains("reference"), "the default music line names the reference: {reply}");
        assert!(!reply.contains('\u{2014}') && !reply.contains('\u{2013}'), "no dashes: {reply}");
    }

    #[test]
    fn the_build_reply_names_a_watermark_from_brand_json() {
        let mut c = ctx();
        c.brand_configured = true;
        let reply = reply_for(&locked(&c, "just build it"));
        assert!(reply.contains("brand.json"), "{reply}");
    }

    #[test]
    fn nothing_is_asked_when_the_attachments_and_the_reference_settle_everything() {
        let (st, step) = run(&ctx(), &BriefState::default(), &[], "make it like this");
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert!(st.asked.is_empty());
        assert_eq!(brief.music, MusicBrief::SameAsReference, "music is never a question when the track was found");
        assert_eq!(brief.footage.extra_sources, vec![]);
        assert_eq!(brief.text.mode, TextMode::None);
        assert_eq!(brief.brand, BrandBrief::None);
    }

    #[test]
    fn short_footage_asks_where_the_rest_comes_from_with_the_users_clips_recommended_first() {
        let mut c = ctx();
        c.user_footage_sec = 8.0;
        let (_, step) = run(&c, &BriefState::default(), &[], "");
        let Step::Ask { questions, .. } = &step else { panic!("{step:?}") };
        assert_eq!(questions[0].id, "footage");
        assert!(questions[0].options[0].recommended);
        assert!(questions[0].question.contains("8 s") && questions[0].question.contains("20 s"));
        assert!(questions[0].options.iter().any(|o| o.value == "user+moviebox"));
    }

    #[test]
    fn at_most_three_questions_are_ever_asked_across_turns() {
        let mut c = ctx();
        c.user_footage_sec = 5.0;
        c.dna = dna(20.0, 3, 0.2, true);
        c.reference_track_found = Some(false);
        let mut st = BriefState::default();
        let mut asked = 0;
        let mut answers: Vec<(&str, &str)> = vec![];
        for turn in 0..6 {
            let (next, step) = run(&c, &st, &answers, "");
            st = next;
            match step {
                Step::Ask { questions, .. } => {
                    asked += questions.len();
                    // answer everything that was asked, the way a user would
                    answers = questions.iter().map(|q| (Box::leak(q.id.clone().into_boxed_str()) as &str, "user+stock")).collect();
                    // 'user+stock' is only valid for footage. other questions take their first option value
                    answers = questions
                        .iter()
                        .map(|q| (Box::leak(q.id.clone().into_boxed_str()) as &str, Box::leak(q.options[0].value.clone().into_boxed_str()) as &str))
                        .collect();
                }
                Step::Ready { brief } => {
                    assert!(brief.questions_asked <= MAX_QUESTIONS);
                    assert!(asked <= MAX_QUESTIONS, "asked {asked}");
                    return;
                }
                Step::Blocked { .. } => panic!("blocked on turn {turn}"),
            }
            assert!(asked <= MAX_QUESTIONS, "asked {asked} by turn {turn}");
        }
        panic!("the brief never locked");
    }

    #[test]
    fn a_question_already_answered_or_asked_is_not_asked_again() {
        let mut c = ctx();
        c.user_footage_sec = 5.0;
        let (st1, step1) = run(&c, &BriefState::default(), &[], "");
        assert_eq!(ids(&step1), vec!["footage"]);
        // the same turn again, with no answer: footage is spent, so the brief locks with its default
        let (_, step2) = run(&c, &st1, &[], "");
        assert!(matches!(step2, Step::Ready { .. }), "{step2:?}");
    }

    #[test]
    fn choosing_stock_leads_to_a_subject_question_unless_the_message_names_one() {
        let mut c = ctx();
        c.user_footage_sec = 5.0;
        let (st1, _) = run(&c, &BriefState::default(), &[], "");
        let (_, step) = run(&c, &st1, &[("footage", "user+stock")], "");
        assert_eq!(ids(&step), vec!["subject"]);

        let (_, step) = run(&c, &st1, &[("footage", "user+stock")], "use clips of rainy city streets at night");
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert_eq!(brief.footage.query.as_deref(), Some("rainy city streets at night"));
        assert_eq!(brief.footage.extra_sources, vec![SourceKind::Pexels, SourceKind::Pixabay]);
    }

    #[test]
    fn the_music_question_appears_only_when_the_full_track_was_not_found() {
        let mut c = ctx();
        c.reference_track_found = Some(false);
        let (_, step) = run(&c, &BriefState::default(), &[], "");
        let Step::Ask { questions, .. } = &step else { panic!("{step:?}") };
        assert_eq!(questions[0].id, "music");
        assert_eq!(questions[0].options[0].value, "reel_audio");
        assert!(questions[0].options[0].recommended);

        // a music file or link from the user settles it
        c.user_music_url = Some("https://example.com/track".into());
        let (_, step) = run(&c, &BriefState::default(), &[], "");
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert_eq!(brief.music, MusicBrief::Link { url: "https://example.com/track".into() });

        // a link in the message settles it too
        let mut c2 = ctx();
        c2.reference_track_found = Some(false);
        let (_, step) = run(&c2, &BriefState::default(), &[], "the song is https://youtu.be/abc123.");
        assert!(matches!(step, Step::Ready { .. }), "{step:?}");
    }

    #[test]
    fn choosing_to_paste_a_link_uses_the_link_from_the_message() {
        let mut c = ctx();
        c.reference_track_found = Some(false);
        let (st, _) = run(&c, &BriefState::default(), &[], "");
        let (_, step) = run(&c, &st, &[("music", "link")], "here https://youtu.be/abc123");
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert_eq!(brief.music, MusicBrief::Link { url: "https://youtu.be/abc123".into() });
        let (_, step) = run(&c, &st, &[("music", "link")], "ok");
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert_eq!(brief.music, MusicBrief::ReelAudio);
        assert!(brief.notes.iter().any(|n| n.contains("none came")));
    }

    #[test]
    fn text_is_asked_only_when_the_reference_has_words_and_the_user_gave_none() {
        let mut c = ctx();
        c.dna = dna(20.0, 2, 0.7, false);
        let (_, step) = run(&c, &BriefState::default(), &[], "");
        let Step::Ask { questions, .. } = &step else { panic!("{step:?}") };
        assert_eq!(questions[0].id, "text");
        assert_eq!(questions[0].options[0].value, "own", "a text-heavy reel recommends the user's own words");

        let (_, step) = run(&c, &BriefState::default(), &[], r#"say "I wake up at 5" then "every day""#);
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert_eq!(brief.text, TextBrief { mode: TextMode::Own, lines: vec!["I wake up at 5".into(), "every day".into()] });

        c.dna = dna(20.0, 2, 0.1, false);
        let (_, step) = run(&c, &BriefState::default(), &[], "");
        let Step::Ask { questions, .. } = &step else { panic!("{step:?}") };
        assert_eq!(questions[0].options[0].value, "none", "light text recommends leaving it out");
    }

    #[test]
    fn the_watermark_question_is_skipped_when_brand_json_exists() {
        let mut c = ctx();
        c.dna = dna(20.0, 0, 0.0, true);
        let (_, step) = run(&c, &BriefState::default(), &[], "");
        assert_eq!(ids(&step), vec!["brand"]);
        c.brand_configured = true;
        let (_, step) = run(&c, &BriefState::default(), &[], "");
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert_eq!(brief.brand, BrandBrief::BrandFile);
    }

    #[test]
    fn a_handle_from_the_message_becomes_the_watermark() {
        let mut c = ctx();
        c.dna = dna(20.0, 0, 0.0, true);
        let (st, _) = run(&c, &BriefState::default(), &[], "");
        let (_, step) = run(&c, &st, &[("brand", "handle")], "my handle is @mia.cuts, thanks");
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert_eq!(brief.brand, BrandBrief::Handle { handle: "@mia.cuts".into() });
    }

    #[test]
    fn just_build_it_fills_every_open_question_with_its_recommended_option_and_says_so() {
        let mut c = ctx();
        c.user_footage_sec = 5.0;
        c.dna = dna(20.0, 2, 0.7, true);
        c.reference_track_found = Some(false);
        let (st, step) = run(&c, &BriefState::default(), &[], "just build it");
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert!(st.asked.is_empty(), "nothing was asked");
        assert_eq!(brief.footage.extra_sources, vec![SourceKind::Pexels, SourceKind::Pixabay]);
        assert_eq!(brief.music, MusicBrief::ReelAudio);
        assert_eq!(brief.brand, BrandBrief::None);
        assert_eq!(brief.text.mode, TextMode::Own);
        assert!(brief.notes.iter().any(|n| n.contains("quotation marks")), "{:?}", brief.notes);
        // the auto_build flag does the same
        let (_, step) = advance(&c, &BriefState::default(), &BTreeMap::new(), "", true);
        assert!(matches!(step, Step::Ready { .. }));
    }

    #[test]
    fn with_no_footage_at_all_the_brief_says_what_to_add() {
        let c = BriefContext { dna: dna(20.0, 0, 0.0, false), ..Default::default() };
        let (_, step) = run(&c, &BriefState::default(), &[], "");
        let Step::Blocked { reply } = step else { panic!("{step:?}") };
        assert!(reply.contains("Attach your own clips"));
    }

    #[test]
    fn without_stock_or_moviebox_short_footage_repeats_and_the_note_says_so() {
        let mut c = ctx();
        c.user_footage_sec = 5.0;
        c.stock_available = false;
        c.moviebox_available = false;
        let (_, step) = run(&c, &BriefState::default(), &[], "");
        let Step::Ask { questions, .. } = &step else { panic!("{step:?}") };
        assert_eq!(questions[0].options.len(), 1);
        let (_, step) = run(&c, &BriefState::default(), &[], "just build it");
        let Step::Ready { brief } = step else { panic!("{step:?}") };
        assert!(brief.notes.iter().any(|n| n.contains("repeat")));
    }

    #[test]
    fn the_same_inputs_give_the_same_step() {
        let mut c = ctx();
        c.user_footage_sec = 5.0;
        c.dna = dna(20.0, 2, 0.7, true);
        assert_eq!(run(&c, &BriefState::default(), &[], "hello"), run(&c, &BriefState::default(), &[], "hello"));
    }

    #[test]
    fn message_helpers() {
        assert!(wants_just_build("OK just build it please"));
        assert!(!wants_just_build("build a plan first"));
        assert_eq!(quoted_text("say \u{201C}hello there\u{201D} and \"bye\""), vec!["hello there", "bye"]);
        assert_eq!(urls("a https://x.com/a, and (https://y.org/b)."), vec!["https://x.com/a", "https://y.org/b"]);
        assert_eq!(subject_query("use footage of old trains in snow, then cut"), Some("old trains in snow".into()));
        assert_eq!(subject_query("make it punchy"), None);
    }

    #[test]
    fn dna_facts_come_from_the_deconstructor_output() {
        let dna: EditDna = serde_json::from_str(include_str!("../dna/fixtures/slate30.dna.json")).unwrap();
        let f = DnaFacts::from_dna(&dna);
        assert!(f.duration_sec > 5.0 && f.slot_count >= 3);
        assert!(f.has_watermark, "the slate carries a watermark");
        assert!(f.text_layers >= 1 && f.text_coverage > 0.0 && f.text_coverage <= 1.0);
    }
}
