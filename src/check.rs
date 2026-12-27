//! The `check` command: fetch robots.txt and the sitemaps, test every listed URL, optionally
//! crawl, and collect what is wrong.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::crawl::{crawl, page_noindex};
use crate::fetch::Client;
use crate::html::{robots_directive_noindex, scan_html};
use crate::robots::{parse_robots, robots_allow_all, robots_disallow_all, Robots, Verdict};
use crate::sitemap_xml::{parse_sitemap, SitemapDoc, SitemapKind};
use crate::url::{parse_url, Url};

/// One thing the report flags. Any problem makes the run exit 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// A stable code such as `url_status` or `missing_from_sitemap` (see the README).
    pub kind: String,
    pub url: String,
    pub detail: String,
}

/// One sitemap file the check read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SitemapSummary {
    pub url: String,
    /// `urlset`, `index`, or `error`.
    pub kind: String,
    /// URLs it lists: pages for a urlset, child sitemaps for an index.
    pub entries: usize,
}

/// Everything `check` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub site: String,
    pub agent: String,
    pub robots_url: String,
    /// `found`, `missing` (4xx, so everything is allowed) or `unreachable` (so nothing is).
    pub robots_status: String,
    pub sitemaps: Vec<SitemapSummary>,
    /// Distinct page URLs the sitemaps list.
    pub listed: usize,
    /// Listed URLs that were fetched and answered 2xx with nothing wrong.
    pub ok: usize,
    /// Pages fetched by `--crawl`, 0 without it.
    pub crawled: usize,
    pub crawl_truncated: bool,
    pub problems: Vec<Problem>,
    /// Things worth knowing that are not problems, such as ignored robots.txt lines.
    pub notes: Vec<String>,
}

impl Report {
    fn problem(&mut self, kind: &str, url: &str, detail: impl Into<String>) {
        self.problems.push(Problem {
            kind: kind.into(),
            url: url.into(),
            detail: detail.into(),
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOptions {
    pub site: String,
    /// The robots.txt user agent to obey.
    pub agent: String,
    /// Sitemaps to read instead of the ones robots.txt names.
    pub sitemaps: Vec<String>,
    pub crawl: bool,
    /// Pages to fetch at most while crawling.
    pub limit: usize,
    /// Listed URLs to fetch at most; the rest are counted but not fetched.
    pub max_urls: usize,
}

impl Default for CheckOptions {
    fn default() -> Self {
        CheckOptions {
            site: String::new(),
            agent: "*".into(),
            sitemaps: Vec::new(),
            crawl: false,
            limit: 100,
            max_urls: 1000,
        }
    }
}

/// A command line or URL the tool can't use. The run exits 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError {
    pub detail: String,
}

impl UsageError {
    pub fn new(detail: impl Into<String>) -> Self {
        UsageError {
            detail: detail.into(),
        }
    }
}

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for UsageError {}

/// How robots.txt was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RobotsFetch {
    pub url: String,
    /// `found`, `missing` or `unreachable`.
    pub status: &'static str,
    pub robots: Robots,
    /// Why it couldn't be read, when `status` is `unreachable`.
    pub error: String,
}

/// Fetches and parses `origin`'s robots.txt, following up to 5 redirects. A 4xx means no rules;
/// a 5xx, a network error or too many redirects means everything is blocked (RFC 9309 section
/// 2.3.1).
pub fn fetch_robots(client: &Client, origin: &Url) -> RobotsFetch {
    let url = format!("{}/robots.txt", origin.origin());
    let page = client.fetch_following(&url);
    if page.is_ok() {
        RobotsFetch {
            url,
            status: "found",
            robots: parse_robots(&page.body),
            error: String::new(),
        }
    } else if (400..=499).contains(&page.status) {
        RobotsFetch {
            url,
            status: "missing",
            robots: robots_allow_all(),
            error: String::new(),
        }
    } else {
        RobotsFetch {
            url,
            status: "unreachable",
            robots: robots_disallow_all(),
            error: page.outcome(),
        }
    }
}

/// Reads one sitemap file, recording it in the report. Returns its document if it parsed.
fn read_sitemap(client: &Client, report: &mut Report, url: &str) -> Option<SitemapDoc> {
    let page = client.fetch_following(url);
    let failed = |report: &mut Report, kind: &str, detail: String| {
        report.sitemaps.push(SitemapSummary {
            url: url.into(),
            kind: "error".into(),
            entries: 0,
        });
        report.problem(kind, url, detail);
        None
    };
    if !page.is_ok() {
        return failed(report, "sitemap_unreachable", page.outcome());
    }
    match parse_sitemap(&page.body) {
        Ok(doc) => {
            let kind = if doc.kind == SitemapKind::Index {
                "index"
            } else {
                "urlset"
            };
            report.sitemaps.push(SitemapSummary {
                url: url.into(),
                kind: kind.into(),
                entries: doc.locs.len(),
            });
            if doc.locs.is_empty() {
                report.problem("sitemap_empty", url, "lists no URLs");
            }
            Some(doc)
        }
        Err(e) => failed(report, "sitemap_invalid", e.detail),
    }
}

/// Runs the whole check. Only a bad site URL fails; everything else is a problem in the report.
pub fn run_check(client: &Client, opts: &CheckOptions) -> Result<Report, UsageError> {
    let site = parse_url(&opts.site)
        .ok_or_else(|| UsageError::new(format!("not an absolute http(s) URL: {}", opts.site)))?;
    let rf = fetch_robots(client, &site);
    let mut report = Report {
        site: site.text(),
        agent: opts.agent.clone(),
        robots_url: rf.url.clone(),
        robots_status: rf.status.into(),
        sitemaps: Vec::new(),
        listed: 0,
        ok: 0,
        crawled: 0,
        crawl_truncated: false,
        problems: Vec::new(),
        notes: Vec::new(),
    };
    match rf.status {
        "unreachable" => report.problem(
            "robots_unreachable",
            &rf.url,
            format!("{}; crawlers treat the whole site as blocked", rf.error),
        ),
        "missing" => report
            .notes
            .push(format!("no robots.txt ({}); every path is allowed", rf.url)),
        _ => {}
    }
    for w in &rf.robots.warnings {
        report.notes.push(format!("robots.txt {w}"));
    }

    // Which sitemaps to read: the ones asked for, else robots.txt's, else /sitemap.xml.
    let mut roots = opts.sitemaps.clone();
    if roots.is_empty() {
        roots = rf.robots.sitemaps.clone();
        if roots.is_empty() {
            let guess = format!("{}/sitemap.xml", site.origin());
            report
                .notes
                .push(format!("robots.txt names no sitemap; trying {guess}"));
            roots.push(guess);
        }
    }

    // Page URLs, normalized and deduplicated, in the order the sitemaps list them.
    let mut pages: Vec<Url> = Vec::new();
    let mut listed: HashSet<String> = HashSet::new();
    for root in &roots {
        let Some(doc) = read_sitemap(client, &mut report, root) else {
            continue;
        };
        let mut locs: Vec<String> = Vec::new();
        if doc.kind == SitemapKind::Index {
            for child in &doc.locs {
                let Some(cd) = read_sitemap(client, &mut report, child) else {
                    continue;
                };
                if cd.kind == SitemapKind::Index {
                    report.problem(
                        "sitemap_nested_index",
                        child,
                        "a sitemap index inside a sitemap index is not allowed; not followed",
                    );
                    continue;
                }
                locs.extend(cd.locs);
            }
        } else {
            locs = doc.locs;
        }
        for loc in locs {
            let Some(u) = parse_url(&loc) else {
                report.problem("url_invalid", &loc, "not an absolute http(s) URL");
                continue;
            };
            if listed.insert(u.text()) {
                pages.push(u);
            } else {
                report
                    .notes
                    .push(format!("listed more than once: {}", u.text()));
            }
        }
    }
    report.listed = pages.len();

    let mut fetched = 0;
    let mut over_limit = 0;
    for u in &pages {
        let p = u.text();
        if !u.same_origin(&site) {
            report.problem(
                "url_other_host",
                &p,
                format!(
                    "not on {}; sitemaps may only list URLs on their own site",
                    site.origin()
                ),
            );
            continue;
        }
        let verdict = rf.robots.check(&opts.agent, &u.path);
        if !verdict.allowed {
            report.problem("url_blocked", &p, blocked_detail(&verdict, &opts.agent));
            continue;
        }
        if fetched >= opts.max_urls {
            over_limit += 1;
            continue;
        }
        fetched += 1;
        let page = client.fetch(&p);
        if !page.is_ok() {
            let detail = if page.is_redirect() {
                format!(
                    "{} redirect to {}; list the final URL instead",
                    page.outcome(),
                    page.location
                )
            } else {
                page.outcome()
            };
            report.problem("url_status", &p, detail);
            continue;
        }
        let noindex = (page.is_html() && page_noindex(&page, &scan_html(&page.body)))
            || robots_directive_noindex(&page.x_robots_tag);
        if noindex {
            report.problem(
                "url_noindex",
                &p,
                "the page asks not to be indexed (robots meta tag or X-Robots-Tag)",
            );
            continue;
        }
        report.ok += 1;
    }
    if over_limit > 0 {
        report.notes.push(format!(
            "{over_limit} listed URLs were not fetched (--max-urls {}); raise it to check them",
            opts.max_urls
        ));
    }

    if opts.crawl {
        let result = crawl(client, &site, &rf.robots, &opts.agent, opts.limit);
        report.crawled = result.pages.len();
        report.crawl_truncated = result.truncated;
        if result.truncated {
            report.notes.push(format!(
                "the crawl stopped at --limit {} pages; raise it to crawl further",
                opts.limit
            ));
        }
        for cp in result.pages {
            if cp.indexable && !listed.contains(&cp.url) {
                let via = if cp.found_on.is_empty() {
                    "the start page".to_string()
                } else {
                    format!("linked from {}", cp.found_on)
                };
                report.problem(
                    "missing_from_sitemap",
                    &cp.url,
                    format!("found by crawling ({via}) but not in any sitemap"),
                );
            }
        }
    }
    Ok(report)
}

/// `blocked for * by robots.txt line 3: Disallow: /private`.
pub fn blocked_detail(v: &Verdict, agent: &str) -> String {
    match &v.rule {
        Some(rule) if rule.line == 0 => {
            "robots.txt could not be fetched, so everything is blocked".into()
        }
        Some(rule) => format!(
            "blocked for {agent} by robots.txt line {}: {}",
            rule.line,
            rule.text()
        ),
        None => "blocked by robots.txt".into(),
    }
}
