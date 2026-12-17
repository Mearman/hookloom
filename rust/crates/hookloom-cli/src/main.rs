//! Binary entrypoint for the unified `hookloom` CLI and lifecycle hook dispatcher.

#![forbid(unsafe_code)]

use hookloom_cli::commands::Io;
use hookloom_cli::run_cli;
use std::io::{Read, Write};
use std::process::ExitCode;

fn needs_stdin(args: &[String]) -> bool {
    matches!(
        args.first().map(String::as_str),
        Some("dispatch" | "_sync-worker" | "_example")
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut stdin_text = String::new();
    if needs_stdin(&args) {
        let mut buf = Vec::new();
        if let Err(err) = std::io::stdin().read_to_end(&mut buf) {
            eprintln!("hookloom: failed reading stdin: {err}");
            return ExitCode::from(1);
        }
        stdin_text = String::from_utf8_lossy(&buf).into_owned();
    }

    let mut io = Io::stdio();
    match run_cli(&args, &mut io, &stdin_text) {
        Ok((code, stdout, stderr)) => {
            if !stdout.is_empty() {
                let _ = std::io::stdout().write_all(stdout.as_bytes());
            }
            if !stderr.is_empty() {
                let _ = std::io::stderr().write_all(stderr.as_bytes());
            }
            let exit_u8 = u8::try_from(code.clamp(0, 255)).unwrap_or(1);
            ExitCode::from(exit_u8)
        }
        Err(err) => {
            eprintln!("hookloom: {err}");
            ExitCode::from(1)
        }
    }
}
