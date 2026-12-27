//! A tiny HTTP/1.1 server for tests: it answers each request on 127.0.0.1 from a fixed table of
//! routes, one request per connection, until it is dropped. Tests start it on an ephemeral port
//! so nothing touches the public internet.

#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use rust_sitemap::cli::{run, Io};

/// One canned answer: the status line, content type, extra headers and body for a path.
#[derive(Clone)]
struct Route {
    path: String,
    status: String,
    content_type: String,
    /// Extra header lines, each ending in `\r\n`, such as a `Location`.
    headers: String,
    body: String,
}

/// The routes a fixture site answers. `{{base}}` in a body or header becomes the server's
/// `http://127.0.0.1:PORT`.
#[derive(Clone, Default)]
pub struct Site {
    routes: Vec<Route>,
}

impl Site {
    pub fn new() -> Self {
        Site::default()
    }

    pub fn add(&mut self, path: &str, status: &str, content_type: &str, body: &str) {
        self.add_with(path, status, content_type, "", body);
    }

    /// Like `add`, with one extra header written as `Name: value`. A later route for the same
    /// path replaces the earlier one.
    pub fn add_with(
        &mut self,
        path: &str,
        status: &str,
        content_type: &str,
        header: &str,
        body: &str,
    ) {
        self.routes.retain(|r| r.path != path);
        let headers = if header.is_empty() {
            String::new()
        } else {
            format!("{header}\r\n")
        };
        self.routes.push(Route {
            path: path.into(),
            status: status.into(),
            content_type: content_type.into(),
            headers,
            body: body.into(),
        });
    }

    pub fn html(&mut self, path: &str, body: &str) {
        self.add(path, "200 OK", "text/html; charset=utf-8", body);
    }

    pub fn xml(&mut self, path: &str, body: &str) {
        self.add(path, "200 OK", "application/xml", body);
    }

    fn reply(&self, head: &str, base: &str) -> String {
        // The request target of a request line such as `GET /a?b HTTP/1.1`.
        let target = head
            .lines()
            .next()
            .and_then(|l| l.split(' ').nth(1))
            .unwrap_or("/");
        match self.routes.iter().find(|r| r.path == target) {
            Some(r) => {
                let body = r.body.replace("{{base}}", base);
                let headers = r.headers.replace("{{base}}", base);
                format!(
                    "HTTP/1.1 {}\r\nContent-Type: {}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    r.status,
                    r.content_type,
                    body.len()
                )
            }
            None => "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found"
                .into(),
        }
    }
}

/// A running fixture server. Dropping it stops the server.
pub struct Server {
    pub base: String,
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(site: Site) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (stop, base) = (stop.clone(), base.clone());
            std::thread::spawn(move || {
                for conn in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    if let Ok(mut peer) = conn {
                        let head = read_head(&mut peer);
                        let _ = peer.write_all(site.reply(&head, &base).as_bytes());
                        let _ = peer.flush();
                    }
                }
            })
        };
        Server {
            base,
            addr,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wake the blocking accept so the thread sees `stop`.
        let _ = TcpStream::connect(self.addr);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Reads until the end of the request head, or gives up after 3 seconds.
fn read_head(peer: &mut TcpStream) -> String {
    let _ = peer.set_read_timeout(Some(Duration::from_secs(3)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match peer.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// What one run of the command line printed and returned.
pub struct CliRun {
    pub code: u8,
    pub out: String,
    pub err: String,
    /// `http://127.0.0.1:PORT` of the fixture server for this run.
    pub base: String,
}

/// Starts `site` on an ephemeral 127.0.0.1 port, runs the command line `args` in process
/// against it (with `{{base}}` replaced by the server's base URL) and stops the server.
pub fn run_cli_against(site: &Site, args: &[&str]) -> CliRun {
    run_cli_with_stdin(site, args, "")
}

pub fn run_cli_with_stdin(site: &Site, args: &[&str], stdin: &str) -> CliRun {
    let server = Server::start(site.clone());
    let argv: Vec<String> = args
        .iter()
        .map(|a| a.replace("{{base}}", &server.base))
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut input = stdin.as_bytes();
    let code = run(
        &argv,
        &mut Io {
            stdin: &mut input,
            stdout: &mut out,
            stderr: &mut err,
        },
    );
    CliRun {
        code,
        out: String::from_utf8(out).expect("stdout is UTF-8"),
        err: String::from_utf8(err).expect("stderr is UTF-8"),
        base: server.base.clone(),
    }
}

/// A fresh, empty scratch directory for one test.
pub fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rust-sitemap-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
