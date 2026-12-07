use crate::profile;
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
};

const LABEL: &str = "local.open-streamdeck.controller";
pub const USAGE: &str = "open-streamdeck daemon start PROFILE | daemon enable PROFILE | daemon status | daemon stop | daemon disable";
const HEADER: &str =
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- Managed by open-streamdeck -->";

fn gui_domain() -> Result<String, String> {
    let output = Command::new("/usr/bin/id")
        .arg("-u")
        .output()
        .map_err(|e| e.to_string())?;
    let uid: u32 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .map_err(|_| "cannot determine user ID")?;
    if !output.status.success() || uid == 0 {
        return Err("run as your logged-in macOS user, without sudo".into());
    }
    Ok(format!("gui/{uid}"))
}

// XML 1.0 text nodes. Preserve carriage returns through XML newline normalization.
fn plist_path(path: &Path) -> io::Result<String> {
    let invalid = || {
        io::Error::other(format!(
            "path not representable in launchd plist: {}",
            path.display()
        ))
    };
    let s = path.to_str().ok_or_else(invalid)?;
    if s.chars().any(|c| matches!(c, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}')) { return Err(invalid()); }
    Ok(s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\r', "&#13;"))
}

fn launchctl(verb: &str, target: &str, file: Option<&Path>) -> io::Result<()> {
    let status = Command::new("/bin/launchctl")
        .args([verb, target])
        .args(file)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "launchctl {verb} {target}: {status}"
        )));
    }
    Ok(())
}

fn job_plist(label: &str, exe: &Path, profile: &Path, log: &Path) -> io::Result<String> {
    let (exe, dir, log) = (plist_path(exe)?, plist_path(profile)?, plist_path(log)?);
    Ok(format!(
        r#"{HEADER}
<plist version="1.0"><dict>
<key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array><string>{exe}</string><string>run</string><string>{dir}</string></array>
<key>WorkingDirectory</key><string>{dir}</string>
<key>RunAtLoad</key><true/>
<key>StandardErrorPath</key><string>{log}</string>
</dict></plist>
"#
    ))
}

fn with_plist(
    dir: &Path,
    label: &str,
    plist: &str,
    use_file: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let path = dir.join(format!(".{label}-{}.plist", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)?;
    let result = file
        .write_all(plist.as_bytes())
        .and_then(|()| use_file(&path));
    fs::remove_file(path)?;
    result
}

fn bootstrap(domain: &str, label: &str, plist: &str) -> io::Result<()> {
    with_plist(&env::temp_dir(), label, plist, |p| {
        launchctl("bootstrap", domain, Some(p))
    })
}

fn login_path(home: &Path) -> PathBuf {
    home.join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"))
}

fn enable_login(home: &Path, plist: &str) -> io::Result<()> {
    let dest = login_path(home);
    let agents = dest.parent().unwrap();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(agents)?;
    with_plist(agents, LABEL, plist, |p| match fs::hard_link(p, &dest) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if fs::symlink_metadata(&dest)?.is_file() && fs::read(&dest)? == plist.as_bytes() {
                Ok(())
            } else {
                Err(io::Error::other(format!(
                    "{} already exists; not replacing it. Disable the prior managed login item before switching profiles.",
                    dest.display()
                )))
            }
        }
        other => other,
    })
}

fn disable_login(home: &Path) -> io::Result<()> {
    let dest = login_path(home);
    match fs::symlink_metadata(&dest) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(meta) if meta.is_file() && fs::read(&dest)?.starts_with(HEADER.as_bytes()) => {
            fs::remove_file(dest)
        }
        Ok(_) => Err(io::Error::other(format!(
            "not a managed login item: {}",
            dest.display()
        ))),
        Err(e) => Err(e),
    }
}

// launchd appends forever. Start over when a new controller inherits a large log.
pub fn trim_log() {
    use std::os::{fd::AsFd, unix::fs::MetadataExt};
    let Ok(log) = home().map(|h| h.join("Library/Logs/open-streamdeck/controller.log")) else {
        return;
    };
    if let (Ok(log), Ok(fd)) = (fs::metadata(log), io::stderr().as_fd().try_clone_to_owned()) {
        let file = fs::File::from(fd);
        if file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.ino() == log.ino() && m.dev() == log.dev())
            && log.len() > 1 << 20
        {
            let _ = file.set_len(0);
        }
    }
}

fn home() -> Result<PathBuf, String> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME not set".into())
}

pub fn run(args: &[std::ffi::OsString]) -> Result<(), String> {
    let domain = gui_domain()?;
    let target = format!("{domain}/{LABEL}");
    match args {
        [cmd] if cmd == "status" => launchctl("print", &target, None).map_err(|e| e.to_string()),
        [cmd] if cmd == "stop" => launchctl("bootout", &target, None).map_err(|e| e.to_string()),
        [cmd] if cmd == "disable" => {
            disable_login(&home()?).map_err(|e| e.to_string())?;
            println!("Login start disabled. Any running controller is unchanged.");
            Ok(())
        }
        [cmd, path] if cmd == "start" || cmd == "enable" => {
            let dir = fs::canonicalize(path)
                .map_err(|e| format!("{}: {e}", Path::new(path).display()))?;
            profile::check(&dir)?;
            let exe = env::current_exe().map_err(|e| e.to_string())?;
            let home = home()?;
            let logs = home.join("Library/Logs/open-streamdeck");
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&logs)
                .map_err(|e| format!("{}: {e}", logs.display()))?;
            let log = logs.join("controller.log");
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&log)
                .map_err(|e| format!("{}: {e}", log.display()))?;
            let plist = job_plist(LABEL, &exe, &dir, &log).map_err(|e| e.to_string())?;
            if cmd == "enable" {
                enable_login(&home, &plist).map_err(|e| e.to_string())?;
                println!(
                    "Enabled at next login: {}. Current session unchanged.",
                    dir.display()
                );
                return Ok(());
            }
            bootstrap(&domain, LABEL, &plist).map_err(|e| {
                format!("{e}. Check daemon status; stop an existing job before starting another.")
            })?;
            println!(
                "Submitted {} to launchd. Check daemon status and {} for startup errors.",
                dir.display(),
                log.display()
            );
            Ok(())
        }
        _ => Err(format!("usage: {USAGE}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, thread, time::Duration};

    #[test]
    fn plist_paths_preserve_literal_text_or_fail_before_submission() {
        assert_eq!(
            plist_path(Path::new("a<&>\r's $x")).unwrap(),
            "a&lt;&amp;&gt;&#13;'s $x"
        );
        assert!(plist_path(Path::new("a\u{1}b")).is_err());
    }

    #[test]
    fn login_item_is_idempotent_and_does_not_clobber_other_files() {
        let home = env::temp_dir().join(format!("deck-login-test-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let path = login_path(&home);
        let plist = job_plist(
            LABEL,
            Path::new("/tmp/controller"),
            Path::new("/tmp/Work & Play"),
            Path::new("/tmp/log"),
        )
        .unwrap();
        enable_login(&home, &plist).unwrap();
        enable_login(&home, &plist).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), plist);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(enable_login(&home, "different profile").is_err());
        disable_login(&home).unwrap();
        disable_login(&home).unwrap();
        fs::write(&path, "user plist").unwrap();
        assert!(enable_login(&home, &plist).is_err());
        assert!(disable_login(&home).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "user plist");
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    #[ignore = "requires a logged-in macOS GUI session; registers a short-lived test job"]
    fn launchd_lifecycle_without_hardware() {
        let domain = gui_domain().unwrap();
        let label = format!("{LABEL}.test.{}", std::process::id());
        let target = format!("{domain}/{label}");
        let path = env::temp_dir().join(&label);
        fs::create_dir(&path).unwrap();
        let profile = path.join("sample <deck> & keys");
        fs::create_dir(&profile).unwrap();
        let exe = path.join("stub controller");
        fs::write(
            &exe,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >&2\nexec /bin/sleep 30\n",
        )
        .unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
        let log = path.join("log");
        let plist = job_plist(&label, &exe, &profile, &log).unwrap();
        let result = std::panic::catch_unwind(|| {
            bootstrap(&domain, &label, &plist).unwrap();
            for _ in 0..100 {
                if fs::read_to_string(&log).is_ok_and(|s| s.contains("& keys")) {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(
                fs::read_to_string(&log).unwrap(),
                format!("run\n{}\n", profile.display())
            );
            assert!(bootstrap(&domain, &label, &plist).is_err());
            let status = Command::new("/bin/launchctl")
                .args(["print", &target])
                .output()
                .unwrap();
            assert!(status.status.success());
            assert!(String::from_utf8_lossy(&status.stdout).contains("state = running"));
        });
        let stop = launchctl("bootout", &target, None);
        fs::remove_dir_all(&path).unwrap();
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
        stop.unwrap();
        assert!(
            !Command::new("/bin/launchctl")
                .args(["print", &target])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
}
