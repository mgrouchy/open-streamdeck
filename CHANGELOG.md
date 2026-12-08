# Changelog

## Unreleased

- Brightness: `deck:brightness` sets the backlight (0 to 100, or a +/- step), and deck sleep now turns the backlight off.
- `deck:text` types text and `deck:media` sends system media keys, both through `deck-key`.
- Import draws Elgato key titles into the key art, and maps Kolaborate's meeting keys (mic, camera, hand, leave) to the new `meeting` plugin for Google Meet and Zoom when it is installed.
- Sync no longer reports Elgato's changes to untouched translated keys as your edits; imports record what they wrote in `.deck-imported`.
- The controller log is also trimmed after presses and reloads, since actions and plugins write to it.
- `import-profile sync PROFILE` re-imports an Elgato profile in place and keeps hand-made bindings on unchanged slots, matching pages by their Elgato identity.
- Live plugins run in their own process group and are stopped together with anything they started; previously a helper left running by `live` (as in the `clock` example) outlived every page change.
- Actions and plugins no longer inherit an ignored SIGHUP. A plugin's long non-`image` output no longer closes its pipe.
- A failed image write no longer disables the deck until it is replugged; faces are repainted at the next key press. A foreground `run` stops when its terminal closes.
- Editor: moves, swaps, pastes, removals and undo are all-or-nothing and are rolled back after a crash or error; undo and clipboard copies are independent files; undo refuses to overwrite a key changed by another tool. Startup decodes icons in one batch (about 175 ms to 30 ms). Emoji widths, incomplete escape sequences, pastes containing an end marker and legacy mouse reports are handled.
- Internal: the action grammar, key file names, the migration report format and image conversion options each have one shared definition used by the controller, editor and importer. A controller that fails to start no longer leaves live plugins running.
- `doctor` distinguishes a controller that exited from one that is running; a failed `daemon reload` is logged as a failure.

## 0.1.0 (2026-12-07)

First public release.

- Controller for the Stream Deck MK.2 (`0fd9:0080`) on macOS: static key images, one action per press, pages, folders, profile switching, sleep, reconnect, and `daemon` start, stop, reload, status and start at login.
- Bindings: any executable with literal arguments, `deck:page`, `deck:folder`, `deck:back`, `deck:profile`, `deck:blank`, `deck:audio`, `deck:key`, `deck:plugin` and `deck:live`.
- User plugins: one executable per plugin, run as a separate process, able to draw on their key; live plugins run while their page is shown.
- `deck-builder`: terminal editor with mouse and keyboard, profile picker, Run Shortcut, and inline icon previews.
- `import-profile`: converts an Elgato ProfilesV3 bundle; unmapped plugin keys keep their settings as `NN.source.json`.
- `open-streamdeck check` and `doctor` for validation and first-run diagnosis.
- `streamdeck-key` agent skill for adding keys and writing plugins.

Known limitations: no Elgato plugin runtime, no brightness or backlight sleep, other deck models unsupported.

**Profile format stability:** the files described in [docs/profile-format.md](docs/profile-format.md) are intended to stay readable by later 0.x releases. A release that must break that will say so here and explain how to convert.
