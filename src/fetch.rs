//! One GET at a time, with the answer reduced to what the checks need.

use std::time::Duration;

use ureq::Agent;

/// The `User-Agent` header this tool sends. The robots.txt group it obeys is chosen separately
/// with `--agent`.
pub const USER_AGENT: &str = concat!(
    "rust-sitemap/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/coreyhaines31/rust-sitemap)"
);

/// Bodies larger than this are refused. The sitemap protocol caps a file at 50 MB uncompressed.
pub const MAX_BODY_BYTES: u64 = 52_428_800;

/// Redirects followed for robots.txt and sitemap files, as RFC 9309 asks for robots.txt.
const MAX_REDIRECTS: u32 = 5;

/// The answer to one GET. `status` is 0 when no response arrived; `error` says why.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    pub url: String,
    pub status: u16,
    pub error: String,
    pub content_type: String,
    pub location: String,
    pub x_robots_tag: String,
    pub body: String,
}

impl Page {
    pub fn is_ok(&self) -> bool {
        (200..=299).contains(&self.status)
    }

    pub fn is_redirect(&self) -> bool {
        (300..=399).contains(&self.status) && !self.location.is_empty()
    }

    pub fn is_html(&self) -> bool {
        let ct = self.content_type.to_ascii_lowercase();
        ct.contains("text/html") || ct.contains("application/xhtml")
    }

    /// The status as report text: `HTTP 404`, or the network error.
    pub fn outcome(&self) -> String {
        if self.status == 0 {
            self.error.clone()
        } else {
            format!("HTTP {}", self.status)
        }
    }
}

/// An HTTP client for `http://` and `https://` URLs, including private addresses such as
/// `localhost`, so a staging build can be checked. It sends no cookies, reads no proxy settings
/// and asks for no compression.
pub struct Client {
    direct: Agent,
    following: Agent,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        Client {
            direct: agent(0),
            following: agent(MAX_REDIRECTS),
        }
    }

    /// GETs `url` without following redirects, so a redirecting sitemap URL shows up as one.
    /// Network failures come back as a `Page` with status 0 rather than failing, so one bad URL
    /// never stops a run.
    pub fn fetch(&self, url: &str) -> Page {
        get(&self.direct, url)
    }

    /// GETs `url`, following up to 5 redirects. Used for robots.txt and sitemap files.
    pub fn fetch_following(&self, url: &str) -> Page {
        get(&self.following, url)
    }
}

fn agent(max_redirects: u32) -> Agent {
    Agent::config_builder()
        .user_agent(USER_AGENT)
        .http_status_as_error(false)
        .max_redirects(max_redirects)
        .max_redirects_will_error(false)
        .proxy(None)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}

fn get(agent: &Agent, url: &str) -> Page {
    let mut page = Page {
        url: url.into(),
        ..Page::default()
    };
    let mut resp = match agent.get(url).call() {
        Ok(resp) => resp,
        Err(e) => {
            page.error = e.to_string();
            return page;
        }
    };
    let header = |name: &str| {
        resp.headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    let (content_type, location, x_robots_tag) = (
        header("content-type"),
        header("location"),
        header("x-robots-tag"),
    );
    match resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_vec()
    {
        Ok(body) => {
            page.status = resp.status().as_u16();
            page.content_type = content_type;
            page.location = location;
            page.x_robots_tag = x_robots_tag;
            page.body = String::from_utf8_lossy(&body).into_owned();
        }
        Err(e) => page.error = e.to_string(),
    }
    page
}
