use open_streamdeck::layout::{Binding, LOG_KEYS_REFUSED, MEDIA_KEYS, key_chord};
use std::{
    env,
    ffi::{c_char, c_void},
    process::ExitCode,
    ptr,
};

type Ref = *mut c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
    fn CGEventCreateKeyboardEvent(source: Ref, key: u16, down: bool) -> Ref;
    fn CGEventKeyboardSetUnicodeString(event: Ref, length: usize, text: *const u16);
    fn CGEventSetFlags(event: Ref, flags: u64);
    fn CGEventPost(tap: u32, event: Ref);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: Ref);
}

// AppKit is opened only for media keys, so chords and text don't pay its load time.
#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Ref;
    fn sel_registerName(name: *const c_char) -> Ref;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> Ref;
    fn objc_autoreleasePoolPop(pool: Ref);
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> Ref;
}

const RETURN: u16 = 36;
// CGEventKeyboardSetUnicodeString takes at most 20 UTF-16 units per event.
const CHUNK: usize = 20;

enum Input<'a> {
    Chord(u16, u64),
    Text(&'a [String]),
    Media(u32),
}

fn input(args: &[String]) -> Option<Input<'_>> {
    // The legacy form: KEYCODE [modifier]...
    if !args.first()?.starts_with("deck:") {
        let (code, mods) = args.split_first()?;
        let (code, flags) = key_chord(code, mods)?;
        return Some(Input::Chord(code, flags));
    }
    Some(match Binding::parse(args)? {
        Binding::Key { code, flags } => Input::Chord(code, flags),
        Binding::Text(lines) => Input::Text(lines),
        Binding::Media(name) => Input::Media(MEDIA_KEYS.iter().find(|(k, _)| *k == name)?.1),
        _ => return None,
    })
}

// One key down and up. `text` replaces what the key types; flags are set explicitly so a
// modifier the user is holding does not change the result.
unsafe fn tap(code: u16, flags: u64, text: &[u16]) -> Result<(), &'static str> {
    for down in [true, false] {
        unsafe {
            let event = CGEventCreateKeyboardEvent(ptr::null_mut(), code, down);
            if event.is_null() {
                return Err("could not create key event");
            }
            if !text.is_empty() {
                CGEventKeyboardSetUnicodeString(event, text.len(), text.as_ptr());
            }
            CGEventSetFlags(event, flags);
            CGEventPost(0, event); // kCGHIDEventTap
            CFRelease(event);
        }
    }
    Ok(())
}

fn type_text(lines: &[String]) -> Result<(), &'static str> {
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            unsafe { tap(RETURN, 0, &[])? };
        }
        let units: Vec<u16> = line.encode_utf16().collect();
        let mut start = 0;
        while start < units.len() {
            let mut end = (start + CHUNK).min(units.len());
            // Never split a surrogate pair across two events.
            if end < units.len() && (0xdc00..0xe000).contains(&units[end]) {
                end -= 1;
            }
            unsafe { tap(0, 0, &units[start..end])? };
            start = end;
        }
    }
    Ok(())
}

#[repr(C)]
struct Point {
    x: f64,
    y: f64,
}

// NX_SYSDEFINED media key events, as the keyboard's own media keys send them.
fn media(key: u32) -> Result<(), &'static str> {
    type Send = unsafe extern "C" fn(Ref, Ref) -> Ref;
    type Other = unsafe extern "C" fn(
        Ref,
        Ref,
        usize,
        Point,
        usize,
        f64,
        isize,
        Ref,
        i16,
        isize,
        isize,
    ) -> Ref;
    unsafe {
        if dlopen(
            c"/System/Library/Frameworks/AppKit.framework/AppKit".as_ptr(),
            1,
        )
        .is_null()
        {
            return Err("could not load AppKit");
        }
        let class = objc_getClass(c"NSEvent".as_ptr());
        if class.is_null() {
            return Err("could not find NSEvent");
        }
        let other: Other = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let send: Send = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let make = sel_registerName(
            c"otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:"
                .as_ptr(),
        );
        let to_cg = sel_registerName(c"CGEvent".as_ptr());
        let pool = objc_autoreleasePoolPush();
        let mut result = Ok(());
        for state in [0xa, 0xb] {
            let data1 = (key << 16 | state << 8) as isize;
            let event = other(
                class,
                make,
                14, // NSEventTypeSystemDefined
                Point { x: 0.0, y: 0.0 },
                (state << 8) as usize,
                0.0,
                0,
                ptr::null_mut(),
                8, // media key subtype
                data1,
                -1,
            );
            let cg = if event.is_null() {
                ptr::null_mut()
            } else {
                send(event, to_cg)
            };
            if cg.is_null() {
                result = Err("could not create media key event");
                break;
            }
            CGEventPost(0, cg);
        }
        objc_autoreleasePoolPop(pool);
        result
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let Some(input) = input(&args) else {
        eprintln!(
            "usage: deck-key KEYCODE [command|control|option|shift]... | deck-key ACTION-LINES..."
        );
        return ExitCode::FAILURE;
    };
    unsafe {
        if !CGPreflightPostEventAccess() {
            // Ask once; macOS names the responsible app (the controller or its terminal).
            CGRequestPostEventAccess();
            eprintln!(
                "deck-key: {LOG_KEYS_REFUSED}. Allow the controller in System Settings > Privacy & Security > Accessibility, then restart it."
            );
            return ExitCode::FAILURE;
        }
    }
    let result = match input {
        Input::Chord(code, flags) => unsafe { tap(code, flags, &[]) },
        Input::Text(lines) => type_text(lines),
        Input::Media(key) => media(key),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("deck-key: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn reads_the_legacy_form_and_whole_actions() {
        assert!(matches!(
            input(&args("124\ncontrol")),
            Some(Input::Chord(124, 0x4_0000))
        ));
        assert!(matches!(
            input(&args("deck:key\n124\ncontrol")),
            Some(Input::Chord(124, 0x4_0000))
        ));
        assert!(matches!(
            input(&args("deck:media\nmute")),
            Some(Input::Media(7))
        ));
        assert!(matches!(
            input(&args("deck:text\nhi\n\n")),
            Some(Input::Text(lines)) if lines == ["hi", ""]
        ));
        for bad in ["", "deck:page\n.", "deck:media\nstop", "/bin/echo\nhi", "x"] {
            assert!(input(&args(bad)).is_none(), "{bad}");
        }
    }
}
