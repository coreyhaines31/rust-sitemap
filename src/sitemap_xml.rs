//! sitemap.xml reading and writing (<https://www.sitemaps.org/protocol.html>): a `<urlset>` of
//! page URLs or a `<sitemapindex>` of child sitemap URLs.

use std::fmt;

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::html::entity_char;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SitemapKind {
    UrlSet,
    Index,
}

/// The `<loc>` values of one sitemap file, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitemapDoc {
    pub kind: SitemapKind,
    pub locs: Vec<String>,
}

/// Why a sitemap could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitemapError {
    pub detail: String,
}

impl fmt::Display for SitemapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for SitemapError {}

fn malformed(why: impl fmt::Display) -> SitemapError {
    SitemapError {
        detail: format!("not well-formed XML ({why})"),
    }
}

/// Reads the `<loc>` of every `<url>` in a `<urlset>`, or of every `<sitemap>` in a
/// `<sitemapindex>`. Extension elements such as `<image:loc>` are skipped.
pub fn parse_sitemap(text: &str) -> Result<SitemapDoc, SitemapError> {
    let mut reader = Reader::from_str(text);
    let mut kind: Option<SitemapKind> = None;
    let mut locs = Vec::new();
    // Qualified names of the open elements, outermost first.
    let mut open: Vec<String> = Vec::new();
    let mut loc: Option<String> = None;
    loop {
        let event = reader.read_event().map_err(malformed)?;
        match event {
            Event::Start(ref tag) | Event::Empty(ref tag) => {
                let name = String::from_utf8_lossy(tag.name().as_ref()).into_owned();
                let k = match kind {
                    Some(k) => k,
                    None => {
                        let k = match tag.local_name().as_ref() {
                            b"urlset" => SitemapKind::UrlSet,
                            b"sitemapindex" => SitemapKind::Index,
                            _ => {
                                return Err(SitemapError {
                                    detail: format!(
                                        "root element is <{name}>, not <urlset> or <sitemapindex>"
                                    ),
                                })
                            }
                        };
                        *kind.insert(k)
                    }
                };
                if let Event::Start(_) = event {
                    let entry = if k == SitemapKind::Index {
                        "sitemap"
                    } else {
                        "url"
                    };
                    if name == "loc" && open.len() == 2 && open[1] == entry {
                        loc = Some(String::new());
                    }
                    open.push(name);
                }
            }
            Event::End(_) => {
                if let Some(value) = loc.take() {
                    let value = value.trim();
                    if !value.is_empty() {
                        locs.push(value.to_string());
                    }
                }
                open.pop();
            }
            Event::Text(t) => {
                if let Some(l) = loc.as_mut() {
                    l.push_str(&String::from_utf8_lossy(&t));
                }
            }
            Event::CData(t) => {
                if let Some(l) = loc.as_mut() {
                    l.push_str(&String::from_utf8_lossy(&t));
                }
            }
            Event::GeneralRef(r) => {
                if let Some(l) = loc.as_mut() {
                    let name = String::from_utf8_lossy(&r);
                    match entity_char(&name) {
                        Some(c) => l.push(c),
                        None => return Err(malformed(format_args!("unknown entity &{name};"))),
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if let Some(name) = open.last() {
        return Err(malformed(format_args!("<{name}> is never closed")));
    }
    let Some(kind) = kind else {
        return Err(SitemapError {
            detail: "no <urlset> or <sitemapindex> element".into(),
        });
    };
    Ok(SitemapDoc { kind, locs })
}

/// Escapes the five XML special characters, as the sitemap protocol asks for in `<loc>`.
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// A `<urlset>` sitemap listing `urls` in order.
pub fn render_sitemap(urls: &[String]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for u in urls {
        out.push_str(&format!("  <url><loc>{}</loc></url>\n", xml_escape(u)));
    }
    out.push_str("</urlset>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const URLSET: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"
        xmlns:image="http://www.google.com/schemas/sitemap-image/1.1">
  <url>
    <loc>https://example.com/</loc>
    <lastmod>2026-12-01</lastmod>
  </url>
  <url>
    <loc>
      https://example.com/search?q=a&amp;page=2
    </loc>
    <image:image><image:loc>https://example.com/photo.jpg</image:loc></image:image>
  </url>
  <!-- <url><loc>https://example.com/commented-out</loc></url> -->
  <url><loc><![CDATA[https://example.com/cdata?a=1&b=2]]></loc></url>
  <url><loc>https://example.com/caf&#233;&#x3F;x=1</loc></url>
  <url><loc></loc></url>
</urlset>
"#;

    const INDEX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <sitemap><loc>https://example.com/sitemap-pages.xml</loc></sitemap>
  <sitemap><loc>https://example.com/sitemap-posts.xml</loc><lastmod>2026-12-01</lastmod></sitemap>
</sitemapindex>
"#;

    fn parse_error(text: &str) -> String {
        match parse_sitemap(text) {
            Ok(_) => "<parsed>".into(),
            Err(e) => e.detail,
        }
    }

    #[test]
    fn parse_sitemap_reads_page_locs_decodes_entities_and_cdata_and_skips_extensions() {
        let doc = parse_sitemap(URLSET).unwrap();
        assert_eq!(doc.kind, SitemapKind::UrlSet);
        assert_eq!(
            doc.locs,
            [
                "https://example.com/",
                "https://example.com/search?q=a&page=2",
                "https://example.com/cdata?a=1&b=2",
                "https://example.com/café?x=1",
            ]
        );
    }

    #[test]
    fn parse_sitemap_reads_a_sitemap_index() {
        let doc = parse_sitemap(INDEX).unwrap();
        assert_eq!(doc.kind, SitemapKind::Index);
        assert_eq!(
            doc.locs,
            [
                "https://example.com/sitemap-pages.xml",
                "https://example.com/sitemap-posts.xml"
            ]
        );
    }

    #[test]
    fn parse_sitemap_refuses_html_broken_xml_and_other_roots() {
        assert_eq!(
            parse_error("<html><body>Not found</body></html>"),
            "root element is <html>, not <urlset> or <sitemapindex>"
        );
        assert!(parse_error("").contains("no <urlset>"));
        assert!(parse_error("<urlset><url><loc>a</loc></url").starts_with("not well-formed XML"));
        assert!(parse_error("<urlset><url><loc>a</loc></url>").starts_with("not well-formed XML"));
        assert!(parse_error("<urlset><url><loc>a</url></loc></urlset>")
            .starts_with("not well-formed XML"));
    }

    #[test]
    fn an_empty_root_element_is_a_sitemap_with_no_urls() {
        let doc = parse_sitemap("<urlset/>").unwrap();
        assert_eq!(doc.kind, SitemapKind::UrlSet);
        assert!(doc.locs.is_empty());
    }

    #[test]
    fn render_sitemap_escapes_and_round_trips_through_parse_sitemap() {
        let urls: Vec<String> = [
            "https://example.com/",
            "https://example.com/a?x=1&y=<2>",
            "https://example.com/caf\u{e9}/'q'",
        ]
        .map(String::from)
        .to_vec();
        let text = render_sitemap(&urls);
        assert!(text.contains("<loc>https://example.com/a?x=1&amp;y=&lt;2&gt;</loc>"));
        assert!(text.contains("caf\u{e9}/&apos;q&apos;"));
        assert!(text.starts_with(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">"
        ));
        assert_eq!(parse_sitemap(&text).unwrap().locs, urls);
    }
}
