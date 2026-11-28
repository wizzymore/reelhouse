//! Audiobooks from Audible's catalogue: the same unofficial, keyless catalogue
//! API Audiobookshelf uses (`api.audible.<tld>/1.0/catalog/products`).
//! Square covers up to 2400 px, narrators, series, publisher, rating.

use std::path::Path;

use anyhow::{Context, Result, bail};
use api_types::{GroupMeta, MatchCandidate};
use serde::Deserialize;

const RESPONSE_GROUPS: &str = "contributors,media,product_attrs,product_desc,product_extended_attrs,series,rating,category_ladders";
const IMAGE_SIZES: &str = "500,1024,2400";
/// Prefix of `GroupMeta::source_id` for Audible matches (Open Library's are
/// `/works/…`).
pub const ID_PREFIX: &str = "audible:";

/// Audible stores: setting value, API domain, name.
pub const STORES: &[(&str, &str, &str)] = &[
    ("us", "com", "United States"),
    ("uk", "co.uk", "United Kingdom"),
    ("ca", "ca", "Canada"),
    ("au", "com.au", "Australia"),
    ("de", "de", "Germany"),
    ("fr", "fr", "France"),
    ("it", "it", "Italy"),
    ("es", "es", "Spain"),
    ("in", "in", "India"),
    ("jp", "co.jp", "Japan"),
];

pub fn is_store(code: &str) -> bool {
    STORES.iter().any(|(c, _, _)| *c == code)
}

#[derive(Clone)]
pub struct Audible {
    http: reqwest::Client,
    domain: &'static str,
}

#[derive(Debug, Deserialize)]
struct Search {
    #[serde(default)]
    products: Vec<Product>,
}

#[derive(Debug, Deserialize)]
struct One {
    product: Product,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Product {
    pub asin: String,
    title: Option<String>,
    subtitle: Option<String>,
    #[serde(default)]
    authors: Vec<Person>,
    #[serde(default)]
    narrators: Vec<Person>,
    publisher_name: Option<String>,
    release_date: Option<String>,
    runtime_length_min: Option<u32>,
    publisher_summary: Option<String>,
    merchandising_summary: Option<String>,
    #[serde(default)]
    product_images: std::collections::HashMap<String, String>,
    #[serde(default)]
    series: Vec<Series>,
    rating: Option<Rating>,
    #[serde(default)]
    category_ladders: Vec<Ladder>,
}

#[derive(Debug, Clone, Deserialize)]
struct Person {
    name: String,
}

#[derive(Debug, Clone, Deserialize)]
struct Series {
    title: Option<String>,
    sequence: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Rating {
    overall_distribution: Option<Distribution>,
}

#[derive(Debug, Clone, Deserialize)]
struct Distribution {
    display_average_rating: Option<String>,
    num_ratings: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
struct Ladder {
    #[serde(default)]
    ladder: Vec<Category>,
}

#[derive(Debug, Clone, Deserialize)]
struct Category {
    name: String,
}

/// Audible's descriptions are HTML: plain text with paragraph breaks.
fn plain_text(html: &str) -> String {
    let mut out = String::new();
    let mut tag = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let t = tag.trim_start_matches('/').to_ascii_lowercase();
                if t.starts_with('p') || t.starts_with("br") || t.starts_with("li") {
                    out.push('\n');
                }
            }
            c if in_tag => tag.push(c),
            c => out.push(c),
        }
    }
    let out = out
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    // Collapse blank runs: paragraphs separated by one empty line.
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn names(p: &[Person]) -> Vec<String> {
    p.iter()
        .map(|p| p.name.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect()
}

impl Product {
    fn year(&self) -> Option<i32> {
        self.release_date
            .as_deref()
            .and_then(|d| d.get(..4))
            .and_then(|y| y.parse().ok())
    }

    /// The largest cover there is.
    pub fn cover_url(&self) -> Option<&str> {
        ["2400", "1024", "500"]
            .iter()
            .find_map(|s| self.product_images.get(*s))
            .map(String::as_str)
    }

    pub fn meta(&self) -> GroupMeta {
        let authors = names(&self.authors);
        let series = self.series.first();
        let mut genres: Vec<String> = Vec::new();
        for l in &self.category_ladders {
            // The most specific category of each ladder.
            if let Some(c) = l.ladder.last()
                && !genres.contains(&c.name)
            {
                genres.push(c.name.clone());
            }
        }
        genres.truncate(3);
        let rating = self
            .rating
            .as_ref()
            .and_then(|r| r.overall_distribution.as_ref());
        GroupMeta {
            source_id: format!("{ID_PREFIX}{}", self.asin),
            title: self.title.clone(),
            creator: authors.first().cloned(),
            year: self.year(),
            overview: self
                .publisher_summary
                .as_deref()
                .or(self.merchandising_summary.as_deref())
                .map(plain_text)
                .filter(|s| !s.is_empty()),
            genres,
            rating: rating
                .filter(|d| d.num_ratings.unwrap_or(0) >= 5)
                .and_then(|d| d.display_average_rating.as_deref()?.parse().ok()),
            authors,
            narrators: names(&self.narrators),
            series: series.and_then(|s| s.title.clone()),
            series_position: series
                .and_then(|s| s.sequence.clone())
                .filter(|s| !s.is_empty()),
            publisher: self.publisher_name.clone(),
            subtitle: self.subtitle.clone(),
            runtime_mins: self.runtime_length_min.filter(|m| *m > 0),
            version: super::BOOK_VERSION,
            ..Default::default()
        }
    }

    pub fn candidate(&self) -> MatchCandidate {
        MatchCandidate {
            id: format!("{ID_PREFIX}{}", self.asin),
            title: self.title.clone().unwrap_or_default(),
            creator: self.authors.first().map(|a| a.name.clone()),
            year: self.year(),
            overview: self
                .narrators
                .first()
                .map(|n| format!("Narrated by {}", n.name)),
            poster_url: self.product_images.get("500").cloned(),
            source: Some("Audible".into()),
        }
    }
}

/// Lowercase letters and digits only, for comparing titles.
fn simplify(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The best result: the first whose title matches what we searched for (it
/// may add "A Novel" or the like), else the first.
pub fn pick<'a>(products: &'a [Product], title: &str) -> Option<&'a Product> {
    let want = simplify(&super::openlibrary::clean_title(title));
    products
        .iter()
        .take(5)
        .find(|p| {
            let t = simplify(p.title.as_deref().unwrap_or_default());
            !want.is_empty()
                && (t == want || t.starts_with(&want) || want.starts_with(&t) && !t.is_empty())
        })
        .or(products.first())
}

/// "George R. R. Martin, Elio M. García Jr." → "George R. R. Martin": the
/// search wants one name.
pub fn first_author(tag: &str) -> &str {
    tag.split([',', ';', '&', '/']).next().unwrap_or(tag).trim()
}

impl Audible {
    /// `store`: one of [`STORES`] (unknown ones mean the US store).
    pub fn new(http: reqwest::Client, store: &str) -> Self {
        let domain = STORES
            .iter()
            .find(|(c, _, _)| *c == store)
            .map_or("com", |(_, d, _)| *d);
        Self { http, domain }
    }

    fn api(&self) -> String {
        format!("https://api.audible.{}/1.0/catalog/products", self.domain)
    }

    pub async fn search(&self, title: &str, author: Option<&str>) -> Result<Vec<Product>> {
        let mut q = vec![
            ("title", super::openlibrary::clean_title(title)),
            ("num_results", "10".into()),
            ("products_sort_by", "Relevance".into()),
            ("response_groups", RESPONSE_GROUPS.into()),
            ("image_sizes", IMAGE_SIZES.into()),
        ];
        if let Some(a) = author.map(first_author).filter(|a| {
            let l = a.to_lowercase();
            !a.is_empty() && l != "unknown author" && l != "unknown artist"
        }) {
            q.push(("author", a.to_string()));
        }
        let res = self
            .http
            .get(self.api())
            .query(&q)
            .send()
            .await
            .context("contacting Audible")?;
        if !res.status().is_success() {
            bail!("Audible answered {}", res.status());
        }
        let s: Search = res.json().await.context("reading Audible's answer")?;
        // Podcasts and other non-books sometimes come along; they have no
        // authors.
        Ok(s.products
            .into_iter()
            .filter(|p| !p.authors.is_empty())
            .collect())
    }

    /// One product by ASIN (for "Fix match").
    pub async fn product(&self, asin: &str) -> Result<Product> {
        if asin.is_empty() || !asin.chars().all(|c| c.is_ascii_alphanumeric()) {
            bail!("not an Audible id: {asin}");
        }
        let res = self
            .http
            .get(format!("{}/{asin}", self.api()))
            .query(&[
                ("response_groups", RESPONSE_GROUPS),
                ("image_sizes", IMAGE_SIZES),
            ])
            .send()
            .await
            .context("contacting Audible")?;
        if !res.status().is_success() {
            bail!("Audible answered {}", res.status());
        }
        let one: One = res.json().await.context("reading Audible's answer")?;
        Ok(one.product)
    }

    /// Download the cover; `Ok(false)`: the product has none.
    pub async fn download_cover(&self, product: &Product, dest: &Path) -> Result<bool> {
        let Some(url) = product.cover_url() else {
            return Ok(false);
        };
        // Only Amazon's image servers.
        let host_ok = url
            .strip_prefix("https://")
            .and_then(|r| r.split('/').next())
            .is_some_and(|h| {
                h.ends_with(".media-amazon.com") || h.ends_with(".ssl-images-amazon.com")
            });
        if !host_ok {
            bail!("unexpected cover address {url}");
        }
        let res = self
            .http
            .get(url)
            .send()
            .await
            .context("downloading the cover")?;
        if !res.status().is_success() {
            bail!("Audible's image server answered {}", res.status());
        }
        super::save(dest, &res.bytes().await?).await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"products":[
      {"asin":"B0B4F2Z2Q1","title":"The Rise of the Dragon","subtitle":"An Illustrated History of the Targaryen Dynasty, Volume One",
       "authors":[{"name":"George R. R. Martin"},{"name":"Elio M. García Jr."}],
       "narrators":[{"name":"Simon Vance"}],"publisher_name":"Random House Audio","release_date":"2022-10-25",
       "runtime_length_min":585,
       "publisher_summary":"<p><b>The definitive history</b> of House Targaryen &amp; more.</p><p>Second&nbsp;paragraph.</p>",
       "product_images":{"500":"https://m.media-amazon.com/images/I/a._SL500_.jpg","2400":"https://m.media-amazon.com/images/I/a._SL2400_.jpg"},
       "series":[{"title":"The Targaryen Dynasty","sequence":"1"}],
       "rating":{"overall_distribution":{"display_average_rating":"4.6","num_ratings":1200}},
       "category_ladders":[{"ladder":[{"name":"Literature & Fiction"},{"name":"Fantasy"}]},{"ladder":[{"name":"History"}]}]},
      {"asin":"PODCAST1","title":"Dragon Talk","authors":[]}
    ]}"#;

    #[test]
    fn product_to_meta() {
        let s: Search = serde_json::from_str(SAMPLE).unwrap();
        let p = &s.products[0];
        let m = p.meta();
        assert_eq!(m.source_id, "audible:B0B4F2Z2Q1");
        assert_eq!(m.creator.as_deref(), Some("George R. R. Martin"));
        assert_eq!(m.authors.len(), 2);
        assert_eq!(m.narrators, ["Simon Vance"]);
        assert_eq!(m.series.as_deref(), Some("The Targaryen Dynasty"));
        assert_eq!(m.series_position.as_deref(), Some("1"));
        assert_eq!(m.year, Some(2022));
        assert_eq!(m.rating, Some(4.6));
        assert_eq!(m.runtime_mins, Some(585));
        assert_eq!(m.genres, ["Fantasy", "History"]);
        assert_eq!(
            m.overview.as_deref(),
            Some("The definitive history of House Targaryen & more.\n\nSecond paragraph.")
        );
        assert_eq!(
            p.cover_url(),
            Some("https://m.media-amazon.com/images/I/a._SL2400_.jpg")
        );
        let c = p.candidate();
        assert_eq!(c.overview.as_deref(), Some("Narrated by Simon Vance"));
        assert_eq!(c.source.as_deref(), Some("Audible"));
    }

    #[test]
    fn picks_the_title() {
        let mut s: Search = serde_json::from_str(SAMPLE).unwrap();
        s.products.reverse(); // the podcast first
        let p = pick(&s.products, "The Rise of the Dragon (Unabridged)").unwrap();
        assert_eq!(p.asin, "B0B4F2Z2Q1");
        assert_eq!(
            first_author("George R. R. Martin, Elio M. García Jr."),
            "George R. R. Martin"
        );
        assert_eq!(first_author("A & B"), "A");
        assert!(is_store("uk") && !is_store("xx"));
        let http = super::super::http().unwrap();
        assert_eq!(
            Audible::new(http.clone(), "uk").api(),
            "https://api.audible.co.uk/1.0/catalog/products"
        );
        assert_eq!(Audible::new(http, "zz").domain, "com");
    }
}
