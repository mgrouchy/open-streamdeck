use crate::profile;
use open_streamdeck::layout::{LOG_KEYS_REFUSED, LOG_STARTED, plugin_dir, plugin_name};
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
};

const LABEL: &str = "local.open-streamdeck.controller";
pub const USAGE: &str = "open-streamdeck daemon start PROFILE | daemon enable PROFILE | daemon status | daemon reload | daemon stop | daemon disable";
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

fn log_path(home: &Path) -> PathBuf {
    home.join("Library/Logs/open-streamdeck/controller.log")
}

// The controller log, when stderr is it. launchd appends forever, and actions and
// plugins write their own stderr there too.
pub fn log() -> Option<fs::File> {
    use std::os::{fd::AsFd, unix::fs::MetadataExt};
    let log = fs::metadata(log_path(&home().ok()?)).ok()?;
    let file = fs::File::from(io::stderr().as_fd().try_clone_to_owned().ok()?);
    let m = file.metadata().ok()?;
    (m.is_file() && m.ino() == log.ino() && m.dev() == log.dev()).then_some(file)
}

// Start the log over once it is large. One fstat, so it can run after every press.
pub fn trim(log: &fs::File) {
    if log.metadata().is_ok_and(|m| m.len() > 1 << 20) {
        let _ = log.set_len(0);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Ok,
    Fix,
    Info,
}

impl Level {
    fn of(ok: bool) -> Self {
        if ok { Self::Ok } else { Self::Fix }
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Ok => "ok  ",
            Self::Fix => "FIX ",
            Self::Info => "   ",
        }
    }
}

type Finding = (Level, String);

fn probe_decks() -> Finding {
    let decks = crate::hid::present();
    (
        Level::of(decks > 0),
        format!("{decks} Stream Deck MK.2 (0fd9:0080) attached"),
    )
}

fn probe_elgato() -> Finding {
    let running = Command::new("/usr/bin/pgrep")
        .args(["-x", "Stream Deck"])
        .output()
        .is_ok_and(|out| out.status.success());
    (
        Level::of(!running),
        if running {
            "Elgato's Stream Deck app is running; quit it from its menu-bar icon".into()
        } else {
            "Elgato's Stream Deck app is not running".into()
        },
    )
}

fn probe_helper(exe: &Path, helper: &str) -> Finding {
    let found = exe.with_file_name(helper).is_file();
    (
        Level::of(found),
        format!(
            "{helper} {} beside {}",
            if found { "installed" } else { "missing" },
            exe.display()
        ),
    )
}

fn probe_job() -> Result<Finding, String> {
    // launchctl print succeeds for any loaded job, including one that has exited.
    let job = Command::new("/bin/launchctl")
        .args(["print", &format!("{}/{LABEL}", gui_domain()?)])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).contains("state = running"));
    Ok(match job {
        Some(false) => (
            Level::Fix,
            "background controller was started but has exited; the reason is at the end of the log"
                .into(),
        ),
        Some(true) => (Level::Info, "background controller running".into()),
        None => (Level::Info, "background controller not started".into()),
    })
}

fn probe_login(home: &Path) -> Finding {
    let state = if login_path(home).is_file() {
        "enabled"
    } else {
        "disabled"
    };
    (Level::Info, format!("start at login {state}"))
}

fn probe_permissions(home: &Path) -> Finding {
    let log = log_path(home);
    let recent = fs::read_to_string(&log).unwrap_or_default();
    // Only the current controller run counts; older refusals may already be fixed.
    let denied = recent
        .lines()
        .rev()
        .take_while(|line| !line.starts_with(LOG_STARTED))
        .any(|line| line.contains(LOG_KEYS_REFUSED));
    (
        Level::of(!denied),
        if denied {
            "hotkey keys were refused: allow open-streamdeck under Privacy & Security > Accessibility, then restart the controller".into()
        } else {
            format!("no permission refusals in {}", log.display())
        },
    )
}

fn probe_plugins() -> Finding {
    let plugins = plugin_dir("x")
        .and_then(|dir| fs::read_dir(dir.parent()?).ok())
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|name| plugin_name(name))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    (
        Level::Info,
        format!(
            "plugins installed: {}",
            if plugins.is_empty() { "none" } else { &plugins }
        ),
    )
}

fn probe_profile(dir: &Path) -> Finding {
    match profile::check(dir) {
        Ok(pages) => (
            Level::Ok,
            format!("profile valid, {pages} page(s) reachable"),
        ),
        Err(e) => (Level::Fix, e),
    }
}

// A read-only report for first-run problems. Nothing here opens the deck or changes state.
pub fn doctor(profile: Option<&Path>) -> Result<(), String> {
    let mut problems = 0;
    let mut say = |(level, text): Finding| {
        problems += usize::from(level == Level::Fix);
        println!("{} {text}", level.tag());
    };
    say(probe_decks());
    say(probe_elgato());
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    for helper in ["deck-builder", "import-profile", "deck-audio", "deck-key"] {
        say(probe_helper(&exe, helper));
    }
    let home = home()?;
    say(probe_job()?);
    say(probe_login(&home));
    say(probe_permissions(&home));
    say(probe_plugins());
    if let Some(dir) = profile {
        say(probe_profile(dir));
    }
    if problems == 0 {
        Ok(())
    } else {
        Err(format!("{problems} item(s) need attention"))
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
        [cmd] if cmd == "reload" => {
            launchctl("kill", "SIGHUP", Some(Path::new(&target))).map_err(|e| e.to_string())
        }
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
            let log = log_path(&home);
            let logs = log.parent().unwrap();
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(logs)
                .map_err(|e| format!("{}: {e}", logs.display()))?;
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
        let home = open_streamdeck::testing::TempDir::new("deck-login-test");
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
    }

    #[test]
    fn log_starts_over_only_past_one_mebibyte() {
        let dir = open_streamdeck::testing::TempDir::new("deck-trim-test");
        let path = dir.join("log");
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        log.set_len(1 << 20).unwrap();
        trim(&log);
        assert_eq!(fs::metadata(&path).unwrap().len(), 1 << 20);
        (&log).write_all(b"x").unwrap();
        trim(&log);
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        (&log).write_all(b"after\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "after\n");
    }

    #[test]
    fn doctor_reports_key_refusals_only_from_the_current_run() {
        let home = open_streamdeck::testing::TempDir::new("deck-doctor-test");
        let log = log_path(&home);
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        // The lines the controller and deck-key write.
        let started = format!("{LOG_STARTED}; Ctrl-C to stop\n");
        let refused = format!("deck-key: {LOG_KEYS_REFUSED}. Allow the controller\n");
        for (text, level) in [
            (String::new(), Level::Ok),
            (format!("{started}{refused}"), Level::Fix),
            (format!("{refused}{started}"), Level::Ok),
        ] {
            fs::write(&log, text).unwrap();
            assert!(probe_permissions(&home).0 == level);
        }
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
