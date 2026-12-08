# Running the controller

## Try it without installing

Quit Stream Deck from Elgato's menu-bar menu first; closing its window is not enough. Nothing here changes its profiles or login settings.

```sh
cargo build --release --locked --offline
./target/release/open-streamdeck listen       # read-only; press keys, then Ctrl-C
./target/release/open-streamdeck run example
```

The example's first three buttons open Finder, Terminal, and Notes. Ctrl-C stops the controller. Reopen Elgato's app to switch back. No installation, sudo, or login item required. To use the remaining examples without installing, run `export PATH="$PWD/target/release:$PATH"` from the checkout in this shell. If Rust is installed via rustup but cargo is not on PATH, use `~/.cargo/bin/cargo` for the build.

If opening the device fails with `0xe00002c5`, another process has exclusive access. Quit the other controller and retry. If macOS explicitly denies input access, check Privacy & Security > Input Monitoring for the terminal or executable you launched, then restart it.

## Run in the background on macOS

Quit Elgato's menu-bar app and any foreground controller first. In a terminal in your logged-in desktop session:

```sh
profile="$HOME/Library/Application Support/open-streamdeck/Work"  # use your layout's directory
open-streamdeck daemon start "$profile"
open-streamdeck daemon status
tail -n 20 "$HOME/Library/Logs/open-streamdeck/controller.log"
```

`start` validates the profile, then asks launchd to run the same controller as your user. You can close the terminal and the editor. A successful submission does not mean the deck is connected: check for `state = running` in status and look in the log for connection or permission errors. Device access or Automation approval may differ from a terminal launch.

Stop it with `open-streamdeck daemon stop`. There is one job per user. It survives terminal exit, not logout or reboot. A controller started in the foreground with `run` stops when its terminal closes. `daemon start` by itself installs no login item and adds no restart loop. Actions and plugins write their errors to the same log. The controller empties it once it exceeds 1 MiB, checked at startup, after each press and at each reload, so a plugin that keeps writing without any presses can still grow it. On failure, inspect the log, stop the registered job, then start again. After editing, `open-streamdeck daemon reload` re-reads the active page and repaints only changed faces (it sends SIGHUP; nothing watches the files). To switch profiles, stop and start with the desired directory. Actions run with the profile's root directory as their working directory in both foreground and background modes, with no terminal input. Stop the daemon before starting a foreground controller or reopening Elgato’s app.

### Start at login

Use the installed binary and a profile you trust. To start the deck automatically when **you log in to macOS**:

```sh
open-streamdeck daemon enable "$HOME/Library/Application Support/open-streamdeck/Work"
```

Replace `Work` with your profile name. This installs a per-user LaunchAgent for the next login, not a system service at boot. It does not start or restart the deck now. Keep the binary and profile at those paths and turn off Elgato’s own login startup to avoid competing for the device.

Undo with `open-streamdeck daemon disable` (future logins only). Use `daemon stop` separately to stop the current session. To change the login profile, disable then enable the new path.
