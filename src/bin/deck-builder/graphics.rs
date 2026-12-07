use super::preview::Preview;
use open_streamdeck::layout::{KEYS, SIDE};
use std::{
    cell::Cell,
    env,
    fmt::Write as _,
    hash::{BuildHasher, RandomState},
    sync::OnceLock,
};

fn detect(mode: &str, term: &str, program: &str, kitty_window: bool, multiplexed: bool) -> bool {
    match mode {
        "kitty" => true,
        "auto" if !multiplexed => {
            (term == "xterm-kitty" && kitty_window)
                || (term == "xterm-ghostty" && program.eq_ignore_ascii_case("ghostty"))
                || (matches!(term, "rex" | "rex-direct" | "xterm-256color")
                    && program.eq_ignore_ascii_case("rex"))
        }
        _ => false,
    }
}

pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        detect(
            &env::var("DECK_BUILDER_GRAPHICS").unwrap_or_else(|_| "auto".into()),
            &env::var("TERM").unwrap_or_default(),
            &env::var("TERM_PROGRAM").unwrap_or_default(),
            env::var_os("KITTY_WINDOW_ID").is_some_and(|v| !v.is_empty()),
            env::var_os("TMUX").is_some() || env::var_os("STY").is_some(),
        )
    })
}

// The editor draws and restores the terminal on one thread. Reserve a random
// image ID prefix to avoid clashing with unrelated graphics clients' counters.
const _: () = assert!(KEYS <= 15);
thread_local! { static PLACED: Cell<u16> = const { Cell::new(0) }; }
fn image_id(slot: usize) -> u32 {
    static PREFIX: OnceLock<u32> = OnceLock::new();
    *PREFIX.get_or_init(|| RandomState::new().hash_one(std::process::id()) as u32 & !15)
        | (slot as u32 + 1)
}

pub fn clear(out: &mut String) {
    let placed = PLACED.replace(0);
    for slot in 0..KEYS {
        if placed & (1 << slot) != 0 {
            write!(out, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", image_id(slot)).unwrap();
        }
    }
}

/// Place the entire upright image at the cursor, without moving the cursor.
/// The caller supplies a zero-based deck slot and nonzero terminal-cell extents.
pub fn place(out: &mut String, image: &Preview, slot: usize, cols: usize, rows: usize) {
    if enabled() && slot < KEYS && cols > 0 && rows > 0 {
        place_kitty(out, image, slot, cols, rows);
    }
}

fn place_kitty(out: &mut String, image: &Preview, slot: usize, cols: usize, rows: usize) {
    PLACED.set(PLACED.get() | (1 << slot));
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    // Each RGB triplet is one base64 quartet; Kitty limits payloads to 4096 bytes.
    let chunks = image.pixels().chunks(1024);
    let count = chunks.len();
    for (i, chunk) in chunks.enumerate() {
        out.push_str("\x1b_G");
        if i == 0 {
            write!(
                out,
                "a=T,f=24,s={SIDE},v={SIDE},i={},c={cols},r={rows},C=1,",
                image_id(slot)
            )
            .unwrap();
        }
        out.push_str(if i + 1 < count {
            "q=2,m=1;"
        } else {
            "q=2,m=0;"
        });
        for &[r, g, b] in chunk {
            for n in [
                r >> 2,
                (r & 3) << 4 | g >> 4,
                (g & 15) << 2 | b >> 6,
                b & 63,
            ] {
                out.push(char::from(B64[n as usize]));
            }
        }
        out.push_str("\x1b\\");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_requires_direct_terminal_signature_or_explicit_override() {
        assert!(detect("auto", "xterm-kitty", "", true, false));
        assert!(detect("auto", "xterm-ghostty", "ghostty", false, false));
        assert!(!detect("auto", "xterm-kitty", "", false, false));
        assert!(!detect("auto", "xterm-kitty", "", true, true));
        assert!(!detect("auto", "screen-256color", "ghostty", false, false));
        assert!(detect("auto", "xterm-256color", "rex", false, false));
        assert!(!detect("auto", "xterm-256color", "rex", false, true));
        assert!(!detect("auto", "xterm-256color", "Unknown", false, false));
        assert!(!detect("blocks", "xterm-kitty", "", true, false));
        assert!(!detect("invalid", "xterm-kitty", "", true, false));
        assert!(detect("kitty", "xterm-256color", "", false, false));
    }

    #[test]
    fn placement_and_clear_are_quiet_cursor_stable_and_slot_scoped() {
        let mut bmp = vec![0; 54 + SIDE * SIDE * 3];
        bmp[..2].copy_from_slice(b"BM");
        bmp[10] = 54;
        bmp[14] = 40;
        bmp[18] = SIDE as u8;
        bmp[22] = SIDE as u8;
        bmp[26] = 1;
        bmp[28] = 24;
        let end = bmp.len();
        // BGR, bottom-up. Distinct endpoints catch row/channel reversals.
        bmp[end - SIDE * 3..][..3].copy_from_slice(&[3, 2, 1]);
        bmp[54 + (SIDE - 1) * 3..][..3].copy_from_slice(&[6, 5, 4]);
        let img = Preview::decode(&bmp).unwrap();
        let mut out = String::new();
        place_kitty(&mut out, &img, 14, 9, 4);
        let commands: Vec<_> = out.split_terminator("\x1b\\").collect();
        assert_eq!(commands.len(), 6);
        let mut payload = String::new();
        for (i, cmd) in commands.iter().enumerate() {
            let (header, data) = cmd.strip_prefix("\x1b_G").unwrap().split_once(';').unwrap();
            match i {
                0 => assert_eq!(
                    header,
                    format!("a=T,f=24,s=72,v=72,i={},c=9,r=4,C=1,q=2,m=1", image_id(14))
                ),
                5 => assert_eq!(header, "q=2,m=0"),
                _ => assert_eq!(header, "q=2,m=1"),
            }
            assert_eq!(data.len(), if i == 5 { 256 } else { 4096 });
            payload.push_str(data);
        }
        assert_eq!(
            payload,
            format!("AQID{}BAUG", "AAAA".repeat(SIDE * SIDE - 2))
        );
        out.clear();
        place_kitty(&mut out, &img, 0, 5, 2);
        out.clear();
        clear(&mut out);
        assert_ne!(image_id(0), image_id(14));
        assert_eq!(
            out,
            format!(
                "\x1b_Ga=d,d=I,i={},q=2\x1b\\\x1b_Ga=d,d=I,i={},q=2\x1b\\",
                image_id(0),
                image_id(14)
            )
        );
        out.clear();
        clear(&mut out);
        assert!(out.is_empty());
    }
}
