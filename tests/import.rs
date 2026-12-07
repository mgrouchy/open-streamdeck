use open_streamdeck::{
    layout::{
        COLS, MAPPED, MUSIC_TOGGLE, PAGE_ID, REPORT, SOURCE_ID, UNSUPPORTED, arguments, slot_name,
    },
    report,
    testing::TempDir,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
};

// An Elgato key position, "x,y" in a manifest.
#[derive(Clone, Copy)]
struct Key(usize, usize);

impl Key {
    fn position(self) -> String {
        format!("{},{}", self.0, self.1)
    }

    fn file(self, ext: &str) -> String {
        slot_name(1 + self.0 + COLS * self.1, ext)
    }
}

// The active page "ABC", which becomes the root layout.
const UNKNOWN_PLUGIN: Key = Key(0, 0);
const GO_TO_PAGE_ONE: Key = Key(1, 0);
const SPEAKER_DOWN: Key = Key(2, 0);
const MIC_MUTE: Key = Key(3, 0);
const GO_TO_PAGE_ZERO: Key = Key(4, 0);
const CONTROL_LEFT_ARROW: Key = Key(0, 1);
const SWITCH_TO_THIS_PROFILE: Key = Key(1, 1);
const PROFILE_ON_ANOTHER_DECK: Key = Key(2, 1);
const OPEN_NOTES: Key = Key(3, 1);
const TWO_HOTKEYS: Key = Key(4, 1);
const PREVIOUS_PAGE: Key = Key(0, 2);
const NEXT_TRACK: Key = Key(1, 2);
const WEBSITE: Key = Key(2, 2);
const PLAY_PAUSE: Key = Key(3, 2);
const OFF_GRID: Key = Key(5, 2);

// The first listed page "DEF", which becomes page-01.
const NEXT_PAGE: Key = Key(1, 0);
const OPEN_FOLDER: Key = Key(2, 0);

// The folder, which becomes folder-01.
const BACK: Key = Key(0, 0);

// The Default page "COMMON", pinned under every listed page's empty slots.
const PINNED_SLEEP: Key = Key(4, 2);
const PINNED_UNDER_UNKNOWN: Key = Key(0, 0);

const FOLDER_ID: &str = "d2e8ea96-8e99-4f6f-bb40-33d08f6c5c92";
// The same folder id in the base32 form some unpacked exports use.
const FOLDER_DIR: &str = "QBKEL5KEJ57MWEQ06F88VR2SI8Z";

const PROFILE: &str = r#"{
  "Device": {"Model": "20GBA9901", "UUID": "local"},
  "Pages": {"Current": "abc", "Default": "COMMON", "Pages": ["def", "abc"]}
}"#;

struct Fixture {
    root: TempDir,
    source: PathBuf,
}

fn keypad(keys: &[(String, &str)]) -> String {
    let actions = keys
        .iter()
        .map(|(position, action)| format!("        \"{position}\": {action}"))
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{{\n  \"Controllers\": [\n    {{\n      \"Type\": \"Keypad\",\n      \"Actions\": {{\n{actions}\n      }}\n    }}\n  ]\n}}\n"
    )
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = TempDir::new(&format!("import-{name}"));
        let source = root.join("01234567-89AB-CDEF-0123-456789ABCDEF.sdProfile");
        let f = Self { root, source };
        fs::create_dir_all(f.source.join("Profiles")).unwrap();
        fs::write(f.source.join("manifest.json"), PROFILE).unwrap();
        f.page(
            "ABC",
            &[
                (
                    NEXT_TRACK,
                    r#"{"UUID": "com.elgato.applemusic.next", "States": [{"Image": "icon.jpg"}]}"#,
                ),
                (
                    UNKNOWN_PLUGIN,
                    r#"{"UUID": "unknown", "States": [{"Image": "../outside.png"}]}"#,
                ),
                (
                    CONTROL_LEFT_ARROW,
                    r#"{"UUID": "com.elgato.streamdeck.system.hotkey", "Settings": {"Hotkeys": [
                        {"NativeCode": 123, "KeyCmd": false, "KeyCtrl": true, "KeyOption": false, "KeyShift": false}
                    ]}}"#,
                ),
                (
                    TWO_HOTKEYS,
                    r#"{"UUID": "com.elgato.streamdeck.system.hotkey", "Settings": {"Hotkeys": [
                        {"NativeCode": 1, "KeyCmd": false, "KeyCtrl": true, "KeyOption": false, "KeyShift": false},
                        {"NativeCode": 2}
                    ]}}"#,
                ),
                (
                    PREVIOUS_PAGE,
                    r#"{"UUID": "com.elgato.streamdeck.page.previous"}"#,
                ),
                (
                    GO_TO_PAGE_ONE,
                    r#"{"UUID": "com.elgato.streamdeck.page.goto", "Settings": {"PageIndex": 1}}"#,
                ),
                (
                    SPEAKER_DOWN,
                    r#"{"UUID": "com.elgato.volume-controller.output-device-control", "Settings": {
                        "deviceId": "USB:Speaker_output", "friendlyName": "USB Speaker",
                        "volumeStep": "-4", "action": "adjust"
                    }}"#,
                ),
                (
                    MIC_MUTE,
                    r#"{"UUID": "com.elgato.volume-controller.input-device-control", "Settings": {
                        "deviceId": "USB:Mic_input", "friendlyName": "USB Mic", "action": "mute"
                    }}"#,
                ),
                (
                    GO_TO_PAGE_ZERO,
                    r#"{"UUID": "com.elgato.streamdeck.page.goto", "Settings": {"PageIndex": 0}}"#,
                ),
                (
                    SWITCH_TO_THIS_PROFILE,
                    r#"{"UUID": "com.elgato.streamdeck.profile.rotate", "Settings": {
                        "DeviceUUID": "local", "ProfileUUID": "01234567-89AB-CDEF-0123-456789ABCDEF"
                    }}"#,
                ),
                (
                    PROFILE_ON_ANOTHER_DECK,
                    r#"{"UUID": "com.elgato.streamdeck.profile.rotate", "Settings": {
                        "DeviceUUID": "another deck", "ProfileUUID": "01234567-89AB-CDEF-0123-456789ABCDEF"
                    }}"#,
                ),
                (
                    OPEN_NOTES,
                    r#"{"UUID": "com.elgato.streamdeck.system.open", "Settings": {"path": "\"/Applications/Notes.app\""}}"#,
                ),
                (
                    WEBSITE,
                    r#"{"UUID": "com.elgato.streamdeck.system.website", "Settings": {
                        "openInBrowser": true, "path": "https://example.com/a?b=1"
                    }}"#,
                ),
                (PLAY_PAUSE, r#"{"UUID": "com.elgato.applemusic.play"}"#),
                (OFF_GRID, r#"{"UUID": "invalid"}"#),
            ],
        );
        fs::write(
            f.source.join("Profiles/ABC/icon.jpg"),
            include_bytes!("../example/01.jpg"),
        )
        .unwrap();
        f.page(
            "DEF",
            &[
                (NEXT_PAGE, r#"{"UUID": "com.elgato.streamdeck.page.next"}"#),
                (
                    OPEN_FOLDER,
                    &format!(
                        r#"{{"UUID": "com.elgato.streamdeck.profile.openchild", "Settings": {{"ProfileUUID": "{FOLDER_ID}"}}}}"#
                    ),
                ),
            ],
        );
        f.page(
            FOLDER_DIR,
            &[(
                BACK,
                r#"{"UUID": "com.elgato.streamdeck.profile.backtoparent"}"#,
            )],
        );
        f.page(
            "COMMON",
            &[
                (
                    PINNED_SLEEP,
                    r#"{"UUID": "com.elgato.streamdeck.system.sleep"}"#,
                ),
                (
                    PINNED_UNDER_UNKNOWN,
                    r#"{"UUID": "com.elgato.streamdeck.system.sleep"}"#,
                ),
            ],
        );
        f
    }

    fn page(&self, dir: &str, keys: &[(Key, &str)]) {
        let dir = self.source.join("Profiles").join(dir);
        fs::create_dir(&dir).unwrap();
        let keys: Vec<_> = keys
            .iter()
            .map(|(key, action)| (key.position(), *action))
            .collect();
        fs::write(dir.join("manifest.json"), keypad(&keys)).unwrap();
    }

    fn import(&self, dest: &Path) -> ExitStatus {
        Command::new(env!("CARGO_BIN_EXE_import-profile"))
            .arg(&self.source)
            .arg(dest)
            .output()
            .unwrap()
            .status
    }

    // Imports into a library that does not exist yet.
    fn imported(&self) -> PathBuf {
        let dest = self.root.join("new library/out");
        assert!(self.import(&dest).success());
        dest
    }
}

fn read(dir: &Path, file: &str) -> Option<String> {
    fs::read_to_string(dir.join(file)).ok()
}

#[test]
fn pages_folders_and_pins_become_layouts() {
    let f = Fixture::new("pages");
    let dest = f.imported();
    assert!(dest.join("page-01").is_dir());
    assert_eq!(
        read(&dest, SOURCE_ID).as_deref(),
        Some("01234567-89ab-cdef-0123-456789abcdef\n")
    );
    assert_eq!(read(&dest, PAGE_ID).as_deref(), Some("abc\n"));
    let folder = dest.join("folder-01");
    assert_eq!(
        read(&folder, PAGE_ID).as_deref(),
        Some(&*format!("{FOLDER_ID}\n"))
    );
    let page = dest.join("page-01");
    for (dir, key, definition) in [
        (&page, NEXT_PAGE, "deck:page\n.\n"),
        (&page, OPEN_FOLDER, "deck:folder\nfolder-01\n"),
        (&folder, BACK, "deck:back\n"),
        (&dest, GO_TO_PAGE_ONE, "deck:page\npage-01\n"),
        (&dest, PREVIOUS_PAGE, "deck:page\npage-01\n"),
        (
            &dest,
            SWITCH_TO_THIS_PROFILE,
            "deck:profile\n01234567-89ab-cdef-0123-456789abcdef\n",
        ),
        // Pins fill only free slots, and only on listed pages.
        (&dest, PINNED_SLEEP, "deck:blank\n"),
        (&page, PINNED_SLEEP, "deck:blank\n"),
        (&page, PINNED_UNDER_UNKNOWN, "deck:blank\n"),
    ] {
        assert_eq!(read(dir, &key.file("action")).as_deref(), Some(definition));
    }
    for (dir, key) in [
        (&dest, PROFILE_ON_ANOTHER_DECK),
        (&dest, GO_TO_PAGE_ZERO),
        (&dest, PINNED_UNDER_UNKNOWN),
        (&folder, PINNED_SLEEP),
    ] {
        assert!(!dir.join(key.file("action")).exists());
    }
}

#[test]
fn actions_map_to_literal_commands() {
    let f = Fixture::new("actions");
    let dest = f.imported();
    for (key, definition) in [
        (
            SPEAKER_DOWN,
            "deck:audio\noutput\nUSB:Speaker\nUSB Speaker\nadjust\n-4\n",
        ),
        (MIC_MUTE, "deck:audio\ninput\nUSB:Mic\nUSB Mic\nmute\n"),
        (OPEN_NOTES, "/usr/bin/open\n/Applications/Notes.app\n"),
        (WEBSITE, "/usr/bin/open\n-u\nhttps://example.com/a?b=1\n"),
        (
            NEXT_TRACK,
            "/usr/bin/osascript\n-e\ntell application \"Music\" to next track\n",
        ),
        (CONTROL_LEFT_ARROW, "deck:key\n123\ncontrol\n"),
    ] {
        assert_eq!(
            read(&dest, &key.file("action")).as_deref(),
            Some(definition)
        );
    }
    assert_eq!(
        arguments(&read(&dest, &PLAY_PAUSE.file("action")).unwrap()).unwrap(),
        MUSIC_TOGGLE
    );
    // Unmapped keys stay inactive and keep their source for a later mapping.
    for key in [UNKNOWN_PLUGIN, TWO_HOTKEYS, OFF_GRID] {
        assert!(!dest.join(key.file("action")).exists());
    }
    assert!(
        read(&dest, &UNKNOWN_PLUGIN.file("source.json"))
            .unwrap()
            .contains("unknown")
    );
    assert!(!dest.join(CONTROL_LEFT_ARROW.file("source.json")).exists());
}

#[test]
fn icons_are_converted_or_generated_and_never_read_outside_a_page() {
    let f = Fixture::new("icons");
    let dest = f.imported();
    assert!(dest.join(NEXT_TRACK.file("jpg")).is_file());
    assert!(dest.join(GO_TO_PAGE_ONE.file("jpg")).is_file());
    assert!(!dest.join(UNKNOWN_PLUGIN.file("jpg")).exists());
    for scratch in [".import-scratch", ".glyph.svg"] {
        assert!(!dest.join(scratch).exists());
    }
}

#[test]
fn report_lists_every_key_and_a_matching_summary() {
    let f = Fixture::new("report");
    let dest = f.imported();
    let report = read(&dest, REPORT).unwrap();
    for row in [
        r#"09 [3,1] mapped: com.elgato.streamdeck.system.open; key launches "/Applications/Notes.app" | blank icon"#,
        r#"13 [2,2] mapped: com.elgato.streamdeck.system.website; key launches "https://example.com/a?b=1" | blank icon"#,
        "01 [0,0] UNSUPPORTED (inactive): unknown | custom icon not converted (no verified native mapping for these settings)",
    ] {
        assert!(report.lines().any(|line| line == row), "{row}\n{report}");
    }
    let rows = |status: &str| {
        report::rows(&report)
            .filter(|(_, row)| row.status == status)
            .count()
    };
    assert!(report.ends_with(&format!(
        "\nSummary: {} mapped, {} inactive across 3 layouts.\n",
        rows(MAPPED),
        rows(UNSUPPORTED)
    )));
}

#[test]
fn refuses_unsafe_destinations_and_cleans_up_a_failed_import() {
    let f = Fixture::new("refusals");
    let inside = f.source.join("Profiles/inside");
    assert!(!f.import(&inside).success());
    assert!(!inside.exists());
    let dest = f.imported();
    // Never merge into an existing directory.
    assert!(!f.import(&dest).success());
    assert!(!f.import(&f.source.join("inside")).success());
    fs::remove_dir_all(f.source.join("Profiles/ABC")).unwrap();
    let failed = f.root.join("failed");
    assert!(!f.import(&failed).success());
    assert!(!failed.exists());
    assert_eq!(read(&f.source, "manifest.json").as_deref(), Some(PROFILE));
}
