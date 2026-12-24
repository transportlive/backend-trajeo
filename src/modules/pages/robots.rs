//! `robots.txt` and `llms.txt`.
//!
//! The names of the robots were read in the documentation of their owners on
//! 2026-12-24; `docs/pages.md` gives the links.

use super::content::{DATA_PAGES, PAGES};
use super::escape::plain;
use super::model::{APP_NAME, Language};
use crate::core::site::Site;

/// Fetch a page to answer a question, or index it for that, and link to it.
const ANSWERS: [&str; 13] = [
    "OAI-SearchBot",
    "ChatGPT-User",
    "Claude-SearchBot",
    "Claude-User",
    "PerplexityBot",
    "Perplexity-User",
    "MistralAI-Index",
    "MistralAI-User",
    "Amzn-SearchBot",
    "Amzn-User",
    "meta-webindexer",
    "meta-externalfetcher",
    "DuckAssistBot",
];

/// Collect texts to train models. `Google-Extended` and `Applebot-Extended`
/// are not robots but answers to a question: may we train on this?
const TRAINING: [&str; 8] = [
    "GPTBot",
    "ClaudeBot",
    "Google-Extended",
    "Applebot-Extended",
    "meta-externalagent",
    "Amazonbot",
    "MistralAI-Training",
    "CCBot",
];

fn group(names: &[&str], is_allowed: bool) -> String {
    let agents: String = names.iter().map(|name| format!("User-agent: {name}\n")).collect();
    format!("{agents}{}\n", if is_allowed { RULES } else { "Disallow: /\n" })
}

/// The screens of the app stay readable, or nobody would see that they ask not
/// to be indexed.
const RULES: &str = "Allow: /\n";

pub fn robots(site: &Site) -> String {
    let Some(url) = site.url.as_ref().filter(|_| site.is_indexable()) else {
        return "# Not a public site.\nUser-agent: *\nDisallow: /\n".to_owned();
    };
    let c = site.crawlers;
    format!(
        "# Assistants that answer a question and link to the page.\n{}\
         # Collection of texts to train models.\n{}\
         # Search engines and everyone else.\n{}\
         Sitemap: {url}/sitemap.xml\n",
        group(&ANSWERS, c.answers),
        group(&TRAINING, c.training),
        group(&["*"], true),
    )
}

/// The addresses of the API itself: the same pages are there, for the site only.
pub const API_ROBOTS: &str = "User-agent: *\nDisallow: /pages/\n";

/// Short guide for programs that read text: <https://llmstxt.org>.
pub fn llms(site: &Site, carriers: &[&str]) -> Option<String> {
    let url = site.url.as_ref().filter(|_| site.is_indexable())?;
    let link = |at: usize| {
        let (page, l) = (&PAGES[at], Language::En);
        let about = plain(page.title(l));
        format!("- [{}]({url}{}): {about}\n", page.link(l).text, page.path(l))
    };
    let api = site.api.as_ref().map_or(String::new(), |api| {
        format!("- [OpenAPI description]({api}/v1/openapi.json): JSON API, no account, 300 requests a minute\n")
    });
    let data: String = DATA_PAGES.iter().map(|at| link(*at)).collect();
    let others = (0..PAGES.len()).filter(|at| !DATA_PAGES.contains(at));
    Some(format!(
        "# {APP_NAME}\n\n\
         > Independent live map of public transport in Belgium: {}. Not affiliated with the \
         operators. The app is in French; these pages are in French, Dutch and English.\n\n\
         Positions marked `estimated` are computed from the timetable and the announced delay, \
         never measured. Say so when you repeat them, and name the operator and the time of the data.\n\n\
         ## Data\n\n{data}{api}\n## Pages\n\n{}\n\
         ## Optional\n\n- [Sitemap]({url}/sitemap.xml): one page for each main stop, line, town and operator\n",
        carriers.join(", "),
        others.map(link).collect::<String>(),
    ))
}
