mod daemon;
mod hid;
mod profile;
mod protocol;

use std::{env, path::Path, process::ExitCode};

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [mode, rest @ ..] if mode == "daemon" => daemon::run(rest),
        [mode] if mode == "listen" => hid::run(None, None),
        [mode, rest @ ..] if mode == "doctor" && rest.len() <= 1 => {
            daemon::doctor(rest.first().map(Path::new))
        }
        [mode, path] if mode == "run" || mode == "check" => {
            let path = Path::new(path);
            if mode == "check" {
                println!("Profile OK: {} page(s) reachable", profile::check(path)?);
                Ok(())
            } else {
                let log = daemon::log();
                log.iter().for_each(daemon::trim);
                hid::run(Some(profile::Active::new(path, profile::load(path)?)?), log)
            }
        }
        _ => Err(format!(
            "usage: open-streamdeck listen | check PROFILE | run PROFILE | doctor [PROFILE]\n       {}",
            daemon::USAGE
        )),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
