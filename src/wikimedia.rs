// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Freely licensed images from Wikipedia articles and Wikimedia Commons.
//! Good for unpackaged items like vegetables, which product databases lack.
//!
//! Only `upload.wikimedia.org` is fetched for images; the API hosts come from
//! configuration. Each image keeps its author and license for attribution.

use bytes::Bytes;
use reqwest::Url;
use serde::Deserialize;

use crate::fetch::{self, FetchError, Fetcher};
use crate::images::Source;

const IMAGE_HOSTS: [&str; 1] = ["upload.wikimedia.org"];
const MAX_JSON: usize = 1024 * 1024;
const HITS: &str = "4";
const MIMES: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/tiff"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The lead image of a Wikipedia article.
    Wikipedia,
    /// A file found on Commons.
    Commons,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub kind: Kind,
    /// Article or file title.
    pub title: String,
    /// `File:…` page of the image.
    pub file: String,
    pub thumb: Url,
    /// API that knows the file.
    pub api: Url,
}

#[derive(Deserialize)]
struct Response {
    query: Option<Query>,
}

#[derive(Deserialize)]
struct Query {
    #[serde(default)]
    pages: Vec<Page>,
}

#[derive(Deserialize)]
struct Page {
    title: String,
    #[serde(default)]
    index: i64,
    thumbnail: Option<Thumbnail>,
    pageimage: Option<String>,
    #[serde(default)]
    imageinfo: Vec<ImageInfo>,
}

#[derive(Deserialize)]
struct Thumbnail {
    source: String,
}

#[derive(Deserialize)]
struct ImageInfo {
    thumburl: Option<String>,
    descriptionurl: Option<String>,
    mime: Option<String>,
    extmetadata: Option<ExtMetadata>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ExtMetadata {
    artist: Option<Value>,
    license_short_name: Option<Value>,
}

#[derive(Deserialize)]
struct Value {
    value: String,
}

/// Plain text from the HTML snippets Commons uses for authors.
fn plain(html: &str) -> Option<String> {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ");
    let out: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let out: String = out.chars().take(200).collect();
    (!out.is_empty()).then_some(out)
}

fn valid_lang(lang: &str) -> bool {
    (2..=3).contains(&lang.len()) && lang.bytes().all(|b| b.is_ascii_lowercase())
}

#[derive(Clone)]
pub struct Wikimedia {
    fetch: Fetcher,
    /// Base URL with a `{lang}` placeholder, e.g. `https://{lang}.wikipedia.org`.
    wikipedia: String,
    commons: Url,
}

impl Wikimedia {
    pub fn new(wikipedia: &str, commons: &str, contact: Option<&str>) -> anyhow::Result<Self> {
        let https_only = !wikipedia.starts_with("http://") && !commons.starts_with("http://");
        Ok(Self {
            fetch: Fetcher::new(contact, https_only)?,
            wikipedia: wikipedia.trim_end_matches('/').to_owned(),
            commons: Url::parse(commons)?,
        })
    }

    fn wikipedia_api(&self, lang: &str) -> Option<Url> {
        let lang = if valid_lang(lang) { lang } else { "en" };
        Url::parse(&format!(
            "{}/w/api.php",
            self.wikipedia.replace("{lang}", lang)
        ))
        .ok()
    }

    fn allowed(&self, url: &Url, api: &Url) -> bool {
        fetch::allowed(url, &IMAGE_HOSTS, api) || fetch::allowed(url, &IMAGE_HOSTS, &self.commons)
    }

    async fn query(&self, mut api: Url, params: &[(&str, &str)]) -> Result<Vec<Page>, FetchError> {
        api.query_pairs_mut()
            .append_pair("action", "query")
            .append_pair("format", "json")
            .append_pair("formatversion", "2")
            .extend_pairs(params);
        let Some(body) = self.fetch.get(api, MAX_JSON).await? else {
            return Ok(Vec::new());
        };
        let res: Response = serde_json::from_slice(&body).map_err(|_| FetchError::Upstream)?;
        let mut pages = res.query.map(|q| q.pages).unwrap_or_default();
        pages.sort_by_key(|p| p.index);
        Ok(pages)
    }

    /// Lead images of matching Wikipedia articles, then matching Commons
    /// files. Only freely licensed images.
    pub async fn search(&self, query: &str, lang: &str) -> Result<Vec<Hit>, FetchError> {
        let mut hits = Vec::new();
        if let Some(api) = self.wikipedia_api(lang) {
            let pages = self
                .query(
                    api.clone(),
                    &[
                        ("generator", "search"),
                        ("gsrsearch", query),
                        ("gsrnamespace", "0"),
                        ("gsrlimit", HITS),
                        ("redirects", "1"),
                        ("prop", "pageimages"),
                        ("piprop", "thumbnail|name"),
                        ("pithumbsize", "320"),
                        ("pilicense", "free"),
                    ],
                )
                .await?;
            for p in pages {
                let (Some(t), Some(file)) = (p.thumbnail, p.pageimage) else {
                    continue;
                };
                let Some(thumb) = Url::parse(&t.source).ok().filter(|u| self.allowed(u, &api))
                else {
                    continue;
                };
                hits.push(Hit {
                    kind: Kind::Wikipedia,
                    title: p.title,
                    file: format!("File:{file}"),
                    thumb,
                    api: api.clone(),
                });
            }
        }

        let api = self
            .commons
            .join("w/api.php")
            .map_err(|_| FetchError::Upstream)?;
        let search = format!("{query} filetype:bitmap");
        let pages = self
            .query(
                api.clone(),
                &[
                    ("generator", "search"),
                    ("gsrsearch", &search),
                    ("gsrnamespace", "6"),
                    ("gsrlimit", HITS),
                    ("prop", "imageinfo"),
                    ("iiprop", "url|mime"),
                    ("iiurlwidth", "320"),
                ],
            )
            .await?;
        for p in pages {
            let Some(info) = p.imageinfo.into_iter().next() else {
                continue;
            };
            if !info.mime.as_deref().is_some_and(|m| MIMES.contains(&m)) {
                continue;
            }
            let Some(thumb) = info
                .thumburl
                .and_then(|u| Url::parse(&u).ok())
                .filter(|u| self.allowed(u, &api))
            else {
                continue;
            };
            if hits.iter().any(|h| h.file == p.title) {
                continue;
            }
            let title = p
                .title
                .trim_start_matches("File:")
                .rsplit_once('.')
                .map_or(p.title.as_str(), |(name, _)| name)
                .replace('_', " ");
            hits.push(Hit {
                kind: Kind::Commons,
                title,
                file: p.title,
                thumb,
                api: api.clone(),
            });
        }
        Ok(hits)
    }

    /// Downloads a thumbnail found by [`Wikimedia::search`].
    pub async fn thumb(&self, hit: &Hit) -> Result<Option<Bytes>, FetchError> {
        if !self.allowed(&hit.thumb, &hit.api) {
            return Err(FetchError::Upstream);
        }
        self.fetch
            .get(hit.thumb.clone(), crate::images::MAX_UPLOAD)
            .await
    }

    /// Downloads a hit's image at full size, with its attribution.
    pub async fn image(&self, hit: &Hit) -> Result<Option<(Bytes, Source)>, FetchError> {
        let max = crate::images::MAX_DIM.to_string();
        let pages = self
            .query(
                hit.api.clone(),
                &[
                    ("titles", &hit.file),
                    ("prop", "imageinfo"),
                    ("iiprop", "url|mime|extmetadata"),
                    ("iiurlwidth", &max),
                    ("iiextmetadatafilter", "Artist|LicenseShortName"),
                ],
            )
            .await?;
        let Some(info) = pages
            .into_iter()
            .find_map(|p| p.imageinfo.into_iter().next())
        else {
            return Ok(None);
        };
        let Some(url) = info
            .thumburl
            .and_then(|u| Url::parse(&u).ok())
            .filter(|u| self.allowed(u, &hit.api))
        else {
            return Ok(None);
        };
        let meta = info.extmetadata;
        let source = Source {
            source: "Wikimedia Commons".into(),
            author: meta
                .as_ref()
                .and_then(|m| m.artist.as_ref())
                .and_then(|a| plain(&a.value)),
            license: meta
                .and_then(|m| m.license_short_name)
                .and_then(|l| plain(&l.value)),
            url: info.descriptionurl,
        };
        Ok(self
            .fetch
            .get(url, crate::images::MAX_UPLOAD)
            .await?
            .map(|bytes| (bytes, source)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_from_html() {
        assert_eq!(
            plain(r#"<a href="//commons.wikimedia.org/wiki/User:X">Jane &amp; Joe</a>"#).as_deref(),
            Some("Jane & Joe")
        );
        assert_eq!(plain("<span></span>"), None);
    }

    #[test]
    fn language_cannot_change_the_host() {
        let w = Wikimedia::new(
            "https://{lang}.wikipedia.org",
            "https://commons.wikimedia.org",
            None,
        )
        .unwrap();
        assert_eq!(
            w.wikipedia_api("de").unwrap().as_str(),
            "https://de.wikipedia.org/w/api.php"
        );
        for evil in ["evil.example/x#", "de.evil", "DE", ""] {
            assert_eq!(
                w.wikipedia_api(evil).unwrap().host_str(),
                Some("en.wikipedia.org"),
                "{evil}"
            );
        }
    }
}
