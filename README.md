# open-streamdeck

A small Rust controller for the **15-key Elgato Stream Deck MK.2, USB 0fd9:0080**, on macOS. No external crates, vendor SDK, GUI, or background polling. It uploads static key images on connection and runs a local command once per press.

## Install once, run from anywhere

With Rust and Cargo installed on macOS, run this from the checkout. It installs the controller (`open-streamdeck`), offline editor (`deck-builder`), one-time Elgato importer (`import-profile`), and on-demand CoreAudio helper (`deck-audio`) together:

```sh
cargo install --path . --locked --offline
./tools/install-skill all   # optional: Claude Code, Codex, and Pi
```

Make sure Cargo's bin directory (normally `~/.cargo/bin`) is on `PATH`. Then run **`deck-builder`** from any directory. Pick a profile or press **n** to create one, for example `Work`. Select a key, press **o**, enter an app name, and press **Enter** to save. None of this requires a connected deck.

When ready to use the hardware, quit Elgato's menu-bar app and choose one mode:

| Mode | Start | Stop |
| --- | --- | --- |
| Foreground | In the editor, press **s** and type `run` to confirm. | **Ctrl-C** in that terminal. |
| Background | In the editor, press **s** and type `daemon`, or use the [CLI](#run-in-the-background-on-macos). | `open-streamdeck daemon stop` |

To start automatically, see [Start at login](#start-at-login). To uninstall, disable login startup with `open-streamdeck daemon disable` and stop any running controller first, then run `cargo uninstall open-streamdeck`. Saved profiles are untouched.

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

Stop it with `open-streamdeck daemon stop`. There is one job per user. It survives terminal exit, not logout or reboot. `daemon start` by itself installs no login item and adds no restart loop. The controller empties its log at startup once it exceeds 1 MiB. On failure, inspect the log, stop the registered job, then start again. To reload edits or switch profiles, stop and start with the desired directory. Actions run with the profile's root directory as their working directory in both foreground and background modes, with no terminal input. Stop the daemon before starting a foreground controller or reopening Elgato’s app.

### Start at login

Use the installed binary and a profile you trust. To start the deck automatically when **you log in to macOS**:

```sh
open-streamdeck daemon enable "$HOME/Library/Application Support/open-streamdeck/Work"
```

Replace `Work` with your profile name. This installs a per-user LaunchAgent for the next login, not a system service at boot. It does not start or restart the deck now. Keep the binary and profile at those paths and turn off Elgato’s own login startup to avoid competing for the device.

Undo with `open-streamdeck daemon disable` (future logins only). Use `daemon stop` separately to stop the current session. To change the login profile, disable then enable the new path.

## Profile builder (optional)

Use a true-color UTF-8 terminal. Browsing and editing require no deck, HID permission, or running controller.

```sh
deck-builder                       # pick from the default profile library
deck-builder browse ~/my-decks     # pick from another collection directory
deck-builder new my-profile        # new directory, refuses overwrite
deck-builder edit my-profile
open-streamdeck check my-profile   # validate without running it
```

First launch opens an empty library instead of exiting. Click **New profile** or press **n**, enter a name, and save to start a blank layout. Existing names are never overwritten.

Deck Studio shows a 5×3 keybed with upright artwork and a lilac caption under the selected key. At 88 columns by 22 rows or larger, a side inspector shows the binding or import state. Narrow windows show details below the deck. Enter edits the selected command. Click a key or use **arrows/hjkl** to select it. Click the toolbar or use **a** for Command, **o** for App, **i** for Icon, **d** for Remove, **v** for Zoom, or **q** to quit. Mouse input uses standard xterm SGR reporting; keyboard controls work without mouse support. Resizing redraws automatically; moving between keys in grid view updates only the labels and key details.

The inline command editor starts with the existing executable and arguments. Click a line or use arrows to position the cursor; Enter splits a line, Backspace joins at the start, and Ctrl-U clears the current line. Click **Save** or press **Ctrl-S** to apply. Click **Cancel** or press **Esc** to discard. Enter also saves single-field forms. Pasted text is inserted as text: a pasted newline never saves a form or starts the deck, and only the command editor splits pasted lines. Icon input expects a path to an upright image, not an already rotated panel JPEG.

Artwork uses real 72×72 Kitty-protocol bitmaps in recognized direct Rex, Ghostty, and Kitty sessions. Other terminals and multiplexers use true-color half blocks. Override detection with `DECK_BUILDER_GRAPHICS=blocks` or `DECK_BUILDER_GRAPHICS=kitty`. This only affects the editor. No React, Node, or extra image service is required.

When artwork is missing, the editor draws a small symbol: a plus for empty keys, a prompt for commands, and distinct legends for recognized inactive imports such as sleep and audio. These symbols are not saved or sent to the deck. Zoom shows the original image or “No artwork”. Select a key to see assignment or repair details. A broken key remains editable without hiding valid keys or replacing their icons. Use Command or Icon to repair it, or Remove to discard the bad component. An unsupported action is inactive, not a validation error.

Press **p** in the grid to switch profiles or imported pages. Click a row to open it, or use **↑/↓**, **j/k**, or the mouse wheel and press **Enter**. **q** or **Esc** cancels. With no arguments the builder browses `~/Library/Application Support/open-streamdeck/`. Direct `new` and `edit` browse siblings of the opened profile. Discovery includes native key files, imported layouts (including their `page-NN` directories), and empty profiles created with `new`. Put profiles next to each other to see them in the same picker.

Press **s** in the grid to start the physical deck with the displayed layout. Quit Elgato or another controller first. Review the selected layout. Type **daemon** to hand off to `open-streamdeck daemon start` and return to the shell, or **run** for foreground operation. The editor exits on handoff and neither choice changes startup at login. Use `open-streamdeck daemon stop` for background mode or **Ctrl-C** for foreground mode. If the sibling executable is missing, you can still edit or run the controller separately.

Only saved edits change the profile. An invalid replacement image leaves the previous one intact. Start is blocked on invalid slots; the builder selects the first one to repair. After confirmation the builder reloads the on-disk layout and runs `open-streamdeck check` on it; a failure blocks the start and shows the reason. The terminal is restored on exit, handoff, panic, SIGTERM and SIGHUP. Saves are fsynced, and scratch directories left by a crashed editor are removed on the next load. Selecting a layout does not execute an action or change a running deck.

## Import an existing Elgato MK.2 profile

Use the separate one-shot importer with an unpacked ProfilesV3 `.sdProfile` directory. No deck access is needed, and Elgato can stay running while you import: the importer works from a private copy of the manifests, so a concurrent rewrite cannot produce a mixed layout. For example, set `SOURCE` to the desired bundle under `~/Library/Application Support/com.elgato.StreamDeck/ProfilesV3/`:

```sh
import-profile "$SOURCE" imported-deck
deck-builder edit imported-deck
open-streamdeck check imported-deck
```

Transparent icon sources are composited onto a dark background before JPEG conversion; non-square art is letterboxed, not stretched. A generated symbol that cannot be rendered leaves the key blank and is noted in the report. Earlier imports may have baked a white symbol and its background into a solid white JPEG. Reimport from the original `.sdProfile` into a new directory to recover those pixels; changing terminal renderers alone cannot recover them.

The destination must be new and its parent must exist. The source is read-only. The current listed page becomes the root layout (otherwise the first page). Other pages and reachable folders use `page-NN/` and `folder-NN/`. Read `MIGRATION.txt` for **every populated slot**, including inactive actions. **Next Page, Previous Page, Go to Page, Open Folder, and Back** now change both physical key images and bindings, not just the editor selection. Reimport to a **new** directory to upgrade an older conversion; existing profiles are never rewritten.

| Source action | Native behavior |
| --- | --- |
| Previous, next, Go to Page | Resolve against the ordered page list, not UUID sort order. Go to Page uses the manifest's one-based index. |
| Folder, parent folder | Resolve `Settings.ProfileUUID` inside the bundle; remember the caller for nested Back. |
| Switch Profile | An explicit same-device profile UUID resolves to its uniquely matching imported sibling. Import both native profiles into the same library. A missing or duplicate match leaves the current layout active and logs why. |
| Pin to pages | Fill unoccupied positions from `Pages.Default` on listed pages. An explicit local key wins. |
| Deck sleep (local) | Blank the key faces. The first new press wakes the deck without executing its binding. Does not put the Mac to sleep. |
| Hotkey, Apple Music | Preserve a single macOS key chord and its modifiers, or play/pause, previous, next, and shuffle. macOS may require Automation or Accessibility permission. |
| Open, Website | Open a single supported absolute path or an explicit HTTP(S) URL in the default browser. `MIGRATION.txt` states what each such key launches; review it before running a bundle you did not author. Never evaluate the source as shell code. |
| Volume Controller | Adjust by the saved signed percentage step or toggle mute on the saved input/output device. Match CoreAudio UID first, otherwise require a unique compatible name and direction. Devices without a master control are changed on each writable channel. Never substitute the default mic or speaker. No meter or hold-repeat. |

**Apple Music play/pause:** The controller listens for macOS Music playback notifications. While Music is playing it shows a Pause symbol on each visible imported play/pause key; Paused or Stopped restores the profile’s original image. This also follows playback changes made outside the deck. On startup the saved image stays visible until Music sends its first state notification. No polling, Automation query, profile edit, or reimport is needed. The offline editor still previews the saved image.

Custom artwork wins on import. When Elgato supplied an icon at runtime, the importer can use static Music assets or generate a page, folder, sleep, or audio symbol. **Not full Elgato parity:** switching another physical device or rotating through an implicit profile list, automatic app-focus changes, multi-actions, arbitrary plugin behavior, clipboard text/paste, and live indicators such as My IP are not implemented. Unsupported settings stay inactive and appear in `MIGRATION.txt`. Profile import never executes a configured command, changes audio, or claims the device.

## Profile file format

Copy `example/` to a directory of your own. Key numbers run **01 through 15**, left to right, top to bottom. Files are optional:

- `04.action`: for a local command, use an absolute executable path on the first line, then **one literal argument per line**. No shell quoting, variable expansion, or splitting on spaces. Use only profiles you trust. Missing action means do nothing.
- Imported controller bindings in `.action` use reserved first lines (`deck:page`, `deck:folder`, `deck:profile`, `deck:back`, `deck:blank`, `deck:audio`). These are not shell commands. Page/folder targets are restricted to the imported layout family. The audio helper is resolved next to the controller, not from PATH.
- `04.jpg`: 72×72 JPEG, rotated 180° for the panel, at most 64 KiB. Missing image means a blank key. To make one from an existing square icon using macOS: `sips -Z 72 -r 180 -s format jpeg -p 72 72 --padColor 181818 icon.png --out my-profile/04.jpg`.

For example, open an app whose name has a space with this `04.action`:

```text
/usr/bin/open
/Applications/Utilities/Activity Monitor.app
```

Run `open-streamdeck check my-profile` to validate without touching hardware. It checks every page and folder reachable from the layout, that each navigation target exists inside the profile, and that each image really is a 72×72 JPEG. `daemon start` and `daemon enable` run the same check; the resident controller still loads only the active page. Restart `run` after edits. A held button does not repeat. A second press of the same key is ignored while its previous command is running; other keys stay responsive. Reconnecting the deck reapplies the profile.

## Install the key-authoring skill

From this checkout, install the optional [streamdeck-key skill](skills/streamdeck-key/SKILL.md) for your account:

```sh
./tools/install-skill all       # or: claude, codex, pi
```

Claude Code uses `~/.claude/skills/streamdeck-key`. Codex and Pi share `~/.agents/skills/streamdeck-key`, so installing for either makes it available to both. The installer copies the skill, not the controller, and refuses to overwrite a different copy. Put the trusted `open-streamdeck` binary on PATH or tell the agent its absolute path. No USB access, API keys, or new runtime dependencies are needed.

Start a new client session (or `/reload` in Pi). Ask **“In my Work profile, bind key 04 to Activity Monitor.”** To select the skill explicitly, use `/streamdeck-key` in Claude Code, `$streamdeck-key` in Codex, or `/skill:streamdeck-key` in Pi. It checks the profile, writes a new action without executing it, and leaves icons and running controllers alone.

To uninstall, remove just the installed `streamdeck-key` directory from the relevant location above. Removing the shared copy removes it for both Codex and Pi. To upgrade a modified installation, move it aside and run the installer again. Neither operation changes profiles.

## Size and verification

On this Apple Silicon Mac the stripped controller with daemon and navigation support is about **365 KiB**; the separate audio helper is loaded only for an audio action. The controller has **zero external Rust crates**. `otool -L` shows only IOKit, CoreFoundation, and libSystem. It sleeps on the HID run loop: no file watcher, timer, or audio polling. It keeps the active page, shares a single blank JPEG, and only uploads changed key faces on a transition. Reconnect still uploads all faces.

With the migrated profile loaded under launchd, a release measurement build using an impossible USB vendor ID sampled at **4,160 KiB RSS and 0.0% CPU** at both 2 and 7 seconds. This measures waiting for a deck, not connected idle, button latency, or the cost of launched commands.

After an offline release build, `sh tests/skill.sh` tests installation and offline key authoring in a temporary home. `cargo test --offline` includes real terminal regression tests for first-run creation, mouse input, inline edits, cancellation, bounded selection redraws, and invalid-slot repair with a stand-in controller (no hardware). It also covers button transitions, malformed reports, image packet boundaries, literal argument parsing, and executing a configured action. On a real MK.2 under launchd the controller connects, uploads all faces, and runs actions from presses (seen in the log); connected idle sampled at about 4 MiB RSS, 0.0% CPU, 2 threads. Brightness and reset feature reports were tried and removed: `IOHIDDeviceSetReport` for feature report 3 timed out after 5 s (`0xe00002d6`) on this deck, blocking the run loop, so sleep still blanks faces and leaves the backlight on.

## Source guide

- [src/protocol.rs](src/protocol.rs): decode button edges and split JPEGs into USB reports.
- [src/profile.rs](src/profile.rs): load keys and run their commands.
- [src/hid.rs](src/hid.rs): connection lifecycle and the sleeping macOS run loop. Raw system declarations are in [src/hid/ffi.rs](src/hid/ffi.rs).
- Wire format reference: [python-elgato-streamdeck OriginalV2](https://github.com/abcminiuser/python-elgato-streamdeck/blob/d48c65d4b49d47e9b31a0cf79b0a6b5257934a61/src/StreamDeck/Devices/StreamDeckOriginalV2.py). No library code is linked.
- The importer, editor and audio helper are optional separate binaries; the controller never spawns or watches the first two.

This version does not run Elgato plugins, animate keys, or support other deck models.
