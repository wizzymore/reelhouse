//! The Movie Database (TMDB) API v3: search, details and pictures.
//! <https://developer.themoviedb.org/reference>

use std::path::Path;

use anyhow::{Context, Result, bail};
use api_types::{CastMember, GroupMeta, ItemMeta, MatchCandidate};
use serde::Deserialize;
use serde::de::DeserializeOwned;

const API: &str = "https://api.themoviedb.org/3";
const IMAGES: &str = "https://image.tmdb.org/t/p";
const LANGUAGE: &str = "en-US";

/// A request TMDB refused because of the key: no point trying more.
#[derive(Debug)]
pub struct BadKey;

impl std::fmt::Display for BadKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TMDB rejected the API key")
    }
}

impl std::error::Error for BadKey {}

#[derive(Clone)]
pub struct Tmdb {
    http: reqwest::Client,
    key: String,
}

#[derive(Debug, Deserialize)]
struct Page<T> {
    results: Vec<T>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchResult {
    pub id: i64,
    /// Movies.
    pub title: Option<String>,
    /// Shows.
    pub name: Option<String>,
    pub release_date: Option<String>,
    pub first_air_date: Option<String>,
    pub overview: Option<String>,
    pub poster_path: Option<String>,
}

impl SearchResult {
    fn year(&self) -> Option<i32> {
        year_of(
            self.release_date
                .as_deref()
                .or(self.first_air_date.as_deref()),
        )
    }

    pub fn candidate(&self) -> MatchCandidate {
        MatchCandidate {
            id: self.id.to_string(),
            title: self
                .title
                .clone()
                .or_else(|| self.name.clone())
                .unwrap_or_default(),
            creator: None,
            year: self.year(),
            overview: self.overview.clone().filter(|o| !o.is_empty()),
            poster_url: self
                .poster_path
                .as_ref()
                .map(|p| format!("{IMAGES}/w185{p}")),
            source: None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Genre {
    name: String,
}

#[derive(Debug, Deserialize)]
struct MovieDetails {
    id: i64,
    title: Option<String>,
    release_date: Option<String>,
    overview: Option<String>,
    tagline: Option<String>,
    #[serde(default)]
    genres: Vec<Genre>,
    vote_average: Option<f32>,
    vote_count: Option<u32>,
    runtime: Option<u32>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    belongs_to_collection: Option<Collection>,
    /// `append_to_response=credits,recommendations,similar`
    credits: Option<Credits>,
    recommendations: Option<Page<Related>>,
    similar: Option<Page<Related>>,
}

#[derive(Debug, Deserialize)]
struct Collection {
    id: i64,
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Credits {
    #[serde(default)]
    cast: Vec<Actor>,
    #[serde(default)]
    crew: Vec<Crew>,
}

#[derive(Debug, Deserialize)]
struct Actor {
    name: String,
    character: Option<String>,
    profile_path: Option<String>,
    /// `aggregate_credits` (shows): the roles over all episodes.
    #[serde(default)]
    roles: Vec<Role>,
}

#[derive(Debug, Deserialize)]
struct Role {
    character: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Crew {
    name: String,
    job: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Related {
    id: i64,
}

#[derive(Debug, Deserialize)]
struct ShowDetails {
    id: i64,
    name: Option<String>,
    first_air_date: Option<String>,
    overview: Option<String>,
    #[serde(default)]
    genres: Vec<Genre>,
    vote_average: Option<f32>,
    vote_count: Option<u32>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    /// `append_to_response=aggregate_credits`
    aggregate_credits: Option<Credits>,
}

/// Cast members shown per movie or show.
const CAST: usize = 15;

fn cast(credits: &Credits) -> Vec<CastMember> {
    credits
        .cast
        .iter()
        .take(CAST)
        .map(|a| CastMember {
            name: a.name.clone(),
            character: text(
                a.character
                    .clone()
                    .or_else(|| a.roles.iter().find_map(|r| r.character.clone())),
            ),
            photo: a.profile_path.clone().filter(|p| is_image_file(p)),
        })
        .collect()
}

/// `/abc123.jpg`: a TMDB picture file name (also what our image proxy
/// accepts).
pub fn is_image_file(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(|f| {
        let (stem, ext) = f.rsplit_once('.').unwrap_or(("", ""));
        !stem.is_empty()
            && stem
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            && matches!(ext, "jpg" | "png")
    })
}

#[derive(Debug, Deserialize)]
struct Season {
    #[serde(default)]
    episodes: Vec<EpisodeDetails>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EpisodeDetails {
    pub episode_number: u32,
    name: Option<String>,
    overview: Option<String>,
    air_date: Option<String>,
    vote_average: Option<f32>,
    vote_count: Option<u32>,
    runtime: Option<u32>,
    still_path: Option<String>,
}

/// What to download for a match.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pictures {
    pub poster: Option<String>,
    pub backdrop: Option<String>,
}

fn year_of(date: Option<&str>) -> Option<i32> {
    date.and_then(|d| d.get(..4)).and_then(|y| y.parse().ok())
}

fn text(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// A score is only worth showing with some votes behind it.
fn rating(avg: Option<f32>, votes: Option<u32>) -> Option<f32> {
    avg.filter(|r| *r > 0.0 && votes.unwrap_or(0) >= 5)
        .map(|r| (r * 10.0).round() / 10.0)
}

/// The best search result for a title from a file name. TMDB orders
/// results by relevance; the year (when the file has one) picks among the
/// first few, as remakes share titles.
pub fn pick(results: &[SearchResult], year: Option<i32>) -> Option<&SearchResult> {
    let top = &results[..results.len().min(5)];
    if let Some(y) = year {
        if let Some(r) = top.iter().find(|r| r.year() == Some(y)) {
            return Some(r);
        }
        // Release dates differ by country; a film can be listed a year off.
        if let Some(r) = top
            .iter()
            .find(|r| r.year().is_some_and(|ry| (ry - y).abs() == 1))
        {
            return Some(r);
        }
    }
    results.first()
}

/// `true` for a v4 "API Read Access Token" (a JWT), sent as a bearer token;
/// otherwise it's a v3 API key, sent as a query parameter.
fn is_token(key: &str) -> bool {
    key.starts_with("eyJ")
}

impl Tmdb {
    pub fn new(http: reqwest::Client, key: String) -> Self {
        Self {
            http,
            key: key.trim().to_string(),
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T> {
        let mut req = self
            .http
            .get(format!("{API}{path}"))
            .query(&[("language", LANGUAGE)])
            .query(query);
        req = if is_token(&self.key) {
            req.bearer_auth(&self.key)
        } else {
            req.query(&[("api_key", &self.key)])
        };
        let res = req.send().await.context("contacting TMDB")?;
        match res.status() {
            s if s.is_success() => Ok(res.json().await.context("reading TMDB's answer")?),
            reqwest::StatusCode::UNAUTHORIZED => Err(BadKey.into()),
            s => bail!("TMDB answered {s} for {path}"),
        }
    }

    /// Fails with [`BadKey`] if TMDB doesn't accept the key.
    pub async fn check_key(&self) -> Result<()> {
        let _: serde_json::Value = self.get("/configuration", &[]).await?;
        Ok(())
    }

    pub async fn search_movies(&self, title: &str, year: Option<i32>) -> Result<Vec<SearchResult>> {
        let mut q = vec![
            ("query", title.to_string()),
            ("include_adult", "false".into()),
        ];
        if let Some(y) = year {
            q.push(("year", y.to_string()));
        }
        let page: Page<SearchResult> = self.get("/search/movie", &q).await?;
        if page.results.is_empty() && year.is_some() {
            // The file's year may be wrong (or the re-release's).
            return Box::pin(self.search_movies(title, None)).await;
        }
        Ok(page.results)
    }

    pub async fn search_shows(&self, title: &str, year: Option<i32>) -> Result<Vec<SearchResult>> {
        let mut q = vec![
            ("query", title.to_string()),
            ("include_adult", "false".into()),
        ];
        if let Some(y) = year {
            q.push(("first_air_date_year", y.to_string()));
        }
        let page: Page<SearchResult> = self.get("/search/tv", &q).await?;
        Ok(page.results)
    }

    pub async fn movie(&self, id: i64) -> Result<(ItemMeta, Pictures)> {
        let d: MovieDetails = self
            .get(
                &format!("/movie/{id}"),
                &[(
                    "append_to_response",
                    "credits,recommendations,similar".into(),
                )],
            )
            .await?;
        let pictures = Pictures {
            poster: d.poster_path,
            backdrop: d.backdrop_path,
        };
        let credits = d.credits.unwrap_or_default();
        let mut related: Vec<i64> = d
            .recommendations
            .into_iter()
            .chain(d.similar)
            .flat_map(|p| p.results)
            .map(|r| r.id)
            .collect();
        related.sort_unstable();
        related.dedup();
        Ok((
            ItemMeta {
                tmdb_id: d.id,
                title: text(d.title),
                year: year_of(d.release_date.as_deref()),
                overview: text(d.overview),
                tagline: text(d.tagline),
                genres: d.genres.into_iter().map(|g| g.name).collect(),
                rating: rating(d.vote_average, d.vote_count),
                runtime_mins: d.runtime.filter(|r| *r > 0),
                has_poster: pictures.poster.is_some(),
                has_backdrop: pictures.backdrop.is_some(),
                locked: false,
                cast: cast(&credits),
                directors: credits
                    .crew
                    .iter()
                    .filter(|c| c.job.as_deref() == Some("Director"))
                    .map(|c| c.name.clone())
                    .collect(),
                collection: d
                    .belongs_to_collection
                    .as_ref()
                    .and_then(|c| text(c.name.clone())),
                collection_id: d.belongs_to_collection.map(|c| c.id),
                related,
                version: super::META_VERSION,
            },
            pictures,
        ))
    }

    pub async fn show(&self, id: i64) -> Result<(GroupMeta, Pictures)> {
        let d: ShowDetails = self
            .get(
                &format!("/tv/{id}"),
                &[("append_to_response", "aggregate_credits".into())],
            )
            .await?;
        let pictures = Pictures {
            poster: d.poster_path,
            backdrop: d.backdrop_path,
        };
        Ok((
            GroupMeta {
                id: 0,
                source_id: d.id.to_string(),
                title: text(d.name),
                creator: None,
                year: year_of(d.first_air_date.as_deref()),
                overview: text(d.overview),
                genres: d.genres.into_iter().map(|g| g.name).collect(),
                rating: rating(d.vote_average, d.vote_count),
                has_poster: pictures.poster.is_some(),
                has_backdrop: pictures.backdrop.is_some(),
                locked: false,
                cast: d.aggregate_credits.as_ref().map(cast).unwrap_or_default(),
                version: super::META_VERSION,
                ..Default::default()
            },
            pictures,
        ))
    }

    /// The episodes of a season (empty if TMDB doesn't know the season).
    pub async fn season(&self, show_id: i64, season: u32) -> Result<Vec<EpisodeDetails>> {
        match self
            .get::<Season>(&format!("/tv/{show_id}/season/{season}"), &[])
            .await
        {
            Ok(s) => Ok(s.episodes),
            Err(e) if format!("{e}").contains("404") => Ok(vec![]),
            Err(e) => Err(e),
        }
    }

    /// Download a picture (`size`: `w500`, `w1280`, ...) to `dest`.
    pub async fn download(&self, path: &str, size: &str, dest: &Path) -> Result<()> {
        download_image(&self.http, path, size, dest).await
    }
}

/// A picture from TMDB's image server (no key needed).
pub async fn download_image(
    http: &reqwest::Client,
    path: &str,
    size: &str,
    dest: &Path,
) -> Result<()> {
    let res = http
        .get(format!("{IMAGES}/{size}{path}"))
        .send()
        .await
        .context("downloading a picture from TMDB")?;
    if !res.status().is_success() {
        bail!("TMDB image server answered {}", res.status());
    }
    super::save(dest, &res.bytes().await?).await
}

impl EpisodeDetails {
    /// `show_tmdb_id`: the show's TMDB id (an episode has none of its own
    /// that's useful here).
    pub fn meta(&self, show_tmdb_id: i64) -> (ItemMeta, Pictures) {
        let pictures = Pictures {
            poster: None,
            backdrop: self.still_path.clone(),
        };
        (
            ItemMeta {
                tmdb_id: show_tmdb_id,
                title: text(self.name.clone()),
                year: year_of(self.air_date.as_deref()),
                overview: text(self.overview.clone()),
                tagline: None,
                genres: vec![],
                rating: rating(self.vote_average, self.vote_count),
                runtime_mins: self.runtime.filter(|r| *r > 0),
                has_poster: false,
                has_backdrop: pictures.backdrop.is_some(),
                ..Default::default()
            },
            pictures,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn results(json: &str) -> Vec<SearchResult> {
        serde_json::from_str::<Page<SearchResult>>(json)
            .unwrap()
            .results
    }

    #[test]
    fn picks_by_year_among_the_top_results() {
        let r = results(
            r#"{"results":[
                {"id":1,"title":"Dune","release_date":"2021-09-15","poster_path":"/a.jpg"},
                {"id":2,"title":"Dune","release_date":"1984-12-14","poster_path":null},
                {"id":3,"title":"Dune: Part Two","release_date":"2024-02-27"}
            ]}"#,
        );
        assert_eq!(pick(&r, Some(1984)).unwrap().id, 2);
        assert_eq!(pick(&r, Some(2021)).unwrap().id, 1);
        assert_eq!(pick(&r, Some(1985)).unwrap().id, 2, "a year off");
        assert_eq!(
            pick(&r, Some(1950)).unwrap().id,
            1,
            "else the most relevant"
        );
        assert_eq!(pick(&r, None).unwrap().id, 1);
        assert!(pick(&[], Some(2000)).is_none());

        let c = r[0].candidate();
        assert_eq!(
            (c.title.as_str(), c.year, c.poster_url.as_deref()),
            (
                "Dune",
                Some(2021),
                Some("https://image.tmdb.org/t/p/w185/a.jpg")
            )
        );
    }

    #[test]
    fn shows_use_name_and_first_air_date() {
        let r = results(
            r#"{"results":[{"id":1399,"name":"Game of Thrones","first_air_date":"2011-04-17","overview":""}]}"#,
        );
        let c = r[0].candidate();
        assert_eq!((c.title.as_str(), c.year), ("Game of Thrones", Some(2011)));
        assert_eq!(c.overview, None, "empty overviews are dropped");
    }

    #[test]
    fn details_become_meta() {
        let d: MovieDetails = serde_json::from_str(
            r#"{"id":120,"title":"The Lord of the Rings: The Fellowship of the Ring",
                "release_date":"2001-12-18","overview":"Young hobbit Frodo...","tagline":" ",
                "genres":[{"id":12,"name":"Adventure"},{"id":14,"name":"Fantasy"}],
                "vote_average":8.416,"vote_count":26000,"runtime":179,
                "poster_path":"/p.jpg","backdrop_path":null}"#,
        )
        .unwrap();
        assert_eq!(d.genres.len(), 2);
        assert_eq!(rating(d.vote_average, d.vote_count), Some(8.4));
        assert_eq!(rating(Some(9.0), Some(2)), None, "too few votes");
        assert_eq!(text(d.tagline), None);
        assert_eq!(year_of(d.release_date.as_deref()), Some(2001));

        let e: EpisodeDetails = serde_json::from_str(
            r#"{"episode_number":3,"name":"Lord Snow","overview":"","air_date":"2011-05-01",
                "vote_average":8.1,"vote_count":200,"runtime":58,"still_path":"/s.jpg"}"#,
        )
        .unwrap();
        let (m, p) = e.meta(1399);
        assert_eq!(m.title.as_deref(), Some("Lord Snow"));
        assert_eq!(
            (m.tmdb_id, m.has_backdrop, m.has_poster),
            (1399, true, false)
        );
        assert_eq!(p.backdrop.as_deref(), Some("/s.jpg"));
    }

    #[test]
    fn credits_collection_and_related() {
        let d: MovieDetails = serde_json::from_str(
            r#"{"id":120,"title":"F","belongs_to_collection":{"id":119,"name":"The Lord of the Rings Collection"},
                "credits":{"cast":[{"name":"Elijah Wood","character":"Frodo","profile_path":"/7UK.jpg"},
                                   {"name":"X","character":"","profile_path":"/../etc/passwd"}],
                           "crew":[{"name":"Peter Jackson","job":"Director"},{"name":"Y","job":"Editor"}]},
                "recommendations":{"results":[{"id":121},{"id":122}]},
                "similar":{"results":[{"id":122},{"id":500}]}}"#,
        )
        .unwrap();
        let credits = d.credits.unwrap();
        let c = cast(&credits);
        assert_eq!(c[0].character.as_deref(), Some("Frodo"));
        assert_eq!(c[0].photo.as_deref(), Some("/7UK.jpg"));
        assert_eq!(c[1].character, None);
        assert_eq!(c[1].photo, None, "only plain TMDB file names");
        assert_eq!(d.belongs_to_collection.unwrap().id, 119);

        // Shows: the character comes from the roles.
        let s: Credits = serde_json::from_str(
            r#"{"cast":[{"name":"Emilia Clarke","roles":[{"character":"Daenerys Targaryen"}]}]}"#,
        )
        .unwrap();
        assert_eq!(cast(&s)[0].character.as_deref(), Some("Daenerys Targaryen"));

        assert!(is_image_file("/abc_D-1.jpg"));
        assert!(!is_image_file("abc.jpg"));
        assert!(!is_image_file("/a/b.jpg"));
        assert!(!is_image_file("/a.gif"));
    }

    #[test]
    fn keys_and_tokens() {
        assert!(is_token("eyJhbGciOiJIUzI1NiJ9.e30.x"));
        assert!(!is_token("0123456789abcdef0123456789abcdef"));
    }
}
