# Profile file format

## Profile file format

Copy `example/` to a directory of your own. Key numbers run **01 through 15**, left to right, top to bottom. Files are optional:

- `04.action`: for a local command, use an absolute executable path on the first line, then **one literal argument per line**. No shell quoting, variable expansion, or splitting on spaces. Use only profiles you trust. Missing action means do nothing.
- Imported controller bindings in `.action` use reserved first lines (`deck:page`, `deck:folder`, `deck:profile`, `deck:back`, `deck:blank`, `deck:audio`, `deck:key`, `deck:text`, `deck:media`, `deck:brightness`, `deck:plugin`, `deck:live`). These are not shell commands. `deck:key` takes a macOS virtual key code (0 to 127) on the second line, then any of `command`, `control`, `option`, `shift`, one per line. `deck:text` types the lines that follow (up to 4 KiB), pressing Return between lines; end with an empty line to press Return after the last one. `deck:media` takes one of `play`, `next`, `previous`, `volume-up`, `volume-down`, `mute` and sends that system media key. All three are posted by the `deck-key` helper and need the same Accessibility permission. `deck:brightness` takes a backlight level from `0` to `100`, or a signed step such as `+20` or `-20`; the controller sets it directly, starts at 100% and restores the level when a sleeping deck wakes. Page/folder targets are restricted to the imported layout family. The audio helper is resolved next to the controller, not from PATH.
- `04.jpg`: 72×72 JPEG, rotated 180° for the panel, at most 64 KiB. Missing image means a blank key. To make one from an existing square icon using macOS: `sips -Z 72 -r 180 -s format jpeg -p 72 72 --padColor 181818 icon.png --out my-profile/04.jpg`.

For example, open an app whose name has a space with this `04.action`:

```text
/usr/bin/open
/Applications/Utilities/Activity Monitor.app
```

Run `open-streamdeck check my-profile` to validate without touching hardware. It checks every page and folder reachable from the layout, that each navigation target exists inside the profile, and that each image really is a 72×72 JPEG. `daemon start` and `daemon enable` run the same check; the resident controller still loads only the active page. After edits, send the foreground controller SIGHUP or use `daemon reload`; other pages are read fresh when you navigate to them. A held button does not repeat. A second press of the same key is ignored while its previous command is running; other keys stay responsive. Actions are spawned directly with no waiting thread, so a failed command's exit status appears in the log at the next key press. Reconnecting the deck reapplies the profile.
