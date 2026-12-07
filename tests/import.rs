use open_streamdeck::layout::{MAPPED, MUSIC_TOGGLE, REPORT, UNSUPPORTED, arguments};
use std::{fs, path::Path, process::Command};

#[test]
fn migrates_current_and_other_pages_without_overwriting() {
    let root = std::env::temp_dir().join(format!("mk2-import-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let source = root.join("01234567-89AB-CDEF-0123-456789ABCDEF.sdProfile");
    let page = source.join("Profiles/ABC");
    fs::create_dir_all(&page).unwrap();
    for id in ["DEF", "QBKEL5KEJ57MWEQ06F88VR2SI8Z", "COMMON"] {
        fs::create_dir(source.join("Profiles").join(id)).unwrap();
    }
    fs::write(source.join("Profiles/QBKEL5KEJ57MWEQ06F88VR2SI8Z/manifest.json"),r#"{"Controllers":[{"Type":"Keypad","Actions":{"0,0":{"UUID":"com.elgato.streamdeck.profile.backtoparent"}}}]}"#).unwrap();
    fs::write(source.join("Profiles/COMMON/manifest.json"),r#"{"Controllers":[{"Type":"Keypad","Actions":{"4,2":{"UUID":"com.elgato.streamdeck.system.sleep"},"0,0":{"UUID":"com.elgato.streamdeck.system.sleep"}}}]}"#).unwrap();
    let manifest = r#"{"Device":{"Model":"20GBA9901","UUID":"local"},"Pages":{"Current":"abc","Default":"COMMON","Pages":["def","abc"]}}"#;
    fs::write(source.join("manifest.json"), manifest).unwrap();
    fs::write(
        source.join("Profiles/DEF/manifest.json"),
        r#"{"Controllers":[{"Type":"Keypad","Actions":{"1,0":{"UUID":"com.elgato.streamdeck.page.next"},"2,0":{"UUID":"com.elgato.streamdeck.profile.openchild","Settings":{"ProfileUUID":"d2e8ea96-8e99-4f6f-bb40-33d08f6c5c92"}}}}]}"#,
    )
    .unwrap();
    fs::write(page.join("icon.jpg"), include_bytes!("../example/01.jpg")).unwrap();
    fs::write(page.join("manifest.json"), r#"{"Controllers":[{"Type":"Keypad","Actions":{
        "1,2":{"UUID":"com.elgato.applemusic.next","States":[{"Image":"icon.jpg"}]},
        "0,0":{"UUID":"unknown","States":[{"Image":"../outside.png"}]},
        "0,1":{"UUID":"com.elgato.streamdeck.system.hotkey","Settings":{"Hotkeys":[{"NativeCode":123,"KeyCmd":false,"KeyCtrl":true,"KeyOption":false,"KeyShift":false}]}},
        "4,1":{"UUID":"com.elgato.streamdeck.system.hotkey","Settings":{"Hotkeys":[{"NativeCode":1,"KeyCmd":false,"KeyCtrl":true,"KeyOption":false,"KeyShift":false},{"NativeCode":2}]}},
        "0,2":{"UUID":"com.elgato.streamdeck.page.previous"},
        "1,0":{"UUID":"com.elgato.streamdeck.page.goto","Settings":{"PageIndex":1}},
        "2,0":{"UUID":"com.elgato.volume-controller.output-device-control","Settings":{"deviceId":"USB:Speaker_output","friendlyName":"USB Speaker","volumeStep":"-4","action":"adjust"}},
        "3,0":{"UUID":"com.elgato.volume-controller.input-device-control","Settings":{"deviceId":"USB:Mic_input","friendlyName":"USB Mic","action":"mute"}},
        "4,0":{"UUID":"com.elgato.streamdeck.page.goto","Settings":{"PageIndex":0}},
        "1,1":{"UUID":"com.elgato.streamdeck.profile.rotate","Settings":{"DeviceUUID":"local","ProfileUUID":"01234567-89AB-CDEF-0123-456789ABCDEF"}},
        "2,1":{"UUID":"com.elgato.streamdeck.profile.rotate","Settings":{"DeviceUUID":"another deck","ProfileUUID":"01234567-89AB-CDEF-0123-456789ABCDEF"}},
        "3,1":{"UUID":"com.elgato.streamdeck.system.open","Settings":{"path":"\"/Applications/Notes.app\""}},
        "2,2":{"UUID":"com.elgato.streamdeck.system.website","Settings":{"openInBrowser":true,"path":"https://example.com/a?b=1"}},
        "3,2":{"UUID":"com.elgato.applemusic.play"},
        "5,2":{"UUID":"invalid"}
    }}]}"#).unwrap();
    let import = |dest: &Path| {
        Command::new(env!("CARGO_BIN_EXE_import-profile"))
            .arg(&source)
            .arg(dest)
            .output()
            .unwrap()
            .status
    };
    let dest = root.join("new library/out");
    assert!(!import(&source.join("Profiles/inside")).success());
    assert!(!source.join("Profiles/inside").exists());
    assert!(import(&dest).success());
    assert!(dest.join("page-01").is_dir());
    assert_eq!(
        fs::read_to_string(dest.join(".elgato-profile-id")).unwrap(),
        "01234567-89ab-cdef-0123-456789abcdef\n"
    );
    assert_eq!(
        fs::read_to_string(dest.join("07.action")).unwrap(),
        "deck:profile\n01234567-89ab-cdef-0123-456789abcdef\n"
    );
    assert!(!dest.join("08.action").exists());
    for (file, definition) in [
        ("page-01/02.action", "deck:page\n.\n"),
        ("page-01/03.action", "deck:folder\nfolder-01\n"),
        ("folder-01/01.action", "deck:back\n"),
        ("02.action", "deck:page\npage-01\n"),
        ("11.action", "deck:page\npage-01\n"),
        ("15.action", "deck:blank\n"),
        (
            "03.action",
            "deck:audio\noutput\nUSB:Speaker\nUSB Speaker\nadjust\n-4\n",
        ),
        ("04.action", "deck:audio\ninput\nUSB:Mic\nUSB Mic\nmute\n"),
        ("09.action", "/usr/bin/open\n/Applications/Notes.app\n"),
        (
            "13.action",
            "/usr/bin/open\n-u\nhttps://example.com/a?b=1\n",
        ),
    ] {
        assert_eq!(fs::read_to_string(dest.join(file)).unwrap(), definition);
    }
    assert!(!dest.join("folder-01/15.action").exists());
    assert!(!dest.join("05.action").exists());
    assert!(dest.join("02.jpg").is_file());
    assert_eq!(
        fs::read_to_string(dest.join("12.action")).unwrap(),
        "/usr/bin/osascript\n-e\ntell application \"Music\" to next track\n"
    );
    assert_eq!(
        fs::read_to_string(dest.join("06.action")).unwrap(),
        "deck:key\n123\ncontrol\n"
    );
    assert!(dest.join("12.jpg").is_file());
    assert!(
        fs::read_to_string(dest.join("01.source.json"))
            .unwrap()
            .contains("unknown")
    );
    assert!(!dest.join("06.source.json").exists());
    for absent in ["01.action", "01.jpg", "10.action", "16.action"] {
        assert!(!dest.join(absent).exists());
    }
    assert_eq!(
        arguments(&fs::read_to_string(dest.join("14.action")).unwrap()).unwrap(),
        MUSIC_TOGGLE
    );
    let report = fs::read_to_string(dest.join(REPORT)).unwrap();
    for row in [
        r#"09 [3,1] mapped: com.elgato.streamdeck.system.open; key launches "/Applications/Notes.app" | blank icon"#,
        r#"13 [2,2] mapped: com.elgato.streamdeck.system.website; key launches "https://example.com/a?b=1" | blank icon"#,
        "01 [0,0] UNSUPPORTED (inactive): unknown | custom icon not converted (no verified native mapping for these settings)",
    ] {
        assert!(report.lines().any(|line| line == row), "{row}\n{report}");
    }
    let rows = |status: &str| {
        let infix = format!("] {status}: ");
        report.lines().filter(|l| l.contains(&infix)).count()
    };
    assert!(report.ends_with(&format!(
        "\nSummary: {} mapped, {} inactive across 3 layouts.\n",
        rows(MAPPED),
        rows(UNSUPPORTED)
    )));
    for scratch in [".import-scratch", ".glyph.svg"] {
        assert!(!dest.join(scratch).exists());
    }
    assert!(!import(&dest).success());
    assert!(!import(&source.join("inside")).success());
    fs::remove_dir_all(&page).unwrap();
    assert!(!import(&root.join("failed")).success());
    assert!(!root.join("failed").exists());
    assert_eq!(
        fs::read_to_string(source.join("manifest.json")).unwrap(),
        manifest
    );
    fs::remove_dir_all(root).unwrap();
}
