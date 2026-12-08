# Plugins and the agent skill

## Write your own plugin

A plugin is one executable named `run` in its own directory under `~/Library/Application Support/open-streamdeck/plugins/NAME/`. It can be a shell script, Python, a compiled binary, anything. Bind a key to it with an action file:

```text
deck:plugin
notify
Build finished
```

The second line is the plugin name (lowercase letters, digits and hyphens); every following line is passed to `run` as one literal argument. The repository's `plugins/` directory has examples to copy: `notify` (arguments), `toggle` (draws on its key), `clock` (a live key), `shortcut` (runs a macOS Shortcut), `meeting` (Google Meet and Zoom controls) and `home-assistant` (a web request with its token in the Keychain). Try one:

```sh
mkdir -p "$HOME/Library/Application Support/open-streamdeck/plugins"
cp -R plugins/notify "$HOME/Library/Application Support/open-streamdeck/plugins/"
```

Plugins are isolated from the controller. Each press starts `run` as a separate short-lived process; nothing is loaded into the controller, so a plugin that crashes, hangs or leaks cannot take the deck down, and plugins cost nothing while idle. A plugin gets no access to the USB device or other keys. It runs in its own directory with no terminal input and receives `DECK_KEY` (1 to 15) and `DECK_PROFILE` (the profile's root directory) in its environment. A second press of the same key is ignored while the first is still running, and a non-zero exit is logged at the next press. Profiles name plugins, not paths, so a shared profile works wherever the same plugin is installed; `open-streamdeck check` reports any plugin that is missing. A plugin runs with your user's permissions like any other action: install only code you trust.  The [streamdeck-key skill](../skills/streamdeck-key/SKILL.md) also teaches a coding agent this contract: install it and ask, for example, “write a Stream Deck plugin that toggles my office lights and bind it to key 07”.

### Drawing on the key

A plugin changes its own key's image by printing a line to standard output:

```text
image on.jpg
```

The path is relative to the plugin's directory and must be a panel-ready image: a 72×72 JPEG rotated 180°, at most 64 KiB (make one with the `sips` command under [Profile file format](profile-format.md#profile-file-format)). Printing `image` alone restores the key's saved face. The controller reads this output on its existing event loop only when a plugin writes, shows only the newest line, and ignores output from a page that is no longer displayed. The image lasts until the page changes. See `plugins/toggle` for a complete example.

### Live keys

For a key that updates on its own (a clock, a status light), add a second executable named `live` beside `run` and bind the key with `deck:live` in place of `deck:plugin`. The controller starts `live` when the key's page is shown and stops it when the page changes or reloads. `live` prints `image` lines whenever it likes; each press of the key arrives on its standard input as the line `press`. When the page changes or reloads, the controller kills `live` together with every process it started (its process group), so helpers cannot be left behind. It must also exit when its input closes, which is how it learns the controller itself has gone. Only lines starting with `image` matter on standard output; anything else, however long, is ignored, but redirect a tool's bulky output to `/dev/null` anyway. A live plugin runs for as long as its page is visible, so its memory and CPU are its own: sleep between updates, do not spin.

## Install the key-authoring skill

From this checkout, install the optional [streamdeck-key skill](../skills/streamdeck-key/SKILL.md) for your account:

```sh
./tools/install-skill all       # or: claude, codex, pi
```

Claude Code uses `~/.claude/skills/streamdeck-key`. Codex and Pi share `~/.agents/skills/streamdeck-key`, so installing for either makes it available to both. The installer copies the skill, not the controller, and refuses to overwrite a different copy. Put the trusted `open-streamdeck` binary on PATH or tell the agent its absolute path. No USB access, API keys, or new runtime dependencies are needed.

Start a new client session (or `/reload` in Pi). Ask **“In my Work profile, bind key 04 to Activity Monitor.”** To select the skill explicitly, use `/streamdeck-key` in Claude Code, `$streamdeck-key` in Codex, or `/skill:streamdeck-key` in Pi. It checks the profile, writes a new action without executing it, and leaves icons and running controllers alone.

To uninstall, remove just the installed `streamdeck-key` directory from the relevant location above. Removing the shared copy removes it for both Codex and Pi. To upgrade a modified installation, move it aside and run the installer again. Neither operation changes profiles.
