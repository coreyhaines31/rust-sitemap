//! End-to-end tests: the real command line against the local fixture server.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;

use common::{run_cli_against, run_cli_with_stdin, scratch_dir, CliRun, Server, Site};
use rust_sitemap::check::{Report, SitemapSummary};
use rust_sitemap::cli::{PathVerdict, RobotsReport, RuleOut};
use rust_sitemap::sitemap_xml::parse_sitemap;

const PAGE_HOME: &str = r#"<html><body>
  <a href="/about">About</a>
  <a href="/blog/">Blog</a>
  <a href="https://elsewhere.test/">Off-site</a>
</body></html>
"#;

/// A site with nothing wrong: robots.txt points at an index, the index at one urlset, and the
/// crawl finds exactly the listed pages.
fn healthy_site() -> Site {
    let mut s = Site::new();
    s.add(
        "/robots.txt",
        "200 OK",
        "text/plain",
        "User-agent: *\nDisallow: /admin/\nSitemap: {{base}}/sitemap_index.xml\n",
    );
    s.xml(
        "/sitemap_index.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <sitemap><loc>{{base}}/sitemap-pages.xml</loc></sitemap>
</sitemapindex>
"#,
    );
    s.xml(
        "/sitemap-pages.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <url><loc>{{base}}/</loc></url>
  <url><loc>{{base}}/about</loc></url>
  <url><loc>{{base}}/blog/</loc></url>
</urlset>
"#,
    );
    s.html("/", PAGE_HOME);
    s.html(
        "/about",
        r#"<a href="/">Home</a> <a href="/admin/">Admin</a>"#,
    );
    s.html("/blog/", r#"<a href="../about#team">About</a>"#);
    s
}

/// A site with one of every problem.
fn broken_site() -> Site {
    let mut s = Site::new();
    s.add(
        "/robots.txt",
        "200 OK",
        "text/plain",
        "User-agent: *
Disallow: /private/
Sitemap: {{base}}/sitemap_index.xml
Sitemap: {{base}}/missing-sitemap.xml
",
    );
    s.xml(
        "/sitemap_index.xml",
        r#"<sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <sitemap><loc>{{base}}/sitemap-pages.xml</loc></sitemap>
  <sitemap><loc>{{base}}/nested-index.xml</loc></sitemap>
  <sitemap><loc>{{base}}/not-xml.xml</loc></sitemap>
</sitemapindex>
"#,
    );
    s.xml(
        "/nested-index.xml",
        "<sitemapindex><sitemap><loc>{{base}}/deeper.xml</loc></sitemap></sitemapindex>",
    );
    s.html("/not-xml.xml", "<html><body>Oops</body></html>");
    s.xml(
        "/sitemap-pages.xml",
        r#"<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <url><loc>{{base}}/</loc></url>
  <url><loc>{{base}}/gone</loc></url>
  <url><loc>{{base}}/old</loc></url>
  <url><loc>{{base}}/private/report</loc></url>
  <url><loc>{{base}}/draft</loc></url>
  <url><loc>{{base}}/feed</loc></url>
  <url><loc>https://other.test/page</loc></url>
  <url><loc>/relative</loc></url>
  <url><loc>{{base}}/</loc></url>
</urlset>
"#,
    );
    s.html(
        "/",
        r#"<a href="/unlisted">Unlisted</a> <a href="/draft">Draft</a> <a href="/private/report">Private</a>"#,
    );
    s.add_with(
        "/old",
        "301 Moved Permanently",
        "text/html",
        "Location: {{base}}/new",
        "",
    );
    s.html("/new", "new");
    s.html("/draft", r#"<meta name="robots" content="noindex"> draft"#);
    s.add_with(
        "/feed",
        "200 OK",
        "application/rss+xml",
        "X-Robots-Tag: noindex",
        "<rss/>",
    );
    s.html("/unlisted", r#"<a href="/">Home</a>"#);
    s.add("/private/report", "200 OK", "text/html", "secret");
    s
}

fn report_of(run: &CliRun) -> Report {
    serde_json::from_str(&run.out).expect("check --json prints a report")
}

fn kinds_of(r: &Report) -> Vec<String> {
    r.problems
        .iter()
        .map(|p| format!("{} {}", p.kind, p.url))
        .collect()
}

#[test]
fn the_fixture_server_answers_a_request_over_a_real_socket() {
    let mut site = Site::new();
    site.add("/hello", "200 OK", "text/plain", "hi from {{base}}");
    let server = Server::start(site);
    let addr = server.base.trim_start_matches("http://");
    let mut conn = TcpStream::connect(addr).unwrap();
    conn.write_all(b"GET /hello HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut got = String::new();
    conn.read_to_string(&mut got).unwrap();
    assert!(got.starts_with("HTTP/1.1 200 OK\r\n"), "{got}");
    assert!(
        got.ends_with(&format!("\r\n\r\nhi from {}", server.base)),
        "{got}"
    );
}

#[test]
fn check_passes_a_healthy_site_with_and_without_crawling() {
    let plain = run_cli_against(&healthy_site(), &["check", "{{base}}"]);
    assert_eq!(plain.code, 0, "{}", plain.out);
    let b = &plain.base;
    assert!(plain
        .out
        .starts_with(&format!("rust-sitemap check {b}/ (user agent: *)\n\n")));
    assert!(plain
        .out
        .contains(&format!("robots.txt  {b}/robots.txt: found")));
    assert!(plain.out.contains(&format!(
        "sitemap     {b}/sitemap_index.xml: index of 1 sitemap"
    )));
    assert!(plain
        .out
        .contains(&format!("sitemap     {b}/sitemap-pages.xml: 3 URLs")));
    assert!(plain.out.contains("pages       3 listed, 3 OK"));
    assert!(plain.out.ends_with("No problems found.\n"));

    let crawled = run_cli_against(
        &healthy_site(),
        &["check", "{{base}}/", "--crawl", "--json"],
    );
    assert_eq!(crawled.code, 0, "{}", crawled.out);
    let r = report_of(&crawled);
    assert_eq!((r.listed, r.ok), (3, 3));
    // `/`, `/about` and `/blog/`; `/admin/` is blocked and the off-site link is ignored.
    assert_eq!(r.crawled, 3);
    assert!(r.problems.is_empty());
}

#[test]
fn check_flags_every_kind_of_sitemap_and_url_problem_and_exits_1() {
    let run1 = run_cli_against(&broken_site(), &["check", "{{base}}", "--crawl", "--json"]);
    assert_eq!(run1.code, 1);
    let b = &run1.base;
    let r = report_of(&run1);
    assert_eq!(
        kinds_of(&r),
        [
            format!("sitemap_nested_index {b}/nested-index.xml"),
            format!("sitemap_invalid {b}/not-xml.xml"),
            "url_invalid /relative".into(),
            format!("sitemap_unreachable {b}/missing-sitemap.xml"),
            format!("url_status {b}/gone"),
            format!("url_status {b}/old"),
            format!("url_blocked {b}/private/report"),
            format!("url_noindex {b}/draft"),
            format!("url_noindex {b}/feed"),
            "url_other_host https://other.test/page".into(),
            format!("missing_from_sitemap {b}/unlisted"),
        ]
    );
    assert_eq!((r.listed, r.ok), (7, 1));
    assert!(r.notes.contains(&format!("listed more than once: {b}/")));
    assert_eq!(
        r.problems[1].detail,
        "root element is <html>, not <urlset> or <sitemapindex>"
    );
    assert_eq!(r.problems[3].detail, "HTTP 404");
    assert_eq!(
        r.problems[5].detail,
        format!("HTTP 301 redirect to {b}/new; list the final URL instead")
    );
    assert_eq!(
        r.problems[6].detail,
        "blocked for * by robots.txt line 2: Disallow: /private/"
    );
    assert_eq!(
        r.problems[10].detail,
        format!("found by crawling (linked from {b}/) but not in any sitemap")
    );

    let text = run_cli_against(&broken_site(), &["check", "{{base}}"]);
    assert_eq!(text.code, 1);
    assert!(text.out.contains(&format!(
        "  BAD STATUS      {}/gone\n                  HTTP 404\n",
        text.base
    )));
    assert!(text.out.contains(&format!(
        "sitemap     {}/not-xml.xml: could not be read\n",
        text.base
    )));
    assert!(text.out.ends_with("10 problems found.\n"));
}

#[test]
fn check_flags_an_empty_sitemap() {
    let mut s = Site::new();
    s.xml(
        "/sitemap.xml",
        r#"<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"/>"#,
    );
    let got = run_cli_against(&s, &["check", "{{base}}", "--json"]);
    assert_eq!(got.code, 1);
    let r = report_of(&got);
    assert_eq!(
        kinds_of(&r),
        [format!("sitemap_empty {}/sitemap.xml", got.base)]
    );
    assert_eq!(
        r.notes[0],
        format!(
            "no robots.txt ({}/robots.txt); every path is allowed",
            got.base
        )
    );
}

#[test]
fn check_obeys_the_chosen_user_agents_robots_txt_group() {
    let mut s = Site::new();
    s.add(
        "/robots.txt",
        "200 OK",
        "text/plain",
        "User-agent: *\nAllow: /\n\nUser-agent: Googlebot\nDisallow: /beta\n",
    );
    s.xml(
        "/sitemap.xml",
        "<urlset><url><loc>{{base}}/beta</loc></url></urlset>",
    );
    s.html("/beta", "beta");
    let star = run_cli_against(&s, &["check", "{{base}}"]);
    assert_eq!(star.code, 0, "{}", star.out);
    assert!(star.out.contains(&format!(
        "robots.txt names no sitemap; trying {}/sitemap.xml",
        star.base
    )));
    let google = run_cli_against(&s, &["check", "{{base}}", "--agent", "Googlebot"]);
    assert_eq!(google.code, 1);
    assert!(google
        .out
        .contains("blocked for Googlebot by robots.txt line 5: Disallow: /beta"));
}

#[test]
fn a_missing_robots_txt_allows_everything_and_an_unreachable_one_blocks_everything() {
    let mut missing = Site::new();
    missing.xml(
        "/sitemap.xml",
        "<urlset><url><loc>{{base}}/</loc></url></urlset>",
    );
    missing.html("/", "home");
    let m = run_cli_against(&missing, &["check", "{{base}}", "--json"]);
    assert_eq!(m.code, 0, "{}", m.out);
    let mr = report_of(&m);
    assert_eq!(mr.robots_status, "missing");
    assert_eq!(mr.ok, 1);

    let mut down = Site::new();
    down.add(
        "/robots.txt",
        "503 Service Unavailable",
        "text/plain",
        "busy",
    );
    down.xml(
        "/sitemap.xml",
        "<urlset><url><loc>{{base}}/</loc></url></urlset>",
    );
    down.html("/", "home");
    let d = run_cli_against(&down, &["check", "{{base}}", "--json"]);
    assert_eq!(d.code, 1);
    let dr = report_of(&d);
    assert_eq!(dr.robots_status, "unreachable");
    assert_eq!(
        kinds_of(&dr),
        [
            format!("robots_unreachable {}/robots.txt", d.base),
            format!("url_blocked {}/", d.base)
        ]
    );
    assert_eq!(
        dr.problems[0].detail,
        "HTTP 503; crawlers treat the whole site as blocked"
    );
    assert_eq!(
        dr.problems[1].detail,
        "robots.txt could not be fetched, so everything is blocked"
    );
}

#[test]
fn a_site_that_does_not_answer_is_unreachable_not_a_crash() {
    // Bind and drop a listener so the port is very likely closed.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = vec![
        "check".to_string(),
        format!("http://127.0.0.1:{port}"),
        "--json".into(),
    ];
    let code = rust_sitemap::cli::run(
        &argv,
        &mut rust_sitemap::cli::Io {
            stdin: &mut std::io::empty(),
            stdout: &mut out,
            stderr: &mut err,
        },
    );
    assert_eq!(code, 1);
    let r: Report = serde_json::from_slice(&out).unwrap();
    assert_eq!(r.robots_status, "unreachable");
    assert_eq!(r.problems[0].kind, "robots_unreachable");
    assert!(
        !r.problems[0].detail.starts_with(';'),
        "{}",
        r.problems[0].detail
    );
}

#[test]
fn check_follows_redirects_for_robots_txt_and_sitemap_files() {
    let mut s = Site::new();
    s.add_with(
        "/robots.txt",
        "301 Moved Permanently",
        "text/plain",
        "Location: {{base}}/live/robots.txt",
        "",
    );
    s.add(
        "/live/robots.txt",
        "200 OK",
        "text/plain",
        "User-agent: *\nDisallow: /tmp/\nSitemap: {{base}}/sitemap.xml\n",
    );
    s.add_with(
        "/sitemap.xml",
        "302 Found",
        "text/plain",
        "Location: {{base}}/live/sitemap.xml",
        "",
    );
    s.xml(
        "/live/sitemap.xml",
        "<urlset><url><loc>{{base}}/</loc></url><url><loc>{{base}}/tmp/x</loc></url></urlset>",
    );
    s.html("/", "home");
    let got = run_cli_against(&s, &["check", "{{base}}", "--json"]);
    let r = report_of(&got);
    assert_eq!(r.robots_status, "found");
    assert_eq!(
        r.sitemaps,
        [SitemapSummary {
            url: format!("{}/sitemap.xml", got.base),
            kind: "urlset".into(),
            entries: 2
        }]
    );
    assert_eq!(kinds_of(&r), [format!("url_blocked {}/tmp/x", got.base)]);
    assert_eq!(got.code, 1);
}

#[test]
fn more_than_five_redirects_for_robots_txt_counts_as_unreachable() {
    let mut s = Site::new();
    s.add_with(
        "/robots.txt",
        "302 Found",
        "text/plain",
        "Location: {{base}}/r1",
        "",
    );
    for i in 1..=6 {
        s.add_with(
            &format!("/r{i}"),
            "302 Found",
            "text/plain",
            &format!("Location: {{{{base}}}}/r{}", i + 1),
            "",
        );
    }
    s.add("/r7", "200 OK", "text/plain", "User-agent: *\nAllow: /\n");
    let got = run_cli_against(&s, &["robots", "{{base}}", "--path", "/", "--json"]);
    assert_eq!(got.code, 1);
    let r: RobotsReport = serde_json::from_str(&got.out).unwrap();
    assert_eq!(r.status, "unreachable");
    assert_eq!(r.paths[0].rule, "robots.txt unreachable");
}

#[test]
fn check_reads_only_the_sitemaps_given_with_sitemap_and_caps_fetches_with_max_urls() {
    let mut s = Site::new();
    s.add(
        "/robots.txt",
        "200 OK",
        "text/plain",
        "Sitemap: {{base}}/broken.xml\n",
    );
    s.xml(
        "/good.xml",
        "<urlset><url><loc>{{base}}/a</loc></url><url><loc>{{base}}/b</loc></url><url><loc>{{base}}/c</loc></url></urlset>",
    );
    s.html("/a", "a");
    s.html("/b", "b");
    let got = run_cli_against(
        &s,
        &[
            "check",
            "{{base}}",
            "--sitemap={{base}}/good.xml",
            "--max-urls",
            "2",
            "--json",
        ],
    );
    assert_eq!(got.code, 0, "{}", got.out);
    let r = report_of(&got);
    assert_eq!((r.sitemaps.len(), r.listed, r.ok), (1, 3, 2));
    assert_eq!(
        r.notes,
        ["1 listed URLs were not fetched (--max-urls 2); raise it to check them"]
    );
}

#[test]
fn check_crawl_stops_at_the_limit_and_says_so() {
    let got = run_cli_against(
        &healthy_site(),
        &["check", "{{base}}", "--crawl", "--limit", "1"],
    );
    assert_eq!(got.code, 0, "{}", got.out);
    assert!(got
        .out
        .contains("crawl       1 page fetched (stopped at the page limit)\n"));
    assert!(got
        .out
        .contains("  - the crawl stopped at --limit 1 pages; raise it to crawl further\n"));
}

#[test]
fn robots_reports_rules_and_path_verdicts_exiting_1_when_a_path_is_blocked() {
    let blocked = run_cli_against(
        &broken_site(),
        &[
            "robots",
            "{{base}}",
            "--path",
            "/private/x",
            "--path",
            "{{base}}/blog?x=1",
        ],
    );
    assert_eq!(blocked.code, 1);
    let b = &blocked.base;
    assert!(blocked
        .out
        .starts_with(&format!("robots.txt {b}/robots.txt: found\n")));
    assert!(blocked.out.contains("user agent *, group: *\n"));
    assert!(blocked.out.contains("  line 2: Disallow: /private/\n"));
    assert!(blocked
        .out
        .contains("  BLOCKED  /private/x  Disallow: /private/ (line 2)\n"));
    assert!(blocked.out.contains("  allowed  /blog?x=1\n"));
    assert!(blocked.out.contains(&format!(
        "Sitemaps\n  {b}/sitemap_index.xml\n  {b}/missing-sitemap.xml\n"
    )));

    let fine = run_cli_against(
        &broken_site(),
        &["robots", "{{base}}", "--path", "/about", "--json"],
    );
    assert_eq!(fine.code, 0);
    let r: RobotsReport = serde_json::from_str(&fine.out).unwrap();
    assert_eq!(r.status, "found");
    assert_eq!(r.group, "*");
    assert_eq!(
        r.paths,
        [PathVerdict {
            path: "/about".into(),
            allowed: true,
            rule: String::new()
        }]
    );
    assert_eq!(
        r.rules,
        [RuleOut {
            kind: "disallow".into(),
            pattern: "/private/".into(),
            line: 2
        }]
    );
}

#[test]
fn robots_lists_ignored_lines_and_an_agent_with_no_group() {
    let mut s = Site::new();
    s.add(
        "/robots.txt",
        "200 OK",
        "text/plain",
        "User-agent: bingbot\nDisallow: /\nbogus\n",
    );
    let got = run_cli_against(
        &s,
        &[
            "robots",
            "{{base}}",
            "--agent",
            "Googlebot",
            "--path",
            "pricing",
        ],
    );
    assert_eq!(got.code, 0, "{}", got.out);
    assert!(got
        .out
        .contains("user agent Googlebot, group: none (everything allowed)\n"));
    assert!(got
        .out
        .contains("\nIgnored lines\n  line 3: no `field: value`, ignored\n"));
    assert!(got.out.contains("  allowed  /pricing\n"));
    assert!(!got.out.contains("Rules"));
}

#[test]
fn generate_crawl_writes_the_indexable_same_host_pages_it_finds() {
    let all = run_cli_against(&healthy_site(), &["generate", "--crawl", "{{base}}/"]);
    assert_eq!(all.code, 0, "{}", all.err);
    let doc = parse_sitemap(&all.out).unwrap();
    let b = &all.base;
    assert_eq!(
        doc.locs,
        [format!("{b}/"), format!("{b}/about"), format!("{b}/blog/")]
    );
    assert_eq!(all.err, "skipped 1 URL blocked by robots.txt for *\n");

    // The noindex draft is crawled but left out, and the redirect is followed.
    let mut s = broken_site();
    s.html(
        "/unlisted",
        r#"<a href="/old">Old</a> <a href="/gone">Gone</a>"#,
    );
    let dir = scratch_dir("generate-crawl");
    let out_path = dir.join("sitemap.xml");
    let out_arg = out_path.to_str().unwrap();
    let mixed = run_cli_against(
        &s,
        &["generate", "--crawl", "{{base}}", "--output", out_arg],
    );
    assert_eq!(mixed.code, 1);
    let written = parse_sitemap(&std::fs::read_to_string(&out_path).unwrap()).unwrap();
    let b = &mixed.base;
    assert_eq!(
        written.locs,
        [format!("{b}/"), format!("{b}/unlisted"), format!("{b}/new")]
    );
    assert!(mixed.err.contains(&format!(
        "broken link: {b}/gone answered HTTP 404 (linked from {b}/unlisted)\n"
    )));
    assert!(mixed.err.contains(&format!("wrote 3 URLs to {out_arg}\n")));
    assert!(mixed.out.is_empty());

    let capped = run_cli_against(
        &healthy_site(),
        &["generate", "--crawl", "{{base}}", "--limit", "2"],
    );
    assert_eq!(capped.code, 0);
    assert_eq!(parse_sitemap(&capped.out).unwrap().locs.len(), 2);
    assert!(capped
        .err
        .contains("stopped at --limit 2 pages; the sitemap may be incomplete\n"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn generate_crawl_resolves_links_against_base_href_and_skips_non_html() {
    let mut s = Site::new();
    s.html(
        "/",
        r#"<base href="/docs/"><a href="guide">Guide</a> <a href="/logo.png">Logo</a> <a href="mailto:a@b.test">Mail</a>"#,
    );
    s.html("/docs/guide", "guide");
    s.add("/logo.png", "200 OK", "image/png", "png");
    let got = run_cli_against(&s, &["generate", "--crawl", "{{base}}"]);
    assert_eq!(got.code, 0, "{}", got.err);
    let b = &got.base;
    assert_eq!(
        parse_sitemap(&got.out).unwrap().locs,
        [format!("{b}/"), format!("{b}/docs/guide")]
    );
}

#[test]
fn generate_crawl_refuses_when_robots_txt_is_unreachable() {
    let mut s = Site::new();
    s.add(
        "/robots.txt",
        "500 Internal Server Error",
        "text/plain",
        "oops",
    );
    let got = run_cli_against(&s, &["generate", "--crawl", "{{base}}"]);
    assert_eq!(got.code, 1);
    assert_eq!(
        got.err,
        format!(
            "robots.txt {}/robots.txt is unreachable (HTTP 500), so nothing may be crawled\n",
            got.base
        )
    );
    assert!(got.out.is_empty());
}

#[test]
fn generate_urls_normalizes_deduplicates_and_reports_bad_lines() {
    let dir = scratch_dir("generate-urls");
    let urls = dir.join("urls.txt");
    std::fs::write(
        &urls,
        "# pages\nHTTPS://Example.com\nhttps://example.com/\nhttps://example.com/a?x=1&y=2#frag\n\nnot-a-url\n",
    )
    .unwrap();
    let got = run_cli_against(
        &Site::new(),
        &["generate", "--urls", urls.to_str().unwrap()],
    );
    assert_eq!(got.code, 1);
    assert_eq!(
        got.err,
        "line 6: not an absolute http(s) URL, skipped: not-a-url\n"
    );
    assert!(got
        .out
        .contains("<loc>https://example.com/a?x=1&amp;y=2</loc>"));
    assert_eq!(
        parse_sitemap(&got.out).unwrap().locs,
        ["https://example.com/", "https://example.com/a?x=1&y=2"]
    );

    let clean = dir.join("clean.txt");
    std::fs::write(&clean, "https://example.com/\n").unwrap();
    let arg = format!("--urls={}", clean.to_str().unwrap());
    let ok = run_cli_against(&Site::new(), &["generate", &arg]);
    assert_eq!(ok.code, 0);

    let stdin = run_cli_with_stdin(
        &Site::new(),
        &["generate", "--urls", "-"],
        "https://example.com/b\r\n",
    );
    assert_eq!(stdin.code, 0);
    assert_eq!(
        parse_sitemap(&stdin.out).unwrap().locs,
        ["https://example.com/b"]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn usage_errors_exit_2_with_a_message() {
    let none = run_cli_against(&Site::new(), &[]);
    assert!(none.code == 2 && none.out.contains("Usage:"));
    let help = run_cli_against(&Site::new(), &["--help"]);
    assert!(help.code == 0 && help.out.contains("Exit status: 0 no problems"));
    let version = run_cli_against(&Site::new(), &["--version"]);
    assert_eq!(
        (version.code, version.out.as_str()),
        (0, "rust-sitemap 0.1.0\n")
    );
    let dir = scratch_dir("usage");
    let missing = dir.join("does-not-exist");
    let not_utf8 = dir.join("latin1.txt");
    std::fs::write(&not_utf8, b"https://example.com/caf\xe9\n").unwrap();
    let cases: Vec<Vec<&str>> = vec![
        vec!["check"],
        vec!["check", "example.com"],
        vec!["check", "{{base}}", "--limit", "0"],
        vec!["check", "{{base}}", "--limit", "ten"],
        vec!["check", "{{base}}", "--limit"],
        vec!["check", "{{base}}", "--json=yes"],
        vec!["check", "{{base}}", "--agent", "/2.0"],
        vec!["check", "{{base}}", "--bogus"],
        vec!["check", "{{base}}", "extra"],
        vec!["robots"],
        vec!["robots", "ftp://example.com"],
        vec!["generate"],
        vec!["generate", "{{base}}"],
        vec!["generate", "--urls", "/a", "--crawl", "{{base}}"],
        vec!["generate", "--crawl", "example.com"],
        vec!["generate", "--urls", missing.to_str().unwrap()],
        vec!["generate", "--urls", not_utf8.to_str().unwrap()],
        vec!["deploy", "{{base}}"],
    ];
    for c in &cases {
        let r = run_cli_against(&Site::new(), c);
        assert_eq!(r.code, 2, "{c:?}: {}", r.err);
        assert!(r.err.starts_with("rust-sitemap: "), "{c:?}: {}", r.err);
        assert!(
            r.err.ends_with("Run `rust-sitemap --help` for usage.\n"),
            "{c:?}: {}",
            r.err
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}
