//! The user's own footage: the library (downloads and ingests) and the files attached to the request.

use super::{Availability, ClipRef, ClipSource, SourceKind, SourceQuery};
use crate::library::{LibraryItem, LibraryStatus};
use crate::models::VideoProbe;
use anyhow::Result;
use futures_util::future::BoxFuture;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct UserLibrarySource {
    clips: Vec<ClipRef>,
}

impl UserLibrarySource {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ready library items that have a file. A MovieBox highlight the user already ingested is theirs to use.
    pub fn with_library(mut self, items: &[LibraryItem]) -> Self {
        for it in items {
            if it.status != LibraryStatus::Ready {
                continue;
            }
            let Some(path) = &it.path else { continue };
            let (w, h, dur) = match &it.probe {
                Some(p) => (p.width, p.height, p.duration_sec),
                None => (0, 0, it.duration_sec.unwrap_or(0.0)),
            };
            self.push(ClipRef {
                id: format!("user_library:{}", it.id),
                kind: SourceKind::UserLibrary,
                title: it.title.clone(),
                duration_sec: dur,
                width: w,
                height: h,
                local_path: Some(path.clone()),
                remote_url: None,
                page_url: None,
                thumb_url: None,
                license: None,
            });
        }
        self
    }

    /// Files attached to the request. Still images have no duration and are not clips.
    pub fn with_probes(mut self, probes: &[VideoProbe]) -> Self {
        for p in probes {
            if p.duration_sec <= 0.0 {
                continue;
            }
            self.push(ClipRef {
                id: format!("user_library:file:{}", p.path),
                kind: SourceKind::UserLibrary,
                title: p.filename.clone(),
                duration_sec: p.duration_sec,
                width: p.width,
                height: p.height,
                local_path: Some(p.path.clone()),
                remote_url: None,
                page_url: None,
                thumb_url: None,
                license: None,
            });
        }
        self
    }

    fn push(&mut self, c: ClipRef) {
        if !self.clips.iter().any(|e| e.id == c.id || e.local_path == c.local_path) {
            self.clips.push(c);
        }
    }
}

impl ClipSource for UserLibrarySource {
    fn kind(&self) -> SourceKind {
        SourceKind::UserLibrary
    }

    fn availability(&self) -> Availability {
        if self.clips.is_empty() { Availability::Unavailable("no clips in your library or attached".into()) } else { Availability::Ready }
    }

    fn search<'a>(&'a self, query: &'a SourceQuery) -> BoxFuture<'a, Result<Vec<ClipRef>>> {
        // The user's own footage is returned whole. The query text is for stock, where it picks what to look up.
        let out: Vec<ClipRef> = self.clips.iter().filter(|c| c.duration_sec >= query.min_duration_sec).cloned().collect();
        Box::pin(async move { Ok(out) })
    }

    fn fetch<'a>(&'a self, clip: &'a ClipRef, _dest: &'a Path) -> BoxFuture<'a, Result<PathBuf>> {
        let p = clip.local_path.clone();
        Box::pin(async move { p.map(PathBuf::from).ok_or_else(|| anyhow::anyhow!("'{}' has no file", clip.title)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn item(id: &str, status: LibraryStatus, path: Option<&str>, dur: f64) -> LibraryItem {
        LibraryItem {
            id: id.into(),
            title: format!("clip {id}"),
            source: "url".into(),
            provider: None,
            season: None,
            episode: None,
            cover_url: None,
            status,
            progress_pct: 100.0,
            path: path.map(String::from),
            subtitle_path: None,
            thumb_path: None,
            probe: Some(VideoProbe { path: path.unwrap_or("").into(), filename: "f.mp4".into(), width: 1080, height: 1920, fps: 30.0, duration_sec: dur, has_audio: true, sample_rate: 48000, audio_channels: 2, codec: "h264".into() }),
            error: None,
            start_sec: None,
            duration_sec: None,
            created_at: Utc::now(),
        }
    }

    fn probe(path: &str, dur: f64) -> VideoProbe {
        VideoProbe { path: path.into(), filename: path.rsplit('/').next().unwrap().into(), width: 1080, height: 1920, fps: 30.0, duration_sec: dur, has_audio: false, sample_rate: 0, audio_channels: 0, codec: "h264".into() }
    }

    #[tokio::test]
    async fn only_ready_library_items_with_a_file_are_offered() {
        let items = vec![
            item("a", LibraryStatus::Ready, Some("/lib/a.mp4"), 12.0),
            item("b", LibraryStatus::Downloading, Some("/lib/b.mp4"), 12.0),
            item("c", LibraryStatus::Ready, None, 12.0),
            item("d", LibraryStatus::Failed, Some("/lib/d.mp4"), 12.0),
        ];
        let s = UserLibrarySource::new().with_library(&items);
        let got = s.search(&SourceQuery::default()).await.unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "user_library:a");
        assert_eq!(got[0].local_path.as_deref(), Some("/lib/a.mp4"));
    }

    #[tokio::test]
    async fn attached_files_join_the_library_without_duplicates_and_images_are_skipped() {
        let s = UserLibrarySource::new()
            .with_library(&[item("a", LibraryStatus::Ready, Some("/lib/a.mp4"), 12.0)])
            .with_probes(&[probe("/lib/a.mp4", 12.0), probe("/up/b.mp4", 6.0), probe("/up/photo.jpg", 0.0)]);
        let got = s.search(&SourceQuery::default()).await.unwrap();
        let paths: Vec<_> = got.iter().filter_map(|c| c.local_path.as_deref()).collect();
        assert_eq!(paths, vec!["/lib/a.mp4", "/up/b.mp4"]);
    }

    #[tokio::test]
    async fn the_query_text_does_not_hide_the_users_own_clips() {
        let s = UserLibrarySource::new().with_probes(&[probe("/up/b.mp4", 6.0)]);
        let q = SourceQuery { text: Some("beach sunset".into()), ..SourceQuery::default() };
        assert_eq!(s.search(&q).await.unwrap().len(), 1);
    }

    #[test]
    fn an_empty_library_says_why() {
        assert!(matches!(UserLibrarySource::new().availability(), Availability::Unavailable(_)));
    }

    #[tokio::test]
    async fn fetching_returns_the_file_that_is_already_there() {
        let s = UserLibrarySource::new().with_probes(&[probe("/up/b.mp4", 6.0)]);
        let c = s.search(&SourceQuery::default()).await.unwrap().remove(0);
        assert_eq!(s.fetch(&c, Path::new("/tmp")).await.unwrap(), PathBuf::from("/up/b.mp4"));
    }
}
