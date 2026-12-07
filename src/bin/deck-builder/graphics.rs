use super::{preview::Preview, theme::at};
use std::{
    cell::Cell,
    env,
    fmt::Write as _,
    hash::{BuildHasher, Hash, Hasher, RandomState},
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

// Pixels per panel pixel worth rendering: half blocks cannot show more than 1x.
pub fn scale(bitmap: usize) -> usize {
    if enabled() { bitmap } else { 1 }
}

// Image numbers: grid keys 0..15, the zoomed key 15, picker keys 16..31.
pub const ZOOM: usize = 15;
pub const MINI: usize = 16;
const IMAGES: usize = 32;

// The editor draws and restores the terminal on one thread. A random image ID
// prefix avoids clashing with unrelated graphics clients' counters.
thread_local! {
    static PLACED: Cell<u32> = const { Cell::new(0) };
    // Fingerprint of the bitmap the terminal holds for each image, 0 for none.
    static SENT: Cell<[u64; IMAGES]> = const { Cell::new([0; IMAGES]) };
}
fn image_id(n: usize) -> u32 {
    static PREFIX: OnceLock<u32> = OnceLock::new();
    *PREFIX.get_or_init(|| RandomState::new().hash_one(std::process::id()) as u32 & !63)
        | (n as u32 + 1)
}

// Removes placements but keeps transmitted data, so the next frame can reuse it.
pub fn clear(out: &mut String) {
    let placed = PLACED.replace(0);
    for n in 0..IMAGES {
        if placed & (1 << n) != 0 {
            write!(out, "\x1b_Ga=d,d=i,i={},q=2\x1b\\", image_id(n)).unwrap();
        }
    }
}

// The next placements transmit their pixels again.
pub fn forget() {
    SENT.set([0; IMAGES]);
}

// Frees every transmitted image, for exit and handoff.
pub fn release(out: &mut String) {
    PLACED.set(0);
    let sent = SENT.replace([0; IMAGES]);
    for (n, fingerprint) in sent.into_iter().enumerate() {
        if fingerprint != 0 {
            write!(out, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", image_id(n)).unwrap();
        }
    }
}

fn fingerprint(image: &Preview) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    image.side().hash(&mut h);
    image.pixels().hash(&mut h);
    h.finish() | 1
}

/// Place the entire upright image at the cursor, without moving the cursor.
/// The caller supplies an image number below 32 and nonzero terminal-cell extents.
pub fn place(out: &mut String, image: &Preview, n: usize, cols: usize, rows: usize) {
    if enabled() && n < IMAGES && cols > 0 && rows > 0 {
        place_kitty(out, image, n, cols, rows);
    }
}

fn place_kitty(out: &mut String, image: &Preview, n: usize, cols: usize, rows: usize) {
    PLACED.set(PLACED.get() | (1 << n));
    let id = image_id(n);
    let fingerprint = fingerprint(image);
    let mut sent = SENT.get();
    if sent[n] == fingerprint {
        write!(out, "\x1b_Ga=p,i={id},c={cols},r={rows},C=1,q=2\x1b\\").unwrap();
        return;
    }
    sent[n] = fingerprint;
    SENT.set(sent);
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    // Each RGB triplet is one base64 quartet; Kitty limits payloads to 4096 bytes.
    let chunks = image.pixels().chunks(1024);
    let count = chunks.len();
    let side = image.side();
    for (i, chunk) in chunks.enumerate() {
        out.push_str("\x1b_G");
        if i == 0 {
            write!(
                out,
                "a=T,f=24,s={side},v={side},i={id},c={cols},r={rows},C=1,"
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

// An image `side` columns wide at column x, row y: a bitmap when the terminal shows
// them, half blocks otherwise.
pub fn draw_image(f: &mut String, img: &Preview, n: usize, x: usize, y: usize, side: usize) {
    if enabled() {
        at(f, y, x);
        place(f, img, n, side, side / 2)
    } else {
        for dy in (0..side).step_by(2) {
            at(f, y + dy / 2, x);
            for dx in 0..side {
                let [r, g, b] = img.sample(dx, dy, side);
                let [r2, g2, b2] = img.sample(dx, dy + 1, side);
                write!(f, "\x1b[38;2;{r};{g};{b};48;2;{r2};{g2};{b2}m▀").unwrap()
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use open_streamdeck::layout::SIDE;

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
    fn placement_and_clear_are_quiet_cursor_stable_and_numbered() {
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
                "\x1b_Ga=d,d=i,i={},q=2\x1b\\\x1b_Ga=d,d=i,i={},q=2\x1b\\",
                image_id(0),
                image_id(14)
            )
        );
        out.clear();
        clear(&mut out);
        assert!(out.is_empty());

        // Unchanged bitmaps are placed again by id; a changed one is retransmitted.
        place_kitty(&mut out, &img, 14, 9, 4);
        assert_eq!(
            out,
            format!("\x1b_Ga=p,i={},c=9,r=4,C=1,q=2\x1b\\", image_id(14))
        );
        out.clear();
        let big = Preview::paint(SIDE * 3, |_, _| [9; 3]);
        place_kitty(&mut out, &big, 14, 9, 4);
        assert!(out.starts_with(&format!("\x1b_Ga=T,f=24,s=216,v=216,i={},", image_id(14))));
        out.clear();
        release(&mut out);
        assert_eq!(
            out,
            format!(
                "\x1b_Ga=d,d=I,i={},q=2\x1b\\\x1b_Ga=d,d=I,i={},q=2\x1b\\",
                image_id(0),
                image_id(14)
            )
        );
        out.clear();
        place_kitty(&mut out, &big, 14, 9, 4);
        assert!(out.contains("a=T,"));
    }
}
