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
    /// The image of a Wikidata item.
    Wikidata,
    /// The lead image of a Wikipedia article.
    Wikipedia,
    /// A file found on Commons.
    Commons,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub kind: Kind,
    /// Article, item or file title.
    pub title: String,
    /// Short description, e.g. of a Wikidata item.
    pub description: Option<String>,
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
struct Entities {
    #[serde(default)]
    search: Vec<Entity>,
}

#[derive(Deserialize)]
struct Entity {
    id: String,
    label: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
struct Claims {
    #[serde(default)]
    claims: std::collections::HashMap<String, Vec<Claim>>,
}

#[derive(Deserialize)]
struct Claim {
    mainsnak: Snak,
    #[serde(default)]
    rank: String,
}

#[derive(Deserialize)]
struct Snak {
    datavalue: Option<Value>,
}

/// Wikidata items searched per query.
const ITEMS: usize = 4;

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
    #[serde(default)]
    langlinks: Vec<LangLink>,
}

#[derive(Deserialize)]
struct LangLink {
    title: String,
}

/// Lead images of matching articles, and the English titles of those
/// articles for searching Commons, where most files are described in
/// English.
#[derive(Debug, Default)]
pub struct WikipediaResult {
    pub hits: Vec<Hit>,
    pub english: Vec<String>,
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
    /// On the `MediaWiki` list of images not to show out of context.
    #[serde(default)]
    badfile: bool,
    extmetadata: Option<ExtMetadata>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ExtMetadata {
    artist: Option<Value>,
    /// Attribution text the author asks for, replacing `Artist`.
    attribution: Option<Value>,
    /// Machine name, e.g. `cc-by-sa-4.0`.
    license: Option<Value>,
    license_short_name: Option<Value>,
    license_url: Option<Value>,
    /// Keywords such as `trademarked` or `personality`.
    restrictions: Option<Value>,
}

#[derive(Deserialize)]
struct Value {
    value: serde_json::Value,
}

impl Value {
    fn text(&self) -> String {
        match &self.value {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }
}

/// Restrictions that are fine for product and food pictures. Anything else
/// (people, political or protected symbols, costumes, obscenity warnings …)
/// is not shown.
const ALLOWED_RESTRICTIONS: [&str; 2] = ["trademarked", "design"];

fn restrictions(meta: &ExtMetadata) -> Vec<String> {
    meta.restrictions
        .as_ref()
        .map(Value::text)
        .unwrap_or_default()
        .split(['|', ',', ' '])
        .map(|r| r.trim().to_lowercase())
        .filter(|r| !r.is_empty())
        .collect()
}

/// Public domain, CC0, CC BY and CC BY-SA. Not GFDL-only, which requires
/// shipping the license text with every copy, and nothing non-commercial or
/// no-derivatives.
fn license_ok(meta: &ExtMetadata) -> bool {
    [&meta.license, &meta.license_short_name]
        .into_iter()
        .flatten()
        .map(|v| v.text().to_lowercase())
        .any(|l| {
            let tokens: Vec<&str> = l.split(['-', ' ', '_']).filter(|t| !t.is_empty()).collect();
            let free_cc = tokens.first() == Some(&"cc")
                && tokens.get(1) == Some(&"by")
                && !tokens.iter().any(|t| *t == "nc" || *t == "nd");
            let public = l.starts_with("cc0")
                || l == "pd"
                || l.starts_with("pd-")
                || l.contains("public domain");
            free_cc || public
        })
}

/// Whether hol may show and store the image.
fn suitable(info: &ImageInfo) -> bool {
    !info.badfile
        && info.extmetadata.as_ref().is_some_and(|m| {
            license_ok(m)
                && restrictions(m)
                    .iter()
                    .all(|r| ALLOWED_RESTRICTIONS.contains(&r.as_str()))
        })
}

fn same_file(a: &str, b: &str) -> bool {
    a.replace('_', " ") == b.replace('_', " ")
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
    /// Wikidata base URL ending in `/`, if enabled.
    wikidata: Option<Url>,
    /// Base URL with a `{lang}` placeholder, e.g. `https://{lang}.wikipedia.org`.
    wikipedia: String,
    commons: Url,
}

impl Wikimedia {
    pub fn new(wikipedia: &str, commons: &str, contact: Option<&str>) -> anyhow::Result<Self> {
        let https_only = !wikipedia.starts_with("http://") && !commons.starts_with("http://");
        Ok(Self {
            fetch: Fetcher::new(contact, https_only)?,
            wikidata: None,
            wikipedia: wikipedia.trim_end_matches('/').to_owned(),
            commons: Url::parse(commons)?,
        })
    }

    /// Also searches Wikidata at `base`, e.g. `https://www.wikidata.org`.
    pub fn with_wikidata(mut self, base: &str) -> anyhow::Result<Self> {
        self.wikidata = Some(Url::parse(&format!("{}/", base.trim_end_matches('/')))?);
        Ok(self)
    }

    #[must_use]
    pub fn has_wikidata(&self) -> bool {
        self.wikidata.is_some()
    }

    fn commons_api(&self) -> Result<Url, FetchError> {
        self.commons
            .join("w/api.php")
            .map_err(|_| FetchError::Upstream("commons: invalid URL".into()))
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

    /// Calls a `MediaWiki` API and decodes its answer. Errors, which
    /// `MediaWiki` reports with status 200, become [`FetchError::Upstream`].
    async fn api<T: serde::de::DeserializeOwned>(
        &self,
        mut api: Url,
        params: &[(&str, &str)],
    ) -> Result<T, FetchError> {
        api.query_pairs_mut()
            .append_pair("format", "json")
            .append_pair("formatversion", "2")
            .extend_pairs(params);
        let host = api.host_str().unwrap_or_default().to_owned();
        let Some(body) = self.fetch.get(api, MAX_JSON).await? else {
            return Err(FetchError::Upstream(format!("{host}: API not found (404)")));
        };
        let invalid = || FetchError::Upstream(format!("{host}: invalid response"));
        let value: serde_json::Value = serde_json::from_slice(&body).map_err(|_| invalid())?;
        if let Some(e) = value.get("error") {
            let field = |k: &str| e.get(k).and_then(|v| v.as_str()).unwrap_or_default();
            let info: String = field("info").chars().take(200).collect();
            return Err(FetchError::Upstream(format!(
                "{host}: {}: {info}",
                field("code")
            )));
        }
        serde_json::from_value(value).map_err(|_| invalid())
    }

    async fn query(&self, api: Url, params: &[(&str, &str)]) -> Result<Vec<Page>, FetchError> {
        let mut all = vec![("action", "query")];
        all.extend_from_slice(params);
        let res: Response = self.api(api, &all).await?;
        let mut pages = res.query.map(|q| q.pages).unwrap_or_default();
        pages.sort_by_key(|p| p.index);
        Ok(pages)
    }

    /// Lead images of matching Wikipedia articles, if they are suitable
    /// (see [`suitable`]).
    pub async fn search_wikipedia(
        &self,
        query: &str,
        lang: &str,
    ) -> Result<WikipediaResult, FetchError> {
        let api = self
            .wikipedia_api(lang)
            .ok_or_else(|| FetchError::Upstream("wikipedia: invalid URL".into()))?;
        let english_wiki = api.host_str().is_some_and(|h| h.starts_with("en."));
        let pages = self
            .query(
                api.clone(),
                &[
                    ("generator", "search"),
                    ("gsrsearch", query),
                    ("gsrnamespace", "0"),
                    ("gsrlimit", HITS),
                    ("redirects", "1"),
                    ("prop", "pageimages|langlinks"),
                    ("piprop", "thumbnail|name"),
                    ("pithumbsize", "320"),
                    ("pilicense", "free"),
                    ("lllang", "en"),
                    ("lllimit", "max"),
                ],
            )
            .await?;
        // The two best matching articles, in English.
        let english: Vec<String> = pages
            .iter()
            .take(2)
            .filter_map(|p| {
                if english_wiki {
                    Some(p.title.clone())
                } else {
                    p.langlinks.first().map(|l| l.title.clone())
                }
            })
            .collect();
        let found = pages.len();
        let mut lead = Vec::new();
        for p in pages {
            let (Some(t), Some(file)) = (p.thumbnail, p.pageimage) else {
                tracing::debug!(article = p.title, "wikipedia: no free lead image");
                continue;
            };
            let Some(thumb) = Url::parse(&t.source).ok().filter(|u| self.allowed(u, &api)) else {
                continue;
            };
            lead.push(Hit {
                kind: Kind::Wikipedia,
                title: p.title,
                description: None,
                file: format!("File:{file}"),
                thumb,
                api: api.clone(),
            });
        }
        // Page images carry no license details; look them up in one go.
        if !lead.is_empty() {
            let titles = lead
                .iter()
                .map(|h| h.file.as_str())
                .collect::<Vec<_>>()
                .join("|");
            let infos = self
                .query(
                    api.clone(),
                    &[
                        ("titles", &titles),
                        ("prop", "imageinfo"),
                        ("iiprop", "mime|extmetadata|badfile"),
                        (
                            "iiextmetadatafilter",
                            "License|LicenseShortName|Restrictions",
                        ),
                    ],
                )
                .await?;
            lead.retain(|h| {
                let ok = infos.iter().any(|p| {
                    same_file(&p.title, &h.file) && p.imageinfo.first().is_some_and(suitable)
                });
                if !ok {
                    tracing::debug!(file = h.file, "wikipedia: lead image not suitable");
                }
                ok
            });
        }
        tracing::info!(
            lang,
            articles = found,
            images = lead.len(),
            english = ?english,
            "wikipedia search answered"
        );
        Ok(WikipediaResult {
            hits: lead,
            english,
        })
    }

    /// `(index, "File:…")` of the image (P18) of each item that has one.
    /// One small request per item: whole entities can be megabytes.
    async fn item_images(
        &self,
        api: &Url,
        items: &[Entity],
    ) -> Result<Vec<(usize, String)>, FetchError> {
        let mut tasks = tokio::task::JoinSet::new();
        for (i, entity) in items.iter().take(ITEMS).enumerate() {
            let (w, api, id) = (self.clone(), api.clone(), entity.id.clone());
            tasks.spawn(async move {
                let params = [
                    ("action", "wbgetclaims"),
                    ("entity", id.as_str()),
                    ("property", "P18"),
                ];
                let claims: Result<Claims, _> = w.api(api, &params).await;
                (i, claims)
            });
        }
        let mut files = Vec::new();
        while let Some(joined) = tasks.join_next().await {
            let Ok((i, claims)) = joined else { continue };
            let claims = claims?;
            let mut images: Vec<&Claim> = claims
                .claims
                .get("P18")
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter(|c| c.rank != "deprecated")
                .collect();
            images.sort_by_key(|c| c.rank != "preferred");
            if let Some(file) = images
                .first()
                .and_then(|c| c.mainsnak.datavalue.as_ref())
                .map(Value::text)
            {
                files.push((i, format!("File:{file}")));
            }
        }
        Ok(files)
    }

    /// The images of Wikidata items matching `query` in `lang`, if they are
    /// suitable. Items name the one image that represents them best, which
    /// fits a shopping list better than a full-text search on Commons.
    pub async fn search_wikidata(&self, query: &str, lang: &str) -> Result<Vec<Hit>, FetchError> {
        let Some(api) = self
            .wikidata
            .as_ref()
            .and_then(|b| b.join("w/api.php").ok())
        else {
            return Ok(Vec::new());
        };
        let lang = if valid_lang(lang) { lang } else { "en" };
        let limit = ITEMS.to_string();
        let found: Entities = self
            .api(
                api.clone(),
                &[
                    ("action", "wbsearchentities"),
                    ("search", query),
                    ("language", lang),
                    ("uselang", lang),
                    ("type", "item"),
                    ("limit", &limit),
                ],
            )
            .await?;
        let mut files = self.item_images(&api, &found.search).await?;
        files.sort();
        let mut hits = Vec::new();
        if !files.is_empty() {
            let commons = self.commons_api()?;
            let titles = files
                .iter()
                .map(|(_, f)| f.as_str())
                .collect::<Vec<_>>()
                .join("|");
            let infos = self
                .query(
                    commons.clone(),
                    &[
                        ("titles", &titles),
                        ("prop", "imageinfo"),
                        ("iiprop", "url|mime|extmetadata|badfile"),
                        (
                            "iiextmetadatafilter",
                            "License|LicenseShortName|Restrictions",
                        ),
                        ("iiurlwidth", "320"),
                    ],
                )
                .await?;
            for (i, file) in files {
                let entity = &found.search[i];
                let info = infos
                    .iter()
                    .find(|p| same_file(&p.title, &file))
                    .and_then(|p| p.imageinfo.first());
                let Some(info) = info.filter(|info| {
                    info.mime.as_deref().is_some_and(|m| MIMES.contains(&m)) && suitable(info)
                }) else {
                    tracing::debug!(item = entity.id, file, "wikidata: image not suitable");
                    continue;
                };
                let Some(thumb) = info
                    .thumburl
                    .as_deref()
                    .and_then(|u| Url::parse(u).ok())
                    .filter(|u| self.allowed(u, &commons))
                else {
                    continue;
                };
                hits.push(Hit {
                    kind: Kind::Wikidata,
                    title: entity.label.clone().unwrap_or_else(|| entity.id.clone()),
                    description: entity.description.clone(),
                    file,
                    thumb,
                    api: commons.clone(),
                });
            }
        }
        tracing::info!(
            lang,
            items = found.search.len(),
            images = hits.len(),
            "wikidata search answered"
        );
        Ok(hits)
    }

    /// Suitable Commons files matching `query`.
    pub async fn search_commons(&self, query: &str) -> Result<Vec<Hit>, FetchError> {
        let mut hits = Vec::new();
        let api = self.commons_api()?;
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
                    ("iiprop", "url|mime|extmetadata|badfile"),
                    (
                        "iiextmetadatafilter",
                        "License|LicenseShortName|Restrictions",
                    ),
                    ("iiurlwidth", "320"),
                ],
            )
            .await?;
        let found = pages.len();
        for p in pages {
            let Some(info) = p.imageinfo.into_iter().next() else {
                continue;
            };
            if !info.mime.as_deref().is_some_and(|m| MIMES.contains(&m)) {
                tracing::debug!(file = p.title, mime = ?info.mime, "commons: unsupported type");
                continue;
            }
            if !suitable(&info) {
                tracing::debug!(
                    file = p.title,
                    "commons: license or restrictions not suitable"
                );
                continue;
            }
            let Some(thumb) = info
                .thumburl
                .and_then(|u| Url::parse(&u).ok())
                .filter(|u| self.allowed(u, &api))
            else {
                continue;
            };
            let title = p
                .title
                .trim_start_matches("File:")
                .rsplit_once('.')
                .map_or(p.title.as_str(), |(name, _)| name)
                .replace('_', " ");
            hits.push(Hit {
                kind: Kind::Commons,
                title,
                description: None,
                file: p.title,
                thumb,
                api: api.clone(),
            });
        }
        tracing::info!(
            term = query,
            files = found,
            suitable = hits.len(),
            "commons search answered"
        );
        Ok(hits)
    }

    /// The Wikipedia icon, as served by the site.
    pub async fn wikipedia_icon(&self) -> Result<Option<Bytes>, FetchError> {
        let url = Url::parse(&format!(
            "{}/static/favicon/wikipedia.ico",
            self.wikipedia.replace("{lang}", "en")
        ))
        .map_err(|_| FetchError::Upstream("wikipedia: invalid URL".into()))?;
        self.fetch.get(url, fetch::MAX_ICON).await
    }

    /// The Wikidata icon, as served by the site.
    pub async fn wikidata_icon(&self) -> Result<Option<Bytes>, FetchError> {
        let Some(base) = &self.wikidata else {
            return Ok(None);
        };
        let url = base
            .join("static/favicon/wikidata.ico")
            .map_err(|_| FetchError::Upstream("wikidata: invalid URL".into()))?;
        self.fetch.get(url, fetch::MAX_ICON).await
    }

    /// The Wikimedia Commons icon, as served by the site.
    pub async fn commons_icon(&self) -> Result<Option<Bytes>, FetchError> {
        let url = self
            .commons
            .join("static/favicon/commons.ico")
            .map_err(|_| FetchError::Upstream("commons: invalid URL".into()))?;
        self.fetch.get(url, fetch::MAX_ICON).await
    }

    /// Downloads a thumbnail found by [`Wikimedia::search`].
    pub async fn thumb(&self, hit: &Hit) -> Result<Option<Bytes>, FetchError> {
        if !self.allowed(&hit.thumb, &hit.api) {
            return Err(FetchError::Upstream(
                "wikimedia: image host not allowed".into(),
            ));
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
                    ("iiprop", "url|mime|extmetadata|badfile"),
                    ("iiurlwidth", &max),
                    (
                        "iiextmetadatafilter",
                        "Artist|Attribution|License|LicenseShortName|LicenseUrl|Restrictions",
                    ),
                ],
            )
            .await?;
        let Some(info) = pages
            .into_iter()
            .find_map(|p| p.imageinfo.into_iter().next())
        else {
            return Ok(None);
        };
        // Checked again: the file page may have changed since the search.
        if !suitable(&info) {
            return Ok(None);
        }
        let Some(url) = info
            .thumburl
            .and_then(|u| Url::parse(&u).ok())
            .filter(|u| self.allowed(u, &hit.api))
        else {
            return Ok(None);
        };
        let Some(meta) = info.extmetadata else {
            return Ok(None);
        };
        let text = |v: &Option<Value>| v.as_ref().and_then(|v| plain(&v.text()));
        let source = Source {
            source: "Wikimedia Commons".into(),
            author: text(&meta.attribution).or_else(|| text(&meta.artist)),
            license: text(&meta.license_short_name),
            license_url: text(&meta.license_url)
                .map(|u| {
                    if u.starts_with("//") {
                        format!("https:{u}")
                    } else {
                        u
                    }
                })
                .filter(|u| u.starts_with("https://") || u.starts_with("http://")),
            url: info.descriptionurl,
            restrictions: restrictions(&meta),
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

    fn meta(license: &str, short: &str, restrictions: &str) -> ExtMetadata {
        let v = |s: &str| {
            (!s.is_empty()).then(|| Value {
                value: serde_json::Value::String(s.into()),
            })
        };
        ExtMetadata {
            artist: None,
            attribution: None,
            license: v(license),
            license_short_name: v(short),
            license_url: None,
            restrictions: v(restrictions),
        }
    }

    #[test]
    fn licenses() {
        for ok in [
            ("cc-by-sa-4.0", "CC BY-SA 4.0"),
            ("cc-by-2.0", ""),
            ("cc0", "CC0"),
            ("pd", "Public domain"),
            ("", "Public domain"),
            ("cc-by-sa-3.0-de", "CC BY-SA 3.0 de"),
        ] {
            assert!(license_ok(&meta(ok.0, ok.1, "")), "{ok:?}");
        }
        for bad in [
            ("gfdl", "GFDL"),
            ("cc-by-nc-sa-2.0", "CC BY-NC-SA 2.0"),
            ("cc-by-nd-4.0", ""),
            ("", ""),
            ("", "Copyrighted free use"),
        ] {
            assert!(!license_ok(&meta(bad.0, bad.1, "")), "{bad:?}");
        }
    }

    #[test]
    fn suitability() {
        let info = |m: ExtMetadata, badfile: bool| ImageInfo {
            thumburl: None,
            descriptionurl: None,
            mime: None,
            badfile,
            extmetadata: Some(m),
        };
        assert!(suitable(&info(meta("cc0", "", ""), false)));
        assert!(suitable(&info(
            meta("cc0", "", "trademarked|design"),
            false
        )));
        assert!(!suitable(&info(meta("cc0", "", "personality"), false)));
        assert!(!suitable(&info(meta("cc0", "", "trademarked|nazi"), false)));
        assert!(!suitable(&info(meta("cc0", "", ""), true)));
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
