//! A document as HTML, and the headers that go with it.

use std::sync::LazyLock;

use axum::http::header::{
    CACHE_CONTROL, CONTENT_LANGUAGE, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG, IF_NONE_MATCH,
    LOCATION,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

use super::content::{PAGES, home};
use super::escape::{Esc, script_json};
use super::model::{APP_NAME, Document, Language, Link};
use super::views::{self, data};
use crate::core::site::Site;
use crate::timetable::naming::hash64;

const STYLE: &str = include_str!("style.css");
const ROBOTS: HeaderName = HeaderName::from_static("x-robots-tag");
const NOINDEX: HeaderValue = HeaderValue::from_static("noindex");
/// An hour in the caches; then a day more if this service does not answer.
const KEEP: &str = "public, max-age=3600, stale-if-error=86400";

/// No script at all, and only the style above: whatever slipped into a page
/// could not run.
static POLICY: LazyLock<String> = LazyLock::new(|| {
    let style = STANDARD.encode(Sha256::digest(STYLE));
    format!(
        "default-src 'none'; style-src 'sha256-{style}'; img-src 'self'; manifest-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    )
});

/// Cut at a word, for the results of a search.
pub fn shortened(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let cut: String = text.chars().take(most).collect();
    let words = cut.rsplit_once(' ').map_or(cut.as_str(), |(words, _)| words);
    format!("{}…", words.trim_end_matches([' ', ',', ':', '-']))
}

fn head(d: &Document, site: &Site, is_indexed: bool) -> String {
    let title = format!("{} | {APP_NAME}", shortened(&d.title, 90));
    let (title, description) = (Esc(&title), shortened(&d.description, 200));
    let mut out = format!(
        "<meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title}</title><meta name=\"description\" content=\"{}\">",
        Esc(&description)
    );
    if !is_indexed {
        out += "<meta name=\"robots\" content=\"noindex\">";
    }
    if let Some(url) = &site.url {
        let address = |path: &str| Esc(&format!("{url}{path}")).to_string();
        let link = |lang: &str, path: &str| {
            format!("<link rel=\"alternate\" hreflang=\"{lang}\" href=\"{}\">", address(path))
        };
        out += &format!("<link rel=\"canonical\" href=\"{}\">", address(&d.path));
        for (language, path) in &d.alternates {
            out += &link(language.code(), path);
            if *language == Language::En {
                // The map itself is the page of everyone: it speaks the three languages.
                let is_first = path == "/en/";
                out += &link("x-default", if is_first { "/" } else { path });
            }
        }
        let l = d.language;
        out += &format!(
            "<meta property=\"og:type\" content=\"website\"><meta property=\"og:site_name\" content=\"{APP_NAME}\">\
             <meta property=\"og:locale\" content=\"{}\"><meta property=\"og:url\" content=\"{}\">\
             <meta property=\"og:title\" content=\"{title}\"><meta property=\"og:description\" content=\"{}\">\
             <meta property=\"og:image\" content=\"{url}/share.jpg\"><meta property=\"og:image:width\" content=\"1200\">\
             <meta property=\"og:image:height\" content=\"630\"><meta property=\"og:image:alt\" content=\"{APP_NAME}\">\
             <meta name=\"twitter:card\" content=\"summary_large_image\">",
            l.of("fr_BE", "nl_BE", "en_GB"),
            address(&d.path),
            Esc(&description)
        );
        // The first page is about the app, the others have a way that leads to them.
        let own = match d.trail.len() {
            1 => data::application(url, &d.path, &d.description),
            _ => data::trail(url, &d.trail),
        };
        for value in [own].iter().chain(&d.data) {
            out += &format!("<script type=\"application/ld+json\">{}</script>", script_json(value));
        }
    }
    out + "<meta name=\"theme-color\" content=\"#F3F5F6\" media=\"(prefers-color-scheme: light)\">\
         <meta name=\"theme-color\" content=\"#111618\" media=\"(prefers-color-scheme: dark)\">\
         <link rel=\"icon\" href=\"/favicon.ico\"><link rel=\"apple-touch-icon\" href=\"/apple-touch-icon.png\">\
         <link rel=\"manifest\" href=\"/manifest.webmanifest\">"
}

/// The same page in the other languages, or their first page.
fn languages(d: &Document) -> String {
    let others = Language::ALL.into_iter().filter(|l| *l != d.language);
    let item = |l: Language| {
        let same = d.alternates.iter().find(|(language, _)| *language == l);
        let path = same.map_or_else(|| home(l).path, |(_, path)| path.clone());
        let (code, name) = (l.code(), l.of("Français", "Nederlands", "English"));
        format!("<li><a href=\"{path}\" hreflang=\"{code}\" lang=\"{code}\">{name}</a></li>")
    };
    others.map(item).collect()
}

fn trail(d: &Document) -> String {
    let Some((last, before)) = d.trail.split_last().filter(|(_, before)| !before.is_empty()) else {
        return String::new();
    };
    let label = d.language.of("Fil d’Ariane", "Kruimelpad", "Breadcrumb");
    let links: String =
        before.iter().map(|link| format!("<li>{}</li>", views::anchor(link))).collect();
    format!(
        "<nav class=\"trail\" aria-label=\"{label}\"><ul>{links}\
         <li><span aria-current=\"page\">{}</span></li></ul></nav>",
        Esc(&last.text)
    )
}

fn footer(d: &Document, site: &Site) -> String {
    let l = d.language;
    let links = PAGES.iter().map(|p| format!("<li>{}</li>", views::anchor(&p.link(l))));
    let legal =
        Link::new(l.of("Mentions légales", "Juridische info", "Legal notice"), "/legal/mentions");
    let project = site.project.as_ref().map_or(String::new(), |url| {
        let text = l.of("Le projet", "Het project", "The project");
        format!("<li><a href=\"{}\">{text}</a></li>", Esc(url))
    });
    let updated = d.updated.map_or(String::new(), |day| {
        let text = l.of("Contenu mis à jour le", "Inhoud bijgewerkt op", "Content updated on");
        format!("<p>{text} {}.</p>", views::time(l, day))
    });
    format!(
        "<footer>{updated}<p>{}</p><nav aria-label=\"{}\"><ul>{}{project}<li>{}</li></ul></nav></footer>",
        l.of(
            format!("{APP_NAME} est un service indépendant, non affilié aux transporteurs. Les horaires sont donnés sans garantie."),
            format!("{APP_NAME} is een onafhankelijke dienst, niet verbonden met de vervoerders. De dienstregeling is zonder garantie."),
            format!("{APP_NAME} is an independent service, not affiliated with the operators. Times come without guarantee."),
        ),
        l.of("Pages", "Pagina’s", "Pages"),
        links.collect::<String>(),
        views::anchor(&legal).replacen("<a ", "<a rel=\"nofollow\" ", 1),
    )
}

fn html(d: &Document, site: &Site, is_indexed: bool) -> String {
    let l = d.language;
    // In French, these signs never begin a line.
    let space = l.of("\u{a0}", " ", " ");
    let body = d.body.replace(" :", &format!("{space}:")).replace(" ?", &format!("{space}?"));
    format!(
        "<!DOCTYPE html><html lang=\"{}\"><head>{}<style>{STYLE}</style></head><body><header>\
         <a class=\"brand\" href=\"{}\"><img src=\"/logo-64.png\" width=\"32\" height=\"32\" alt=\"\">{APP_NAME}</a>\
         <nav aria-label=\"{}\"><ul>{}</ul></nav></header><main>{}{}</main>{}</body></html>",
        l.code(),
        head(d, site, is_indexed),
        home(l).path,
        l.of("Langues", "Talen", "Languages"),
        languages(d),
        trail(d),
        body,
        footer(d, site)
    )
}

fn known(headers: &HeaderMap, tag: &str) -> bool {
    let tags = headers.get(IF_NONE_MATCH).and_then(|v| v.to_str().ok()).unwrap_or_default();
    tags.split(',').any(|t| t.trim().trim_start_matches("W/") == tag)
}

/// A text with its tag, or "not modified".
pub fn text(headers: &HeaderMap, kind: &'static str, body: String) -> Response {
    let tag = format!("\"{:016x}\"", hash64(body.as_bytes()));
    let common = [(ETAG, tag.clone()), (CACHE_CONTROL, KEEP.to_owned())];
    if known(headers, &tag) {
        return (StatusCode::NOT_MODIFIED, common).into_response();
    }
    (common, [(CONTENT_TYPE, kind)], body).into_response()
}

pub fn page(headers: &HeaderMap, d: &Document, site: &Site) -> Response {
    let is_indexed = d.is_indexed && site.is_indexable();
    let mut response = text(headers, "text/html; charset=utf-8", html(d, site, is_indexed));
    let set = response.headers_mut();
    set.insert(CONTENT_LANGUAGE, HeaderValue::from_static(d.language.code()));
    if let Ok(policy) = HeaderValue::from_str(&POLICY) {
        set.insert(CONTENT_SECURITY_POLICY, policy);
    }
    if !is_indexed {
        set.insert(ROBOTS, NOINDEX);
    }
    response
}

/// `path` is one of ours: ASCII without anything to escape.
pub fn moved(path: &str) -> Response {
    let status = StatusCode::MOVED_PERMANENTLY;
    (status, [(LOCATION, path.to_owned()), (CACHE_CONTROL, KEEP.to_owned())]).into_response()
}

pub fn missing(l: Language, is_gone: bool, site: &Site) -> Response {
    let title = match is_gone {
        true => l.of(
            "Cette page n’existe plus",
            "Deze pagina bestaat niet meer",
            "This page no longer exists",
        ),
        false => l.of("Page introuvable", "Pagina niet gevonden", "Page not found"),
    };
    let text = l.of(
        "L’arrêt ou la ligne a peut-être changé. Cherchez-le sur la carte.",
        "De halte of de lijn is misschien gewijzigd. Zoek ze op de kaart.",
        "The stop or the line may have changed. Look for it on the map.",
    );
    let button = l.of("Ouvrir la carte", "Open de kaart", "Open the map");
    let document = Document {
        language: l,
        path: home(l).path,
        alternates: Vec::new(),
        title: title.to_owned(),
        description: text.to_owned(),
        trail: Vec::new(),
        is_indexed: false,
        updated: None,
        body: format!("<h1>{title}</h1><p>{text}</p>{}", views::app_button(l, "/", button)),
        data: Vec::new(),
    };
    // No address of its own: nothing must say that this is the first page.
    let bare = Site { url: None, ..site.clone() };
    let mut response = page(&HeaderMap::new(), &document, &bare);
    *response.status_mut() = if is_gone { StatusCode::GONE } else { StatusCode::NOT_FOUND };
    let set = response.headers_mut();
    set.remove(ETAG);
    set.insert(CACHE_CONTROL, HeaderValue::from_static("public, max-age=600"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_are_cut_at_a_word() {
        assert_eq!(shortened("Liège Guillemins", 40), "Liège Guillemins");
        assert_eq!(shortened("Liège Guillemins, train", 18), "Liège Guillemins…");
        assert_eq!(shortened("ééééééé", 3), "ééé…");
    }
}
