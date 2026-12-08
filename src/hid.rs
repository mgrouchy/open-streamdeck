mod ffi;
mod music;

use crate::{
    profile::Active,
    protocol::{Buttons, Lines, image_reports},
};
use ffi::*;
use open_streamdeck::layout::{KEYS, LOG_STARTED};
use std::{
    collections::HashMap, fs::File, io::Read, os::fd::AsRawFd, process::ChildStdout, ptr, slice,
};

struct Controller {
    profile: Option<Active>,
    devices: HashMap<Ref, Buttons>,
    // An image write failed, so some deck shows old faces. A deck stays usable after a
    // failed write and only unplugging removes it, so the next repaint of any kind
    // redraws every key on every deck.
    stale: bool,
    // The launchd log, trimmed after the events that start actions or plugins.
    log: Option<File>,
}

fn display(device: Ref, profile: &Active, changed: u16) -> bool {
    for i in 0..KEYS {
        if changed & (1 << i) == 0 {
            continue;
        }
        for report in image_reports(i, profile.face(i)) {
            let rc = unsafe {
                IOHIDDeviceSetReport(device, 1, 2, report.as_ptr(), report.len() as isize)
            };
            if rc != 0 {
                eprintln!(
                    "key {} image: HID {rc:#x}; retrying at the next repaint",
                    i + 1
                );
                return false;
            }
        }
    }
    true
}

// MK.2 feature report 3, command 8: backlight percent. Asynchronous with a timeout, so a
// deck that never answers costs a log line, not a stalled run loop. The report lives
// until its callback.
fn light(device: Ref, percent: u8) {
    let mut report = Box::new([0u8; 32]);
    report[..3].copy_from_slice(&[3, 8, percent]);
    let report = Box::into_raw(report);
    unsafe {
        let rc = IOHIDDeviceSetReportWithCallback(
            device,
            2, // kIOHIDReportTypeFeature
            3,
            report.cast(),
            32,
            2.0,
            lit,
            report.cast(),
        );
        if rc != 0 {
            drop(Box::from_raw(report));
            eprintln!("brightness: HID {rc:#x}");
        }
    }
}

extern "C" fn lit(context: Ref, result: i32, _: Ref, _: u32, _: u32, _: *mut u8, _: isize) {
    drop(unsafe { Box::from_raw(context.cast::<[u8; 32]>()) });
    if result != 0 {
        eprintln!("brightness: HID {result:#x}");
    }
}

impl Controller {
    fn repaint(&mut self, changed: u16) {
        let changed = if self.stale { u16::MAX } else { changed };
        if changed != 0
            && let Some(p) = &self.profile
        {
            // Every deck is painted, so this must not stop at the first failure.
            self.stale = false;
            for device in self.devices.keys() {
                self.stale |= !display(*device, p, changed);
            }
        }
    }

    fn relight(&mut self) {
        if let Some(level) = self.profile.as_mut().and_then(Active::take_light) {
            for device in self.devices.keys() {
                light(*device, level);
            }
        }
    }

    fn trim_log(&self) {
        self.log.iter().for_each(crate::daemon::trim);
    }

    fn music_state(&mut self, playing: bool) {
        if let Some(profile) = &mut self.profile {
            let changed = profile.music_state(playing);
            self.repaint(changed);
        }
    }
}

// One plugin's stdout, read on the main run loop only when it has data.
struct Feed {
    controller: *mut Controller,
    slot: usize,
    generation: u32,
    output: ChildStdout,
    lines: Lines,
    source: Ref,
}

extern "C" fn plugin_output(context: Ref) {
    let feed = unsafe { &mut *context.cast::<Feed>() };
    let mut chunk = [0; 1024];
    let count = feed.output.read(&mut chunk).unwrap_or(0);
    if count == 0 {
        return unsafe { dispatch_source_cancel(feed.source) };
    }
    let ctl = unsafe { &mut *feed.controller };
    if let Some(line) = feed.lines.push(&chunk[..count])
        && let Some(profile) = &mut ctl.profile
    {
        let changed = profile.plugin_line(feed.slot, feed.generation, &line);
        ctl.repaint(changed);
    }
}

extern "C" fn plugin_closed(context: Ref) {
    let feed = unsafe { Box::from_raw(context.cast::<Feed>()) };
    unsafe { dispatch_release(feed.source) };
}

impl Controller {
    // Watch the stdout of plugins started since the last call. Costs nothing without plugins.
    fn attach(&mut self) {
        let controller = &raw mut *self;
        let Some(profile) = &mut self.profile else {
            return;
        };
        for (slot, generation, output) in profile.take_outputs() {
            unsafe {
                let source = dispatch_source_create(
                    &raw const _dispatch_source_type_read,
                    output.as_raw_fd() as usize,
                    0,
                    &raw const _dispatch_main_q,
                );
                if source.is_null() {
                    continue;
                }
                let feed = Box::into_raw(Box::new(Feed {
                    controller,
                    slot,
                    generation,
                    output,
                    lines: Lines::default(),
                    source,
                }));
                dispatch_set_context(source, feed.cast());
                dispatch_source_set_event_handler_f(source, plugin_output);
                dispatch_source_set_cancel_handler_f(source, plugin_closed);
                dispatch_resume(source);
            }
        }
    }
}

extern "C" fn reload(context: Ref) {
    let ctl = unsafe { &mut *context.cast::<Controller>() };
    if let Some(profile) = &mut ctl.profile {
        match profile.reload() {
            Ok(changed) => {
                ctl.repaint(changed);
                ctl.attach();
                ctl.trim_log();
                eprintln!("Reloaded the active page");
            }
            Err(e) => eprintln!("reload failed, keeping the page as it was: {e}"),
        }
    }
}

extern "C" fn observed(_: i32) {}

// Stop a live plugin together with anything it started in its process group.
pub fn kill_group(leader: u32) {
    if let Ok(leader) = i32::try_from(leader)
        && leader > 1
    {
        unsafe { kill(-leader, 9) };
    }
}

// SIGHUP re-reads the active page on the main run loop; nothing watches the files.
fn reload_on_hangup(context: Ref) {
    const SIGHUP: usize = 1;
    unsafe {
        let source = dispatch_source_create(
            &raw const _dispatch_source_type_signal,
            SIGHUP,
            0,
            &raw const _dispatch_main_q,
        );
        if source.is_null() {
            return;
        }
        dispatch_set_context(source, context);
        dispatch_source_set_event_handler_f(source, reload);
        dispatch_resume(source);
        // A handler, unlike SIG_IGN, is not inherited by the actions and plugins we
        // start; the source still observes the signal.
        signal(SIGHUP as i32, observed as *const () as usize);
    }
}

// IOKit delivers all three callbacks on the run loop that owns Controller.
extern "C" fn connected(context: Ref, result: i32, _: Ref, device: Ref) {
    if result != 0 {
        eprintln!("could not connect: HID {result:#x}");
        return;
    }
    let ctl = unsafe { &mut *context.cast::<Controller>() };
    // Only the new deck is painted, so a failure here cannot clear another deck's staleness.
    ctl.stale |= ctl
        .profile
        .as_ref()
        .is_some_and(|p| !display(device, p, u16::MAX));
    if let Some(p) = &ctl.profile {
        light(device, p.light());
    }
    ctl.devices.insert(device, Buttons::default());
    eprintln!("Stream Deck MK.2 connected");
}

extern "C" fn disconnected(context: Ref, _: i32, _: Ref, device: Ref) {
    let ctl = unsafe { &mut *context.cast::<Controller>() };
    ctl.devices.remove(&device);
    eprintln!("Stream Deck MK.2 disconnected");
}

extern "C" fn input(
    context: Ref,
    result: i32,
    device: Ref,
    kind: u32,
    id: u32,
    data: *mut u8,
    len: isize,
) {
    if result != 0 || kind != 0 || id != 1 || len <= 0 || data.is_null() {
        return;
    }
    let ctl = unsafe { &mut *context.cast::<Controller>() };
    let Some(buttons) = ctl.devices.get_mut(&device) else {
        return;
    };
    // IOKit owns this report and guarantees its validity only during this callback.
    let mut changed = None;
    buttons.update(unsafe { slice::from_raw_parts(data, len as usize) }, |i| {
        // Don't dispatch other edges in this report against a new layout.
        if changed.is_some() {
            return;
        }
        match &mut ctl.profile {
            Some(p) => match p.press(i) {
                Ok(layout) => changed = layout,
                Err(e) => eprintln!("key {}: {e}", i + 1),
            },
            None => eprintln!("pressed {:02}", i + 1),
        }
    });
    ctl.repaint(changed.unwrap_or(0));
    ctl.relight();
    ctl.attach();
    ctl.trim_log();
}

fn match_mk2(manager: Ref) {
    // The CFType dictionary retains its entries; the manager retains the filter.
    unsafe {
        let filter = CFDictionaryCreateMutable(
            ptr::null_mut(),
            2,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        for (name, id) in [(c"VendorID", 0x0fd9), (c"ProductID", 0x0080)] {
            let key = CFStringCreateWithCString(ptr::null_mut(), name.as_ptr(), 0x08000100); // UTF-8
            let number = CFNumberCreate(ptr::null_mut(), 3, &id); // kCFNumberSInt32Type
            CFDictionarySetValue(filter, key, number);
            CFRelease(number);
            CFRelease(key);
        }
        IOHIDManagerSetDeviceMatching(manager, filter);
        CFRelease(filter);
    }
}

// Count attached decks without opening them, so it works while another program owns one.
pub fn present() -> usize {
    unsafe {
        let manager = IOHIDManagerCreate(ptr::null_mut(), 0);
        if manager.is_null() {
            return 0;
        }
        match_mk2(manager);
        let devices = IOHIDManagerCopyDevices(manager);
        let count = if devices.is_null() {
            0
        } else {
            let count = CFSetGetCount(devices);
            CFRelease(devices);
            count
        };
        CFRelease(manager);
        count as usize
    }
}

pub fn run(profile: Option<Active>, log: Option<File>) -> Result<(), String> {
    // A controller with a profile seizes the deck; listen only watches it.
    let managed = profile.is_some();
    let mut ctl = Controller {
        profile,
        devices: HashMap::new(),
        stale: false,
        log,
    };
    let context = (&raw mut ctl).cast();
    // Context outlives the manager. No callbacks are scheduled on other threads.
    unsafe {
        let manager = IOHIDManagerCreate(ptr::null_mut(), 0);
        if manager.is_null() {
            return Err("could not create HID manager".into());
        }
        match_mk2(manager);
        IOHIDManagerRegisterDeviceMatchingCallback(manager, connected, context);
        IOHIDManagerRegisterDeviceRemovalCallback(manager, disconnected, context);
        IOHIDManagerRegisterInputReportCallback(manager, input, context);
        let run_loop = CFRunLoopGetCurrent();
        IOHIDManagerScheduleWithRunLoop(manager, run_loop, kCFRunLoopDefaultMode);
        let rc = IOHIDManagerOpen(manager, u32::from(managed)); // kIOHIDOptionsTypeSeizeDevice
        if rc == 0 {
            // Like the HID callbacks, distributed notifications run on the main run loop.
            // Drop the observer before the controller context goes out of scope.
            let _music = if managed {
                music::Observer::register(context.cast(), c"com.apple.Music.playerInfo")
            } else {
                None
            };
            if managed {
                // In a terminal, a hangup means the window closed: stop and free the deck.
                if !std::io::IsTerminal::is_terminal(&std::io::stderr()) {
                    reload_on_hangup(context);
                }
                (*context.cast::<Controller>()).attach();
            }
            eprintln!("{LOG_STARTED}; Ctrl-C to stop");
            CFRunLoopRun();
        }
        IOHIDManagerUnscheduleFromRunLoop(manager, run_loop, kCFRunLoopDefaultMode);
        IOHIDManagerClose(manager, 0);
        CFRelease(manager);
        if rc != 0 {
            return Err(format!(
                "HID open: {rc:#x}; check device permissions and quit competing controllers"
            ));
        }
    }
    Ok(())
}
