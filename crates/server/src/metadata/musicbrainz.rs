//! Albums from MusicBrainz, covers from the Cover Art Archive. No key; the
//! rules are a descriptive User-Agent and at most one request per second
//! (<https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting>).

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use api_types::{GroupMeta, MatchCandidate};
use serde::Deserialize;
use tokio::sync::Mutex;

const API: &str = "https://musicbrainz.org/ws/2";
const COVERS: &str = "https://coverartarchive.org";
const MIN_INTERVAL: Duration = Duration::from_millis(1100);
/// MusicBrainz's search score (0–100) a match needs.
const MIN_SCORE: u32 = 90;

#[derive(Clone)]
pub struct MusicBrainz {
    http: reqwest::Client,
    last: Arc<Mutex<Option<Instant>>>,
}

#[derive(Debug, Deserialize)]
struct Search {
    #[serde(rename = "release-groups", default)]
    release_groups: Vec<ReleaseGroup>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseGroup {
    pub id: String,
    #[serde(default)]
    score: u32,
    title: String,
    #[serde(rename = "first-release-date")]
    first_release_date: Option<String>,
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<ArtistCredit>,
    #[serde(default)]
    tags: Vec<Tag>,
}

#[derive(Debug, Clone, Deserialize)]
struct ArtistCredit {
    name: String,
    #[serde(default)]
    joinphrase: String,
}

#[derive(Debug, Clone, Deserialize)]
struct Tag {
    name: String,
    #[serde(default)]
    count: i32,
}

/// Lucene phrase: quotes and backslashes escaped.
fn phrase(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Artist names that say nothing about the album.
fn is_placeholder_artist(a: &str) -> bool {
    let a = a.trim().to_lowercase();
    a.is_empty() || a == "unknown artist" || a == "various artists" || a == "various"
}

impl ReleaseGroup {
    fn artist(&self) -> Option<String> {
        let s: String = self
            .artist_credit
            .iter()
            .map(|c| format!("{}{}", c.name, c.joinphrase))
            .collect();
        Some(s.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn year(&self) -> Option<i32> {
        self.first_release_date
            .as_deref()
            .and_then(|d| d.get(..4))
            .and_then(|y| y.parse().ok())
    }

    /// The most-voted tags, as genres.
    fn genres(&self) -> Vec<String> {
        let mut tags: Vec<&Tag> = self.tags.iter().filter(|t| t.count > 0).collect();
        tags.sort_by_key(|t| std::cmp::Reverse(t.count));
        tags.iter().take(4).map(|t| t.name.clone()).collect()
    }

    pub fn meta(&self) -> GroupMeta {
        GroupMeta {
            id: 0,
            source_id: self.id.clone(),
            title: Some(self.title.clone()),
            creator: self.artist(),
            year: self.year(),
            overview: None,
            genres: self.genres(),
            ..Default::default()
        }
    }

    pub fn candidate(&self) -> MatchCandidate {
        MatchCandidate {
            id: self.id.clone(),
            title: self.title.clone(),
            creator: self.artist(),
            year: self.year(),
            overview: None,
            poster_url: Some(format!("{COVERS}/release-group/{}/front-250", self.id)),
            source: None,
        }
    }
}

/// The first result scored high enough.
pub fn pick(results: &[ReleaseGroup]) -> Option<&ReleaseGroup> {
    results.iter().find(|r| r.score >= MIN_SCORE)
}

impl MusicBrainz {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            last: Arc::new(Mutex::new(None)),
        }
    }

    /// Wait for our turn: one request per [`MIN_INTERVAL`], across tasks.
    async fn turn(&self) {
        let mut last = self.last.lock().await;
        if let Some(t) = *last {
            let next = t + MIN_INTERVAL;
            if next > Instant::now() {
                tokio::time::sleep_until(next.into()).await;
            }
        }
        *last = Some(Instant::now());
    }

    /// GET with our rate limit. MusicBrainz answers 503 when it's busy or we
    /// went too fast: wait a little and try again.
    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<reqwest::Response> {
        for attempt in 1..=3u32 {
            self.turn().await;
            let res = self
                .http
                .get(format!("{API}{path}"))
                .query(query)
                .send()
                .await
                .context("contacting MusicBrainz")?;
            match res.status() {
                reqwest::StatusCode::SERVICE_UNAVAILABLE if attempt < 3 => {
                    tokio::time::sleep(Duration::from_secs(2 * u64::from(attempt))).await;
                }
                s if s.is_success() => return Ok(res),
                s => bail!("MusicBrainz answered {s}"),
            }
        }
        unreachable!("the last attempt returns")
    }

    /// Release groups (albums) named `album`, by `artist` when it's a real
    /// name.
    pub async fn search(&self, album: &str, artist: Option<&str>) -> Result<Vec<ReleaseGroup>> {
        let mut query = format!("releasegroup:{}", phrase(album));
        if let Some(a) = artist.filter(|a| !is_placeholder_artist(a)) {
            query.push_str(&format!(" AND artist:{}", phrase(a)));
        }
        let res = self
            .get(
                "/release-group",
                &[("query", query.as_str()), ("fmt", "json"), ("limit", "8")],
            )
            .await?;
        let s: Search = res.json().await.context("reading MusicBrainz's answer")?;
        Ok(s.release_groups)
    }

    /// One release group by id (for "Fix match").
    pub async fn release_group(&self, id: &str) -> Result<ReleaseGroup> {
        if !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            bail!("not a MusicBrainz id: {id}");
        }
        let res = self
            .get(
                &format!("/release-group/{id}"),
                &[("fmt", "json"), ("inc", "artist-credits+tags")],
            )
            .await?;
        let mut rg: ReleaseGroup = res.json().await.context("reading MusicBrainz's answer")?;
        rg.score = 100;
        Ok(rg)
    }

    /// The release group's front cover, 500 px. `Ok(false)`: it has none.
    pub async fn download_cover(&self, id: &str, dest: &Path) -> Result<bool> {
        let res = self
            .http
            .get(format!("{COVERS}/release-group/{id}/front-500"))
            .send()
            .await
            .context("contacting the Cover Art Archive")?;
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(false);
        }
        if !res.status().is_success() {
            bail!("the Cover Art Archive answered {}", res.status());
        }
        super::save(dest, &res.bytes().await?).await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_picks() {
        let s: Search = serde_json::from_str(
            r#"{"release-groups":[
                {"id":"a","score":72,"title":"OK Computer OKNOTOK","first-release-date":"2017-06-23",
                 "artist-credit":[{"name":"Radiohead"}]},
                {"id":"b","score":100,"title":"OK Computer","first-release-date":"1997-05-21",
                 "artist-credit":[{"name":"Radiohead","joinphrase":" & "},{"name":"Friends"}],
                 "tags":[{"name":"rock","count":3},{"name":"alternative rock","count":9},{"name":"meh","count":0}]}
            ]}"#,
        )
        .unwrap();
        // The first result scores too low; the second is the album.
        let rg = pick(&s.release_groups).unwrap();
        assert_eq!(rg.id, "b");
        let m = rg.meta();
        assert_eq!(m.title.as_deref(), Some("OK Computer"));
        assert_eq!(m.creator.as_deref(), Some("Radiohead & Friends"));
        assert_eq!(m.year, Some(1997));
        assert_eq!(m.genres, ["alternative rock", "rock"]);
        assert_eq!(
            rg.candidate().poster_url.as_deref(),
            Some("https://coverartarchive.org/release-group/b/front-250")
        );
        assert!(pick(&s.release_groups[..1]).is_none());
    }

    #[test]
    fn queries() {
        assert_eq!(phrase(r#"Say "Hi" \o/"#), r#""Say \"Hi\" \\o/""#);
        assert!(is_placeholder_artist("Unknown artist"));
        assert!(is_placeholder_artist("Various Artists"));
        assert!(!is_placeholder_artist("Radiohead"));
    }
}
