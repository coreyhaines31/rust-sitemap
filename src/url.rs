//! Absolute http(s) URLs: parsing, normalizing for comparison, and resolving links against a page.

/// An absolute `http` or `https` URL. `host` is lowercase, `port` is explicit (80 or 443 when the
/// text left it out) and `path` starts with `/` and keeps the query but never the fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
}

fn default_port(scheme: &str) -> u16 {
    if scheme == "https" {
        443
    } else {
        80
    }
}

impl Url {
    /// `scheme://host[:port]`, leaving out the scheme's default port.
    pub fn origin(&self) -> String {
        if self.port == default_port(&self.scheme) {
            format!("{}://{}", self.scheme, self.host)
        } else {
            format!("{}://{}:{}", self.scheme, self.host, self.port)
        }
    }

    /// The normalized text of the URL, which two equal URLs share.
    pub fn text(&self) -> String {
        format!("{}{}", self.origin(), self.path)
    }

    /// The path without its query, such as `/blog/` for `/blog/?page=2`.
    pub fn path_only(&self) -> &str {
        match self.path.find('?') {
            Some(at) => &self.path[..at],
            None => &self.path,
        }
    }

    /// Whether `self` and `other` share scheme, host and port.
    pub fn same_origin(&self, other: &Url) -> bool {
        self.scheme == other.scheme && self.host == other.host && self.port == other.port
    }
}

/// Drops `#fragment` from `text`.
fn strip_fragment(text: &str) -> &str {
    match text.find('#') {
        Some(at) => &text[..at],
        None => text,
    }
}

/// Parses an absolute `http://` or `https://` URL, or returns `None` for anything else.
pub fn parse_url(text: &str) -> Option<Url> {
    let t = strip_fragment(text.trim());
    let sep = t.find("://")?;
    let scheme = t[..sep].to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let rest = &t[sep + 3..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    // Userinfo (`user@host`) is refused: sitemap and crawl URLs never need it.
    if authority.contains('@') || authority.is_empty() {
        return None;
    }
    let colon = authority.rfind(':').unwrap_or(authority.len());
    let host = &authority[..colon];
    let mut port = default_port(&scheme);
    if colon + 1 < authority.len() {
        let digits = &authority[colon + 1..];
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n: u64 = digits.parse().ok()?;
        if n == 0 || n > 65535 {
            return None;
        }
        port = n as u16;
    }
    if host.is_empty() {
        return None;
    }
    let path = if tail.is_empty() {
        "/".to_string()
    } else if tail.starts_with('?') {
        format!("/{tail}")
    } else {
        tail.to_string()
    };
    Some(Url {
        scheme,
        host: host.to_ascii_lowercase(),
        port,
        path: remove_dot_segments(&path),
    })
}

/// Resolves `.` and `..` segments in the path part of `path` (RFC 3986 section 5.2.4), keeping
/// the query untouched.
fn remove_dot_segments(path: &str) -> String {
    let (only, query) = match path.find('?') {
        Some(at) => path.split_at(at),
        None => (path, ""),
    };
    if !only.contains("/.") {
        return path.to_string();
    }
    let parts: Vec<&str> = only.split('/').collect();
    let last = parts.len() - 1;
    let mut out: Vec<&str> = Vec::new();
    for (i, seg) in parts.iter().enumerate().skip(1) {
        match *seg {
            "." => {
                if i == last {
                    out.push("");
                }
            }
            ".." => {
                out.pop();
                if i == last {
                    out.push("");
                }
            }
            _ => out.push(seg),
        }
    }
    format!("/{}{}", out.join("/"), query)
}

/// Whether `href` starts with a URI scheme such as `mailto:` or `https:`.
fn has_scheme(href: &str) -> bool {
    for (i, b) in href.bytes().enumerate() {
        if b == b':' {
            return i > 0;
        }
        let ok = b.is_ascii_alphabetic()
            || (i > 0 && (b.is_ascii_digit() || b == b'+' || b == b'-' || b == b'.'));
        if !ok {
            return false;
        }
    }
    false
}

/// Resolves a link found on page `base` to an absolute URL, or returns `None` for links that
/// are not http(s), such as `mailto:` or `javascript:`.
pub fn resolve(base: &Url, href: &str) -> Option<Url> {
    let h = strip_fragment(href.trim());
    if has_scheme(h) {
        return parse_url(h);
    }
    if h.starts_with("//") {
        return parse_url(&format!("{}:{}", base.scheme, h));
    }
    if h.is_empty() {
        return Some(base.clone());
    }
    let path = if h.starts_with('/') {
        h.to_string()
    } else if h.starts_with('?') {
        format!("{}{}", base.path_only(), h)
    } else {
        let dir = base.path_only();
        let cut = dir.rfind('/').unwrap_or(0);
        format!("{}{}", &dir[..=cut], h)
    };
    parse_url(&format!("{}{}", base.origin(), path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url_text(text: &str) -> String {
        parse_url(text).map_or("<none>".into(), |u| u.text())
    }

    fn resolved(base: &str, href: &str) -> String {
        let b = parse_url(base).expect("base parses");
        resolve(&b, href).map_or("<none>".into(), |u| u.text())
    }

    #[test]
    fn parse_url_normalizes_case_default_ports_empty_paths_and_fragments() {
        assert_eq!(url_text("HTTPS://Example.COM"), "https://example.com/");
        assert_eq!(url_text("http://example.com:80/a"), "http://example.com/a");
        assert_eq!(
            url_text("https://example.com:443/a"),
            "https://example.com/a"
        );
        assert_eq!(
            url_text("http://127.0.0.1:8080/a?b=1#top"),
            "http://127.0.0.1:8080/a?b=1"
        );
        assert_eq!(
            url_text("https://example.com?q=1"),
            "https://example.com/?q=1"
        );
        // Path case is significant and stays as written.
        assert_eq!(
            url_text("https://example.com/Blog/"),
            "https://example.com/Blog/"
        );
    }

    #[test]
    fn parse_url_refuses_non_http_schemes_userinfo_and_bad_ports() {
        assert_eq!(url_text("ftp://example.com/"), "<none>");
        assert_eq!(url_text("/relative"), "<none>");
        assert_eq!(url_text("https://user@example.com/"), "<none>");
        assert_eq!(url_text("http://example.com:0/"), "<none>");
        assert_eq!(url_text("http://example.com:70000/"), "<none>");
        assert_eq!(url_text("http://example.com:+80/"), "<none>");
        assert_eq!(url_text("http://:80/"), "<none>");
    }

    #[test]
    fn parse_url_removes_dot_segments_but_keeps_the_query() {
        assert_eq!(
            url_text("https://example.com/a/./b/../c"),
            "https://example.com/a/c"
        );
        assert_eq!(
            url_text("https://example.com/a/b/.."),
            "https://example.com/a/"
        );
        assert_eq!(
            url_text("https://example.com/../x?y=../z"),
            "https://example.com/x?y=../z"
        );
    }

    #[test]
    fn resolve_handles_absolute_root_relative_query_and_scheme_relative_links() {
        let page = "https://example.com/blog/post.html?x=1";
        assert_eq!(resolved(page, "/about"), "https://example.com/about");
        assert_eq!(
            resolved(page, "other.html"),
            "https://example.com/blog/other.html"
        );
        assert_eq!(resolved(page, "../pricing"), "https://example.com/pricing");
        assert_eq!(
            resolved(page, "?page=2"),
            "https://example.com/blog/post.html?page=2"
        );
        assert_eq!(
            resolved(page, "#comments"),
            "https://example.com/blog/post.html?x=1"
        );
        assert_eq!(
            resolved(page, "//cdn.example.com/a.js"),
            "https://cdn.example.com/a.js"
        );
        assert_eq!(
            resolved(page, "https://other.test/x#y"),
            "https://other.test/x"
        );
        assert_eq!(resolved(page, "mailto:hi@example.com"), "<none>");
        assert_eq!(resolved(page, "javascript:void(0)"), "<none>");
        assert_eq!(resolved(page, "tel:+15555550100"), "<none>");
    }

    #[test]
    fn same_origin_compares_scheme_host_and_port() {
        let a = parse_url("http://127.0.0.1:8080/a").unwrap();
        let b = parse_url("http://127.0.0.1:8080/b").unwrap();
        let c = parse_url("http://127.0.0.1:8081/a").unwrap();
        let d = parse_url("https://127.0.0.1:8080/a").unwrap();
        assert!(a.same_origin(&b));
        assert!(!a.same_origin(&c));
        assert!(!a.same_origin(&d));
    }
}
