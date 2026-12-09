//! Stock footage from Pexels and Pixabay. Both need a free API key, read from `PEXELS_API_KEY` and
//! `PIXABAY_API_KEY`. Without a key the source reports itself unavailable and says which variable to set.
//!
//! The query text goes to the provider, so it is only what the user said the clips should show. Parsing is
//! separate from the network call so that it is tested against recorded response shapes. The live calls are
//! not exercised by the test suite.

use super::{Availability, ClipRef, ClipSource, License, SourceKind, SourceQuery};
use anyhow::{Context, Result, bail};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Pexels,
    Pixabay,
}

pub struct StockSource {
    provider: Provider,
    api_key: Option<String>,
    http: reqwest::Client,
}

impl StockSource {
    pub fn new(provider: Provider, api_key: Option<String>) -> Self {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).user_agent("cutcraft").build().unwrap_or_default();
        Self { provider, api_key: api_key.filter(|k| !k.trim().is_empty()), http }
    }

    pub fn from_env(provider: Provider) -> Self {
        let var = match provider {
            Provider::Pexels => "PEXELS_API_KEY",
            Provider::Pixabay => "PIXABAY_API_KEY",
        };
        Self::new(provider, std::env::var(var).ok())
    }

    fn env_name(&self) -> &'static str {
        match self.provider {
            Provider::Pexels => "PEXELS_API_KEY",
            Provider::Pixabay => "PIXABAY_API_KEY",
        }
    }
}

impl ClipSource for StockSource {
    fn kind(&self) -> SourceKind {
        match self.provider {
            Provider::Pexels => SourceKind::Pexels,
            Provider::Pixabay => SourceKind::Pixabay,
        }
    }

    fn availability(&self) -> Availability {
        if self.api_key.is_some() { Availability::Ready } else { Availability::Unavailable(format!("set {} to use {}", self.env_name(), self.kind().label())) }
    }

    fn search<'a>(&'a self, q: &'a SourceQuery) -> BoxFuture<'a, Result<Vec<ClipRef>>> {
        Box::pin(async move {
            let key = self.api_key.as_deref().context("no API key")?;
            let per_page = q.limit.clamp(1, 40).to_string();
            let body: Value = match self.provider {
                Provider::Pexels => {
                    let req = match q.text.as_deref().filter(|t| !t.trim().is_empty()) {
                        Some(t) => self.http.get("https://api.pexels.com/videos/search").query(&[("query", t), ("per_page", per_page.as_str()), ("orientation", if q.vertical { "portrait" } else { "landscape" })]),
                        None => self.http.get("https://api.pexels.com/videos/popular").query(&[("per_page", per_page.as_str())]),
                    };
                    req.header("Authorization", key).send().await?.error_for_status()?.json().await?
                }
                Provider::Pixabay => {
                    let text = q.text.as_deref().unwrap_or("");
                    self.http
                        .get("https://pixabay.com/api/videos/")
                        .query(&[("key", key), ("q", text), ("per_page", per_page.as_str()), ("safesearch", "true")])
                        .send()
                        .await?
                        .error_for_status()?
                        .json()
                        .await?
                }
            };
            Ok(match self.provider {
                Provider::Pexels => parse_pexels(&body, q),
                Provider::Pixabay => parse_pixabay(&body, q),
            })
        })
    }

    fn fetch<'a>(&'a self, clip: &'a ClipRef, dest_dir: &'a Path) -> BoxFuture<'a, Result<PathBuf>> {
        Box::pin(async move {
            let url = clip.remote_url.as_deref().context("the clip has no download link")?;
            tokio::fs::create_dir_all(dest_dir).await?;
            let name: String = clip.id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
            let out = dest_dir.join(format!("{name}.mp4"));
            if tokio::fs::metadata(&out).await.map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(out);
            }
            let mut resp = self.http.get(url).send().await?.error_for_status()?;
            let tmp = dest_dir.join(format!("{name}.part"));
            let mut f = tokio::fs::File::create(&tmp).await?;
            let mut total = 0u64;
            while let Some(chunk) = resp.chunk().await? {
                total += chunk.len() as u64;
                if total > 400 * 1024 * 1024 {
                    let _ = tokio::fs::remove_file(&tmp).await;
                    bail!("the file is larger than 400 MB");
                }
                f.write_all(&chunk).await?;
            }
            f.flush().await?;
            drop(f);
            tokio::fs::rename(&tmp, &out).await?;
            Ok(out)
        })
    }
}

fn pexels_license(user: &str) -> License {
    License {
        name: "Pexels License".into(),
        url: Some("https://www.pexels.com/license/".into()),
        credit: (!user.is_empty()).then(|| format!("Video by {user} on Pexels")),
        note: Some("Free to use. Credit is appreciated, and the license page lists what is not allowed.".into()),
    }
}

fn pixabay_license(user: &str) -> License {
    License {
        name: "Pixabay Content License".into(),
        url: Some("https://pixabay.com/service/license-summary/".into()),
        credit: (!user.is_empty()).then(|| format!("Video by {user} on Pixabay")),
        note: Some("Free to use. The license page lists what is not allowed.".into()),
    }
}

/// Turns a Pexels `videos` response into clips. The file closest to a 1080 short side is chosen.
pub fn parse_pexels(body: &Value, q: &SourceQuery) -> Vec<ClipRef> {
    let mut out = Vec::new();
    for v in body["videos"].as_array().into_iter().flatten() {
        let Some(id) = v["id"].as_u64() else { continue };
        let files = v["video_files"].as_array().cloned().unwrap_or_default();
        let best = files
            .iter()
            .filter(|f| f["file_type"].as_str().unwrap_or("video/mp4") == "video/mp4" && f["link"].as_str().is_some())
            .min_by_key(|f| {
                let short = f["width"].as_u64().unwrap_or(0).min(f["height"].as_u64().unwrap_or(0)) as i64;
                (short - 1080).abs()
            });
        let Some(f) = best else { continue };
        let (w, h) = (f["width"].as_u64().unwrap_or(0) as u32, f["height"].as_u64().unwrap_or(0) as u32);
        if q.vertical && w > h {
            continue;
        }
        let user = v["user"]["name"].as_str().unwrap_or("").to_string();
        out.push(ClipRef {
            id: format!("pexels:{id}"),
            kind: SourceKind::Pexels,
            title: v["url"].as_str().and_then(|u| u.trim_end_matches('/').rsplit('/').next()).unwrap_or("pexels clip").replace('-', " "),
            duration_sec: v["duration"].as_f64().unwrap_or(0.0),
            width: w,
            height: h,
            local_path: None,
            remote_url: f["link"].as_str().map(String::from),
            page_url: v["url"].as_str().map(String::from),
            thumb_url: v["image"].as_str().map(String::from),
            license: Some(pexels_license(&user)),
        });
    }
    out
}

/// Turns a Pixabay `hits` response into clips. The largest rendition with a link is chosen.
pub fn parse_pixabay(body: &Value, q: &SourceQuery) -> Vec<ClipRef> {
    let mut out = Vec::new();
    for hit in body["hits"].as_array().into_iter().flatten() {
        let Some(id) = hit["id"].as_u64() else { continue };
        let chosen = ["large", "medium", "small", "tiny"].iter().find_map(|k| {
            let r = &hit["videos"][*k];
            r["url"].as_str().filter(|u| !u.is_empty()).map(|u| (u.to_string(), r["width"].as_u64().unwrap_or(0) as u32, r["height"].as_u64().unwrap_or(0) as u32))
        });
        let Some((url, w, h)) = chosen else { continue };
        if q.vertical && w > h {
            continue;
        }
        let user = hit["user"].as_str().unwrap_or("").to_string();
        out.push(ClipRef {
            id: format!("pixabay:{id}"),
            kind: SourceKind::Pixabay,
            title: hit["tags"].as_str().unwrap_or("pixabay clip").to_string(),
            duration_sec: hit["duration"].as_f64().unwrap_or(0.0),
            width: w,
            height: h,
            local_path: None,
            remote_url: Some(url),
            page_url: hit["pageURL"].as_str().map(String::from),
            thumb_url: hit["picture_id"].as_str().filter(|p| !p.is_empty()).map(|p| format!("https://i.vimeocdn.com/video/{p}_640x360.jpg")),
            license: Some(pixabay_license(&user)),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vertical() -> SourceQuery {
        SourceQuery::default()
    }

    #[test]
    fn a_pexels_response_becomes_clips_with_the_closest_file_to_1080() {
        let body = json!({"videos": [{
            "id": 3571264, "width": 1080, "height": 1920, "url": "https://www.pexels.com/video/a-man-walking-on-a-beach-3571264/",
            "image": "https://images.pexels.com/videos/3571264/thumb.jpg", "duration": 14, "user": {"id": 9, "name": "Ana Lima", "url": "https://www.pexels.com/@ana"},
            "video_files": [
                {"id": 1, "quality": "sd", "file_type": "video/mp4", "width": 540, "height": 960, "link": "https://videos.pexels.com/sd.mp4"},
                {"id": 2, "quality": "hd", "file_type": "video/mp4", "width": 1080, "height": 1920, "link": "https://videos.pexels.com/hd.mp4"},
                {"id": 3, "quality": "uhd", "file_type": "video/mp4", "width": 2160, "height": 3840, "link": "https://videos.pexels.com/uhd.mp4"},
                {"id": 4, "quality": "hls", "file_type": "application/x-mpegURL", "width": 0, "height": 0, "link": "https://videos.pexels.com/x.m3u8"}]}]});
        let clips = parse_pexels(&body, &vertical());
        assert_eq!(clips.len(), 1);
        let c = &clips[0];
        assert_eq!(c.id, "pexels:3571264");
        assert_eq!(c.remote_url.as_deref(), Some("https://videos.pexels.com/hd.mp4"));
        assert_eq!((c.width, c.height, c.duration_sec), (1080, 1920, 14.0));
        assert_eq!(c.title, "a man walking on a beach 3571264");
        assert_eq!(c.license.as_ref().unwrap().credit.as_deref(), Some("Video by Ana Lima on Pexels"));
    }

    #[test]
    fn landscape_files_are_dropped_for_a_vertical_edit_and_kept_otherwise() {
        let body = json!({"videos": [{"id": 1, "url": "https://www.pexels.com/video/x-1/", "duration": 5, "user": {"name": "B"},
            "video_files": [{"file_type": "video/mp4", "width": 1920, "height": 1080, "link": "https://v/1.mp4"}]}]});
        assert!(parse_pexels(&body, &vertical()).is_empty());
        let wide = SourceQuery { vertical: false, ..SourceQuery::default() };
        assert_eq!(parse_pexels(&body, &wide).len(), 1);
    }

    #[test]
    fn a_pixabay_response_uses_the_largest_rendition_that_has_a_link() {
        let body = json!({"hits": [
            {"id": 125, "pageURL": "https://pixabay.com/videos/id-125/", "tags": "flowers, yellow, blossom", "duration": 10, "picture_id": "529927645", "user": "Coverr-Free-Footage",
             "videos": {"large": {"url": "", "width": 0, "height": 0}, "medium": {"url": "https://cdn.pixabay.com/video/medium.mp4", "width": 1080, "height": 1920}, "small": {"url": "https://cdn.pixabay.com/video/small.mp4", "width": 640, "height": 1136}}},
            {"id": 126, "tags": "wide", "duration": 8, "user": "x", "videos": {"large": {"url": "https://cdn/wide.mp4", "width": 1920, "height": 1080}}},
            {"id": 127, "videos": {}}]});
        let clips = parse_pixabay(&body, &vertical());
        assert_eq!(clips.len(), 1, "the wide clip and the one with no file are dropped");
        let c = &clips[0];
        assert_eq!(c.remote_url.as_deref(), Some("https://cdn.pixabay.com/video/medium.mp4"));
        assert_eq!(c.title, "flowers, yellow, blossom");
        assert_eq!(c.thumb_url.as_deref(), Some("https://i.vimeocdn.com/video/529927645_640x360.jpg"));
        assert_eq!(c.license.as_ref().unwrap().name, "Pixabay Content License");
    }

    #[test]
    fn a_response_with_no_results_is_not_an_error() {
        assert!(parse_pexels(&json!({"videos": []}), &vertical()).is_empty());
        assert!(parse_pexels(&json!({"error": "x"}), &vertical()).is_empty());
        assert!(parse_pixabay(&json!({"hits": []}), &vertical()).is_empty());
    }

    #[test]
    fn without_a_key_the_source_names_the_variable_to_set() {
        let s = StockSource::new(Provider::Pexels, None);
        assert_eq!(s.availability(), Availability::Unavailable("set PEXELS_API_KEY to use Pexels".into()));
        assert_eq!(StockSource::new(Provider::Pixabay, Some("  ".into())).availability(), Availability::Unavailable("set PIXABAY_API_KEY to use Pixabay".into()));
        assert_eq!(StockSource::new(Provider::Pixabay, Some("k".into())).availability(), Availability::Ready);
    }
}
