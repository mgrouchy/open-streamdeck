use std::{fs, os::unix::fs::PermissionsExt, process::Command};

fn tty(case: &str) {
    let temp = std::env::temp_dir().join(format!("deck-pty-{case}-{}", std::process::id()));
    fs::create_dir(&temp).unwrap();
    let builder = temp.join("deck-builder");
    fs::copy(env!("CARGO_BIN_EXE_deck-builder"), &builder).unwrap();
    // Never claim hardware, even if the UI mistakenly hands off early.
    let stub = temp.join("open-streamdeck");
    fs::write(
        &stub,
        r#"#!/bin/sh
if [ "$1" = check ]; then
    printf '%s\n' "$@" > "$HOME/checked"
    [ ! -e "$HOME/reject" ] || { echo 'page-02.action: unreachable page' >&2; exit 1; }
    exit 0
fi
printf '%s\n' "$#" "$@" > "$HOME/launched"
"#,
    )
    .unwrap();
    fs::set_permissions(stub, fs::Permissions::from_mode(0o700)).unwrap();
    // Stands in for /usr/bin/shortcuts so no test reads or runs the user's shortcuts.
    let shortcuts = temp.join("shortcuts");
    fs::write(
        &shortcuts,
        r#"#!/bin/sh
[ "$1" = list ] || exit 2
echo >> "$HOME/listed"
[ ! -e "$HOME/broken-shortcuts" ] || { echo 'shortcuts are unavailable' >&2; exit 1; }
[ -e "$HOME/no-shortcuts" ] || printf '%s\n' 'Lights off' 'Movie time' '映画 night'
"#,
    )
    .unwrap();
    fs::set_permissions(&shortcuts, fs::Permissions::from_mode(0o700)).unwrap();
    let out = Command::new("/usr/bin/expect")
        .args(["-f", "tests/builder.exp", case])
        .arg(&builder)
        .env("HOME", &temp)
        .env("DECK_BUILDER_SHORTCUTS", &shortcuts)
        .output()
        .unwrap();
    fs::remove_dir_all(temp).unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn first_run_mouse_editor_and_partial_redraw() {
    tty("new");
}
#[test]
fn bitmap_lifecycle_and_block_fallback() {
    tty("art");
}

#[test]
fn picker_tree_preview_filter_and_navigation() {
    tty("library");
}

#[test]
fn shortcut_chooser_lists_on_demand_and_falls_back_to_typing() {
    tty("shortcut");
}

#[test]
fn drag_keyboard_move_undo_and_paste_keep_every_slot_file() {
    tty("move");
}

#[test]
fn invalid_keys_can_be_repaired_before_handoff() {
    tty("repair");
}
