//! robots.txt parsing and matching, following RFC 9309: groups of `User-agent` lines with their
//! `Allow` and `Disallow` rules, `Sitemap` lines, `*` and `$` in patterns, the longest matching
//! rule wins and `Allow` wins a tie.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleKind {
    Allow,
    Disallow,
}

impl RuleKind {
    /// `Allow` or `Disallow`, as robots.txt spells the field.
    pub fn word(self) -> &'static str {
        match self {
            RuleKind::Allow => "Allow",
            RuleKind::Disallow => "Disallow",
        }
    }
}

/// One `Allow` or `Disallow` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub kind: RuleKind,
    pub pattern: String,
    /// The 1-based line number in robots.txt, or 0 for the rule `robots_disallow_all` invents.
    pub line: usize,
}

impl Rule {
    /// `Disallow: /private/`.
    pub fn text(&self) -> String {
        format!("{}: {}", self.kind.word(), self.pattern)
    }
}

/// One group: the user agents it names and the rules that apply to them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub agents: Vec<String>,
    pub rules: Vec<Rule>,
}

/// A parsed robots.txt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Robots {
    pub groups: Vec<Group>,
    /// `Sitemap:` URLs, in file order.
    pub sitemaps: Vec<String>,
    /// Lines that were ignored, with the reason.
    pub warnings: Vec<String>,
}

/// The rules that apply to one user agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRules {
    /// The group name that matched, such as `googlebot` or `*`, or empty when no group did.
    pub matched: String,
    pub rules: Vec<Rule>,
}

/// Whether one path may be crawled, and the rule that decided it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub allowed: bool,
    pub rule: Option<Rule>,
}

/// The product token of a user agent, lowercased: `Googlebot/2.1` becomes `googlebot`.
pub fn agent_token(agent: &str) -> String {
    let t = agent.trim();
    if t == "*" {
        return "*".into();
    }
    t.bytes()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'-' || *b == b'_')
        .map(|b| b.to_ascii_lowercase() as char)
        .collect()
}

/// A robots.txt that allows everything, as when the file is missing (a 4xx answer).
pub fn robots_allow_all() -> Robots {
    Robots::default()
}

/// A robots.txt that blocks everything, as when it can't be fetched (a 5xx answer or a network
/// error). RFC 9309 section 2.3.1.4 tells crawlers to assume this.
pub fn robots_disallow_all() -> Robots {
    let rule = Rule {
        kind: RuleKind::Disallow,
        pattern: "/".into(),
        line: 0,
    };
    Robots {
        groups: vec![Group {
            agents: vec!["*".into()],
            rules: vec![rule],
        }],
        ..Robots::default()
    }
}

/// Parses robots.txt text. It never fails: lines it can't use become warnings.
pub fn parse_robots(text: &str) -> Robots {
    let mut robots = robots_allow_all();
    let mut agents: Vec<String> = Vec::new();
    let mut rules: Vec<Rule> = Vec::new();
    // True once the current group has a rule, so the next User-agent line starts a new group.
    let mut in_rules = false;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let mut line = match raw.find('#') {
            Some(at) => raw[..at].trim(),
            None => raw.trim(),
        };
        // A UTF-8 byte order mark may start the file.
        if n == 1 {
            if let Some(rest) = line.strip_prefix('\u{feff}') {
                line = rest.trim();
            }
        }
        if line.is_empty() {
            continue;
        }
        let Some(colon) = line.find(':') else {
            robots
                .warnings
                .push(format!("line {n}: no `field: value`, ignored"));
            continue;
        };
        let field = line[..colon].trim().to_ascii_lowercase();
        let value = line[colon + 1..].trim();
        match field.as_str() {
            "user-agent" => {
                if in_rules {
                    robots.groups.push(Group {
                        agents: std::mem::take(&mut agents),
                        rules: std::mem::take(&mut rules),
                    });
                    in_rules = false;
                }
                let token = agent_token(value);
                if token.is_empty() {
                    robots
                        .warnings
                        .push(format!("line {n}: empty user-agent, ignored"));
                } else {
                    agents.push(token);
                }
            }
            "allow" | "disallow" => {
                if agents.is_empty() {
                    robots.warnings.push(format!(
                        "line {n}: `{field}` before any user-agent, ignored"
                    ));
                    continue;
                }
                in_rules = true;
                // An empty pattern matches nothing (RFC 9309 section 2.2.2).
                if value.is_empty() {
                    continue;
                }
                let kind = if field == "allow" {
                    RuleKind::Allow
                } else {
                    RuleKind::Disallow
                };
                rules.push(Rule {
                    kind,
                    pattern: value.into(),
                    line: n,
                });
            }
            "sitemap" => {
                if value.is_empty() {
                    robots
                        .warnings
                        .push(format!("line {n}: empty sitemap, ignored"));
                } else {
                    robots.sitemaps.push(value.into());
                }
            }
            // Nonstandard but common; they don't change what is allowed.
            "crawl-delay" | "host" | "clean-param" => {}
            _ => robots
                .warnings
                .push(format!("line {n}: unknown field `{field}`, ignored")),
        }
    }
    if !agents.is_empty() {
        robots.groups.push(Group { agents, rules });
    }
    robots
}

impl Robots {
    /// The rules for `agent`: every group naming its product token, merged, or else every `*`
    /// group. An agent no group names, with no `*` group, has no rules and may crawl everything.
    pub fn rules_for(&self, agent: &str) -> AgentRules {
        let token = agent_token(agent);
        let found = self.collect_rules(&token);
        if !found.matched.is_empty() || token == "*" {
            return found;
        }
        self.collect_rules("*")
    }

    fn collect_rules(&self, token: &str) -> AgentRules {
        let mut out = AgentRules {
            matched: String::new(),
            rules: Vec::new(),
        };
        for g in self
            .groups
            .iter()
            .filter(|g| g.agents.iter().any(|a| a == token))
        {
            out.matched = token.into();
            out.rules.extend(g.rules.iter().cloned());
        }
        out
    }

    /// Whether `agent` may crawl `path` (the URL path with its query, starting with `/`).
    pub fn check(&self, agent: &str, path: &str) -> Verdict {
        if path == "/robots.txt" {
            return Verdict {
                allowed: true,
                rule: None,
            };
        }
        let mut best: Option<Rule> = None;
        for rule in self.rules_for(agent).rules {
            if !pattern_matches(&rule.pattern, path) {
                continue;
            }
            let wins = match &best {
                None => true,
                Some(b) => {
                    rule.pattern.len() > b.pattern.len()
                        || (rule.pattern.len() == b.pattern.len()
                            && rule.kind == RuleKind::Allow
                            && b.kind == RuleKind::Disallow)
                }
            };
            if wins {
                best = Some(rule);
            }
        }
        match best {
            None => Verdict {
                allowed: true,
                rule: None,
            },
            Some(b) => Verdict {
                allowed: b.kind == RuleKind::Allow,
                rule: Some(b),
            },
        }
    }
}

/// Whether robots.txt `pattern` matches the start of `path`. `*` matches any run of bytes and a
/// final `$` anchors the end.
pub fn pattern_matches(pattern: &str, path: &str) -> bool {
    let anchored = pattern.ends_with('$');
    let pat = if anchored {
        &pattern.as_bytes()[..pattern.len() - 1]
    } else {
        pattern.as_bytes()
    };
    let path = path.as_bytes();
    // Classic wildcard matching with one backtrack point for the last `*`.
    let (mut p, mut s) = (0, 0);
    let mut star: Option<usize> = None;
    let mut star_s = 0;
    loop {
        if p == pat.len() && (!anchored || s == path.len()) {
            return true;
        }
        if p < pat.len() && pat[p] == b'*' {
            star = Some(p);
            star_s = s;
            p += 1;
            continue;
        }
        if p < pat.len() && s < path.len() && pat[p] == path[s] {
            p += 1;
            s += 1;
            continue;
        }
        let Some(sp) = star else { return false };
        if star_s >= path.len() {
            return false;
        }
        star_s += 1;
        s = star_s;
        p = sp + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Example robots.txt
User-agent: *
Disallow: /admin/
Disallow: /search
Allow: /admin/help
Disallow: /*.pdf$

User-agent: Googlebot
User-agent: bingbot/2.0
Disallow: /private
Allow: /

Sitemap: https://example.com/sitemap.xml
Sitemap: https://example.com/news-sitemap.xml
Crawl-delay: 10
Noindex: /x
";

    fn allowed(r: &Robots, agent: &str, path: &str) -> bool {
        r.check(agent, path).allowed
    }

    #[test]
    fn parse_robots_reads_groups_rules_and_sitemaps() {
        let r = parse_robots(SAMPLE);
        assert_eq!(r.groups.len(), 2);
        assert_eq!(r.groups[0].agents, ["*"]);
        assert_eq!(r.groups[0].rules.len(), 4);
        assert_eq!(r.groups[1].agents, ["googlebot", "bingbot"]);
        assert_eq!(
            r.sitemaps,
            [
                "https://example.com/sitemap.xml",
                "https://example.com/news-sitemap.xml"
            ]
        );
        // Crawl-delay is known and silent; Noindex is not part of the standard.
        assert_eq!(r.warnings, ["line 16: unknown field `noindex`, ignored"]);
    }

    #[test]
    fn the_longest_match_wins_and_allow_wins_a_tie() {
        let r = parse_robots(SAMPLE);
        assert!(!allowed(&r, "*", "/admin/users"));
        assert!(allowed(&r, "*", "/admin/help"));
        assert!(allowed(&r, "*", "/admin/helpdesk"));
        assert!(!allowed(&r, "*", "/search?q=x"));
        assert!(!allowed(&r, "*", "/searching"));
        assert!(allowed(&r, "*", "/about"));
        let tie = parse_robots("User-agent: *\nDisallow: /page\nAllow: /page\n");
        assert!(allowed(&tie, "*", "/page"));
        let verdict = r.check("*", "/admin/users");
        assert_eq!(
            verdict.rule,
            Some(Rule {
                kind: RuleKind::Disallow,
                pattern: "/admin/".into(),
                line: 3
            })
        );
    }

    #[test]
    fn wildcards_and_end_anchors() {
        let r = parse_robots(SAMPLE);
        assert!(!allowed(&r, "*", "/files/report.pdf"));
        assert!(allowed(&r, "*", "/files/report.pdf?download=1"));
        assert!(pattern_matches("/*/edit", "/posts/12/edit"));
        assert!(pattern_matches("/a*b*c", "/aXXbYYc/more"));
        assert!(!pattern_matches("/a*b*c", "/aXXbYY"));
        assert!(pattern_matches("/exact$", "/exact"));
        assert!(!pattern_matches("/exact$", "/exact/"));
        assert!(pattern_matches("*", "/anything"));
        assert!(pattern_matches("/*$", "/"));
    }

    #[test]
    fn a_named_agent_uses_its_own_group_and_ignores_the_star_group() {
        let r = parse_robots(SAMPLE);
        assert!(allowed(&r, "Googlebot", "/admin/users"));
        assert!(!allowed(&r, "googlebot", "/private/notes"));
        assert!(!allowed(&r, "Bingbot", "/private"));
        assert_eq!(r.rules_for("Googlebot/2.1").matched, "googlebot");
        // An agent with no group of its own falls back to `*`.
        assert_eq!(r.rules_for("DuckDuckBot").matched, "*");
        assert!(!allowed(&r, "DuckDuckBot", "/admin/users"));
    }

    #[test]
    fn groups_for_the_same_agent_merge_and_an_agent_with_no_group_may_crawl_everything() {
        let r = parse_robots(
            "User-agent: a\nDisallow: /x\n\nUser-agent: b\nDisallow: /y\n\nUser-agent: a\nDisallow: /z\n",
        );
        assert!(!allowed(&r, "a", "/x"));
        assert!(!allowed(&r, "a", "/z"));
        assert!(allowed(&r, "a", "/y"));
        assert!(allowed(&r, "c", "/x"));
    }

    #[test]
    fn edge_cases_empty_disallow_rules_before_a_group_missing_colon_bom_and_robots_txt_itself() {
        let r = parse_robots("\u{feff}Disallow: /early\nUser-agent: *\nDisallow:\njunk line\n");
        assert!(allowed(&r, "*", "/anything"));
        assert!(allowed(&r, "*", "/early"));
        assert_eq!(
            r.warnings,
            [
                "line 1: `disallow` before any user-agent, ignored",
                "line 4: no `field: value`, ignored"
            ]
        );
        let all = robots_disallow_all();
        assert!(!allowed(&all, "*", "/"));
        assert!(!allowed(&all, "Googlebot", "/x"));
        assert!(allowed(&all, "*", "/robots.txt"));
        assert!(allowed(&robots_allow_all(), "*", "/admin"));
    }

    #[test]
    fn crlf_line_endings_and_comments_after_values() {
        let r = parse_robots(
            "User-agent: *\r\nDisallow: /tmp # scratch\r\nSitemap: https://example.com/s.xml\r\n",
        );
        assert!(!allowed(&r, "*", "/tmp/a"));
        assert_eq!(r.sitemaps, ["https://example.com/s.xml"]);
    }
}
