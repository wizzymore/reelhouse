//! Turn file names like `The.Show.S02E05.1080p.WEB.mkv` or
//! `Some Movie (2019) [2160p].mkv` into titles.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Movie {
        title: String,
        year: Option<i32>,
    },
    Episode {
        show: String,
        season: u32,
        episode: u32,
        title: Option<String>,
    },
}

static EPISODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?P<show>.*?)[\s._\-\[(]*(?:s(?P<s>\d{1,2})[\s._\-]?e(?P<e>\d{1,3})|(?P<s2>\d{1,2})x(?P<e2>\d{2,3}))(?:[\s._\-]+(?P<rest>.*))?$").unwrap()
});
static YEAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<title>.+?)[\s._\-(\[]+(?P<year>(?:19|20)\d{2})(?:[\s._\-)\]]|$)").unwrap()
});
static JUNK: LazyLock<Regex> = LazyLock::new(|| {
    // At the start too: the part after `S01E02` may begin with the tags.
    Regex::new(r"(?i)(?:^|[\s._\-\[(])(?:2160p|1080p|1080i|720p|576p|480p|4k|uhd|hdr10?|dv|bluray|blu-ray|bdrip|brrip|web-?dl|webrip|web|hdtv|dvdrip|remux|x26[45]|h\.?26[45]|hevc|av1|aac|ac3|dts|atmos|truehd|proper|repack|extended|unrated)(?:[\s._\-)\]]|$).*$").unwrap()
});
static SEASON_DIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(season|series|staffel|saison)[\s._\-]*\d+$|^s\d{1,2}$").unwrap()
});

fn clean(s: &str) -> String {
    let s = JUNK.replace(s, "");
    let s = s.replace(['.', '_'], " ");
    let s = s.trim_matches(|c: char| c.is_whitespace() || "-[](){}".contains(c));
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse a path into a movie or an episode, based on the file name (and the
/// folder names for episodes that don't name their show).
pub fn parse(path: &Path) -> Parsed {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();

    if let Some(c) = EPISODE.captures(stem) {
        let season = c
            .name("s")
            .or(c.name("s2"))
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(1);
        let episode = c
            .name("e")
            .or(c.name("e2"))
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(1);
        let mut show = clean(c.name("show").map_or("", |m| m.as_str()));
        if show.is_empty() {
            show = show_from_dirs(path).unwrap_or_else(|| "Unknown show".into());
        }
        let title = c
            .name("rest")
            .map(|m| clean(m.as_str()))
            .filter(|t| !t.is_empty());
        return Parsed::Episode {
            show,
            season,
            episode,
            title,
        };
    }

    if let Some(c) = YEAR.captures(stem) {
        return Parsed::Movie {
            title: clean(&c["title"]),
            year: c["year"].parse().ok(),
        };
    }
    let title = clean(stem);
    Parsed::Movie {
        title: if title.is_empty() {
            stem.to_string()
        } else {
            title
        },
        year: None,
    }
}

/// `/tv/Show Name/Season 1/01.mkv` → `Show Name`.
fn show_from_dirs(path: &Path) -> Option<String> {
    let mut dir = path.parent()?;
    let name = dir.file_name()?.to_str()?;
    if SEASON_DIR.is_match(name) {
        dir = dir.parent()?;
    }
    let show = clean(dir.file_name()?.to_str()?);
    (!show.is_empty()).then_some(show)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Parsed {
        parse(Path::new(s))
    }

    #[test]
    fn episode_with_only_release_tags_has_no_title() {
        assert_eq!(
            p("/tv/We.Are.All.Trying.Here.S01E01.1080p.NF.WEB-DL.AAC2.0.H.264-EDITH.mkv"),
            Parsed::Episode {
                show: "We Are All Trying Here".into(),
                season: 1,
                episode: 1,
                title: None,
            }
        );
        assert_eq!(
            p("/tv/Show.S02E03.The.Title.720p.WEB.mkv"),
            Parsed::Episode {
                show: "Show".into(),
                season: 2,
                episode: 3,
                title: Some("The Title".into()),
            }
        );
    }

    #[test]
    fn movies() {
        assert_eq!(
            p("/m/Some.Movie.2019.1080p.BluRay.x264.mkv"),
            Parsed::Movie {
                title: "Some Movie".into(),
                year: Some(2019)
            }
        );
        assert_eq!(
            p("/m/Another Film (2004) [2160p].mkv"),
            Parsed::Movie {
                title: "Another Film".into(),
                year: Some(2004)
            }
        );
        assert_eq!(
            p("/m/home_video.mp4"),
            Parsed::Movie {
                title: "home video".into(),
                year: None
            }
        );
        // A year-like number that is the title itself.
        assert_eq!(
            p("/m/2012.2009.mkv"),
            Parsed::Movie {
                title: "2012".into(),
                year: Some(2009)
            }
        );
    }

    #[test]
    fn episodes() {
        assert_eq!(
            p("/tv/The.Show.S02E05.Pilot.Part.Two.720p.WEB.mkv"),
            Parsed::Episode {
                show: "The Show".into(),
                season: 2,
                episode: 5,
                title: Some("Pilot Part Two".into())
            }
        );
        assert_eq!(
            p("/tv/Show Name/Season 03/1x02.mkv"),
            Parsed::Episode {
                show: "Show Name".into(),
                season: 1,
                episode: 2,
                title: None
            }
        );
        assert_eq!(
            p("/tv/Show Name/Season 1/S01E10 - Finale.mkv"),
            Parsed::Episode {
                show: "Show Name".into(),
                season: 1,
                episode: 10,
                title: Some("Finale".into())
            }
        );
    }
}
