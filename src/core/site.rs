//! Public addresses, and who may read the pages made for search engines.
//!
//! Everything here is refused by default: without `SITE_URL`, outside production
//! or on recorded samples, no page may enter a search engine.

use anyhow::{Result, bail, ensure};

/// Robots that a site can address by name, by what they do with its pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crawlers {
    /// Search engines.
    pub search: bool,
    /// Assistants that answer a question and link to their sources.
    pub answers: bool,
    /// Collection of texts to train models.
    pub training: bool,
}

#[derive(Clone, Debug)]
pub struct Site {
    /// Origin of the site, without a final slash.
    pub url: Option<String>,
    /// This service, as the public reaches it: an origin, or `/api` on that of
    /// the site.
    pub api: Option<String>,
    /// Another site, which presents the project.
    pub project: Option<String>,
    /// Does the form of that site write here?
    pub contributions: bool,
    pub crawlers: Crawlers,
    /// Both must hold besides `url`: real data, on the real site.
    pub is_public: bool,
}

/// `https://`, a host name and nothing else, except a port. As strict as
/// `deploy/image/start.sh` of the app, which reads the same setting.
fn origin(name: &str, value: Option<String>) -> Result<Option<String>> {
    let Some(value) = value.filter(|v| !v.is_empty()) else { return Ok(None) };
    let authority = value.strip_prefix("https://").unwrap_or_default();
    let (host, port) = authority.split_once(':').unwrap_or((authority, "443"));
    let is_name = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-';
    let edges = [host.bytes().next(), host.bytes().last()];
    let is_host = host.bytes().all(is_name)
        && edges.iter().all(|b| b.is_some_and(|b| b.is_ascii_alphanumeric()));
    let is_port = !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit());
    ensure!(
        is_host && is_port,
        "{name} must be like https://trajeo.be: https, lower case, no path"
    );
    Ok(Some(value))
}

fn api(value: Option<String>) -> Result<Option<String>> {
    let Some(bare) = value.as_deref().and_then(|v| v.strip_suffix("/api")) else {
        return origin("API_URL", value);
    };
    ensure!(!bare.is_empty(), "API_URL must be like https://trajeo.be/api");
    Ok(origin("API_URL", Some(bare.to_owned()))?.and(value))
}

impl Site {
    pub fn from_lookup(get: &dyn Fn(&str) -> Option<String>, is_public: bool) -> Result<Self> {
        let allowed = |name: &str, default: bool| match get(name).as_deref() {
            None | Some("") => Ok(default),
            Some("allow") => Ok(true),
            Some("refuse") => Ok(false),
            Some(other) => bail!("{name} must be allow or refuse, not {other}"),
        };
        let contributions = match get("CONTRIBUTIONS_ENABLED").as_deref() {
            None | Some("" | "false") => false,
            Some("true") => true,
            Some(other) => bail!("CONTRIBUTIONS_ENABLED must be true or false, not {other}"),
        };
        let project = origin("PROJECT_URL", get("PROJECT_URL"))?;
        ensure!(
            !contributions || project.is_some(),
            "CONTRIBUTIONS_ENABLED needs PROJECT_URL, the site with the form"
        );
        Ok(Self {
            url: origin("SITE_URL", get("SITE_URL"))?,
            api: api(get("API_URL"))?,
            project,
            contributions,
            crawlers: Crawlers {
                search: allowed("ROBOTS_SEARCH", true)?,
                answers: allowed("ROBOTS_ANSWERS", true)?,
                // Can be opened later, while what was learnt is never given back.
                training: allowed("ROBOTS_TRAINING", false)?,
            },
            is_public,
        })
    }

    /// May the pages enter a search engine?
    pub fn is_indexable(&self) -> bool {
        self.is_public && self.url.is_some() && self.crawlers.search
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(pairs: &[(&str, &str)]) -> Result<Site> {
        let get = |name: &str| {
            pairs.iter().find(|(n, _)| *n == name).map(|(_, value)| (*value).to_owned())
        };
        Site::from_lookup(&get, true)
    }

    #[test]
    fn nothing_is_indexed_without_an_address() {
        assert!(!site(&[]).unwrap().is_indexable());
        assert!(!site(&[("SITE_URL", "")]).unwrap().is_indexable());
        let set = site(&[("SITE_URL", "https://trajeo.example")]).unwrap();
        assert!(set.is_indexable() && !set.crawlers.training && set.crawlers.answers);
        assert!(!Site { is_public: false, ..set }.is_indexable());
        let closed = [("SITE_URL", "https://trajeo.example"), ("ROBOTS_SEARCH", "refuse")];
        assert!(!site(&closed).unwrap().is_indexable());
        assert!(site(&[("ROBOTS_TRAINING", "yes")]).is_err());
    }

    #[test]
    fn a_wrong_address_is_refused() {
        for good in ["https://trajeo.example", "https://a.be:8443"] {
            assert!(site(&[("SITE_URL", good)]).is_ok(), "{good}");
        }
        for bad in [
            "http://trajeo.example",
            "https://trajeo.example/",
            "https://trajeo.example/fr",
            "https://user@trajeo.example",
            "https://Trajeo.example",
            "https://trajeo.example\n",
            "https://\"><script>",
            "https://-a.be",
            "https://a.be:",
            "https://",
            "trajeo.example",
        ] {
            assert!(site(&[("SITE_URL", bad)]).is_err(), "{bad:?}");
            assert!(site(&[("API_URL", bad)]).is_err(), "{bad:?}");
        }
        let api = |value| site(&[("API_URL", value)]).map(|s| s.api);
        assert_eq!(api("https://a.be/api").unwrap().as_deref(), Some("https://a.be/api"));
        for bad in ["/api", "https://a.be/api/", "https://a.be/v1", "https://a.be/api/api"] {
            assert!(api(bad).is_err(), "{bad}");
        }
    }
}
