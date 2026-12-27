//! Runs the compiled `rust-sitemap` binary as a user would: real arguments, stdin, stdout,
//! stderr and exit status, against the local fixture server.

mod common;

use std::io::Write;
use std::process::{Command, Output, Stdio};

use common::{Server, Site};

fn binary(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-sitemap"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start rust-sitemap");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn the_binary_exits_0_1_and_2() {
    let mut site = Site::new();
    site.add(
        "/robots.txt",
        "200 OK",
        "text/plain",
        "User-agent: *\nDisallow: /private/\n",
    );
    let server = Server::start(site);

    let fine = binary(&["robots", &server.base, "--path", "/"], "");
    assert_eq!(fine.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&fine.stdout).contains("  allowed  /\n"));

    let blocked = binary(&["robots", &server.base, "--path", "/private/a"], "");
    assert_eq!(blocked.status.code(), Some(1));

    let usage = binary(&["check"], "");
    assert_eq!(usage.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&usage.stderr),
        "rust-sitemap: check needs a site URL, such as https://example.com\nRun `rust-sitemap --help` for usage.\n"
    );
}

#[test]
fn the_binary_generates_a_sitemap_from_stdin() {
    let got = binary(
        &["generate", "--urls", "-"],
        "# home\nhttps://example.com\nhttps://example.com/a&b\n",
    );
    assert_eq!(got.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&got.stdout),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">
  <url><loc>https://example.com/</loc></url>
  <url><loc>https://example.com/a&amp;b</loc></url>
</urlset>
"
    );
    assert!(got.stderr.is_empty());
}

#[test]
fn the_binary_prints_its_version_and_help() {
    let version = binary(&["--version"], "");
    assert_eq!(version.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("rust-sitemap {}\n", env!("CARGO_PKG_VERSION"))
    );
    let help = binary(&["-h"], "");
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).starts_with("rust-sitemap checks robots.txt"));
}
