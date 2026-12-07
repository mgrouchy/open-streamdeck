use open_streamdeck::layout::{LOG_KEYS_REFUSED, key_chord};
use std::{env, ffi::c_void, process::ExitCode, ptr};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *mut c_void);
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let Some((code, flags)) = args
        .split_first()
        .and_then(|(code, mods)| key_chord(code, mods))
    else {
        eprintln!("usage: deck-key KEYCODE [command|control|option|shift]...");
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
        for down in [true, false] {
            let event = CGEventCreateKeyboardEvent(ptr::null(), code, down);
            if event.is_null() {
                eprintln!("deck-key: could not create key event");
                return ExitCode::FAILURE;
            }
            CGEventSetFlags(event, flags);
            CGEventPost(0, event); // kCGHIDEventTap
            CFRelease(event);
        }
    }
    ExitCode::SUCCESS
}
