# Importing an Elgato profile

## Import an existing Elgato MK.2 profile

Use the separate importer with an unpacked ProfilesV3 `.sdProfile` directory. No deck access is needed, and Elgato can stay running while you import: the importer works from a private copy of the manifests, so a concurrent rewrite cannot produce a mixed layout. For example, set `SOURCE` to the desired bundle under `~/Library/Application Support/com.elgato.StreamDeck/ProfilesV3/`:

```sh
import-profile "$SOURCE" imported-deck
deck-builder edit imported-deck
open-streamdeck check imported-deck
```

Transparent icon sources are composited onto a dark background before JPEG conversion; non-square art is letterboxed, not stretched. A generated symbol that cannot be rendered leaves the key blank and is noted in the report. Earlier imports may have baked a white symbol and its background into a solid white JPEG. Reimport from the original `.sdProfile` into a new directory to recover those pixels; changing terminal renderers alone cannot recover them.

The destination must be new; missing parent directories, such as the library on a new machine, are created. The source is read-only. The current listed page becomes the root layout (otherwise the first page). Other pages and reachable folders use `page-NN/` and `folder-NN/`. Read `MIGRATION.txt` for **every populated slot**, including inactive actions. **Next Page, Previous Page, Go to Page, Open Folder, and Back** now change both physical key images and bindings, not just the editor selection. A plain import never rewrites an existing profile; only [`sync`](#keep-designing-in-elgatos-app) replaces one, and it keeps the previous copy.

| Source action | Native behavior |
| --- | --- |
| Previous, next, Go to Page | Resolve against the ordered page list, not UUID sort order. Go to Page uses the manifest's one-based index. |
| Folder, parent folder | Resolve `Settings.ProfileUUID` inside the bundle; remember the caller for nested Back. |
| Switch Profile | An explicit same-device profile UUID resolves to its uniquely matching imported sibling. Import both native profiles into the same library. A missing or duplicate match leaves the current layout active and logs why. |
| Pin to pages | Fill unoccupied positions from `Pages.Default` on listed pages. An explicit local key wins. |
| Deck sleep (local) | Blank the key faces and turn the backlight off. The first new press wakes the deck without executing its binding. Does not put the Mac to sleep. |
| Hotkey, Apple Music | A single macOS key chord becomes a native `deck:key` binding posted by the `deck-key` helper (about 20 ms, against about 400 ms for `osascript`). The controller must be allowed under Privacy & Security > Accessibility; the first press asks. Play/pause, previous, next, and shuffle use Music scripting, which may need Automation permission. |
| Open, Website | Open a single supported absolute path or an explicit HTTP(S) URL in the default browser. `MIGRATION.txt` states what each such key launches; review it before running a bundle you did not author. Never evaluate the source as shell code. |
| Keynote plugin | Play/Stop, Next, Previous, First and Last Slide use the same Keynote scripting commands as the plugin's own script, without its wrap-around at the first and last slide. Needs Automation permission for Keynote. |
| Meeting Controls (Kolaborate) | Microphone, Camera, Raise Hand and Leave run the repository's `meeting` plugin, which brings the Google Meet tab (Dia, Chrome or Safari) or Zoom meeting forward, sends its shortcut and returns to your app. Zoom asks before leaving; leaving Meet closes its tab. Mapped only when the plugin is installed (`cp -R plugins/meeting "$HOME/Library/Application Support/open-streamdeck/plugins/"`), then reimport. Uses Kolaborate's installed icons. Reactions stay inactive: Meet has no shortcut for them. No live mute or camera state. Needs Accessibility, and Automation for the browser on first use. |
| Soundboard: Play Audio | Play the saved absolute file once with `afplay` at the saved volume. Fades and stop modes are dropped. |
| Volume Controller | Adjust by the saved signed percentage step or toggle mute on the saved input/output device. Match CoreAudio UID first, otherwise require a unique compatible name and direction. Devices without a master control are changed on each writable channel. Never substitute the default mic or speaker. No meter or hold-repeat. |

**Apple Music play/pause:** The controller listens for macOS Music playback notifications. While Music is playing it shows a Pause symbol on each visible imported play/pause key; Paused or Stopped restores the profile’s original image. This also follows playback changes made outside the deck. On startup the saved image stays visible until Music sends its first state notification. No polling, Automation query, profile edit, or reimport is needed. The offline editor still previews the saved image.

Custom artwork wins on import. A key's Elgato title is drawn into its art in the same position, size, color and outline, on black when the key has no icon; a title you hid in Elgato is not drawn. Titles are part of the image, so changing one means reimporting or replacing the icon. When Elgato supplied an icon at runtime, the importer can use static Music assets or generate a page, folder, sleep, or audio symbol. **Not full Elgato parity:** switching another physical device or rotating through an implicit profile list, automatic app-focus changes, multi-actions, arbitrary plugin behavior, clipboard text/paste, and live indicators such as My IP are not implemented. Unsupported settings stay inactive and appear in `MIGRATION.txt`. Each inactive key's original definition, including its plugin settings, is kept beside it as `NN.source.json` so a later mapping does not need a reimport. That file is private to you (mode 600) and may hold plugin credentials: remove these files before sharing a converted profile. The controller and editor ignore them. Profile import never executes a configured command, changes audio, or claims the device.

## Keep designing in Elgato's app

Elgato's app and this controller cannot hold the deck at the same time, but you can take turns: design there, run here. While this controller is running, Elgato's app cannot open the deck and drops it from its device list, so stop the controller first.

```sh
open-streamdeck daemon stop        # free the deck for Elgato's app
# design in Elgato's app, then quit it from its menu-bar icon
import-profile sync "$HOME/Library/Application Support/open-streamdeck/Work"
open-streamdeck daemon start "$HOME/Library/Application Support/open-streamdeck/Work"
```

`sync` imports the Elgato profile again and replaces the converted one in place. It finds the source from the profile's `.elgato-profile-id`; pass the `.sdProfile` directory as a second argument to name it yourself. A source that is not the profile's own is refused. Sync does not signal a running controller: if one is running, stop and start it afterwards so it opens the new root page.

- **Elgato wins** for every key the importer can translate. A change you made to such a key in `deck-builder` is replaced. Each layout's hidden `.deck-imported` file records what the import wrote, so a translated key you never touched is replaced silently, and only keys you changed are listed.
- **Pages are matched by their Elgato identity**, not by directory name, so reordering pages or leaving a different page open in Elgato does not move your bindings to another page. A page binding you made is retargeted when its page's directory name changes.
- **Your own bindings are kept** on slots that are provably unchanged: an inactive plugin key that is still the same Elgato key with the same settings (a plugin update alone does not count as a change), and a slot that is empty in Elgato. The key's icon comes along. Layouts you created yourself come along when Elgato has not taken their name.
- **The previous profile is kept** in `.before-sync` inside the new one, and the end of `MIGRATION.txt` lists what was kept, replaced or left behind. Only one generation is kept: check that list before you sync again, because the next sync replaces the backup.
- Not carried: keys on a page you deleted in Elgato, bindings that led to such a page, and an icon you changed on a key Elgato can translate. A key you moved to another slot with the editor is treated as a new key on an empty slot. A profile imported by an earlier version has no page identities yet, so on its first sync a page keeps your bindings only if none of its Elgato keys changed, and inactive keys are compared by plugin action alone. Without `.deck-imported`, that first sync also lists translated keys Elgato changed as if you had changed them.

If a sync is interrupted, run it again: it puts the profile back first and starts over.

## Keys that use Elgato plugins

Plugins from Elgato's Marketplace are not run by this controller, so a key that uses one imports as inactive: it shows its icon and does nothing. `MIGRATION.txt` marks it `UNSUPPORTED (inactive)` and `NN.source.json` keeps the plugin's original settings.

The intended fix is a small native plugin per key, which a coding agent can write for you:

1. Install the skill: `./tools/install-skill all` (Claude Code, Codex or Pi).
2. Ask, for example: "In my Work profile, key 02 was Elgato's My IP plugin. Write a plugin that does the same and bind it." The skill reads `MIGRATION.txt` and `02.source.json`, writes the plugin under `~/Library/Application Support/open-streamdeck/plugins/`, and binds the key with `deck:plugin` or `deck:live`.
3. Run `open-streamdeck check PROFILE`, then `open-streamdeck daemon reload`.

Limits to expect: the result is a new program that imitates what the key did, not the original plugin, so it only does what you asked for; anything that needs an account (Slack, Discord, smart-home hubs) needs your own token or a macOS Shortcut; and plugins are code that runs as you, so read what the agent wrote. A later `sync` keeps these bindings as long as the Elgato key and its settings are unchanged. See [Plugins and the agent skill](plugins.md).
