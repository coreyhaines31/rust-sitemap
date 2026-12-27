# rust-sitemap

A small command-line checker for a site's `robots.txt` and `sitemap.xml`, written in Rust. It finds the sitemap problems that quietly keep pages out of search results, and it can generate a sitemap when you don't have one.

This is the Rust version of [blood-sitemap](https://github.com/coreyhaines31/blood-sitemap): the same commands, options, reports, problem codes and exit statuses. There is also a Go version, [`go-sitemap`](https://github.com/coreyhaines31/go-sitemap).

One binary, three commands:

- **`check`** reads robots.txt and the sitemaps it names, follows a sitemap index one level down, and fetches every listed URL. It flags URLs that fail or redirect, are blocked by robots.txt, are marked `noindex`, or sit on another host. With `--crawl` it also crawls the site and flags pages that are missing from the sitemap.
- **`robots`** shows which robots.txt rules apply to a user agent (default `*`) and whether given paths are blocked.
- **`generate`** writes a `sitemap.xml` from a list of URLs, or by crawling same-host pages from a start URL.

It prints a readable report or JSON, and **exits non-zero when it finds a problem**, so it can gate CI. It has no accounts, no hosted service, no analytics and no tracking: it only talks to the site you point it at.

## Build

You need Rust 1.85 or newer (install it with [rustup](https://rustup.rs)) and a C compiler, which the TLS library needs at build time.

```sh
git clone https://github.com/coreyhaines31/rust-sitemap && cd rust-sitemap
cargo build --release
./target/release/rust-sitemap --help
```

Or install it onto your `PATH` with `cargo install --path .`.

### Dependencies

`Cargo.lock` is committed, so builds use the exact versions that were tested. The direct dependencies are:

| Crate | Used for |
|---|---|
| [`ureq`](https://crates.io/crates/ureq) | HTTP/1.1 client, with its `rustls` feature for `https://` (rustls with aws-lc-rs, and Mozilla's root certificates bundled through `webpki-roots`) |
| [`quick-xml`](https://crates.io/crates/quick-xml) | Reading sitemap XML |
| [`serde`](https://crates.io/crates/serde), [`serde_json`](https://crates.io/crates/serde_json) | The `--json` reports |

URL parsing, robots.txt matching, HTML scanning and argument parsing use only the standard library. The client reads no proxy settings, sends no cookies and asks for no compression.

## Run

### Check a site

```sh
rust-sitemap check https://example.com --crawl
```

```text
rust-sitemap check https://example.com/ (user agent: *)

robots.txt  https://example.com/robots.txt: found
sitemap     https://example.com/sitemap_index.xml: index of 1 sitemap
sitemap     https://example.com/sitemap-pages.xml: 4 URLs
pages       4 listed, 1 OK
crawl       3 pages fetched

Problems (5)
  BAD STATUS      https://example.com/gone.html
                  HTTP 404
  BLOCKED         https://example.com/private/a.html
                  blocked for * by robots.txt line 2: Disallow: /private/
  BAD STATUS      https://example.com/blog
                  HTTP 301 redirect to /blog/; list the final URL instead
  NOT IN SITEMAP  https://example.com/blog/
                  found by crawling (linked from https://example.com/) but not in any sitemap
  NOT IN SITEMAP  https://example.com/hidden.html
                  found by crawling (linked from https://example.com/) but not in any sitemap

5 problems found.
```

Options:

| Option | Meaning |
|---|---|
| `--agent UA` | Obey the robots.txt group for this user agent, such as `Googlebot` (default `*`). |
| `--sitemap URL` | Check this sitemap instead of the ones robots.txt names. Repeatable. |
| `--crawl` | Also crawl same-host pages from the site URL and flag ones missing from the sitemap. |
| `--limit N` | Fetch at most N pages while crawling (default 100). |
| `--max-urls N` | Fetch at most N sitemap URLs (default 1000); the rest are counted but not fetched. |
| `--json` | Print the report as JSON. |

Options take their value as `--limit 50` or `--limit=50`. When robots.txt names no sitemap and you pass no `--sitemap`, `check` tries `/sitemap.xml`.

`--json` prints the same report as an object with `site`, `agent`, `robots_url`, `robots_status` (`found`, `missing` or `unreachable`), `sitemaps` (each with `url`, `kind` and `entries`), `listed`, `ok`, `crawled`, `crawl_truncated`, `problems` (each with `kind`, `url` and `detail`) and `notes`:

```sh
rust-sitemap check https://example.com --json | jq -r '.problems[] | "\(.kind) \(.url)"'
```

### Check robots.txt rules

```sh
rust-sitemap robots https://example.com --path /private/a.html --path /blog/
```

```text
robots.txt https://example.com/robots.txt: found
user agent *, group: *

Rules
  line 2: Disallow: /private/

Sitemaps
  https://example.com/sitemap_index.xml

Paths
  BLOCKED  /private/a.html  Disallow: /private/ (line 2)
  allowed  /blog/
```

`--path` takes a path or a full URL and can be repeated. The command exits 1 if any path is blocked or robots.txt is unreachable, so `rust-sitemap robots https://example.com --path / --path /pricing` makes a good CI check that your key pages stay crawlable. `--json` prints `url`, `status`, `agent`, `group`, `rules`, `sitemaps`, `warnings` and `paths`.

### Generate a sitemap

```sh
# From a list of URLs: one per line, blank lines and # comments ignored, - reads stdin
rust-sitemap generate --urls urls.txt --output sitemap.xml
printf 'https://example.com/\nhttps://example.com/pricing\n' | rust-sitemap generate --urls -

# By crawling same-host pages, obeying robots.txt
rust-sitemap generate --crawl https://example.com --limit 500 --output sitemap.xml
```

The output is a `<urlset>` with one `<loc>` per URL, escaped as the protocol requires:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <url><loc>https://example.com/</loc></url>
  <url><loc>https://example.com/pricing</loc></url>
</urlset>
```

URLs are normalized (lowercase scheme and host, no default port, no `#fragment`) and deduplicated. A crawl includes only pages that answered 2xx with HTML and don't ask to be left out of the index. Without `--output` the sitemap goes to stdout and messages go to stderr. `generate` exits 1 when a `--urls` line isn't an absolute http(s) URL or a crawled link is broken; the sitemap is still written.

### Use it in CI

```yaml
- name: Check sitemap and robots.txt
  run: ./rust-sitemap check https://staging.example.com --crawl --limit 300
```

`http://` and private addresses such as `localhost` are allowed, so you can check a preview or staging build before it ships.

## What it reports

Exit status: **0** when there are no problems, **1** when there is at least one, **2** for a usage error (a bad option, an unreadable `--urls` file, a site that isn't an http(s) URL).

| Code (`--json`) | Label | Meaning |
|---|---|---|
| `robots_unreachable` | ROBOTS.TXT | robots.txt answered 5xx or didn't answer. Crawlers then treat the whole site as blocked ([RFC 9309](https://www.rfc-editor.org/rfc/rfc9309) §2.3.1.4), and so does this tool. |
| `sitemap_unreachable` | SITEMAP | A sitemap file didn't answer 2xx. |
| `sitemap_invalid` | SITEMAP | A sitemap isn't well-formed XML, or its root isn't `<urlset>` or `<sitemapindex>`. |
| `sitemap_empty` | SITEMAP | A sitemap lists no URLs. |
| `sitemap_nested_index` | SITEMAP | A sitemap index lists another index, which the protocol doesn't allow. It isn't followed. |
| `url_invalid` | INVALID URL | A `<loc>` isn't an absolute http(s) URL. |
| `url_other_host` | OTHER HOST | A listed URL is on a different scheme, host or port than the site (for example `www.` against the bare domain). It isn't fetched. |
| `url_blocked` | BLOCKED | robots.txt blocks a listed URL for the chosen user agent. The report names the rule and its line. It isn't fetched. |
| `url_status` | BAD STATUS | A listed URL answered something other than 2xx, including redirects, or didn't answer. |
| `url_noindex` | NOINDEX | A listed URL asks not to be indexed with a robots meta tag or `X-Robots-Tag` header. |
| `missing_from_sitemap` | NOT IN SITEMAP | `--crawl` found an indexable page that no sitemap lists. |

Notes, such as ignored robots.txt lines, duplicate `<loc>` entries or a crawl that hit its limit, are printed but don't change the exit status.

### How robots.txt is read

It follows RFC 9309. Each group of `User-agent` lines owns the `Allow` and `Disallow` rules under it. The agent's own groups apply, merged, and if it has none the `*` groups apply. User agents match on their product token, case-insensitively, so `Googlebot/2.1` matches `User-agent: googlebot`. The longest matching pattern wins, and `Allow` wins a tie. `*` matches any run of characters and a trailing `$` anchors the end. An empty `Disallow` allows everything. `Sitemap` lines are read wherever they appear. A missing robots.txt (4xx) allows everything. Redirects are followed up to 5 hops for robots.txt and sitemap files.

## Limits of v1

- It fetches one URL at a time, with a 30 second limit per request and no delay between requests. It ignores `Crawl-delay`.
- It reads plain XML sitemaps only: not gzipped `.xml.gz` files, text sitemaps or RSS feeds. A sitemap index is followed one level down.
- It doesn't check or write `<lastmod>`, `<changefreq>`, `<priority>`, or image, video and news extensions. It doesn't check the 50,000 URL limit per file, and it refuses bodies over 50 MB.
- It doesn't follow redirects for listed page URLs on purpose: a sitemap should list final URLs, so a redirect is reported.
- The crawler reads `<a href>`, `<area href>` and `<base href>` from the HTML it receives. It doesn't run JavaScript, read `rel="canonical"`, or skip `rel="nofollow"` links, and it counts only HTML pages as indexable.
- Crawled and listed URLs are compared after normalization but otherwise exactly, so `/blog` and `/blog/` are different pages, and so are different query strings.
- robots.txt paths are matched as written, without percent-encoding normalization.
- It doesn't use HTTP proxies, even when `HTTP_PROXY` or `HTTPS_PROXY` is set.

## Development

```sh
cargo test                                   # unit tests plus end-to-end tests
cargo clippy --all-targets -- -D warnings    # lints
cargo build --release                        # target/release/rust-sitemap
```

The unit tests sit next to the code in each module. The end-to-end tests in `tests/cli.rs` start a small HTTP server on an ephemeral `127.0.0.1` port (`tests/common/mod.rs`), serve fixture sites from route tables, run the real command line against them with captured output, and check the reports and exit codes. `tests/binary.rs` runs the compiled binary for exit statuses and stdin. No test touches the public internet.

| File | What it holds |
|---|---|
| `src/url.rs` | URL parsing, normalization and link resolution |
| `src/robots.rs` | robots.txt parsing and RFC 9309 matching |
| `src/sitemap_xml.rs` | Reading and writing sitemap XML |
| `src/html.rs` | Link, `<base>` and robots meta scanning |
| `src/fetch.rs`, `src/crawl.rs` | HTTP fetching and the same-origin crawler |
| `src/check.rs`, `src/report.rs` | The check pipeline and its text and JSON reports |
| `src/cli.rs`, `src/main.rs` | The command line |

## Related

This tool reports problems but doesn't fix them. If you'd rather have the SEO work done for you once it does, [Marketing Skills](https://marketing-skills.com) by Corey Haines includes SEO skills for agents. [Magister](https://magistermarketing.com/) is a marketing agent platform that gives AI agents marketing context and tools.

## Other Rust primitives

Other small open-source tools in the same set of Rust primitives:

- [rust-analytics](https://github.com/coreyhaines31/rust-analytics): a small self-hosted collector for pageviews and custom events
- [rust-seo-crawler](https://github.com/coreyhaines31/rust-seo-crawler): crawls a site and reports SEO problems
- [rust-forms](https://github.com/coreyhaines31/rust-forms): a single-binary endpoint that stores HTML form submissions
- [rust-links](https://github.com/coreyhaines31/rust-links): a short-link and UTM redirector with click reports
- [rust-email-verifier](https://github.com/coreyhaines31/rust-email-verifier): checks whether an email address can receive mail
- [rust-structured-data](https://github.com/coreyhaines31/rust-structured-data): checks a page's JSON-LD structured data
- [rust-og-image](https://github.com/coreyhaines31/rust-og-image): writes 1200x630 Open Graph PNG images
- [rust-link-preview](https://github.com/coreyhaines31/rust-link-preview): reads a page's title, description, and Open Graph and Twitter tags
- [rust-uptime](https://github.com/coreyhaines31/rust-uptime): checks a site's status, response time, and TLS certificate expiry
- [rust-webhooks](https://github.com/coreyhaines31/rust-webhooks): stores incoming webhooks and forwards them with retries
- [rust-invoice](https://github.com/coreyhaines31/rust-invoice): renders an invoice PDF from JSON
- [rust-email-auth](https://github.com/coreyhaines31/rust-email-auth): checks a domain's SPF, DMARC, and DKIM records
- [rust-llms-txt](https://github.com/coreyhaines31/rust-llms-txt): checks that a site's llms.txt exists and has the usual shape

## License

MIT. See [LICENSE](LICENSE).
