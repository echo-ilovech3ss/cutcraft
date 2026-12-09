//! Footage for the edit, from the user's library, MovieBox or stock sites, behind one interface.
//!
//! `ClipSourcer` builds the pool that casting draws from. The rules, from the source-clips skill:
//!
//! - The user's own footage comes first. Another source is used only when the user chose it, or when the pool
//!   is too small. The fallback reaches for licensed stock only. MovieBox is never added on its own, because
//!   its titles are other people's films.
//! - The originality guard checks every candidate. A candidate that is the reference is dropped and reported.
//! - The report says how many clips each source gave and how many the pool is short. It does not claim variety
//!   that is not there.
//! - Each source's license goes into the export notes.

pub mod moviebox;
pub mod stock;
pub mod user;

use crate::pipeline::originality::OriginalityGuard;
use anyhow::Result;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    UserLibrary,
    MovieBox,
    Pexels,
    Pixabay,
}

impl SourceKind {
    pub fn label(self) -> &'static str {
        match self {
            SourceKind::UserLibrary => "your library",
            SourceKind::MovieBox => "MovieBox",
            SourceKind::Pexels => "Pexels",
            SourceKind::Pixabay => "Pixabay",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SourceKind::UserLibrary => "user_library",
            SourceKind::MovieBox => "moviebox",
            SourceKind::Pexels => "pexels",
            SourceKind::Pixabay => "pixabay",
        }
    }

    /// Stock sources carry a license that allows reuse. The automatic fallback uses only these.
    pub fn is_licensed_stock(self) -> bool {
        matches!(self, SourceKind::Pexels | SourceKind::Pixabay)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct License {
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
    /// Credit line, when the creator asked for one.
    #[serde(default)]
    pub credit: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// A clip a source can supply. It becomes a file once `fetch` has run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipRef {
    /// Stable across runs: `<source key>:<native id>`.
    pub id: String,
    pub kind: SourceKind,
    pub title: String,
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub local_path: Option<String>,
    #[serde(default)]
    pub remote_url: Option<String>,
    #[serde(default)]
    pub page_url: Option<String>,
    #[serde(default)]
    pub thumb_url: Option<String>,
    #[serde(default)]
    pub license: Option<License>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceQuery {
    /// What the clips should show. `None` takes whatever the source has.
    pub text: Option<String>,
    pub vertical: bool,
    pub min_duration_sec: f64,
    pub limit: usize,
}

impl Default for SourceQuery {
    fn default() -> Self {
        Self { text: None, vertical: true, min_duration_sec: 1.0, limit: 20 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Availability {
    Ready,
    /// Why the source cannot be used now, in words the user can act on.
    Unavailable(String),
}

pub trait ClipSource: Send + Sync {
    fn kind(&self) -> SourceKind;
    fn availability(&self) -> Availability;
    fn search<'a>(&'a self, query: &'a SourceQuery) -> BoxFuture<'a, Result<Vec<ClipRef>>>;
    /// Makes the clip a local file in `dest_dir` (or returns the file it already is).
    fn fetch<'a>(&'a self, clip: &'a ClipRef, dest_dir: &'a Path) -> BoxFuture<'a, Result<PathBuf>>;
}

#[derive(Debug, Clone)]
pub struct SourcingPlan {
    /// Sources the user asked for. The user's own footage is always included.
    pub chosen: Vec<SourceKind>,
    pub query: SourceQuery,
    /// Clips the reference needs, so the pool is judged too small below this.
    pub needed_clips: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceReport {
    pub kind: SourceKind,
    pub found: usize,
    pub used: usize,
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Pool {
    pub clips: Vec<ClipRef>,
    pub reports: Vec<SourceReport>,
    /// One line per license in use, for the export notes.
    pub license_notes: Vec<String>,
    /// Candidates the originality guard dropped, with the reason.
    pub rejected: Vec<String>,
    /// How many clips the pool is short of what the reference needs. 0 when it is enough.
    pub shortfall: usize,
}

impl Pool {
    /// One sentence for the reply: the size and where it came from.
    pub fn summary(&self) -> String {
        let parts: Vec<String> = self.reports.iter().filter(|r| r.used > 0).map(|r| format!("{} from {}", r.used, r.kind.label())).collect();
        if self.clips.is_empty() {
            return "The pool is empty.".into();
        }
        let mut s = format!("{} clips ({}).", self.clips.len(), parts.join(", "));
        if self.shortfall > 0 {
            s.push_str(&format!(" That is {} short of what the reference needs.", self.shortfall));
        }
        s
    }
}

pub struct ClipSourcer {
    sources: Vec<Box<dyn ClipSource>>,
}

impl ClipSourcer {
    pub fn new(sources: Vec<Box<dyn ClipSource>>) -> Self {
        Self { sources }
    }

    pub async fn gather(&self, plan: &SourcingPlan, guard: &OriginalityGuard) -> Pool {
        let mut pool = Pool::default();
        let mut seen: HashSet<String> = HashSet::new();

        // 1. the user's own footage, then the sources the user chose, in the order the user listed them
        let mut order: Vec<SourceKind> = vec![SourceKind::UserLibrary];
        for k in &plan.chosen {
            if !order.contains(k) {
                order.push(*k);
            }
        }
        for kind in &order {
            self.take(*kind, plan, guard, &mut pool, &mut seen).await;
        }

        // 2. the pool is too small: licensed stock that the user did not choose, nothing else
        if pool.clips.len() < plan.needed_clips {
            for src in &self.sources {
                let kind = src.kind();
                if kind.is_licensed_stock() && !order.contains(&kind) {
                    self.take(kind, plan, guard, &mut pool, &mut seen).await;
                    if pool.clips.len() >= plan.needed_clips {
                        break;
                    }
                }
            }
        }

        pool.shortfall = plan.needed_clips.saturating_sub(pool.clips.len());
        pool.license_notes = license_notes(&pool.clips);
        pool
    }

    /// Makes the pool's clips local files in `dest_dir`. A clip that is already a file is returned as it is.
    /// A clip that fails to download is left out and named in the second value.
    pub async fn fetch_pool(&self, pool: &Pool, dest_dir: &Path) -> (Vec<PathBuf>, Vec<String>) {
        let mut files: Vec<PathBuf> = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        for clip in &pool.clips {
            if let Some(p) = &clip.local_path {
                files.push(PathBuf::from(p));
                continue;
            }
            let Some(src) = self.sources.iter().find(|s| s.kind() == clip.kind) else {
                failed.push(format!("{}: source not set up", clip.title));
                continue;
            };
            match src.fetch(clip, dest_dir).await {
                Ok(p) => files.push(p),
                Err(e) => failed.push(format!("{}: {e:#}", clip.title)),
            }
        }
        (files, failed)
    }

    async fn take(&self, kind: SourceKind, plan: &SourcingPlan, guard: &OriginalityGuard, pool: &mut Pool, seen: &mut HashSet<String>) {
        let Some(src) = self.sources.iter().find(|s| s.kind() == kind) else {
            if kind != SourceKind::UserLibrary {
                pool.reports.push(SourceReport { kind, found: 0, used: 0, status: "this source is not set up".into() });
            }
            return;
        };
        if let Availability::Unavailable(why) = src.availability() {
            pool.reports.push(SourceReport { kind, found: 0, used: 0, status: why });
            return;
        }
        let found = match src.search(&plan.query).await {
            Ok(v) => v,
            Err(e) => {
                pool.reports.push(SourceReport { kind, found: 0, used: 0, status: format!("search failed: {e:#}") });
                return;
            }
        };
        let total = found.len();
        let mut used = 0usize;
        for clip in found {
            if let Some(p) = &clip.local_path {
                if let Err(v) = guard.check_source_path(&format!("clip '{}'", clip.title), Path::new(p)) {
                    pool.rejected.push(v.to_string());
                    continue;
                }
            }
            if let Some(u) = &clip.remote_url {
                if let Err(v) = guard.check_source_url(&format!("clip '{}'", clip.title), u) {
                    pool.rejected.push(v.to_string());
                    continue;
                }
            }
            if clip.duration_sec > 0.0 && clip.duration_sec < plan.query.min_duration_sec {
                continue;
            }
            if !seen.insert(clip.id.clone()) {
                continue;
            }
            pool.clips.push(clip);
            used += 1;
        }
        pool.reports.push(SourceReport { kind, found: total, used, status: if used == 0 && total > 0 { "nothing usable".into() } else { "ok".into() } });
    }
}

fn license_notes(clips: &[ClipRef]) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();
    let mut kinds: Vec<SourceKind> = Vec::new();
    for c in clips {
        if !kinds.contains(&c.kind) {
            kinds.push(c.kind);
        }
    }
    for k in kinds {
        let sample = clips.iter().find(|c| c.kind == k);
        let line = match (k, sample.and_then(|c| c.license.as_ref())) {
            (SourceKind::UserLibrary, _) => continue,
            (_, Some(l)) => {
                let mut s = format!("{}: {}", k.label(), l.name);
                if let Some(u) = &l.url {
                    s.push_str(&format!(" ({u})"));
                }
                if let Some(n) = &l.note {
                    s.push_str(&format!(". {n}"));
                }
                s
            }
            (SourceKind::MovieBox, None) => "MovieBox: footage from films and shows. You are responsible for the rights to publish it.".to_string(),
            (_, None) => format!("{}: check the license before publishing.", k.label()),
        };
        notes.push(line);
    }
    let credits: Vec<String> = clips.iter().filter_map(|c| c.license.as_ref().and_then(|l| l.credit.clone())).collect();
    if !credits.is_empty() {
        notes.push(format!("Credits: {}", credits.join("; ")));
    }
    notes
}

/// The sources a normal run has: the user's footage, the two stock sites (each unavailable without its key) and
/// MovieBox when a backend is given.
pub fn default_sourcer(user: user::UserLibrarySource, moviebox: Option<Box<dyn moviebox::MovieBoxBackend>>) -> ClipSourcer {
    let mut v: Vec<Box<dyn ClipSource>> = vec![Box::new(user)];
    if let Some(b) = moviebox {
        v.push(Box::new(moviebox::MovieBoxSource::new(b)));
    }
    v.push(Box::new(stock::StockSource::from_env(stock::Provider::Pexels)));
    v.push(Box::new(stock::StockSource::from_env(stock::Provider::Pixabay)));
    ClipSourcer::new(v)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// A source that returns a fixed list, for tests.
    pub struct Fixed {
        pub kind: SourceKind,
        pub clips: Vec<ClipRef>,
        pub availability: Availability,
        pub fail: bool,
    }

    impl ClipSource for Fixed {
        fn kind(&self) -> SourceKind {
            self.kind
        }
        fn availability(&self) -> Availability {
            self.availability.clone()
        }
        fn search<'a>(&'a self, _q: &'a SourceQuery) -> BoxFuture<'a, Result<Vec<ClipRef>>> {
            let (clips, fail) = (self.clips.clone(), self.fail);
            Box::pin(async move { if fail { anyhow::bail!("offline") } else { Ok(clips) } })
        }
        fn fetch<'a>(&'a self, clip: &'a ClipRef, _d: &'a Path) -> BoxFuture<'a, Result<PathBuf>> {
            let p = clip.local_path.clone();
            Box::pin(async move { p.map(PathBuf::from).ok_or_else(|| anyhow::anyhow!("no file")) })
        }
    }

    pub fn clip(kind: SourceKind, id: &str, dur: f64) -> ClipRef {
        ClipRef {
            id: format!("{}:{}", kind.key(), id),
            kind,
            title: id.into(),
            duration_sec: dur,
            width: 1080,
            height: 1920,
            local_path: None,
            remote_url: None,
            page_url: None,
            thumb_url: None,
            license: None,
        }
    }

    pub fn fixed(kind: SourceKind, clips: Vec<ClipRef>) -> Box<dyn ClipSource> {
        Box::new(Fixed { kind, clips, availability: Availability::Ready, fail: false })
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn plan(chosen: Vec<SourceKind>, needed: usize) -> SourcingPlan {
        SourcingPlan { chosen, query: SourceQuery::default(), needed_clips: needed }
    }

    #[tokio::test]
    async fn fetch_pool_returns_local_files_and_names_the_clips_that_failed() {
        let mut have = clip(SourceKind::UserLibrary, "a", 5.0);
        have.local_path = Some("/tmp/a.mp4".into());
        let missing = clip(SourceKind::Pexels, "gone", 5.0);
        let s = ClipSourcer::new(vec![fixed(SourceKind::UserLibrary, vec![have.clone()]), fixed(SourceKind::Pexels, vec![missing.clone()])]);
        let pool = Pool { clips: vec![have, missing], ..Default::default() };
        let (files, failed) = s.fetch_pool(&pool, Path::new("/tmp/out")).await;
        assert_eq!(files, vec![PathBuf::from("/tmp/a.mp4")]);
        assert_eq!(failed.len(), 1);
        assert!(failed[0].starts_with("gone"), "the failure names the clip: {failed:?}");
    }

    #[tokio::test]
    async fn fetch_pool_reports_a_source_that_is_not_set_up() {
        let s = ClipSourcer::new(vec![]);
        let pool = Pool { clips: vec![clip(SourceKind::MovieBox, "m", 5.0)], ..Default::default() };
        let (files, failed) = s.fetch_pool(&pool, Path::new("/tmp/out")).await;
        assert!(files.is_empty());
        assert!(failed[0].contains("not set up"));
    }

    #[tokio::test]
    async fn the_users_own_footage_comes_first_and_alone_when_it_is_enough() {
        let s = ClipSourcer::new(vec![
            fixed(SourceKind::UserLibrary, vec![clip(SourceKind::UserLibrary, "a", 5.0), clip(SourceKind::UserLibrary, "b", 5.0)]),
            fixed(SourceKind::Pexels, vec![clip(SourceKind::Pexels, "s1", 5.0)]),
        ]);
        let pool = s.gather(&plan(vec![], 2), &OriginalityGuard::new()).await;
        assert_eq!(pool.clips.len(), 2);
        assert!(pool.clips.iter().all(|c| c.kind == SourceKind::UserLibrary));
        assert_eq!(pool.shortfall, 0);
        assert!(pool.reports.iter().all(|r| r.kind != SourceKind::Pexels), "stock was not needed");
    }

    #[tokio::test]
    async fn a_source_the_user_chose_is_added_even_when_the_pool_is_big_enough() {
        let s = ClipSourcer::new(vec![
            fixed(SourceKind::UserLibrary, vec![clip(SourceKind::UserLibrary, "a", 5.0), clip(SourceKind::UserLibrary, "b", 5.0)]),
            fixed(SourceKind::MovieBox, vec![clip(SourceKind::MovieBox, "m", 8.0)]),
        ]);
        let pool = s.gather(&plan(vec![SourceKind::MovieBox], 1), &OriginalityGuard::new()).await;
        assert_eq!(pool.clips.len(), 3);
        assert!(pool.summary().contains("1 from MovieBox"));
    }

    #[tokio::test]
    async fn a_small_pool_reaches_for_licensed_stock_but_never_moviebox() {
        let s = ClipSourcer::new(vec![
            fixed(SourceKind::UserLibrary, vec![clip(SourceKind::UserLibrary, "a", 5.0)]),
            fixed(SourceKind::MovieBox, vec![clip(SourceKind::MovieBox, "m", 8.0)]),
            fixed(SourceKind::Pexels, vec![clip(SourceKind::Pexels, "s1", 5.0), clip(SourceKind::Pexels, "s2", 5.0)]),
        ]);
        let pool = s.gather(&plan(vec![], 3), &OriginalityGuard::new()).await;
        assert_eq!(pool.clips.len(), 3);
        assert!(pool.clips.iter().any(|c| c.kind == SourceKind::Pexels));
        assert!(pool.clips.iter().all(|c| c.kind != SourceKind::MovieBox));
    }

    #[tokio::test]
    async fn a_shortfall_is_reported_not_hidden() {
        let s = ClipSourcer::new(vec![fixed(SourceKind::UserLibrary, vec![clip(SourceKind::UserLibrary, "a", 5.0)])]);
        let pool = s.gather(&plan(vec![], 5), &OriginalityGuard::new()).await;
        assert_eq!(pool.shortfall, 4);
        assert!(pool.summary().contains("4 short"));
    }

    #[tokio::test]
    async fn an_unavailable_or_failing_source_is_reported_with_its_reason() {
        let s = ClipSourcer::new(vec![
            fixed(SourceKind::UserLibrary, vec![clip(SourceKind::UserLibrary, "a", 5.0)]),
            Box::new(Fixed { kind: SourceKind::Pexels, clips: vec![], availability: Availability::Unavailable("set PEXELS_API_KEY".into()), fail: false }),
            Box::new(Fixed { kind: SourceKind::Pixabay, clips: vec![], availability: Availability::Ready, fail: true }),
        ]);
        let pool = s.gather(&plan(vec![SourceKind::Pexels, SourceKind::Pixabay], 1), &OriginalityGuard::new()).await;
        let pexels = pool.reports.iter().find(|r| r.kind == SourceKind::Pexels).unwrap();
        assert_eq!(pexels.status, "set PEXELS_API_KEY");
        let pixabay = pool.reports.iter().find(|r| r.kind == SourceKind::Pixabay).unwrap();
        assert!(pixabay.status.starts_with("search failed"));
        assert_eq!(pool.clips.len(), 1);
    }

    #[tokio::test]
    async fn duplicates_and_too_short_clips_are_dropped() {
        let s = ClipSourcer::new(vec![fixed(
            SourceKind::UserLibrary,
            vec![clip(SourceKind::UserLibrary, "a", 5.0), clip(SourceKind::UserLibrary, "a", 5.0), clip(SourceKind::UserLibrary, "tiny", 0.4)],
        )]);
        let pool = s.gather(&plan(vec![], 1), &OriginalityGuard::new()).await;
        assert_eq!(pool.clips.len(), 1);
    }

    #[tokio::test]
    async fn a_candidate_that_is_the_reference_is_dropped_and_reported() {
        let dir = std::env::temp_dir().join(format!("cutcraft-sourcing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reference = dir.join("ref.mp4");
        std::fs::write(&reference, vec![7u8; 4096]).unwrap();
        let mine = dir.join("mine.mp4");
        std::fs::write(&mine, vec![9u8; 4096]).unwrap();
        let mut bad = clip(SourceKind::UserLibrary, "ref", 5.0);
        bad.local_path = Some(reference.to_string_lossy().to_string());
        let mut good = clip(SourceKind::UserLibrary, "mine", 5.0);
        good.local_path = Some(mine.to_string_lossy().to_string());
        let mut hit_url = clip(SourceKind::Pexels, "link", 5.0);
        hit_url.remote_url = Some("https://www.youtube.com/watch?v=RefVideo001".into());
        let s = ClipSourcer::new(vec![fixed(SourceKind::UserLibrary, vec![bad, good]), fixed(SourceKind::Pexels, vec![hit_url])]);
        let guard = OriginalityGuard::new().with_reference_path(&reference).with_reference_url("https://www.youtube.com/watch?v=RefVideo001");
        let pool = s.gather(&plan(vec![SourceKind::Pexels], 1), &guard).await;
        assert_eq!(pool.clips.len(), 1);
        assert_eq!(pool.clips[0].title, "mine");
        assert_eq!(pool.rejected.len(), 2, "{:?}", pool.rejected);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn licenses_and_credits_go_into_the_notes() {
        let mut c = clip(SourceKind::Pexels, "s1", 5.0);
        c.license = Some(License { name: "Pexels License".into(), url: Some("https://www.pexels.com/license/".into()), credit: Some("Video by Ana on Pexels".into()), note: None });
        let s = ClipSourcer::new(vec![
            fixed(SourceKind::UserLibrary, vec![clip(SourceKind::UserLibrary, "a", 5.0)]),
            fixed(SourceKind::Pexels, vec![c]),
            fixed(SourceKind::MovieBox, vec![clip(SourceKind::MovieBox, "m", 5.0)]),
        ]);
        let pool = s.gather(&plan(vec![SourceKind::Pexels, SourceKind::MovieBox], 1), &OriginalityGuard::new()).await;
        let notes = pool.license_notes.join("\n");
        assert!(notes.contains("Pexels: Pexels License"));
        assert!(notes.contains("Credits: Video by Ana on Pexels"));
        assert!(notes.contains("MovieBox: footage from films"));
        assert!(!notes.contains("your library"), "the user's own footage needs no license line");
    }
}
