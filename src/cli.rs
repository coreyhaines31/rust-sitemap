//! Command-line parsing and the three commands. `run` returns the exit status: 0 when nothing is
//! wrong, 1 when the run found a problem, 2 for a usage error.

use std::collections::HashSet;
use std::io::{Read, Write};

use serde::{Deserialize, Serialize};

use crate::check::{fetch_robots, run_check, CheckOptions, UsageError};
use crate::crawl::crawl;
use crate::fetch::Client;
use crate::report::{pad_end, plural, render_json, render_text};
use crate::robots::{agent_token, RuleKind};
use crate::sitemap_xml::render_sitemap;
use crate::url::parse_url;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const USAGE: &str = "\
rust-sitemap checks robots.txt and sitemap.xml, and generates sitemaps.

Usage:
  rust-sitemap check SITE [--agent UA] [--sitemap URL]... [--crawl] [--limit N] [--max-urls N] [--json]
  rust-sitemap robots SITE [--agent UA] [--path PATH]... [--json]
  rust-sitemap generate (--urls FILE | --crawl URL) [--limit N] [--agent UA] [--output FILE]

Commands:
  check     Read robots.txt and the sitemaps it names (or /sitemap.xml), follow a sitemap
            index one level down, and fetch every listed URL. Flags URLs that fail, redirect,
            are blocked by robots.txt, are noindex, or are on another host. With --crawl,
            also crawls the site and flags pages missing from the sitemap.
  robots    Show the robots.txt rules for a user agent, and whether each --path is blocked.
  generate  Write a sitemap.xml from a list of URLs (one per line, # for comments, - for
            stdin) or by crawling same-host pages from a start URL.

Options:
  --agent UA      robots.txt user agent to obey (default *)
  --sitemap URL   sitemap to check instead of the ones robots.txt names (repeatable)
  --crawl         check: also crawl the site; generate: crawl from this URL
  --limit N       most pages to fetch while crawling (default 100)
  --max-urls N    most sitemap URLs to fetch in check (default 1000)
  --path PATH     path to test against robots.txt (repeatable)
  --urls FILE     generate: read URLs from FILE (- for stdin)
  --output FILE   generate: write the sitemap to FILE instead of stdout
  --json          print the report as JSON
  -h, --help      show this help
  --version       show the version

Exit status: 0 no problems, 1 problems found, 2 usage or input error.

";

/// The parsed command line.
#[derive(Debug)]
struct Args {
    command: String,
    operand: String,
    agent: String,
    sitemaps: Vec<String>,
    paths: Vec<String>,
    crawl: bool,
    crawl_url: String,
    urls_file: String,
    output: String,
    limit: usize,
    max_urls: usize,
    json: bool,
}

/// The terminal streams a run reads and writes.
pub struct Io<'a> {
    pub stdin: &'a mut dyn Read,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
}

impl Io<'_> {
    fn out(&mut self, text: &str) {
        if let Err(e) = self
            .stdout
            .write_all(text.as_bytes())
            .and_then(|_| self.stdout.flush())
        {
            let _ = writeln!(
                self.stderr,
                "rust-sitemap: could not write the report ({})",
                e.kind()
            );
        }
    }

    fn eprintln(&mut self, text: &str) {
        let _ = writeln!(self.stderr, "{text}");
    }
}

fn parse_count(flag: &str, value: &str) -> Result<usize, UsageError> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(UsageError::new(format!(
            "{flag} needs a whole number, got `{value}`"
        )));
    }
    let n: usize = value
        .parse()
        .map_err(|_| UsageError::new(format!("{flag} needs a whole number, got `{value}`")))?;
    if n == 0 {
        return Err(UsageError::new(format!("{flag} must be at least 1")));
    }
    Ok(n)
}

fn parse_args(argv: &[String]) -> Result<Args, UsageError> {
    let mut a = Args {
        command: String::new(),
        operand: String::new(),
        agent: "*".into(),
        sitemaps: Vec::new(),
        paths: Vec::new(),
        crawl: false,
        crawl_url: String::new(),
        urls_file: String::new(),
        output: String::new(),
        limit: 100,
        max_urls: 1000,
        json: false,
    };
    let mut rest = argv.iter();
    while let Some(arg) = rest.next() {
        // `--flag=value` and `--flag value` both work.
        let (flag, inline) = match arg.split_once('=') {
            Some((name, given)) if arg.starts_with("--") => (name, Some(given)),
            _ => (arg.as_str(), None),
        };
        let takes_value = matches!(
            flag,
            "--agent" | "--sitemap" | "--path" | "--limit" | "--max-urls" | "--urls" | "--output"
        ) || (flag == "--crawl" && a.command == "generate");
        let mut value = String::new();
        if takes_value {
            value = match inline {
                Some(v) => v.to_string(),
                None => rest
                    .next()
                    .cloned()
                    .ok_or_else(|| UsageError::new(format!("{flag} needs a value")))?,
            };
        } else if inline.is_some() {
            return Err(UsageError::new(format!("{flag} takes no value")));
        }
        match flag {
            "--agent" => {
                if agent_token(&value).is_empty() {
                    return Err(UsageError::new(
                        "--agent needs a product token such as Googlebot or *",
                    ));
                }
                a.agent = value;
            }
            "--sitemap" => a.sitemaps.push(value),
            "--path" => a.paths.push(value),
            "--limit" => a.limit = parse_count(flag, &value)?,
            "--max-urls" => a.max_urls = parse_count(flag, &value)?,
            "--urls" => a.urls_file = value,
            "--output" => a.output = value,
            "--crawl" => {
                a.crawl = true;
                a.crawl_url = value;
            }
            "--json" => a.json = true,
            "-h" | "--help" => {
                a.command = "help".into();
                return Ok(a);
            }
            "--version" => {
                a.command = "version".into();
                return Ok(a);
            }
            _ if flag.starts_with('-') && flag != "-" => {
                return Err(UsageError::new(format!("unknown option {flag}")));
            }
            _ if a.command.is_empty() => a.command = flag.into(),
            _ if a.operand.is_empty() => a.operand = flag.into(),
            _ => return Err(UsageError::new(format!("unexpected argument `{flag}`"))),
        }
    }
    Ok(a)
}

/// Runs the command line `argv` (without the program name) and returns the exit status.
pub fn run(argv: &[String], io: &mut Io) -> u8 {
    match run_inner(argv, io) {
        Ok(code) => code,
        Err(e) => {
            io.eprintln(&format!(
                "rust-sitemap: {}\nRun `rust-sitemap --help` for usage.",
                e.detail
            ));
            2
        }
    }
}

fn run_inner(argv: &[String], io: &mut Io) -> Result<u8, UsageError> {
    let a = parse_args(argv)?;
    match a.command.as_str() {
        "" => {
            io.out(USAGE);
            Ok(2)
        }
        "help" => {
            io.out(USAGE);
            Ok(0)
        }
        "version" => {
            io.out(&format!("rust-sitemap {VERSION}\n"));
            Ok(0)
        }
        "check" => run_check_command(&a, io),
        "robots" => run_robots_command(&a, io),
        "generate" => run_generate_command(&a, io),
        other => Err(UsageError::new(format!(
            "unknown command `{other}`; try check, robots or generate"
        ))),
    }
}

fn need_site(a: &Args) -> Result<&str, UsageError> {
    if a.operand.is_empty() {
        return Err(UsageError::new(format!(
            "{} needs a site URL, such as https://example.com",
            a.command
        )));
    }
    Ok(&a.operand)
}

fn run_check_command(a: &Args, io: &mut Io) -> Result<u8, UsageError> {
    let opts = CheckOptions {
        site: need_site(a)?.into(),
        agent: a.agent.clone(),
        sitemaps: a.sitemaps.clone(),
        crawl: a.crawl,
        limit: a.limit,
        max_urls: a.max_urls,
    };
    let report = run_check(&Client::new(), &opts)?;
    io.out(&if a.json {
        render_json(&report)
    } else {
        render_text(&report)
    });
    Ok(if report.problems.is_empty() { 0 } else { 1 })
}

/// What `robots --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RobotsReport {
    pub url: String,
    pub status: String,
    pub agent: String,
    /// The group that applies, such as `googlebot` or `*`; empty when none does.
    pub group: String,
    pub rules: Vec<RuleOut>,
    pub sitemaps: Vec<String>,
    pub warnings: Vec<String>,
    pub paths: Vec<PathVerdict>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleOut {
    /// `allow` or `disallow`.
    pub kind: String,
    pub pattern: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathVerdict {
    pub path: String,
    pub allowed: bool,
    /// The deciding rule as `Disallow: /x (line 3)`, empty when no rule matched.
    pub rule: String,
}

fn run_robots_command(a: &Args, io: &mut Io) -> Result<u8, UsageError> {
    let site_text = need_site(a)?;
    let site = parse_url(site_text)
        .ok_or_else(|| UsageError::new(format!("not an absolute http(s) URL: {site_text}")))?;
    let rf = fetch_robots(&Client::new(), &site);
    let set = rf.robots.rules_for(&a.agent);
    let mut report = RobotsReport {
        url: rf.url.clone(),
        status: rf.status.into(),
        agent: a.agent.clone(),
        group: set.matched.clone(),
        rules: set
            .rules
            .iter()
            .map(|r| RuleOut {
                kind: if r.kind == RuleKind::Allow {
                    "allow"
                } else {
                    "disallow"
                }
                .into(),
                pattern: r.pattern.clone(),
                line: r.line,
            })
            .collect(),
        sitemaps: rf.robots.sitemaps.clone(),
        warnings: rf.robots.warnings.clone(),
        paths: Vec::new(),
    };
    let mut blocked = 0;
    for raw in &a.paths {
        // Accept full URLs too; only the path and query matter.
        let path = match parse_url(raw) {
            Some(u) => u.path,
            None if raw.starts_with('/') => raw.clone(),
            None => format!("/{raw}"),
        };
        let v = rf.robots.check(&a.agent, &path);
        if !v.allowed {
            blocked += 1;
        }
        let rule = match &v.rule {
            Some(r) if r.line == 0 => "robots.txt unreachable".to_string(),
            Some(r) => format!("{} (line {})", r.text(), r.line),
            None => String::new(),
        };
        report.paths.push(PathVerdict {
            path,
            allowed: v.allowed,
            rule,
        });
    }
    if a.json {
        io.out(&render_json(&report));
    } else {
        let mut t = format!("robots.txt {}: {}", report.url, report.status);
        if rf.status == "unreachable" {
            t.push_str(&format!(" ({}; everything is blocked)", rf.error));
        }
        t.push('\n');
        let group = if report.group.is_empty() {
            "none (everything allowed)"
        } else {
            &report.group
        };
        t.push_str(&format!("user agent {}, group: {group}\n", report.agent));
        if !set.rules.is_empty() {
            t.push_str("\nRules\n");
            for r in set.rules.iter().filter(|r| r.line > 0) {
                t.push_str(&format!("  line {}: {}\n", r.line, r.text()));
            }
        }
        if !report.sitemaps.is_empty() {
            t.push_str("\nSitemaps\n");
            for s in &report.sitemaps {
                t.push_str(&format!("  {s}\n"));
            }
        }
        if !report.warnings.is_empty() {
            t.push_str("\nIgnored lines\n");
            for w in &report.warnings {
                t.push_str(&format!("  {w}\n"));
            }
        }
        if !report.paths.is_empty() {
            t.push_str("\nPaths\n");
            for p in &report.paths {
                let label = pad_end(if p.allowed { "allowed" } else { "BLOCKED" }, 9);
                let why = if p.rule.is_empty() {
                    String::new()
                } else {
                    format!("  {}", p.rule)
                };
                t.push_str(&format!("  {label}{}{why}\n", p.path));
            }
        }
        io.out(&t);
    }
    Ok(if rf.status == "unreachable" || blocked > 0 {
        1
    } else {
        0
    })
}

fn run_generate_command(a: &Args, io: &mut Io) -> Result<u8, UsageError> {
    if !a.operand.is_empty() {
        return Err(UsageError::new(format!(
            "generate takes --urls FILE or --crawl URL, not `{}`",
            a.operand
        )));
    }
    if a.urls_file.is_empty() == a.crawl_url.is_empty() {
        return Err(UsageError::new(
            "generate needs exactly one of --urls FILE or --crawl URL",
        ));
    }
    let mut urls: Vec<String> = Vec::new();
    let mut problems = 0;
    if !a.urls_file.is_empty() {
        let text = read_input(&a.urls_file, io)?;
        let mut seen: HashSet<String> = HashSet::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match parse_url(line) {
                Some(u) => {
                    if seen.insert(u.text()) {
                        urls.push(u.text());
                    }
                }
                None => {
                    io.eprintln(&format!(
                        "line {}: not an absolute http(s) URL, skipped: {line}",
                        i + 1
                    ));
                    problems += 1;
                }
            }
        }
    } else {
        let start = parse_url(&a.crawl_url).ok_or_else(|| {
            UsageError::new(format!("not an absolute http(s) URL: {}", a.crawl_url))
        })?;
        let client = Client::new();
        let rf = fetch_robots(&client, &start);
        if rf.status == "unreachable" {
            io.eprintln(&format!(
                "robots.txt {} is unreachable ({}), so nothing may be crawled",
                rf.url, rf.error
            ));
            return Ok(1);
        }
        let result = crawl(&client, &start, &rf.robots, &a.agent, a.limit);
        for p in &result.pages {
            if p.indexable {
                urls.push(p.url.clone());
            } else if p.status == 0 || p.status >= 400 {
                let answer = if p.status == 0 {
                    "no response".to_string()
                } else {
                    format!("HTTP {}", p.status)
                };
                io.eprintln(&format!(
                    "broken link: {} answered {answer} (linked from {})",
                    p.url, p.found_on
                ));
                problems += 1;
            }
        }
        if result.truncated {
            io.eprintln(&format!(
                "stopped at --limit {} pages; the sitemap may be incomplete",
                a.limit
            ));
        }
        if !result.blocked.is_empty() {
            io.eprintln(&format!(
                "skipped {} blocked by robots.txt for {}",
                plural(result.blocked.len(), "URL", "URLs"),
                a.agent
            ));
        }
    }
    let xml_text = render_sitemap(&urls);
    if a.output.is_empty() {
        io.out(&xml_text);
    } else {
        std::fs::write(&a.output, xml_text)
            .map_err(|e| UsageError::new(format!("could not write {}: {e}", a.output)))?;
        io.eprintln(&format!(
            "wrote {} to {}",
            plural(urls.len(), "URL", "URLs"),
            a.output
        ));
    }
    Ok(if problems > 0 { 1 } else { 0 })
}

/// Reads `path`, or stdin for `-`.
fn read_input(path: &str, io: &mut Io) -> Result<String, UsageError> {
    let mut bytes = Vec::new();
    let read = if path == "-" {
        io.stdin.read_to_end(&mut bytes).map(|_| ())
    } else {
        std::fs::read(path).map(|b| bytes = b)
    };
    read.map_err(|_| UsageError::new(format!("could not read {path}")))?;
    String::from_utf8(bytes).map_err(|_| UsageError::new(format!("{path} is not UTF-8 text")))
}
