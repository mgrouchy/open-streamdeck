# Size, verification and source guide

## Size and verification

On this Apple Silicon Mac the stripped controller with daemon and navigation support is about **380 KiB**; the separate audio and key helpers are loaded only for those actions. The controller has **zero external Rust crates**. `otool -L` shows only IOKit, CoreFoundation, and libSystem. It sleeps on the HID run loop: no file watcher, timer, or audio polling. It keeps the active page, shares a single blank JPEG, and only uploads changed key faces on a transition. Reconnect still uploads all faces.

With the migrated profile loaded under launchd, a release measurement build using an impossible USB vendor ID sampled at **4,160 KiB RSS and 0.0% CPU** at both 2 and 7 seconds. This measures waiting for a deck, not connected idle, button latency, or the cost of launched commands.

After an offline release build, `sh tests/skill.sh` tests installation and offline key authoring in a temporary home. `cargo test --offline` includes real terminal regression tests for first-run creation, mouse input, inline edits, cancellation, bounded selection redraws, and invalid-slot repair with a stand-in controller (no hardware). It also covers button transitions, malformed reports, image packet boundaries, literal argument parsing, and executing a configured action. On a real MK.2 under launchd the controller connects, uploads all faces, and runs actions from presses (seen in the log); connected idle sampled at about 5 MiB RSS, 0.0% CPU, 2 threads. Brightness is feature report 3 (`[3, 8, percent]`, 32 bytes) sent with `IOHIDDeviceSetReportWithCallback` and a 2 s timeout, so a deck that never answers costs a log line, not the run loop. A blocking `IOHIDDeviceSetReport` for the same report, made from a HID callback, timed out after 5 s (`0xe00002d6`): its completion is delivered on the run loop it was blocking. The controller sets the backlight on connect (100% at start) and turns it off while the deck sleeps.

## Source guide

- [src/protocol.rs](../src/protocol.rs): decode button edges and split JPEGs into USB reports.
- [src/profile.rs](../src/profile.rs): load keys and run their commands.
- [src/hid.rs](../src/hid.rs): connection lifecycle and the sleeping macOS run loop. Raw system declarations are in [src/hid/ffi.rs](../src/hid/ffi.rs).
- Wire format reference: [python-elgato-streamdeck OriginalV2](https://github.com/abcminiuser/python-elgato-streamdeck/blob/d48c65d4b49d47e9b31a0cf79b0a6b5257934a61/src/StreamDeck/Devices/StreamDeckOriginalV2.py). No library code is linked.
- The importer, editor and audio helper are optional separate binaries; the controller never spawns or watches the first two.

This version does not run Elgato plugins or support other deck models.
