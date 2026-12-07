# Contributing

Issues and pull requests are welcome. This is a small project with firm constraints; changes that respect them are easy to accept.

## Ground rules

- **The controller stays tiny.** `open-streamdeck run` is a resident process. Nothing goes on its event loop that polls, wakes on a timer, watches files, caches images or links a new framework. Validation and conveniences belong in `check`, `doctor` or the offline tools.
- **No external crates.** Everything uses the Rust standard library and macOS system frameworks or tools.
- **Unsafe code stays in its module.** Raw system bindings live in `src/hid/`, `src/bin/deck-builder/terminal.rs`, `src/bin/deck-audio.rs` and `src/bin/deck-key.rs`.
- **Actions are literal argument lists.** Nothing is ever passed through a shell, and the importer never guesses: an action it cannot translate faithfully stays inactive.
- **Offline tools never touch the deck.** The editor, importer and skill only read and write profile files, and never signal the controller on their own.

## Before you open a pull request

```sh
cargo fmt --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo build --release --locked --offline
cargo test --locked --offline
sh tests/skill.sh
```

Tests need no hardware. If your change affects what the deck shows or does, also run the [hardware checklist](docs/troubleshooting.md#hardware-checklist) and say so in the pull request. For editor changes, look at the rendered screen at a few terminal sizes; passing tests do not show layout problems.

## Common contributions

- **A plugin example:** add a directory under `plugins/` with a `run` (and optionally `live`) script that uses only programs shipped with macOS. See [docs/plugins.md](docs/plugins.md).
- **An importer mapping:** add it in `src/bin/import-profile/builtins.rs` with a test. Base it on the plugin's real saved settings and say where the behaviour was verified. If a setting that changes what a press does cannot be honoured, leave the key inactive; a smaller simplification must be stated in [docs/importing.md](docs/importing.md).
- **Another Stream Deck model:** the USB match is in `src/hid.rs` and the wire format in `src/protocol.rs`. Key count, image size, rotation and report layout differ per model, so this needs the device in hand and the hardware checklist.
- **A new built-in binding:** grammar in `src/layout.rs`, behaviour in `src/profile.rs`, a description in the editor, and a line in [docs/profile-format.md](docs/profile-format.md).

By contributing you agree that your work is released under the [MIT License](LICENSE).
