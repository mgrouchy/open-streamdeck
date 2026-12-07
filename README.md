# open-streamdeck

A small Rust controller for the **15-key Elgato Stream Deck MK.2** on macOS. It replaces Elgato's app with a background process of about 380 KiB that sleeps until you press a key. No external crates, vendor SDK, GUI, or polling.

This is an unofficial project. It is not affiliated with or endorsed by Elgato or Corsair; "Stream Deck" is their trademark.

**Supported:** macOS (developed and tested on Apple Silicon, macOS 27), a current stable Rust (1.88 or newer), and the MK.2 with USB ID `0fd9:0080` only. Other Stream Deck models are not matched and will not work.

## Quick start

1. Install Rust from [rustup.rs](https://rustup.rs) and clone this repository.
2. In the checkout, run `cargo install --path . --locked --offline`.
3. Run `deck-builder`, press **n** to create a profile, select a key, and press **o** (app), **r** (Shortcut) or **a** (command) to bind it. To bring over an existing Elgato layout, see [Import](docs/importing.md#import-an-existing-elgato-mk2-profile).
4. Quit Stream Deck from Elgato's menu-bar icon. Only one program can own the deck.
5. In the editor press **s** and type `daemon`. Stop it later with `open-streamdeck daemon stop`.

## What it does not do

- **No Elgato plugins.** Plugins from Elgato's Marketplace do not run here. If you design in Elgato's app, a key that uses one arrives as an inactive placeholder with its settings kept; only a few common plugins are translated. To make such a key work, [have your coding agent build a small native plugin for it](docs/importing.md#keys-that-use-elgato-plugins), or write [your own](docs/plugins.md#write-your-own-plugin).
- **No brightness control or backlight sleep.** Sleep blanks the key faces but the backlight stays on.
- **No dials, touch strips, multi-actions, or automatic profile switching by app.**
- **Tested on one machine and one deck.** Expect rough edges and please report them.

## Permissions

macOS asks for these the first time a key needs them. Under the background daemon the request names `open-streamdeck`, not your terminal.

| Key type | Permission | Where |
| --- | --- | --- |
| Hotkeys (`deck:key`) | Accessibility | Privacy & Security > Accessibility |
| Apple Music, Keynote keys | Automation for that app | Privacy & Security > Automation |
| Shortcuts keys | Whatever the shortcut itself uses | Asked by Shortcuts |
| Opening the deck | Usually none. If access is denied, Input Monitoring | Privacy & Security > Input Monitoring |

Binaries you build yourself are signed ad hoc, so **every rebuild or update makes macOS forget the Accessibility grant.** Remove the old `open-streamdeck` entry and allow it again after updating. A key that silently does nothing usually means a missing permission: look in `~/Library/Logs/open-streamdeck/controller.log`.

## Security

A profile is code. Every `.action` file and every plugin runs with your user account's full permissions when its key is pressed, so only use profiles and plugins you wrote or have read. Before sharing a converted profile, delete its `NN.source.json` files and its hidden `.before-sync` directory (the previous copy kept by `import-profile sync`): they hold the original plugin settings and can contain tokens. Shared profiles also contain the author's file paths and audio device names, so import from the original `.sdProfile` on your own Mac where you can.

## Install once, run from anywhere

With Rust and Cargo installed on macOS, run this from the checkout. It installs the controller (`open-streamdeck`), offline editor (`deck-builder`), Elgato importer (`import-profile`), and the on-demand helpers (`deck-audio` for CoreAudio, `deck-key` for key chords) together:

```sh
cargo install --path . --locked --offline
./tools/install-skill all   # optional: Claude Code, Codex, and Pi
```

Make sure Cargo's bin directory (normally `~/.cargo/bin`) is on `PATH`. Then run **`deck-builder`** from any directory. Pick a profile or press **n** to create one, for example `Work`. Select a key, press **o**, enter an app name, and press **Enter** to save. None of this requires a connected deck.

When ready to use the hardware, quit Elgato's menu-bar app and choose one mode:

| Mode | Start | Stop |
| --- | --- | --- |
| Foreground | In the editor, press **s** and type `run` to confirm. | **Ctrl-C** in that terminal. |
| Background | In the editor, press **s** and type `daemon`, or use the [CLI](docs/running.md#run-in-the-background-on-macos). | `open-streamdeck daemon stop` |

To start automatically, see [Start at login](docs/running.md#start-at-login). To uninstall, disable login startup with `open-streamdeck daemon disable` and stop any running controller first, then run `cargo uninstall open-streamdeck`. Saved profiles are untouched.

## Documentation

- [Running the controller](docs/running.md): try it without installing, background mode, start at login, reload.
- [The profile editor](docs/editor.md): `deck-builder` keys, mouse, picker and Run Shortcut.
- [Importing an Elgato profile](docs/importing.md): what is converted, what stays inactive, and `sync` for designing in Elgato's app.
- [Profile file format](docs/profile-format.md): action files, bindings and images.
- [Plugins and the agent skill](docs/plugins.md): write a plugin, draw on a key, live keys.
- [Troubleshooting](docs/troubleshooting.md): `open-streamdeck doctor`, common errors, a hardware checklist.
- [Size, verification and source guide](docs/internals.md).
- [Contributing](CONTRIBUTING.md) and [changelog](CHANGELOG.md).

Licensed under the [MIT License](LICENSE).
