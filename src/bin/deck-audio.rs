use open_streamdeck::audio::{Control, Operation};
use std::{env, process::ExitCode};

// HAL calls are made only by this short-lived helper, never by the HID run loop.
mod hal {
    use std::{
        ffi::{CStr, c_char, c_void},
        io,
        mem::size_of_val,
        ptr,
    };
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Address {
        selector: u32,
        scope: u32,
        element: u32,
    }
    pub fn at(selector: &[u8; 4], scope: &[u8; 4], element: u32) -> Address {
        Address {
            selector: u32::from_be_bytes(*selector),
            scope: u32::from_be_bytes(*scope),
            element,
        }
    }
    pub fn addr(selector: &[u8; 4], scope: &[u8; 4]) -> Address {
        at(selector, scope, 0)
    }
    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyDataSize(
            id: u32,
            a: &Address,
            q: u32,
            v: *const c_void,
            n: &mut u32,
        ) -> i32;
        fn AudioObjectGetPropertyData(
            id: u32,
            a: &Address,
            q: u32,
            v: *const c_void,
            n: &mut u32,
            data: *mut c_void,
        ) -> i32;
        fn AudioObjectSetPropertyData(
            id: u32,
            a: &Address,
            q: u32,
            v: *const c_void,
            n: u32,
            data: *const c_void,
        ) -> i32;
        fn AudioObjectIsPropertySettable(id: u32, a: &Address, yes: &mut u8) -> i32;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringGetCString(s: *const c_void, buf: *mut c_char, cap: isize, enc: u32) -> u8;
        fn CFRelease(obj: *const c_void);
    }
    fn ok(rc: i32) -> io::Result<()> {
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::other(format!("CoreAudio status {rc}")))
        }
    }
    pub fn devices() -> io::Result<Vec<u32>> {
        let a = addr(b"dev#", b"glob");
        let mut n = 0;
        ok(unsafe { AudioObjectGetPropertyDataSize(1, &a, 0, ptr::null(), &mut n) })?;
        let mut ids = vec![0u32; (n as usize).div_ceil(4)];
        ok(unsafe {
            AudioObjectGetPropertyData(1, &a, 0, ptr::null(), &mut n, ids.as_mut_ptr().cast())
        })?;
        ids.truncate(n as usize / 4);
        Ok(ids)
    }
    // Internal callers pair each selector with its HAL representation (CFStringRef, UInt32 or Float32).
    fn read<T>(id: u32, a: &Address, mut value: T) -> io::Result<T> {
        let bytes = size_of_val(&value) as u32;
        let mut n = bytes;
        ok(unsafe {
            AudioObjectGetPropertyData(id, a, 0, ptr::null(), &mut n, (&raw mut value).cast())
        })?;
        // A short write never holds a complete CFStringRef, so there is nothing to release.
        if n != bytes {
            return Err(io::Error::other("unexpected CoreAudio value size"));
        }
        Ok(value)
    }
    pub fn text(id: u32, selector: &[u8; 4]) -> Option<String> {
        let s = read(id, &addr(selector, b"glob"), ptr::null::<c_void>()).ok()?;
        if s.is_null() {
            return None;
        }
        let mut buf = [0i8; 4096];
        let converted = unsafe { CFStringGetCString(s, buf.as_mut_ptr(), 4096, 0x08000100) };
        unsafe { CFRelease(s) };
        (converted != 0).then(|| {
            unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        })
    }
    pub fn writable(id: u32, a: &Address) -> bool {
        let mut yes = 0;
        unsafe { AudioObjectIsPropertySettable(id, a, &mut yes) == 0 && yes != 0 }
    }
    fn write<T>(id: u32, a: &Address, v: T) -> io::Result<()> {
        ok(unsafe {
            AudioObjectSetPropertyData(
                id,
                a,
                0,
                ptr::null(),
                size_of_val(&v) as u32,
                (&raw const v).cast(),
            )
        })
    }
    // Sum mNumberChannels over an AudioBufferList: a u32 count, then 16-byte
    // AudioBuffers starting at offset 8. Malformed lists count as no channels.
    pub fn channel_total(list: &[u8]) -> u32 {
        let word = |at: usize| Some(u32::from_ne_bytes(list.get(at..at + 4)?.try_into().ok()?));
        let Some(count) = word(0).map(|n| n as usize) else {
            return 0;
        };
        if list.len() < 8 + 16 * count {
            return 0;
        }
        (0..count)
            .try_fold(0u32, |sum, i| sum.checked_add(word(8 + 16 * i)?))
            .unwrap_or(0)
    }
    fn channels(id: u32, scope: &[u8; 4]) -> u32 {
        let a = addr(b"slay", scope);
        let mut n = 0;
        if unsafe { AudioObjectGetPropertyDataSize(id, &a, 0, ptr::null(), &mut n) } != 0 {
            return 0;
        }
        let mut list = vec![0u64; (n as usize).div_ceil(8)];
        let rc = unsafe {
            AudioObjectGetPropertyData(id, &a, 0, ptr::null(), &mut n, list.as_mut_ptr().cast())
        };
        if rc != 0 {
            return 0;
        }
        let bytes: Vec<u8> = list.iter().flat_map(|w| w.to_ne_bytes()).collect();
        channel_total(&bytes[..(n as usize).min(bytes.len())])
    }
    // Prefer the master element; otherwise use every writable per-channel element.
    pub fn choose(
        selectors: &[&[u8; 4]],
        scope: &[u8; 4],
        channels: u32,
        mut writable: impl FnMut(&Address) -> bool,
    ) -> Vec<Address> {
        for selector in selectors {
            let master = addr(selector, scope);
            if writable(&master) {
                return vec![master];
            }
            let each: Vec<_> = (1..=channels)
                .map(|element| at(selector, scope, element))
                .filter(&mut writable)
                .collect();
            if !each.is_empty() {
                return each;
            }
        }
        Vec::new()
    }
    pub fn controls(id: u32, selectors: &[&[u8; 4]], scope: &[u8; 4]) -> Vec<Address> {
        choose(selectors, scope, channels(id, scope), |a| writable(id, a))
    }
    pub fn mute(id: u32, controls: &[Address], check: bool) -> io::Result<()> {
        let mut muted = true;
        for a in controls {
            muted &= read(id, a, 0u32)? != 0;
        }
        if !check {
            for a in controls {
                write(id, a, u32::from(!muted))?
            }
        }
        Ok(())
    }
    pub fn adjust(
        id: u32,
        scope: &[u8; 4],
        controls: &[Address],
        step: i8,
        check: bool,
    ) -> io::Result<()> {
        let mut volumes = Vec::with_capacity(controls.len());
        for a in controls {
            let current = read(id, a, 0f32)?;
            if !current.is_finite() {
                return Err(io::Error::other("invalid volume"));
            }
            volumes.push(current);
        }
        if !check {
            for (a, current) in controls.iter().zip(volumes) {
                write(id, a, (current + f32::from(step) / 100.).clamp(0., 1.))?;
            }
            if step > 0 {
                for mute in self::controls(id, &[b"mute"], scope) {
                    if read(id, &mute, 0u32)? != 0 {
                        write(id, &mute, 0u32)?
                    }
                }
            }
        }
        Ok(())
    }
}

fn unique(mut candidates: impl Iterator<Item = u32>) -> Result<u32, String> {
    let id = candidates
        .next()
        .ok_or("configured audio device unavailable")?;
    if candidates.next().is_some() {
        return Err("ambiguous audio device name; refusing to change volume".into());
    }
    Ok(id)
}
fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let check = args.first().is_some_and(|a| a == "--check");
    let c = Control::parse(&args[usize::from(check)..])
        .ok_or("expected [--check] input|output UID NAME mute|adjust [STEP]")?;
    let scope = if c.input { b"inpt" } else { b"outp" };
    let selectors: &[&[u8; 4]] = match c.operation {
        Operation::ToggleMute => &[b"mute"],
        Operation::Adjust(_) => &[b"vmvc", b"volm"],
    };
    let property = |id| hal::controls(id, selectors, scope);
    let ids = hal::devices().map_err(|e| e.to_string())?;
    let exact = ids
        .iter()
        .copied()
        .find(|&id| hal::text(id, b"uid ").as_deref() == Some(c.uid));
    let id = match exact {
        Some(id) => id,
        None => unique(ids.into_iter().filter(|&id| {
            hal::text(id, b"lnam").as_deref() == Some(c.name) && !property(id).is_empty()
        }))?,
    };
    let controls = property(id);
    if controls.is_empty() {
        return Err("device has no writable control in requested direction".into());
    }
    match c.operation {
        Operation::ToggleMute => hal::mute(id, &controls, check),
        Operation::Adjust(step) => hal::adjust(id, scope, &controls, step, check),
    }
    .map_err(|e| e.to_string())?;
    if check {
        println!(
            "Available: {} ({})",
            c.name,
            if exact.is_some() {
                "UID match"
            } else {
                "unique name and scope match"
            }
        )
    }
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("deck-audio: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_or_absent_names_never_choose_a_device() {
        assert!(unique([].into_iter()).is_err());
        assert!(unique([2, 3].into_iter()).is_err());
        assert_eq!(unique([4].into_iter()).unwrap(), 4);
    }

    #[test]
    fn master_control_wins_then_writable_channels_then_nothing() {
        use hal::{at, choose};
        let volume: &[&[u8; 4]] = &[b"vmvc", b"volm"];
        let pick = |allowed: &[hal::Address]| choose(volume, b"outp", 3, |a| allowed.contains(a));
        let master = at(b"volm", b"outp", 0);
        let (left, right) = (at(b"volm", b"outp", 1), at(b"volm", b"outp", 2));
        assert_eq!(pick(&[master, left]), [master]);
        assert_eq!(pick(&[left, right]), [left, right]);
        assert_eq!(
            pick(&[at(b"vmvc", b"outp", 0), left]),
            [at(b"vmvc", b"outp", 0)]
        );
        assert_eq!(pick(&[at(b"volm", b"outp", 4)]), []);
        assert_eq!(pick(&[at(b"volm", b"inpt", 1)]), []);
        assert_eq!(pick(&[]), []);
    }

    #[test]
    fn channel_total_reads_audio_buffer_lists_conservatively() {
        let mut list = vec![0u8; 8 + 32];
        list[..4].copy_from_slice(&2u32.to_ne_bytes());
        list[8..12].copy_from_slice(&2u32.to_ne_bytes());
        list[24..28].copy_from_slice(&6u32.to_ne_bytes());
        assert_eq!(hal::channel_total(&list), 8);
        assert_eq!(hal::channel_total(&list[..30]), 0);
        assert_eq!(hal::channel_total(&[]), 0);
        list[..4].copy_from_slice(&0u32.to_ne_bytes());
        assert_eq!(hal::channel_total(&list), 0);
    }
}
