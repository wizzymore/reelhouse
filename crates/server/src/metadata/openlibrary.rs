//! Books from Open Library (<https://openlibrary.org/developers/api>): no
//! key; covers from covers.openlibrary.org.

use std::path::Path;

use anyhow::{Context, Result, bail};
use api_types::{GroupMeta, MatchCandidate};
use serde::Deserialize;

const API: &str = "https://openlibrary.org";
const COVERS: &str = "https://covers.openlibrary.org/b/id";

#[derive(Clone)]
pub struct OpenLibrary {
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct Search {
    #[serde(default)]
    docs: Vec<Doc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Doc {
    /// `/works/OL…W`
    pub key: String,
    title: String,
    #[serde(default)]
    author_name: Vec<String>,
    first_publish_year: Option<i32>,
    cover_i: Option<i64>,
    #[serde(default)]
    subject: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Work {
    title: Option<String>,
    description: Option<Description>,
    #[serde(default)]
    subjects: Vec<String>,
    #[serde(default)]
    covers: Vec<i64>,
    first_publish_date: Option<String>,
}

/// Open Library stores descriptions as text or as `{type, value}`.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Description {
    Text(String),
    Typed { value: String },
}

impl Description {
    fn text(self) -> String {
        match self {
            Self::Text(s) | Self::Typed { value: s } => s,
        }
    }
}

/// Audiobook titles carry edition notes the book's record doesn't:
/// "Dune (Unabridged)", "Project Hail Mary [Dramatized Adaptation]".
pub fn clean_title(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() {
        title.trim().to_string()
    } else {
        out
    }
}

fn is_placeholder_author(a: &str) -> bool {
    let a = a.trim().to_lowercase();
    a.is_empty() || a == "unknown author" || a == "unknown artist"
}

/// Subjects are long and noisy ("Fiction, science fiction, general");
/// a few short ones serve as genres.
fn genres(subjects: &[String]) -> Vec<String> {
    // Library bookkeeping, not what the book is about.
    const NOT_GENRES: &[&str] = &[
        "reviewed",
        "accessible book",
        "protected daisy",
        "in library",
        "large type",
        "open library",
        "staff picks",
        "lending library",
        "award",
        "bestseller",
    ];
    subjects
        .iter()
        .filter(|s| s.len() <= 30 && !s.contains("--") && !s.contains(':'))
        .filter(|s| {
            let l = s.to_lowercase();
            !NOT_GENRES.iter().any(|n| l.contains(n))
        })
        .take(4)
        .cloned()
        .collect()
}

impl Doc {
    pub fn candidate(&self) -> MatchCandidate {
        MatchCandidate {
            id: self.key.clone(),
            title: self.title.clone(),
            creator: self.author_name.first().cloned(),
            year: self.first_publish_year,
            overview: None,
            poster_url: self.cover_i.map(|c| format!("{COVERS}/{c}-M.jpg")),
            source: Some("Open Library".into()),
        }
    }
}

/// The first result with a cover among the top three, else the first.
pub fn pick(docs: &[Doc]) -> Option<&Doc> {
    docs.iter()
        .take(3)
        .find(|d| d.cover_i.is_some())
        .or(docs.first())
}

impl OpenLibrary {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    pub async fn search(&self, title: &str, author: Option<&str>) -> Result<Vec<Doc>> {
        let mut q = vec![
            ("title", clean_title(title)),
            ("limit", "8".into()),
            (
                "fields",
                "key,title,author_name,first_publish_year,cover_i,subject".into(),
            ),
        ];
        if let Some(a) = author.filter(|a| !is_placeholder_author(a)) {
            q.push(("author", a.to_string()));
        }
        let res = self
            .http
            .get(format!("{API}/search.json"))
            .query(&q)
            .send()
            .await
            .context("contacting Open Library")?;
        if !res.status().is_success() {
            bail!("Open Library answered {}", res.status());
        }
        let s: Search = res.json().await.context("reading Open Library's answer")?;
        Ok(s.docs)
    }

    /// Details of a work (`/works/OL…W`): the search result plus its
    /// description. `doc`: the search result, when there is one.
    pub async fn work(&self, key: &str, doc: Option<&Doc>) -> Result<(GroupMeta, Option<i64>)> {
        if !key.starts_with("/works/") || key.contains("..") {
            bail!("not an Open Library work: {key}");
        }
        let res = self
            .http
            .get(format!("{API}{key}.json"))
            .send()
            .await
            .context("contacting Open Library")?;
        if !res.status().is_success() {
            bail!("Open Library answered {}", res.status());
        }
        let w: Work = res.json().await.context("reading Open Library's answer")?;
        let cover = doc
            .and_then(|d| d.cover_i)
            .or_else(|| w.covers.iter().copied().find(|c| *c > 0));
        let subjects = doc
            .map(|d| d.subject.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or(w.subjects);
        let year = doc.and_then(|d| d.first_publish_year).or_else(|| {
            w.first_publish_date
                .as_deref()
                .and_then(|d| d.rsplit(' ').next())
                .and_then(|y| y.parse().ok())
        });
        Ok((
            GroupMeta {
                id: 0,
                source_id: key.to_string(),
                title: doc.map(|d| d.title.clone()).or(w.title),
                creator: doc.and_then(|d| d.author_name.first().cloned()),
                year,
                overview: w
                    .description
                    .map(Description::text)
                    .map(|d| d.trim().to_string())
                    .filter(|d| !d.is_empty()),
                genres: genres(&subjects),
                authors: doc.map(|d| d.author_name.clone()).unwrap_or_default(),
                version: super::BOOK_VERSION,
                ..Default::default()
            },
            cover,
        ))
    }

    /// Cover `id`, large. `Ok(false)`: none.
    pub async fn download_cover(&self, id: i64, dest: &Path) -> Result<bool> {
        // `?default=false`: a 404 instead of a blank placeholder.
        let res = self
            .http
            .get(format!("{COVERS}/{id}-L.jpg?default=false"))
            .send()
            .await
            .context("contacting Open Library covers")?;
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(false);
        }
        if !res.status().is_success() {
            bail!("Open Library covers answered {}", res.status());
        }
        super::save(dest, &res.bytes().await?).await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_lose_edition_notes() {
        assert_eq!(clean_title("Dune (Unabridged)"), "Dune");
        assert_eq!(
            clean_title("Project Hail Mary [Dramatized Adaptation] "),
            "Project Hail Mary"
        );
        assert_eq!(clean_title("(Untitled)"), "(Untitled)");
        assert!(is_placeholder_author("Unknown author"));
    }

    #[test]
    fn parses_search_and_descriptions() {
        let s: Search = serde_json::from_str(
            r#"{"docs":[
                {"key":"/works/OL1W","title":"Dune","author_name":["Frank Herbert"],"first_publish_year":1965},
                {"key":"/works/OL2W","title":"Dune","author_name":["Frank Herbert"],"first_publish_year":1965,
                 "cover_i":123,"subject":["Science fiction","Fiction, science fiction, general","New York Times reviewed","Dune (Imaginary place)"]}
            ]}"#,
        )
        .unwrap();
        let d = pick(&s.docs).unwrap();
        assert_eq!(d.key, "/works/OL2W", "the one with a cover");
        assert_eq!(
            genres(&d.subject),
            ["Science fiction", "Dune (Imaginary place)"]
        );
        let c = d.candidate();
        assert_eq!(c.creator.as_deref(), Some("Frank Herbert"));
        assert_eq!(
            c.poster_url.as_deref(),
            Some("https://covers.openlibrary.org/b/id/123-M.jpg")
        );

        let w: Work =
            serde_json::from_str(r#"{"description":{"type":"/type/text","value":" Arrakis. "}}"#)
                .unwrap();
        assert_eq!(w.description.unwrap().text(), " Arrakis. ");
        let w: Work = serde_json::from_str(r#"{"description":"Plain."}"#).unwrap();
        assert_eq!(w.description.unwrap().text(), "Plain.");
    }
}
