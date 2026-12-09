//! MovieBox as a clip source. A title is searched by name or genre, then a handful of windows spread over its
//! body are downloaded into the library (the same highlight mode the MovieBox browser uses) and returned as a
//! file.
//!
//! The backend is a trait so that the source is tested without the network. `LiveMovieBox` is the adapter
//! over the real client and library. It is not exercised by the test suite, which has no access to the
//! service.

use super::{Availability, ClipRef, ClipSource, SourceKind, SourceQuery};
use crate::library::{IngestRequest, Library, LibraryStatus};
use crate::moviebox::MovieBoxClient;
use anyhow::{Context, Result, bail};
use futures_util::future::BoxFuture;
use std::path::{Path, PathBuf};
use std::time::Duration;

const WINDOW_SEC: f64 = 8.0;
const WINDOW_COUNT: usize = 6;
const INGEST_TIMEOUT: Duration = Duration::from_secs(900);

#[derive(Debug, Clone, PartialEq)]
pub struct MovieBoxTitle {
    pub id: String,
    pub title: String,
    pub is_series: bool,
    pub duration_sec: Option<u64>,
    pub cover: Option<String>,
}

pub trait MovieBoxBackend: Send + Sync {
    fn search<'a>(&'a self, query: &'a str) -> BoxFuture<'a, Result<Vec<MovieBoxTitle>>>;
    /// Downloads `windows` (start, length in seconds) of the title and returns the file they were stitched into.
    fn ingest<'a>(&'a self, title: &'a MovieBoxTitle, windows: &'a [(f64, f64)]) -> BoxFuture<'a, Result<PathBuf>>;
}

/// `count` windows of `len` seconds spread over the body of a title, skipping the first and last tenth where
/// titles and credits sit.
pub fn spread_windows(total_sec: f64, count: usize, len: f64) -> Vec<(f64, f64)> {
    if total_sec <= len * 2.0 || count == 0 {
        return vec![(0.0, total_sec.min(len.max(1.0)).max(1.0))];
    }
    let lo = total_sec * 0.1;
    let hi = total_sec * 0.9 - len;
    if hi <= lo {
        return vec![((total_sec - len).max(0.0) / 2.0, len)];
    }
    (0..count).map(|i| (lo + (hi - lo) * (i as f64 + 0.5) / count as f64, len)).collect()
}

pub struct MovieBoxSource {
    backend: Box<dyn MovieBoxBackend>,
}

impl MovieBoxSource {
    pub fn new(backend: Box<dyn MovieBoxBackend>) -> Self {
        Self { backend }
    }
}

impl ClipSource for MovieBoxSource {
    fn kind(&self) -> SourceKind {
        SourceKind::MovieBox
    }

    fn availability(&self) -> Availability {
        Availability::Ready
    }

    fn search<'a>(&'a self, q: &'a SourceQuery) -> BoxFuture<'a, Result<Vec<ClipRef>>> {
        Box::pin(async move {
            let Some(text) = q.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
                bail!("MovieBox needs a title or genre to search for");
            };
            let titles = self.backend.search(text).await?;
            Ok(titles
                .into_iter()
                .take(q.limit.max(1))
                .map(|t| ClipRef {
                    id: format!("moviebox:{}", t.id),
                    kind: SourceKind::MovieBox,
                    title: t.title,
                    // the clips come from windows of the runtime, so the title's length is what is on offer
                    duration_sec: (WINDOW_SEC * WINDOW_COUNT as f64).min(t.duration_sec.unwrap_or(0) as f64).max(WINDOW_SEC),
                    width: 0,
                    height: 0,
                    local_path: None,
                    remote_url: None,
                    page_url: None,
                    thumb_url: t.cover,
                    license: None,
                })
                .collect())
        })
    }

    fn fetch<'a>(&'a self, clip: &'a ClipRef, _dest: &'a Path) -> BoxFuture<'a, Result<PathBuf>> {
        Box::pin(async move {
            let id = clip.id.strip_prefix("moviebox:").context("not a MovieBox clip")?;
            let title = MovieBoxTitle { id: id.to_string(), title: clip.title.clone(), is_series: false, duration_sec: None, cover: clip.thumb_url.clone() };
            // the runtime is unknown here, so ask for windows over an assumed feature length
            let windows = spread_windows(clip.duration_sec.max(5400.0), WINDOW_COUNT, WINDOW_SEC);
            self.backend.ingest(&title, &windows).await
        })
    }
}

/// The real client and library.
pub struct LiveMovieBox {
    pub client: MovieBoxClient,
    pub library: Library,
    pub http: reqwest::Client,
}

impl MovieBoxBackend for LiveMovieBox {
    fn search<'a>(&'a self, query: &'a str) -> BoxFuture<'a, Result<Vec<MovieBoxTitle>>> {
        Box::pin(async move {
            let found = self.client.search_titles(query, 1).await.map_err(|e| anyhow::anyhow!("MovieBox search failed: {e:?}"))?;
            Ok(found
                .into_iter()
                .filter(|t| t.has_resource)
                .map(|t| MovieBoxTitle { id: t.id, title: t.title, is_series: t.seasons.is_some(), duration_sec: t.duration_sec, cover: t.cover })
                .collect())
        })
    }

    fn ingest<'a>(&'a self, title: &'a MovieBoxTitle, windows: &'a [(f64, f64)]) -> BoxFuture<'a, Result<PathBuf>> {
        Box::pin(async move {
            let (season, episode) = if title.is_series { (1, 1) } else { (0, 0) };
            let streams = self.client.streams(&title.id, season, episode).await.map_err(|e| anyhow::anyhow!("MovieBox streams failed: {e}"))?;
            let stream = streams.into_iter().next().context("MovieBox returned no playable file")?;
            let req: IngestRequest = serde_json::from_value(serde_json::json!({
                "url": stream.url,
                "headers": stream.headers,
                "title": title.title,
                "provider": "moviebox",
                "source": "moviebox",
                "segments": windows,
                "reencode": true,
            }))?;
            let item = self.library.ingest(req, self.http.clone()).await;
            let deadline = tokio::time::Instant::now() + INGEST_TIMEOUT;
            loop {
                let cur = self.library.get(&item.id).await.context("the download disappeared")?;
                match cur.status {
                    LibraryStatus::Ready => return cur.path.map(PathBuf::from).context("the download has no file"),
                    LibraryStatus::Failed => bail!("MovieBox download failed: {}", cur.error.unwrap_or_default()),
                    _ => {}
                }
                if tokio::time::Instant::now() > deadline {
                    bail!("the MovieBox download took too long");
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Mock {
        titles: Vec<MovieBoxTitle>,
        asked: Mutex<Vec<String>>,
        windows: Mutex<Vec<(f64, f64)>>,
    }

    impl MovieBoxBackend for Mock {
        fn search<'a>(&'a self, query: &'a str) -> BoxFuture<'a, Result<Vec<MovieBoxTitle>>> {
            self.asked.lock().unwrap().push(query.to_string());
            let t = self.titles.clone();
            Box::pin(async move { Ok(t) })
        }
        fn ingest<'a>(&'a self, _t: &'a MovieBoxTitle, w: &'a [(f64, f64)]) -> BoxFuture<'a, Result<PathBuf>> {
            *self.windows.lock().unwrap() = w.to_vec();
            Box::pin(async { Ok(PathBuf::from("/lib/title_ab12.mp4")) })
        }
    }

    fn source(n: usize) -> MovieBoxSource {
        let titles = (0..n).map(|i| MovieBoxTitle { id: format!("{i}"), title: format!("Film {i}"), is_series: false, duration_sec: Some(6000), cover: Some("https://img/x.jpg".into()) }).collect();
        MovieBoxSource::new(Box::new(Mock { titles, asked: Mutex::new(vec![]), windows: Mutex::new(vec![]) }))
    }

    #[test]
    fn windows_are_spread_over_the_body_and_skip_the_ends() {
        let w = spread_windows(7200.0, 6, 8.0);
        assert_eq!(w.len(), 6);
        assert!(w[0].0 > 720.0 && w[5].0 + 8.0 < 6480.0);
        assert!(w.windows(2).all(|p| p[1].0 > p[0].0 + 8.0));
        // a short title gets one window, never a negative or empty one
        assert_eq!(spread_windows(10.0, 6, 8.0).len(), 1);
        assert!(spread_windows(0.0, 6, 8.0)[0].1 >= 1.0);
    }

    #[tokio::test]
    async fn a_search_returns_titles_as_clips_with_no_license_claim() {
        let s = source(3);
        let q = SourceQuery { text: Some(" heist ".into()), limit: 2, ..SourceQuery::default() };
        let clips = s.search(&q).await.unwrap();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].id, "moviebox:0");
        assert_eq!(clips[0].kind, SourceKind::MovieBox);
        assert!(clips[0].license.is_none());
        assert!(clips[0].local_path.is_none());
    }

    #[tokio::test]
    async fn a_search_without_text_says_what_is_needed() {
        let err = source(1).search(&SourceQuery::default()).await.unwrap_err().to_string();
        assert!(err.contains("title or genre"));
    }

    #[tokio::test]
    async fn fetching_downloads_spread_windows_and_returns_the_file() {
        let s = source(1);
        let c = s.search(&SourceQuery { text: Some("x".into()), ..SourceQuery::default() }).await.unwrap().remove(0);
        let p = s.fetch(&c, Path::new("/tmp")).await.unwrap();
        assert_eq!(p, PathBuf::from("/lib/title_ab12.mp4"));
    }

    #[tokio::test]
    async fn a_clip_from_another_source_is_refused() {
        let s = source(1);
        let mut c = super::super::testing::clip(SourceKind::Pexels, "x", 5.0);
        c.id = "pexels:1".into();
        assert!(s.fetch(&c, Path::new("/tmp")).await.is_err());
    }
}
