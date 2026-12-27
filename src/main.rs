//! The `rust-sitemap` program entry. Cleartext `http://` and private addresses are allowed, so
//! the tool can check a local or staging site as well as a public one.

use std::io;
use std::process::ExitCode;

use rust_sitemap::cli::{run, Io};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (stdin, stdout, stderr) = (io::stdin(), io::stdout(), io::stderr());
    let mut io = Io {
        stdin: &mut stdin.lock(),
        stdout: &mut stdout.lock(),
        stderr: &mut stderr.lock(),
    };
    ExitCode::from(run(&args, &mut io))
}
