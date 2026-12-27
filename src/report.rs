//! Turning a `Report` into readable text or JSON.

use serde::Serialize;

use crate::check::Report;

/// A short label for a problem code, shown in the text report.
pub fn problem_label(kind: &str) -> String {
    match kind {
        "robots_unreachable" => "ROBOTS.TXT",
        "sitemap_unreachable" | "sitemap_invalid" | "sitemap_empty" | "sitemap_nested_index" => {
            "SITEMAP"
        }
        "url_invalid" => "INVALID URL",
        "url_other_host" => "OTHER HOST",
        "url_blocked" => "BLOCKED",
        "url_status" => "BAD STATUS",
        "url_noindex" => "NOINDEX",
        "missing_from_sitemap" => "NOT IN SITEMAP",
        other => return other.to_ascii_uppercase(),
    }
    .into()
}

/// `s` followed by spaces up to `width` bytes, and always at least one.
pub fn pad_end(s: &str, width: usize) -> String {
    let fill = width.saturating_sub(s.len()).max(1);
    format!("{s}{}", " ".repeat(fill))
}

/// `1 page` or `3 pages`.
pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The report as text for a terminal or a CI log.
pub fn render_text(r: &Report) -> String {
    let mut out = format!(
        "rust-sitemap check {} (user agent: {})\n\n",
        r.site, r.agent
    );
    out.push_str(&format!(
        "robots.txt  {}: {}\n",
        r.robots_url, r.robots_status
    ));
    for s in &r.sitemaps {
        let what = match s.kind.as_str() {
            "index" => format!("index of {}", plural(s.entries, "sitemap", "sitemaps")),
            "urlset" => plural(s.entries, "URL", "URLs"),
            _ => "could not be read".into(),
        };
        out.push_str(&format!("sitemap     {}: {what}\n", s.url));
    }
    out.push_str(&format!("pages       {} listed, {} OK\n", r.listed, r.ok));
    if r.crawled > 0 {
        let more = if r.crawl_truncated {
            " (stopped at the page limit)"
        } else {
            ""
        };
        out.push_str(&format!(
            "crawl       {} fetched{more}\n",
            plural(r.crawled, "page", "pages")
        ));
    }
    if !r.notes.is_empty() {
        out.push_str("\nNotes\n");
        for n in &r.notes {
            out.push_str(&format!("  - {n}\n"));
        }
    }
    if r.problems.is_empty() {
        out.push_str("\nNo problems found.\n");
        return out;
    }
    out.push_str(&format!("\nProblems ({})\n", r.problems.len()));
    let indent = " ".repeat(16);
    for p in &r.problems {
        out.push_str(&format!(
            "  {}{}\n",
            pad_end(&problem_label(&p.kind), 16),
            p.url
        ));
        out.push_str(&format!("  {indent}{}\n", p.detail));
    }
    out.push_str(&format!(
        "\n{} found.\n",
        plural(r.problems.len(), "problem", "problems")
    ));
    out
}

/// A value as pretty-printed JSON with a trailing newline.
pub fn render_json<T: Serialize>(value: &T) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("reports serialize to JSON");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{Problem, SitemapSummary};

    fn report() -> Report {
        Report {
            site: "https://example.com/".into(),
            agent: "*".into(),
            robots_url: "https://example.com/robots.txt".into(),
            robots_status: "found".into(),
            sitemaps: vec![
                SitemapSummary {
                    url: "https://example.com/i.xml".into(),
                    kind: "index".into(),
                    entries: 1,
                },
                SitemapSummary {
                    url: "https://example.com/p.xml".into(),
                    kind: "urlset".into(),
                    entries: 1,
                },
                SitemapSummary {
                    url: "https://example.com/x.xml".into(),
                    kind: "error".into(),
                    entries: 0,
                },
            ],
            listed: 1,
            ok: 0,
            crawled: 1,
            crawl_truncated: true,
            problems: vec![Problem {
                kind: "missing_from_sitemap".into(),
                url: "https://example.com/hidden".into(),
                detail: "found by crawling (the start page) but not in any sitemap".into(),
            }],
            notes: vec!["listed more than once: https://example.com/".into()],
        }
    }

    #[test]
    fn render_text_lays_out_summary_notes_and_problems() {
        assert_eq!(
            render_text(&report()),
            "rust-sitemap check https://example.com/ (user agent: *)

robots.txt  https://example.com/robots.txt: found
sitemap     https://example.com/i.xml: index of 1 sitemap
sitemap     https://example.com/p.xml: 1 URL
sitemap     https://example.com/x.xml: could not be read
pages       1 listed, 0 OK
crawl       1 page fetched (stopped at the page limit)

Notes
  - listed more than once: https://example.com/

Problems (1)
  NOT IN SITEMAP  https://example.com/hidden
                  found by crawling (the start page) but not in any sitemap

1 problem found.
"
        );
    }

    #[test]
    fn render_json_keeps_field_names_and_order() {
        let json = render_json(&report());
        let keys: Vec<&str> = json
            .lines()
            .filter(|l| l.starts_with("  \""))
            .map(|l| l.trim().split('"').nth(1).unwrap())
            .collect();
        assert_eq!(
            keys,
            [
                "site",
                "agent",
                "robots_url",
                "robots_status",
                "sitemaps",
                "listed",
                "ok",
                "crawled",
                "crawl_truncated",
                "problems",
                "notes"
            ]
        );
        assert!(json.ends_with("}\n"));
    }

    #[test]
    fn labels_and_padding() {
        assert_eq!(problem_label("url_status"), "BAD STATUS");
        assert_eq!(problem_label("sitemap_empty"), "SITEMAP");
        assert_eq!(problem_label("something_new"), "SOMETHING_NEW");
        assert_eq!(pad_end("NOT IN SITEMAP", 16), "NOT IN SITEMAP  ");
        assert_eq!(
            pad_end("A VERY LONG LABEL HERE", 16),
            "A VERY LONG LABEL HERE "
        );
    }
}
