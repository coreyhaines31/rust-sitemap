//! Just enough HTML scanning for a crawler: link targets, the `<base>` URL, and whether the page
//! asks not to be indexed. It is a tag scanner, not a full HTML parser.

/// What the crawler needs from one HTML page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageInfo {
    /// `href` of every `<a>` and `<area>`, in document order, before resolving.
    pub links: Vec<String>,
    /// `href` of the first `<base>`, if any.
    pub base: Option<String>,
    /// A `<meta name="robots">` (or `googlebot`) with `noindex` or `none`.
    pub noindex: bool,
}

/// One attribute of a tag. Names are lowercase; values are entity-decoded.
struct Attr {
    name: String,
    value: String,
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// Where the next `needle` (ASCII, compared case-insensitively) starts at or after `from`, or
/// `s.len()` if there is none.
fn find_fold(s: &[u8], needle: &[u8], from: usize) -> usize {
    if from <= s.len() && s.len() - from >= needle.len() {
        for i in from..=s.len() - needle.len() {
            if s[i..i + needle.len()].eq_ignore_ascii_case(needle) {
                return i;
            }
        }
    }
    s.len()
}

/// Decodes the five XML entities and numeric character references. Anything else, such as
/// `&nbsp;` or a stray `&`, is kept as written.
pub(crate) fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        match after
            .find(';')
            .and_then(|semi| entity_char(&after[..semi]).map(|c| (semi, c)))
        {
            Some((semi, c)) => {
                out.push(c);
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The character an entity name (the text between `&` and `;`) stands for.
pub(crate) fn entity_char(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let num = name.strip_prefix('#')?;
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => num.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

/// Reads the attributes of the tag whose name ends at `start`; returns them and the index just
/// past the closing `>`.
fn read_attrs(html: &str, start: usize) -> (Vec<Attr>, usize) {
    let s = html.as_bytes();
    let n = s.len();
    let mut attrs = Vec::new();
    let mut i = start;
    loop {
        while i < n && (is_space(s[i]) || s[i] == b'/') {
            i += 1;
        }
        if i >= n {
            return (attrs, n);
        }
        if s[i] == b'>' {
            return (attrs, i + 1);
        }
        let name_start = i;
        while i < n && !is_space(s[i]) && !matches!(s[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let name = html[name_start..i].to_ascii_lowercase();
        while i < n && is_space(s[i]) {
            i += 1;
        }
        let mut value = "";
        if i < n && s[i] == b'=' {
            i += 1;
            while i < n && is_space(s[i]) {
                i += 1;
            }
            if i < n && (s[i] == b'"' || s[i] == b'\'') {
                let q = s[i];
                let v_start = i + 1;
                i = v_start;
                while i < n && s[i] != q {
                    i += 1;
                }
                value = &html[v_start..i];
                if i < n {
                    i += 1;
                }
            } else {
                let v_start = i;
                while i < n && !is_space(s[i]) && s[i] != b'>' {
                    i += 1;
                }
                value = &html[v_start..i];
            }
        }
        attrs.push(Attr {
            name,
            value: decode_entities(value),
        });
    }
}

fn attr_value<'a>(attrs: &'a [Attr], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| a.name == name)
        .map(|a| a.value.as_str())
}

/// Whether a robots meta or `X-Robots-Tag` value forbids indexing.
pub fn robots_directive_noindex(value: &str) -> bool {
    value.to_ascii_lowercase().split(',').any(|part| {
        let d = part.trim();
        // `X-Robots-Tag: googlebot: noindex` names an agent first; any agent counts here.
        let word = d.rsplit_once(':').map_or(d, |(_, after)| after.trim());
        word == "noindex" || word == "none"
    })
}

/// Scans `html` for links, `<base>` and robots meta tags. Comments, `<script>` and `<style>`
/// bodies are skipped.
pub fn scan_html(html: &str) -> PageInfo {
    let s = html.as_bytes();
    let n = s.len();
    let mut info = PageInfo::default();
    let mut i = 0;
    while i < n {
        let lt = html[i..].find('<').map_or(n, |at| i + at);
        if lt + 1 >= n {
            break;
        }
        if s[lt..].starts_with(b"<!--") {
            let end = find_fold(s, b"-->", lt + 4);
            i = (end + 3).min(n);
            continue;
        }
        let name_start = lt + 1;
        let mut j = name_start;
        while j < n && s[j].is_ascii_alphanumeric() {
            j += 1;
        }
        if j == name_start {
            // `</a>`, `<!DOCTYPE>`, `<?xml?>` or a stray `<`.
            i = lt + 1;
            continue;
        }
        let tag = html[name_start..j].to_ascii_lowercase();
        let (attrs, after) = read_attrs(html, j);
        i = after;
        match tag.as_str() {
            "a" | "area" => {
                if let Some(h) = attr_value(&attrs, "href") {
                    info.links.push(h.into());
                }
            }
            "base" => {
                if info.base.is_none() {
                    info.base = attr_value(&attrs, "href").map(String::from);
                }
            }
            "meta" => {
                let who = attr_value(&attrs, "name")
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if (who == "robots" || who == "googlebot")
                    && robots_directive_noindex(attr_value(&attrs, "content").unwrap_or(""))
                {
                    info.noindex = true;
                }
            }
            "script" | "style" => {
                let close = format!("</{tag}");
                i = find_fold(s, close.as_bytes(), i);
            }
            _ => {}
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<!DOCTYPE html>
<html><head>
  <base href="https://example.com/docs/">
  <META NAME="Robots" CONTENT="index, follow">
  <script>var s = '<a href="/from-script">';</script>
  <style>a[href="/from-style"] { color: red }</style>
</head><body>
  <!-- <a href="/commented">old</a> -->
  <a href="/about">About</a>
  <A HREF='pricing?plan=pro&amp;seats=5'>Pricing</A>
  <a class=nav href=/blog>Blog</a>
  <a name="anchor-only">no href</a>
  <map><area shape="rect" href="/map-target"></map>
  <a href = "mailto:hi@example.com" >Mail</a>
  <a href="/caf&#233;?a=&#x31;&nbsp;">Cafe</a>
</body></html>
"#;

    #[test]
    fn scan_html_finds_links_and_base_skipping_comments_scripts_and_styles() {
        let info = scan_html(PAGE);
        assert_eq!(
            info.links,
            [
                "/about",
                "pricing?plan=pro&seats=5",
                "/blog",
                "/map-target",
                "mailto:hi@example.com",
                "/café?a=1&nbsp;",
            ]
        );
        assert_eq!(info.base.as_deref(), Some("https://example.com/docs/"));
        assert!(!info.noindex);
    }

    #[test]
    fn scan_html_sees_noindex_in_robots_meta_tags() {
        assert!(scan_html(r#"<meta name="robots" content="noindex, follow">"#).noindex);
        assert!(scan_html("<meta content='none' name='googlebot'>").noindex);
        assert!(!scan_html(r#"<meta name="description" content="noindex">"#).noindex);
        assert!(!scan_html(r#"<meta name="robots" content="noarchive">"#).noindex);
    }

    #[test]
    fn robots_directive_noindex_reads_x_robots_tag_values() {
        assert!(robots_directive_noindex("noindex"));
        assert!(robots_directive_noindex("googlebot: noindex"));
        assert!(robots_directive_noindex("noarchive, NoIndex"));
        assert!(!robots_directive_noindex("nofollow, noarchive"));
    }

    #[test]
    fn scan_html_survives_truncated_markup() {
        assert_eq!(scan_html("<a href=\"/x").links, ["/x"]);
        assert!(scan_html("<").links.is_empty());
        assert!(scan_html("<!-- never closed <a href=/y>").links.is_empty());
        assert!(scan_html("<script>never closed <a href=/z>")
            .links
            .is_empty());
    }

    #[test]
    fn scan_html_keeps_multibyte_text_intact() {
        let info = scan_html("<p>café — ünïcödé</p><a href=\"/naïve\">x</a><ä>");
        assert_eq!(info.links, ["/naïve"]);
    }
}
