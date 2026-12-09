//! Originality guard.
//!
//! CutCraft recreates the edit DNA of a reference video (timing, effects, text style, music feel)
//! on the user's own footage. It must never reuse the reference footage or the reference
//! creator's branding. This module is the single place that rule is enforced.
//!
//! What the guard rejects:
//! - a source path that is the reference file (same path, same file through a symlink, or a copy
//!   with the same bytes under another name),
//! - a source URL that points at the reference video,
//! - rendered text (captions, titles, sequence name) that contains the reference creator's handle
//!   or watermark text,
//! - a timeline whose video tracks use the reference,
//! - rendered frames that look like the reference (`dna::runner::visual_check`, perceptual hash).
//!
//! What it allows: the reference's audio. The edit follows the reference's music and sound effects by
//! default, so audio paths and links pass. `allow_reference_audio(false)` restores the strict rule that
//! also refuses the reference as a soundtrack.
//!
//! Limit: the content check is byte level. A re-encoded copy of the reference is not detected
//! here. The fidelity loop compares rendered frames against the reference by perceptual hash.

use crate::models::TimelineIR;
use md5::{Digest, Md5};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const SAMPLE_BYTES: u64 = 64 * 1024;
/// Handles shorter than this are too likely to collide with ordinary words.
const MIN_BRANDING_LEN: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchReason {
    SamePath,
    SameFileContent,
    SameUrl,
}

impl std::fmt::Display for MatchReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            MatchReason::SamePath => "same file path",
            MatchReason::SameFileContent => "identical file content",
            MatchReason::SameUrl => "same URL",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OriginalityViolation {
    #[error(
        "No source clips were provided. CutCraft never reuses the reference footage, so attach your own clips, pick a MovieBox title, or choose stock footage."
    )]
    NoSourceClips,
    #[error("{role} '{path}' is the reference video ({reason}). Use your own footage instead.")]
    ReferenceMedia {
        role: String,
        path: String,
        reason: MatchReason,
    },
    #[error("{role} URL '{url}' points at the reference video ({reason}). Use your own footage instead.")]
    ReferenceUrl {
        role: String,
        url: String,
        reason: MatchReason,
    },
    #[error("{field} contains the reference creator's handle or watermark text '{needle}'. Remove it.")]
    ReferenceBranding { field: String, needle: String },
    #[error(
        "The rendered video '{path}' reuses the reference picture: {matched} of {sampled} sampled frames match it, even after re-encoding, scaling, mirroring or grading. Use your own footage."
    )]
    ReferencePixels { path: String, matched: usize, sampled: usize },
}

/// Cheap-to-compare identity of a file: size first, then a sampled digest, then a full digest.
#[derive(Debug, Clone)]
struct FileIdentity {
    path: PathBuf,
    size: u64,
}

impl FileIdentity {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        Some(Self {
            path: path.to_path_buf(),
            size: meta.len(),
        })
    }

    fn sampled_digest(&self) -> Option<String> {
        let mut file = File::open(&self.path).ok()?;
        let mut hasher = Md5::new();
        hasher.update(self.size.to_le_bytes());
        let mut buf = vec![0u8; SAMPLE_BYTES as usize];
        let windows: [u64; 3] = [
            0,
            self.size.saturating_sub(SAMPLE_BYTES) / 2,
            self.size.saturating_sub(SAMPLE_BYTES),
        ];
        for start in windows {
            file.seek(SeekFrom::Start(start)).ok()?;
            let want = SAMPLE_BYTES.min(self.size.saturating_sub(start)) as usize;
            file.read_exact(&mut buf[..want]).ok()?;
            hasher.update(&buf[..want]);
        }
        Some(hex(hasher.finalize().as_slice()))
    }

    fn full_digest(&self) -> Option<String> {
        let mut file = File::open(&self.path).ok()?;
        let mut hasher = Md5::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = file.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Some(hex(hasher.finalize().as_slice()))
    }

    /// True when both files hold the same bytes. Reads only when the sizes match, and reads the
    /// whole file only when the sampled digests also match.
    fn same_content(&self, other: &FileIdentity) -> bool {
        if self.size != other.size {
            return false;
        }
        match (self.sampled_digest(), other.sampled_digest()) {
            (Some(a), Some(b)) if a == b => {}
            _ => return false,
        }
        match (self.full_digest(), other.full_digest()) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Normalizes a media URL so the common ways of writing the same video compare equal.
/// Handles YouTube, Instagram and TikTok ids. Other URLs compare by host and path.
pub fn canonical_media_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let Ok(url) = url::Url::parse(trimmed) else {
        return trimmed.to_lowercase();
    };
    let host = url.host_str().unwrap_or("").to_lowercase();
    let host = host
        .trim_start_matches("www.")
        .trim_start_matches("m.")
        .to_string();
    let segments: Vec<&str> = url.path_segments().map(|s| s.filter(|p| !p.is_empty()).collect()).unwrap_or_default();

    let is_youtube = host == "youtube.com" || host == "music.youtube.com" || host == "youtube-nocookie.com";
    if is_youtube {
        if let Some((_, v)) = url.query_pairs().find(|(k, _)| k == "v") {
            return format!("youtube:{v}");
        }
        if let [kind, id, ..] = segments.as_slice() {
            if matches!(*kind, "shorts" | "embed" | "live" | "v") {
                return format!("youtube:{id}");
            }
        }
    }
    if host == "youtu.be" {
        if let Some(id) = segments.first() {
            return format!("youtube:{id}");
        }
    }
    if host == "instagram.com" {
        if let [kind, code, ..] = segments.as_slice() {
            if matches!(*kind, "reel" | "reels" | "p" | "tv") {
                return format!("instagram:{code}");
            }
        }
    }
    if host == "tiktok.com" {
        if let Some(pos) = segments.iter().position(|s| *s == "video") {
            if let Some(id) = segments.get(pos + 1) {
                return format!("tiktok:{id}");
            }
        }
    }
    format!("{host}/{}", segments.join("/")).to_lowercase()
}

fn normalize_branding(raw: &str) -> Option<String> {
    let cleaned = raw.trim().trim_start_matches('@').trim().to_lowercase();
    if cleaned.chars().count() < MIN_BRANDING_LEN {
        return None;
    }
    Some(cleaned)
}

fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A dot belongs to a handle only when a token character sits on both sides of it
/// ("editking.official"). A trailing dot is ordinary punctuation.
fn boundary_before(haystack: &str, start: usize) -> bool {
    let mut it = haystack[..start].chars().rev();
    match it.next() {
        None => true,
        Some('.') => it.next().is_none_or(|c| !is_token_char(c)),
        Some(c) => !is_token_char(c),
    }
}

fn boundary_after(haystack: &str, end: usize) -> bool {
    let mut it = haystack[end..].chars();
    match it.next() {
        None => true,
        Some('.') => it.next().is_none_or(|c| !is_token_char(c)),
        Some(c) => !is_token_char(c),
    }
}

/// True when `needle` appears in `haystack` as a whole token. "@creator" and "creator" both match
/// "by @creator!" but neither matches "creatorship".
fn contains_token(haystack: &str, needle: &str) -> bool {
    let mut from = 0;
    while let Some(rel) = haystack[from..].find(needle) {
        let start = from + rel;
        let end = start + needle.len();
        if boundary_before(haystack, start) && boundary_after(haystack, end) {
            return true;
        }
        from = start + haystack[start..].chars().next().map_or(1, |c| c.len_utf8());
        if from >= haystack.len() {
            break;
        }
    }
    false
}

#[derive(Debug, Clone, Default)]
pub struct OriginalityGuard {
    references: Vec<FileIdentity>,
    reference_urls: HashSet<String>,
    branding: Vec<String>,
    allow_reference_audio: bool,
}

impl OriginalityGuard {
    pub fn new() -> Self {
        Self { allow_reference_audio: true, ..Self::default() }
    }

    pub fn with_reference_path(mut self, path: impl AsRef<Path>) -> Self {
        let canon = canonical(path.as_ref());
        if let Some(identity) = FileIdentity::of(&canon) {
            self.references.push(identity);
        } else {
            // The file is gone or unreadable. Keep the path so an exact path match still trips.
            self.references.push(FileIdentity { path: canon, size: 0 });
        }
        self
    }

    pub fn with_reference_url(mut self, url: &str) -> Self {
        if !url.trim().is_empty() {
            self.reference_urls.insert(canonical_media_url(url));
        }
        self
    }

    /// Handles, channel names or watermark text of the reference creator.
    pub fn with_branding<I, S>(mut self, items: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for item in items {
            if let Some(n) = normalize_branding(item.as_ref()) {
                if !self.branding.contains(&n) {
                    self.branding.push(n);
                }
            }
        }
        self
    }

    /// Whether the reference's audio may be the soundtrack. True by default, because the edit follows the
    /// reference's music. Video use stays forbidden either way.
    pub fn allow_reference_audio(mut self, allow: bool) -> Self {
        self.allow_reference_audio = allow;
        self
    }

    pub fn is_armed(&self) -> bool {
        !self.references.is_empty() || !self.reference_urls.is_empty() || !self.branding.is_empty()
    }

    pub fn reference_paths(&self) -> Vec<String> {
        self.references
            .iter()
            .map(|r| r.path.to_string_lossy().to_string())
            .collect()
    }

    fn match_path(&self, path: &Path) -> Option<MatchReason> {
        if self.references.is_empty() {
            return None;
        }
        let canon = canonical(path);
        let candidate = FileIdentity::of(&canon);
        for reference in &self.references {
            if reference.path == canon {
                return Some(MatchReason::SamePath);
            }
            if let Some(c) = &candidate {
                if reference.size > 0 && reference.same_content(c) {
                    return Some(MatchReason::SameFileContent);
                }
            }
        }
        None
    }

    /// Rejects a local media path that is the reference.
    pub fn check_source_path(&self, role: &str, path: &Path) -> Result<(), OriginalityViolation> {
        match self.match_path(path) {
            Some(reason) => Err(OriginalityViolation::ReferenceMedia {
                role: role.to_string(),
                path: path.to_string_lossy().to_string(),
                reason,
            }),
            None => Ok(()),
        }
    }

    /// Same as `check_source_path` for a soundtrack. The reference audio passes only when the
    /// user opted in.
    pub fn check_audio_path(&self, role: &str, path: &Path) -> Result<(), OriginalityViolation> {
        if self.allow_reference_audio {
            return Ok(());
        }
        self.check_source_path(role, path)
    }

    /// Same as `check_source_url` for a soundtrack link.
    pub fn check_audio_url(&self, role: &str, url: &str) -> Result<(), OriginalityViolation> {
        if self.allow_reference_audio {
            return Ok(());
        }
        self.check_source_url(role, url)
    }

    /// Rejects a media URL that is the reference. Non-URLs (local paths) pass through.
    pub fn check_source_url(&self, role: &str, url: &str) -> Result<(), OriginalityViolation> {
        if self.reference_urls.is_empty() || !(url.starts_with("http://") || url.starts_with("https://")) {
            return Ok(());
        }
        if self.reference_urls.contains(&canonical_media_url(url)) {
            return Err(OriginalityViolation::ReferenceUrl {
                role: role.to_string(),
                url: url.to_string(),
                reason: MatchReason::SameUrl,
            });
        }
        Ok(())
    }

    /// Rejects rendered text that carries the reference creator's handle or watermark.
    pub fn check_text(&self, field: &str, text: &str) -> Result<(), OriginalityViolation> {
        if self.branding.is_empty() || text.trim().is_empty() {
            return Ok(());
        }
        let lower = text.to_lowercase();
        for needle in &self.branding {
            if contains_token(&lower, needle) {
                return Err(OriginalityViolation::ReferenceBranding {
                    field: field.to_string(),
                    needle: needle.clone(),
                });
            }
        }
        Ok(())
    }

    /// Final gate for a compiled timeline. Checks every asset, every clip on every track, the
    /// sequence name and the captions.
    pub fn check_timeline(&self, tl: &TimelineIR) -> Result<(), OriginalityViolation> {
        if !self.is_armed() {
            return Ok(());
        }
        self.check_text("sequence name", &tl.name)?;
        for cue in &tl.captions {
            self.check_text(&format!("caption #{}", cue.index), &cue.text)?;
        }
        // compiled (v2) edits keep their text layers and watermark in the effect spec
        if let Some(fx) = tl.metadata.get("fx") {
            if let Some(layers) = fx.get("text_layers").and_then(|v| v.as_array()) {
                for (i, l) in layers.iter().enumerate() {
                    self.check_text(&format!("text layer #{}", i + 1), l.get("text").and_then(|t| t.as_str()).unwrap_or(""))?;
                }
            }
            if let Some(t) = fx.get("brand").and_then(|b| b.get("text")).and_then(|t| t.as_str()) {
                self.check_text("watermark text", t)?;
            }
        }

        let used_on_video: HashSet<&str> = tl
            .video_tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .map(|c| c.asset_id.as_str())
            .collect();
        let used_on_audio: HashSet<&str> = tl
            .audio_tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .map(|c| c.asset_id.as_str())
            .collect();

        for asset in &tl.assets {
            let Some(reason) = self.match_path(Path::new(&asset.path)) else {
                continue;
            };
            let on_video = used_on_video.contains(asset.id.as_str());
            let audio_only_use =
                self.allow_reference_audio && used_on_audio.contains(asset.id.as_str()) && !on_video;
            if audio_only_use {
                continue;
            }
            let role = if on_video {
                format!("video clip '{}'", asset.name)
            } else {
                format!("timeline asset '{}'", asset.name)
            };
            return Err(OriginalityViolation::ReferenceMedia {
                role,
                path: asset.path.clone(),
                reason,
            });
        }
        Ok(())
    }

    /// Serializable form for the Python renderer, which repeats the path check as a last gate.
    pub fn to_spec(&self) -> serde_json::Value {
        serde_json::json!({
            "reference_paths": self.reference_paths(),
            "reference_sizes": self.references.iter().map(|r| r.size).collect::<Vec<_>>(),
            "branding": self.branding,
            "allow_reference_audio": self.allow_reference_audio,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::models::{ClipItem, MediaAsset, MediaType, Track};
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// Fresh scratch directory under the system temp dir. Removed by the caller when done.
    pub(crate) fn scratch_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "cutcraft-orig-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_bytes(path: &Path, len: usize, seed: u8) {
        let data: Vec<u8> = (0..len).map(|i| ((i as u64 * 31 + seed as u64) % 251) as u8).collect();
        std::fs::write(path, data).unwrap();
    }

    fn asset(id: &str, path: &Path) -> MediaAsset {
        MediaAsset {
            id: id.to_string(),
            name: path.file_name().unwrap().to_string_lossy().to_string(),
            path: path.to_string_lossy().to_string(),
            media_type: MediaType::Video,
            duration_sec: 10.0,
            fps: 30.0,
            width: 1080,
            height: 1920,
            has_audio: true,
            sample_rate: 48000,
            audio_channels: 2,
        }
    }

    fn clip(id: &str, asset_id: &str) -> ClipItem {
        ClipItem {
            id: id.to_string(),
            name: id.to_string(),
            asset_id: asset_id.to_string(),
            start_sec: 0.0,
            end_sec: 1.0,
            source_in_sec: 0.0,
            source_out_sec: 1.0,
            speed: 1.0,
            motion: None,
            opacity: None,
            volume_db: None,
            label: None,
            notes: None,
            linked_clip_id: None,
        }
    }

    fn timeline(assets: Vec<MediaAsset>, v: Vec<ClipItem>, a: Vec<ClipItem>) -> TimelineIR {
        TimelineIR {
            id: "t".into(),
            name: "Test_Sequence".into(),
            width: 1080,
            height: 1920,
            fps: 30.0,
            ntsc: false,
            sample_rate: 48000,
            duration_sec: 1.0,
            assets,
            video_tracks: vec![Track { index: 1, name: "V1".into(), clips: v, transitions: vec![] }],
            audio_tracks: if a.is_empty() {
                vec![]
            } else {
                vec![Track { index: 1, name: "A1".into(), clips: a, transitions: vec![] }]
            },
            captions: vec![],
            markers: vec![],
            metadata: Default::default(),
        }
    }

    #[test]
    fn rejects_the_reference_path_and_a_symlink_to_it() {
        let dir = scratch_dir("path");
        let reference = dir.join("ref.mp4");
        write_bytes(&reference, 4096, 1);
        let guard = OriginalityGuard::new().with_reference_path(&reference);

        let err = guard.check_source_path("source clip 1", &reference).unwrap_err();
        assert!(matches!(err, OriginalityViolation::ReferenceMedia { reason: MatchReason::SamePath, .. }));

        let dotted = dir.join(".").join("ref.mp4");
        assert!(guard.check_source_path("source clip 1", &dotted).is_err());

        #[cfg(unix)]
        {
            let link = dir.join("link.mp4");
            std::os::unix::fs::symlink(&reference, &link).unwrap();
            assert!(guard.check_source_path("source clip 1", &link).is_err());
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rejects_a_renamed_copy_but_not_a_different_file_of_the_same_size() {
        let dir = scratch_dir("content");
        let reference = dir.join("ref.mp4");
        write_bytes(&reference, 400_000, 7);
        let copy = dir.join("my_clip.mp4");
        std::fs::copy(&reference, &copy).unwrap();

        let other = dir.join("other.mp4");
        write_bytes(&other, 400_000, 99);

        // Same size, same head, middle and tail samples, different bytes elsewhere.
        let sneaky = dir.join("sneaky.mp4");
        let mut bytes = std::fs::read(&reference).unwrap();
        bytes[SAMPLE_BYTES as usize + 10] ^= 0xFF;
        std::fs::write(&sneaky, bytes).unwrap();

        let guard = OriginalityGuard::new().with_reference_path(&reference);
        let err = guard.check_source_path("source clip 2", &copy).unwrap_err();
        assert!(matches!(err, OriginalityViolation::ReferenceMedia { reason: MatchReason::SameFileContent, .. }));
        assert!(guard.check_source_path("source clip 3", &other).is_ok());
        assert!(guard.check_source_path("source clip 4", &sneaky).is_ok(), "full digest must separate near copies");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn small_files_are_compared_in_full() {
        let dir = scratch_dir("small");
        let reference = dir.join("ref.bin");
        std::fs::write(&reference, b"abc").unwrap();
        let twin = dir.join("twin.bin");
        std::fs::write(&twin, b"abc").unwrap();
        let other = dir.join("other.bin");
        std::fs::write(&other, b"abd").unwrap();
        let guard = OriginalityGuard::new().with_reference_path(&reference);
        assert!(guard.check_source_path("clip", &twin).is_err());
        assert!(guard.check_source_path("clip", &other).is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn urls_compare_by_video_id_across_spellings() {
        let guard = OriginalityGuard::new()
            .with_reference_url("https://www.youtube.com/shorts/AbC123xyz")
            .with_reference_url("https://www.instagram.com/reel/CxYz_12/?igsh=abc");
        assert!(guard.check_source_url("clip", "https://youtu.be/AbC123xyz?t=3").is_err());
        assert!(guard.check_source_url("clip", "https://www.youtube.com/watch?v=AbC123xyz&feature=share").is_err());
        assert!(guard.check_source_url("clip", "https://instagram.com/reel/CxYz_12").is_err());
        assert!(guard.check_source_url("clip", "https://www.youtube.com/watch?v=OtherId0001").is_ok());
        assert!(guard.check_source_url("clip", "/Users/me/clip.mp4").is_ok());
        assert_eq!(
            canonical_media_url("https://www.tiktok.com/@someone/video/7312345678901234567?lang=en"),
            "tiktok:7312345678901234567"
        );
    }

    #[test]
    fn a_compiled_edit_cannot_carry_the_creators_handle_in_a_text_layer_or_the_watermark() {
        let guard = OriginalityGuard::new().with_branding(["@EditKing"]);
        let mut tl = timeline(vec![], vec![], vec![]);
        tl.metadata.insert("fx".into(), serde_json::json!({"text_layers": [{"text": "Never again"}], "brand": {"text": "@maya"}}));
        assert!(guard.check_timeline(&tl).is_ok());
        tl.metadata.insert("fx".into(), serde_json::json!({"text_layers": [{"text": "by @editking"}]}));
        assert!(guard.check_timeline(&tl).is_err());
        tl.metadata.insert("fx".into(), serde_json::json!({"brand": {"text": "@EditKing"}}));
        assert!(guard.check_timeline(&tl).is_err());
    }

    #[test]
    fn branding_matches_whole_tokens_only() {
        let guard = OriginalityGuard::new().with_branding(["@EditKing", "ab", "  "]);
        assert!(guard.check_text("caption", "follow @editking for more").is_err());
        assert!(guard.check_text("caption", "EDITKING").is_err());
        assert!(guard.check_text("caption", "made by editking.").is_err());
        assert!(guard.check_text("caption", "the editkingdom falls").is_ok());
        assert!(guard.check_text("caption", "nothing to see").is_ok());
        // Two-letter handles are dropped so ordinary words are never flagged.
        assert!(guard.check_text("caption", "ab").is_ok());
    }

    #[test]
    fn timeline_with_the_reference_on_video_is_rejected() {
        let dir = scratch_dir("tl");
        let reference = dir.join("ref.mp4");
        write_bytes(&reference, 2048, 3);
        let mine = dir.join("mine.mp4");
        write_bytes(&mine, 2048, 4);
        let guard = OriginalityGuard::new().with_reference_path(&reference);

        let good = timeline(vec![asset("a1", &mine)], vec![clip("c1", "a1")], vec![]);
        assert!(guard.check_timeline(&good).is_ok());

        let bad = timeline(
            vec![asset("a1", &mine), asset("asset-ref-0", &reference)],
            vec![clip("c1", "a1"), clip("c2", "asset-ref-0")],
            vec![],
        );
        assert!(guard.check_timeline(&bad).is_err());

        // An unused reference asset still counts. The old compiler always listed one.
        let unused = timeline(
            vec![asset("a1", &mine), asset("asset-ref-0", &reference)],
            vec![clip("c1", "a1")],
            vec![],
        );
        assert!(guard.check_timeline(&unused).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reference_audio_is_allowed_by_default_and_never_covers_video() {
        let dir = scratch_dir("audio");
        let reference = dir.join("ref.mp4");
        write_bytes(&reference, 2048, 5);
        let mine = dir.join("mine.mp4");
        write_bytes(&mine, 2048, 6);

        let audio_only = timeline(
            vec![asset("a1", &mine), asset("ref-audio", &reference)],
            vec![clip("c1", "a1")],
            vec![clip("m1", "ref-audio")],
        );
        let strict = OriginalityGuard::new().with_reference_path(&reference).allow_reference_audio(false);
        assert!(strict.check_timeline(&audio_only).is_err());

        let opted_in = OriginalityGuard::new().with_reference_path(&reference);
        assert!(opted_in.check_timeline(&audio_only).is_ok());

        let also_on_video = timeline(
            vec![asset("a1", &mine), asset("ref-audio", &reference)],
            vec![clip("c1", "a1"), clip("c2", "ref-audio")],
            vec![clip("m1", "ref-audio")],
        );
        assert!(opted_in.check_timeline(&also_on_video).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn captions_and_sequence_name_are_scanned_for_branding() {
        let dir = scratch_dir("brand");
        let mine = dir.join("mine.mp4");
        write_bytes(&mine, 1024, 8);
        let guard = OriginalityGuard::new().with_branding(["@rival_edits"]);
        let mut tl = timeline(vec![asset("a1", &mine)], vec![clip("c1", "a1")], vec![]);
        assert!(guard.check_timeline(&tl).is_ok());
        tl.captions.push(crate::models::CaptionCue {
            index: 1,
            start_sec: 0.0,
            end_sec: 1.0,
            text: "credit @Rival_Edits".into(),
            style: None,
        });
        assert!(matches!(
            guard.check_timeline(&tl),
            Err(OriginalityViolation::ReferenceBranding { .. })
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn soundtrack_checks_follow_the_audio_setting() {
        let dir = scratch_dir("soundtrack");
        let reference = dir.join("ref.mp4");
        write_bytes(&reference, 1024, 9);
        let url = "https://www.youtube.com/watch?v=RefTrack001";
        let default = OriginalityGuard::new().with_reference_path(&reference).with_reference_url(url);
        assert!(default.check_audio_path("music", &reference).is_ok());
        assert!(default.check_audio_url("music", url).is_ok());
        let strict = default.clone().allow_reference_audio(false);
        assert!(strict.check_audio_path("music", &reference).is_err());
        assert!(strict.check_audio_url("music", url).is_err());
        let opted_in = default;
        // The soundtrack rule does not loosen footage checks.
        assert!(opted_in.check_source_path("source clip 1", &reference).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_unarmed_guard_allows_everything() {
        let guard = OriginalityGuard::new();
        assert!(!guard.is_armed());
        assert!(guard.check_source_path("clip", Path::new("/does/not/exist.mp4")).is_ok());
        assert!(guard.check_text("caption", "@anyone").is_ok());
    }
}
