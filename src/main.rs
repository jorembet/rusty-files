use rusty_files::{execute, parse};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args = std::env::args().skip(1);
    let parsed = match parse(args) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("rusty-files: {}", error);
            return ExitCode::from(2);
        }
    };

    match execute(&parsed.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rusty-files: {}", error);
            ExitCode::FAILURE
        }
    }
}
