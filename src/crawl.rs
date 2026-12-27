//! A polite same-origin crawler: breadth first from one URL, obeying robots.txt, up to a page
//! limit.

use std::collections::{HashSet, VecDeque};

use crate::fetch::{Client, Page};
use crate::html::{robots_directive_noindex, scan_html, PageInfo};
use crate::robots::Robots;
use crate::url::{parse_url, resolve, Url};

/// One page the crawler fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawledPage {
    pub url: String,
    pub status: u16,
    /// 2xx HTML that does not ask to stay out of the index: a page a sitemap should list.
    pub indexable: bool,
    /// The first page that linked here, empty for the start page.
    pub found_on: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrawlResult {
    pub pages: Vec<CrawledPage>,
    /// Same-origin URLs the crawler skipped because robots.txt blocks them.
    pub blocked: Vec<String>,
    /// True when the page limit stopped the crawl with URLs still queued.
    pub truncated: bool,
}

/// Whether `page` asks search engines to leave it out of the index.
pub fn page_noindex(page: &Page, info: &PageInfo) -> bool {
    info.noindex || robots_directive_noindex(&page.x_robots_tag)
}

/// Crawls same-origin pages from `start`, fetching at most `limit` of them. Links are taken from
/// `<a href>` and `<area href>` on HTML pages, and same-origin redirects are followed.
pub fn crawl(
    client: &Client,
    start: &Url,
    robots: &Robots,
    agent: &str,
    limit: usize,
) -> CrawlResult {
    let mut result = CrawlResult::default();
    // Each queued URL with the page that first linked to it.
    let mut queue: VecDeque<(String, String)> = VecDeque::from([(start.text(), String::new())]);
    let mut seen: HashSet<String> = HashSet::from([start.text()]);
    while let Some((url_text, from)) = queue.pop_front() {
        let Some(u) = parse_url(&url_text) else {
            continue;
        };
        if !robots.check(agent, &u.path).allowed {
            result.blocked.push(url_text);
            continue;
        }
        if result.pages.len() >= limit {
            result.truncated = true;
            break;
        }
        let page = client.fetch(&url_text);
        let mut links: Vec<Url> = Vec::new();
        let mut indexable = false;
        if page.is_ok() && page.is_html() {
            let info = scan_html(&page.body);
            indexable = !page_noindex(&page, &info);
            let base = info
                .base
                .as_deref()
                .and_then(|b| resolve(&u, b))
                .unwrap_or_else(|| u.clone());
            links.extend(info.links.iter().filter_map(|href| resolve(&base, href)));
        } else if page.is_redirect() {
            links.extend(resolve(&u, &page.location));
        }
        for link in links {
            if link.same_origin(start) && seen.insert(link.text()) {
                queue.push_back((link.text(), url_text.clone()));
            }
        }
        result.pages.push(CrawledPage {
            url: url_text,
            status: page.status,
            indexable,
            found_on: from,
        });
    }
    result
}
