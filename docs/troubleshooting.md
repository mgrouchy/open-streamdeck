# Troubleshooting

Start with the built-in report. It only reads state; it never opens the deck or changes anything:

```sh
open-streamdeck doctor                 # device, Elgato app, helpers, daemon, permissions, plugins
open-streamdeck doctor ~/my-profile    # the same, plus a full check of that profile
```

Lines marked `FIX` say what to do. In background mode, the controller's messages go to `~/Library/Logs/open-streamdeck/controller.log`.

## Common problems

| Symptom | Cause and fix |
| --- | --- |
| `HID open: 0xe00002c5` | Another program owns the deck. Quit Stream Deck from Elgato's menu-bar icon (closing its window is not enough), or stop another controller with `open-streamdeck daemon stop`. |
| The deck shows the old images and keys do nothing | The controller is not running. `open-streamdeck daemon status`, then start it. The deck keeps its last images after the controller stops. |
| A hotkey key does nothing | Accessibility is not granted, or was reset by a rebuild. Allow `open-streamdeck` under Privacy & Security > Accessibility and restart the controller. See [Permissions](../README.md#permissions). |
| A Music, Keynote or Shortcuts key does nothing | Automation permission was declined. Enable it under Privacy & Security > Automation. |
| A key's failure only shows in the log after the next press | Expected. Actions run without a waiting thread, so an exit status is collected at the next key press. |
| An edit did not show up | Run `open-streamdeck daemon reload`. It re-reads the page being shown; other pages are read when you navigate to them. |
| `check` says a plugin is not installed | Copy the plugin's directory into `~/Library/Application Support/open-streamdeck/plugins/`. |
| `check` rejects an image | Key images must be 72×72 JPEGs under 64 KiB, rotated 180°. Use the editor's Icon action or the `sips` command in [Profile file format](profile-format.md). |
| Icons look soft in the editor | The editor previews the 72-pixel panel image enlarged. The deck shows it at native size. |
| Sleep leaves the backlight on | Known limitation: brightness reports fail on the tested hardware, so sleep only blanks the key faces. |

## Hardware checklist

Run through this after installing or updating, with Elgato's app quit:

1. `open-streamdeck doctor` shows one deck attached and no `FIX` lines.
2. `open-streamdeck listen`, press each of the 15 keys: each prints its number once, top-left is 01, bottom-right is 15. Stop with Ctrl-C.
3. `open-streamdeck run example`: three icons appear upright in the top-left three keys, and they open Finder, Terminal and Notes.
4. Start your own profile in the background. Every key shows the icon the editor shows, in the same position.
5. Press one key of each kind you use: app, hotkey, page and folder navigation and back, Music, volume, Shortcut, plugin.
6. Press a sleep key, then any key: faces blank, then return, and the waking press does nothing else.
7. Unplug and replug the deck: the faces come back within a few seconds.
8. Edit a key, run `open-streamdeck daemon reload`, and see the change without restarting.
