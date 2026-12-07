# The profile editor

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

Deck Studio shows a 5×3 keybed with upright artwork and a lilac caption under the selected key. At 88 columns by 22 rows or larger, a side inspector shows the binding or import state. Narrow windows show details below the deck. Enter edits the selected command. Click a key or use **arrows/hjkl** to select it. Click the toolbar or use **a** for Command, **o** for App, **r** for Shortcut, **i** for Icon, **d** for Remove, **v** for Zoom, or **q** to quit. **r** (Run Shortcut) lists your shortcuts from the Shortcuts app and saves `/usr/bin/shortcuts`, `run`, and the chosen name as the key's action, so a key can run a HomeKit scene, a Focus mode or any other macOS automation. Choosing a shortcut never runs it; if none are listed, type the name. **Ctrl-L** redraws the screen and resends key artwork. Mouse input uses standard xterm SGR reporting with button-event tracking for drags; keyboard controls work without mouse support, and older X10 mouse reports are ignored. Resizing redraws automatically; moving between keys in grid view updates only the labels and key details.

The inline command editor starts with the existing executable and arguments. Click a line or use arrows to position the cursor; Enter splits a line, Backspace joins at the start, and Ctrl-U clears the current line. Click **Save** or press **Ctrl-S** to apply. Click **Cancel** or press **Esc** to discard. Enter also saves single-field forms. Trailing empty lines are dropped before the command is checked and saved. If a save fails, the form stays open with your text and the error, and the key is unchanged. Pasted text is inserted as text: a pasted newline never saves a form or starts the deck, and only the command editor splits pasted lines. Input that arrives within 45 ms of a paste's end, such as the rest of a paste that itself contains the end marker, is treated as pasted text, never as keys. Icon input expects a path to an upright image, not an already rotated panel JPEG.

Artwork uses real Kitty-protocol bitmaps in recognized direct Rex, Ghostty, and Kitty sessions. Other terminals and multiplexers use true-color half blocks. Override detection with `DECK_BUILDER_GRAPHICS=blocks` or `DECK_BUILDER_GRAPHICS=kitty`. This only affects the editor. No React, Node, or extra image service is required.

When artwork is missing, the editor draws a small symbol: a plus for empty keys, a prompt for commands, and distinct legends for recognized inactive imports such as sleep and audio. These symbols are not saved or sent to the deck. Zoom shows the original image or “No artwork”. Select a key to see assignment or repair details. A broken key remains editable without hiding valid keys or replacing their icons. Use Command or Icon to repair it, or Remove to discard the bad component. An unsupported action is inactive, not a validation error.

Press **p** in the grid to switch profiles or imported pages. Imported pages and folders are grouped under their profile as "Page N" and "Folder N · key NN"; each row shows a key count and the open layout is marked. From 88 columns a preview shows the highlighted layout's kind, how many keys are assigned, to map or to repair, and a mini keybed. Click a row to select it and click again (or click the preview) to open it, or use **↑/↓**, **j/k**, **Home/End**, **PgUp/PgDn**, or the mouse wheel and press **Enter**. **/** filters by name; **Esc** clears the filter, then goes back. **q** cancels, or quits on first launch. With no arguments the builder browses `~/Library/Application Support/open-streamdeck/`. Direct `new` and `edit` browse siblings of the opened profile. Discovery includes native key files, imported layouts (including their `page-NN` directories), and empty profiles created with `new`. Put profiles next to each other to see them in the same picker.

Press **s** in the grid to start the physical deck with the displayed layout. Quit Elgato or another controller first. Review the selected layout. Type **daemon** to hand off to `open-streamdeck daemon start` and return to the shell, or **run** for foreground operation. The editor exits on handoff and neither choice changes startup at login. Use `open-streamdeck daemon stop` for background mode or **Ctrl-C** for foreground mode. If the sibling executable is missing, you can still edit or run the controller separately.

Only saved edits change the profile. An invalid replacement image leaves the previous one intact. Start is blocked on invalid slots; the builder selects the first one to repair. After confirmation the builder reloads the on-disk layout and runs `open-streamdeck check` on it; a failure blocks the start and shows the reason. The terminal is restored on exit, handoff, panic, SIGTERM and SIGHUP. Saves are fsynced. Scratch directories left by a crashed editor are removed on the next load, after any change it left unfinished has been rolled back. Selecting a layout does not execute an action or change a running deck.

## Moving, copying and undoing

- **Move or swap:** drag a key onto another. An empty target takes the key; an occupied one swaps. The action, icon and `NN.source.json` travel together. From the keyboard press **m**, choose a key with the arrows and press **Enter**; **Esc** cancels.
- **Copy and paste:** **c** copies the selected key and **Ctrl-V** pastes every part of it onto the selected key, in any profile. The copy holds the files' contents as they were when copied, with symbolic links followed (a key with a broken link cannot be copied); later changes to the key do not change it.
- **Undo:** **u** undoes the changes made to the layout being edited, one at a time (edits, icons, removals, moves, swaps and pastes). Copies of the earlier files are kept in a hidden scratch directory inside the layout and removed on exit. Undo refuses, changing nothing, if a key it would restore was changed by something else since; it never overwrites or deletes such a change. Reopening the same layout with **p** keeps its history; opening another layout clears it, and the status line says so.
- **Double-click** a key to edit its command. Press **?** on any screen to list every key and mouse action.

Every change to a layout (save, removal, move, swap, paste and undo itself) is all or nothing. Before it starts, copies of the affected keys' files are kept in the layout's scratch directory. If a step fails, the editor puts every affected key back as it was and says so; nothing is added to the undo history and earlier steps are kept. If even putting them back fails, the editor says so and tries again before the next change, on exit and at the next load. If the editor stops mid-change, the next load of the layout rolls the change back from those copies before removing the scratch directory, so each key ends up whole as it was before, never mixed with another key's files.

## Reading a key

The inspector describes what a key does in plain words, for example "Volume +4 on USB Speaker output", with the raw action below it. For an inactive import it says what to do next and whether `NN.source.json` still holds the original settings. Keys bound to `deck:plugin NAME` read "Plugin: NAME"; `deck:live NAME` keys read "Live plugin: NAME", and the plugin draws their face while the page is shown.

Keycaps are drawn as 216×216 Kitty-protocol bitmaps in terminals that support them, and unchanged ones are placed again without resending pixels. Icons come from the saved 72×72 panel JPEG, so fine detail stays soft in the editor even though it is exact on the deck. The keybed fits from 33 columns by 20 rows.
