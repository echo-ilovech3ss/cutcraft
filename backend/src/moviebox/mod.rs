//! MovieBox as a first-class edit source.
//!
//! Search the catalogue, open a title (seasons / episodes / dubs), resolve the
//! playable files for a movie or an episode, and fetch its subtitles. The signed
//! mobile-API client is vendored from MovieBox-TUI (MIT OR Apache-2.0); the
//! stream resolution mirrors its `episode_streams` strategy: subject detectors →
//! play-info/v2 (signed DASH) → resource/v2 with resource-position recovery for
//! entries the API masks behind its "update the app" placeholder clip.

pub mod client;
pub mod crypto;
pub mod session;
pub mod title;

pub use client::MovieBoxClient;
use client::ScraperError;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;

pub const STREAM_REFERER: &str = "https://sportslive.wine";
const PLACEHOLDER_CLIP: &str = "https://macdn.aoneroom.com/other/2026/10/10/80da52722ee7de7a4303290af6783424.mp4";

#[derive(Debug, Clone, Serialize)]
pub struct Title {
    pub id: String,
    pub title: String,
    pub kind: &'static str,
    pub year: Option<String>,
    pub cover: Option<String>,
    pub backdrop: Option<String>,
    pub genre: Option<String>,
    pub rating: Option<String>,
    pub country: Option<String>,
    pub duration_sec: Option<u64>,
    pub seasons: Option<u64>,
    pub badge: Option<String>,
    pub has_resource: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Season {
    pub season: u64,
    pub episodes: Vec<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Dub {
    pub id: String,
    pub name: String,
    pub original: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TitleDetails {
    #[serde(flatten)]
    pub title: Title,
    pub description: String,
    pub seasons: Vec<Season>,
    pub dubs: Vec<Dub>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Stream {
    pub url: String,
    pub resolution: Option<u64>,
    pub size_bytes: Option<u64>,
    pub codec: Option<String>,
    pub format: &'static str,
    pub label: String,
    pub resource_id: Option<String>,
    pub duration_sec: Option<u64>,
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamSet {
    pub streams: Vec<Stream>,
    pub caption_resource_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Subtitle {
    pub lang: String,
    pub name: String,
    pub url: String,
}

fn s_of(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn u_of(v: Option<&Value>) -> Option<u64> {
    let v = v?;
    v.as_u64()
        .or_else(|| v.as_i64().map(|n| n.max(0) as u64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn str_field(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(s_of)
}

pub fn is_placeholder_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("1c7de0bd3393702d9191801f15f88f8d")
        || lower.contains("9a0461bc39da389663bf3dbb17091d3f")
        || lower.contains("b164fbfb4347792950bdfbfb563d39d9")
        || lower.contains("/notice.mp4")
        || (lower.contains("macdn.aoneroom.com") && lower.contains("/other/"))
}

fn is_http(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Posters are multi-megabyte originals; the image CDN resizes on the fly.
fn sized(url: &str, w: u32) -> String {
    if url.contains("aoneroom.com/image/") && !url.contains('?') {
        format!("{url}?x-oss-process=image/resize,w_{w}")
    } else {
        url.to_string()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Shelf {
    pub title: String,
    pub items: Vec<Title>,
}

pub fn subject_to_title(s: &Value) -> Option<Title> {
    let id = s.get("subjectId").or_else(|| s.get("id")).and_then(s_of)?;
    let stype = s.get("subjectType").and_then(Value::as_i64).unwrap_or(1);
    let year = str_field(s, "releaseDate").and_then(|d| {
        let y: String = d.chars().take(4).collect();
        (y.len() == 4 && y.chars().all(|c| c.is_ascii_digit())).then_some(y)
    });
    Some(Title {
        id,
        title: str_field(s, "title").unwrap_or_else(|| "Untitled".into()),
        kind: match stype {
            1 => "movie",
            2 => "series",
            7 => "short",
            _ => "other",
        },
        year,
        cover: s.get("cover").and_then(|c| c.get("url")).and_then(s_of).map(|u| sized(&u, 342)),
        backdrop: s.get("stills").and_then(|c| c.get("url")).and_then(s_of).map(|u| sized(&u, 780)),
        genre: str_field(s, "genre"),
        rating: str_field(s, "imdbRatingValue").filter(|r| r != "0" && r != "0.0"),
        country: str_field(s, "countryName"),
        duration_sec: u_of(s.get("durationSeconds")).filter(|d| *d > 0),
        seasons: u_of(s.get("season")).filter(|n| *n > 0),
        badge: str_field(s, "corner"),
        has_resource: s.get("hasResource").and_then(Value::as_bool).unwrap_or(true),
    })
}

fn collect_subjects<'a>(v: &'a Value, out: &mut Vec<&'a Value>, depth: usize) {
    if depth > 6 {
        return;
    }
    match v {
        Value::Object(map) => {
            if map.contains_key("subjectId") && map.contains_key("title") {
                out.push(v);
                return;
            }
            for child in map.values() {
                collect_subjects(child, out, depth + 1);
            }
        }
        Value::Array(arr) => {
            for child in arr {
                collect_subjects(child, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn titles_from(payload: &Value) -> Vec<Title> {
    let mut subjects = Vec::new();
    collect_subjects(payload, &mut subjects, 0);
    let mut seen = HashSet::new();
    subjects
        .into_iter()
        .filter_map(subject_to_title)
        .filter(|t| seen.insert(t.id.clone()))
        .collect()
}

impl MovieBoxClient {
    pub async fn search_raw(&self, query: &str, page: usize) -> Result<Value, ScraperError> {
        let payload = json!({
            "keyword": query,
            "page": page.to_string(),
            "perPage": 20,
            "subjectType": "All",
            "tabId": "All",
        });
        self.post("/wefeed-mobile-bff/subject-api/search/v2", &payload)
            .await
    }

    pub async fn search_titles(&self, query: &str, page: usize) -> Result<Vec<Title>, ScraperError> {
        let raw = self.search_raw(query, page).await?;
        let mut titles: Vec<Title> = titles_from(raw.get("results").unwrap_or(&raw))
            .into_iter()
            .filter(|t| t.kind == "movie" || t.kind == "series")
            .collect();
        // Playable titles first; keep the API's relevance order otherwise.
        titles.sort_by_key(|t| !t.has_resource);
        Ok(titles)
    }

    /// Home shelves (trending movies/series, curated rows), CAM rips and
    /// micro-dramas dropped since they make poor edit material.
    pub async fn home(&self) -> Result<Vec<Shelf>, ScraperError> {
        static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<Shelf>)>> = std::sync::Mutex::new(None);
        if let Some((at, shelves)) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            if at.elapsed() < std::time::Duration::from_secs(900) {
                return Ok(shelves.clone());
            }
        }
        let shelves = self.fetch_home().await?;
        if !shelves.is_empty() {
            *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), shelves.clone()));
        }
        Ok(shelves)
    }

    async fn fetch_home(&self) -> Result<Vec<Shelf>, ScraperError> {
        let mut shelves = Vec::new();
        let mut seen = HashSet::new();
        for tab in ["0", "2"] {
            let raw = match self
                .get(&format!("/wefeed-mobile-bff/tab-operating?page=1&tabId={tab}&version="))
                .await
            {
                Ok(raw) => raw,
                Err(e) if tab == "0" => return Err(e),
                Err(_) => continue,
            };
            for g in raw.get("items").and_then(Value::as_array).cloned().unwrap_or_default() {
                let kind = str_field(&g, "type").unwrap_or_default();
                if matches!(kind.as_str(), "SPORT_LIVE" | "SINGLE_IMAGE" | "FILTER" | "CUSTOM" | "APPOINTMENT_LIST") {
                    continue;
                }
                let mut title = str_field(&g, "title").unwrap_or_default();
                if kind == "BANNER" {
                    title = "Featured".into();
                }
                title = title
                    .trim_matches(|c: char| !c.is_alphanumeric() && c != ')' && c != '!')
                    .trim()
                    .to_string();
                if title.is_empty() || !seen.insert(title.to_lowercase()) {
                    continue;
                }
                let items: Vec<Title> = titles_from(&g)
                    .into_iter()
                    .filter(|t| (t.kind == "movie" || t.kind == "series") && t.has_resource && !t.title.contains("[CAM]"))
                    .take(40)
                    .collect();
                if items.len() >= 4 {
                    shelves.push(Shelf { title, items });
                }
            }
        }
        Ok(shelves)
    }

    pub async fn details_raw(&self, subject_id: &str) -> Result<Value, ScraperError> {
        self.get(&format!(
            "/wefeed-mobile-bff/subject-api/get?subjectId={subject_id}"
        ))
        .await
    }

    pub async fn title_details(&self, subject_id: &str) -> Result<TitleDetails, ScraperError> {
        let raw = self.details_raw(subject_id).await?;
        let data = raw.get("data").unwrap_or(&raw);
        let title = subject_to_title(data).ok_or(ScraperError::MissingToken)?;
        let mut seasons = Vec::new();
        if title.kind == "series" {
            if let Ok(info) = self
                .get(&format!(
                    "/wefeed-mobile-bff/subject-api/season-info?subjectId={subject_id}"
                ))
                .await
            {
                for s in info
                    .get("seasons")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                {
                    let se = u_of(s.get("se")).unwrap_or(1);
                    let all = str_field(&s, "allEp").unwrap_or_default();
                    let episodes: Vec<u64> = if all.trim().is_empty() {
                        (1..=u_of(s.get("maxEp")).unwrap_or(1).max(1)).collect()
                    } else {
                        all.split(',').filter_map(|e| e.trim().parse().ok()).collect()
                    };
                    seasons.push(Season { season: se, episodes });
                }
            }
            if seasons.is_empty() {
                let max_ep = data
                    .get("resourceDetectors")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(|d| u_of(d.get("totalEpisode")))
                    .unwrap_or(1)
                    .max(1);
                seasons.push(Season { season: 1, episodes: (1..=max_ep).collect() });
            }
        }
        let dubs = data
            .get("dubs")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|d| {
                        Some(Dub {
                            id: d.get("subjectId").and_then(s_of)?,
                            name: str_field(d, "lanName").unwrap_or_else(|| "Audio".into()),
                            original: d.get("original").and_then(Value::as_bool).unwrap_or(false),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(TitleDetails {
            title,
            description: str_field(data, "description")
                .unwrap_or_default()
                .replace("&apos;", "'")
                .replace("&quot;", "\"")
                .replace("&amp;", "&"),
            seasons,
            dubs,
        })
    }

    fn file_headers(&self) -> Vec<(String, String)> {
        vec![("User-Agent".into(), self.user_agent().to_string())]
    }

    fn resource_item_to_stream(&self, item: &Value) -> Option<Stream> {
        let url = item
            .get("resourceLink")
            .or_else(|| item.get("url"))
            .and_then(s_of)
            .filter(|u| is_http(u) && !is_placeholder_url(u))?;
        let resolution = u_of(item.get("resolution")).filter(|r| *r > 0);
        let codec = str_field(item, "codecName");
        Some(Stream {
            label: format!(
                "{} {}",
                resolution.map(|r| format!("{r}p")).unwrap_or_else(|| "Auto".into()),
                codec.as_deref().unwrap_or("mp4")
            ),
            url,
            resolution,
            size_bytes: u_of(item.get("size")).filter(|s| *s > 1_000_000),
            codec,
            format: "mp4",
            resource_id: item.get("resourceId").or_else(|| item.get("id")).and_then(s_of),
            duration_sec: u_of(item.get("duration")).filter(|d| *d > 0),
            headers: self.file_headers(),
        })
    }

    fn item_matches(item: &Value, season: u64, episode: u64) -> bool {
        let se = u_of(item.get("se")).unwrap_or(0);
        let ep = u_of(item.get("ep")).unwrap_or(0);
        (season == 0 && episode == 0) || (se == season && ep == episode)
    }

    /// Every playable file for a movie (`season == episode == 0`) or an episode,
    /// best quality first, plus the resource ids subtitles hang off.
    pub async fn streams(&self, id: &str, season: u64, episode: u64) -> Result<Vec<Stream>, String> {
        self.stream_set(id, season, episode).await.map(|s| s.streams)
    }

    pub async fn stream_set(&self, id: &str, season: u64, episode: u64) -> Result<StreamSet, String> {
        let details_path = format!("/wefeed-mobile-bff/subject-api/get?subjectId={id}");
        let play_path = if season == 0 && episode == 0 {
            format!("/wefeed-mobile-bff/subject-api/play-info/v2?subjectId={id}")
        } else {
            format!("/wefeed-mobile-bff/subject-api/play-info/v2?subjectId={id}&se={season}&ep={episode}")
        };
        let resource_path = format!(
            "/wefeed-mobile-bff/subject-api/resource/v2?subjectId={id}&page=1&perPage=20&all=0&startPosition=1&endPosition=1&pagerMode=2&resolution=0&se={season}&epFrom={episode}&epTo={episode}&isVip=true"
        );
        let v1_path = if season == 0 && episode == 0 {
            format!("/wefeed-mobile-bff/subject-api/resource?subjectId={id}&page=1&perPage=20")
        } else {
            format!(
                "/wefeed-mobile-bff/subject-api/resource?subjectId={id}&se={season}&ep={episode}&page={}&perPage=20",
                (episode.saturating_sub(1) / 20) + 1
            )
        };
        let (details, play, resources, v1) = tokio::join!(
            self.get(&details_path),
            self.get(&play_path),
            self.get(&resource_path),
            self.get(&v1_path)
        );

        let mut out: Vec<Stream> = Vec::new();
        let mut seen = HashSet::new();
        let mut placeholders = 0usize;
        let mut caption_ids: Vec<String> = Vec::new();
        let mut push = |s: Stream, out: &mut Vec<Stream>| {
            let base = s.url.split('?').next().unwrap_or(&s.url).to_string();
            if seen.insert(base) {
                out.push(s);
            }
        };

        // 1. Detector lists on the subject itself (movies usually resolve here).
        if let Ok(d) = &details {
            let data = d.get("data").unwrap_or(d);
            for det in data
                .get("resourceDetectors")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
            {
                let list = det
                    .get("resolutionList")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if !list.is_empty() {
                    for item in list.iter().filter(|i| Self::item_matches(i, season, episode)) {
                        if let Some(s) = self.resource_item_to_stream(item) {
                            push(s, &mut out);
                        }
                    }
                } else if season == 0 && episode == 0 {
                    if let Some(url) = str_field(&det, "downloadUrl") {
                        let item = json!({
                            "resourceLink": url,
                            "size": det.get("firstSize"),
                            "codecName": det.get("codecName"),
                            "resourceId": det.get("resourceId"),
                        });
                        if let Some(s) = self.resource_item_to_stream(&item) {
                            push(s, &mut out);
                        }
                    }
                }
            }
        }

        // 2. play-info/v2: signed (often DASH) streams with cookie headers.
        if let Ok(p) = &play {
            let data = p.get("data").unwrap_or(p);
            for st in data
                .get("streams")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
            {
                let url = str_field(&st, "url").unwrap_or_default();
                let cookie = str_field(&st, "signCookie").unwrap_or_default();
                let manifest = dash_manifest_from_cookie(&cookie)
                    .or_else(|| (is_http(&url) && !is_placeholder_url(&url)).then(|| url.clone()));
                let Some(playable) = manifest else {
                    if is_placeholder_url(&url) {
                        placeholders += 1;
                    }
                    continue;
                };
                let mut headers = vec![
                    ("Referer".to_string(), STREAM_REFERER.to_string()),
                    ("User-Agent".to_string(), self.user_agent().to_string()),
                ];
                if !cookie.is_empty() {
                    let clean = cookie
                        .split(';')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("; ");
                    headers.push(("Cookie".into(), clean));
                }
                let resolution = str_field(&st, "resolutions")
                    .and_then(|r| r.split(',').filter_map(|x| x.trim().parse::<u64>().ok()).max());
                let is_dash = playable.ends_with(".mpd");
                let codec = str_field(&st, "codecName");
                push(
                    Stream {
                        label: format!(
                            "{} {}",
                            resolution.map(|r| format!("{r}p")).unwrap_or_else(|| "Auto".into()),
                            if is_dash { "adaptive" } else { codec.as_deref().unwrap_or("mp4") }
                        ),
                        url: playable,
                        resolution,
                        size_bytes: u_of(st.get("size")).filter(|s| *s > 1_000_000),
                        codec,
                        format: if is_dash { "dash" } else { "mp4" },
                        resource_id: st.get("id").and_then(s_of),
                        duration_sec: u_of(st.get("duration")).filter(|d| *d > 30),
                        headers,
                    },
                    &mut out,
                );
            }
        }

        // 3. Legacy listing: sometimes carries the real signed links directly.
        let v1_items = v1
            .ok()
            .and_then(|r| r.get("list").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        for item in v1_items.iter().filter(|i| Self::item_matches(i, season, episode)) {
            if let Some(rid) = item.get("resourceId").and_then(s_of) {
                caption_ids.push(rid);
            }
            if let Some(s) = self.resource_item_to_stream(item) {
                push(s, &mut out);
            }
        }

        // 4. resource/v2 listing, recovering masked entries via resource-position.
        let items = resources
            .ok()
            .and_then(|r| r.get("list").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        for item in items.iter().filter(|i| Self::item_matches(i, season, episode)) {
            if let Some(rid) = item.get("resourceId").and_then(s_of) {
                caption_ids.push(rid);
            }
            if let Some(s) = self.resource_item_to_stream(item) {
                push(s, &mut out);
                continue;
            }
            let origin = item.get("resourceLink").and_then(s_of).unwrap_or_default();
            let Some(rid) = item.get("resourceId").and_then(s_of) else { continue };
            if !(origin.is_empty() || is_placeholder_url(&origin)) {
                continue;
            }
            placeholders += 1;
            let origin = if origin.is_empty() { PLACEHOLDER_CLIP.to_string() } else { origin };
            let q = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("subjectId", id)
                .append_pair("resourceId", &rid)
                .append_pair("failUrl", &origin)
                .append_pair("failCode", "404")
                .append_pair("resourceNum", "0")
                .append_pair("isVip", "true")
                .finish();
            let Ok(pos) = self
                .get(&format!("/wefeed-mobile-bff/subject-api/resource-position/v2?{q}"))
                .await
            else {
                continue;
            };
            let data = pos.get("data").unwrap_or(&pos);
            for cand in data.get("list").and_then(Value::as_array).cloned().unwrap_or_default() {
                if cand.get("resourceId").and_then(s_of).as_deref() != Some(rid.as_str()) {
                    continue;
                }
                if let Some(mut s) = self.resource_item_to_stream(&cand) {
                    if s.resolution.is_none() {
                        s.resolution = u_of(item.get("resolution"));
                    }
                    if s.duration_sec.is_none() {
                        s.duration_sec = u_of(item.get("duration"));
                    }
                    push(s, &mut out);
                    break;
                }
            }
        }

        if out.is_empty() {
            return Err(if placeholders > 0 {
                "MovieBox is only serving its placeholder clip for this title right now — try another dub or title".into()
            } else {
                "No playable streams for this title".into()
            });
        }
        // Prefer progressive MP4s (seekable for clip ranges), then quality.
        out.sort_by(|a, b| {
            (b.format == "mp4")
                .cmp(&(a.format == "mp4"))
                .then(b.resolution.unwrap_or(0).cmp(&a.resolution.unwrap_or(0)))
        });
        let mut dash_seen = HashSet::new();
        out.retain(|s| s.format != "dash" || dash_seen.insert(s.resolution));
        for s in out.iter().filter(|s| s.format == "mp4") {
            if let Some(r) = &s.resource_id {
                caption_ids.push(r.clone());
            }
        }
        caption_ids.dedup();
        Ok(StreamSet { streams: out, caption_resource_ids: caption_ids })
    }

    pub async fn subtitles_for(&self, id: &str, set: &StreamSet) -> Vec<Subtitle> {
        for rid in set.caption_resource_ids.iter().take(3) {
            if let Ok(subs) = self.subtitles(id, rid).await {
                if !subs.is_empty() {
                    return subs;
                }
            }
        }
        Vec::new()
    }

    pub async fn subtitles(&self, id: &str, resource_id: &str) -> Result<Vec<Subtitle>, ScraperError> {
        let raw = self
            .get(&format!(
                "/wefeed-mobile-bff/subject-api/get-ext-captions?subjectId={id}&resourceId={resource_id}"
            ))
            .await?;
        let data = raw.get("data").unwrap_or(&raw);
        Ok(data
            .get("extCaptions")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        let url = str_field(c, "url").filter(|u| is_http(u))?;
                        Some(Subtitle {
                            lang: str_field(c, "lan").unwrap_or_default(),
                            name: str_field(c, "lanName").unwrap_or_else(|| "Subtitles".into()),
                            url,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }
}

fn b64_loose(s: &str, url_alphabet: bool) -> Option<Vec<u8>> {
    use base64::Engine;
    let mut norm: String = s
        .chars()
        .map(|c| match (c, url_alphabet) {
            ('-', _) => '+',
            ('_', true) => '/',
            ('_', false) => '=',
            ('~', _) => '/',
            (o, _) => o,
        })
        .collect();
    while norm.len() % 4 != 0 {
        norm.push('=');
    }
    base64::engine::general_purpose::STANDARD.decode(norm.as_bytes()).ok()
}

/// play-info streams are CloudFront-signed DASH folders; the manifest URL is
/// encoded inside the signed cookie (`urlprefix=` or the policy's Resource).
pub fn dash_manifest_from_cookie(cookie: &str) -> Option<String> {
    let to_mpd = |u: &str| {
        let base = u.trim_end_matches('*').trim_end_matches('/');
        (is_http(base) && base.contains("/dash/")).then(|| format!("{base}/index.mpd"))
    };
    for part in cookie.split(';').map(str::trim) {
        if let Some(idx) = part.find("urlprefix=") {
            let tok = part[idx + 10..].split(':').next().unwrap_or("").trim();
            if let Some(mpd) = b64_loose(tok, true)
                .and_then(|b| String::from_utf8(b).ok())
                .and_then(|u| to_mpd(&u))
            {
                return Some(mpd);
            }
        }
        if let Some(policy) = part.strip_prefix("CloudFront-Policy=") {
            if let Some(res) = b64_loose(policy.trim(), false)
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .and_then(|j| j["Statement"][0]["Resource"].as_str().map(String::from))
                .and_then(|u| to_mpd(&u))
            {
                return Some(res);
            }
        }
    }
    None
}

#[cfg(test)]
mod live {
    use super::*;
    /// `cargo test --release moviebox_live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn moviebox_live_dump() {
        let c = MovieBoxClient::new();
        for (id, se, ep) in [("6207982430134357800", 1, 1), ("6207982430134357800", 3, 7), ("5038022591622040232", 0, 0)] {
            match c.stream_set(id, se, ep).await {
                Ok(set) => {
                    println!("STREAMS {id} s{se}e{ep} {:?}", set.streams.iter().map(|s| &s.label).collect::<Vec<_>>());
                    println!("  SUBS {}", c.subtitles_for(id, &set).await.len());
                }
                Err(e) => println!("STREAMS ERR {e}"),
            }
        }
    }
}
