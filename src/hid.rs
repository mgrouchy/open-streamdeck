mod ffi;
mod music;

use crate::{
    profile::Active,
    protocol::{Buttons, image_reports},
};
use ffi::*;
use std::{collections::HashMap, ptr, slice};

struct Controller {
    profile: Option<Active>,
    devices: HashMap<Ref, Buttons>,
}

fn display(device: Ref, profile: &Active, changed: u16) -> bool {
    for i in 0..open_streamdeck::layout::KEYS {
        if changed & (1 << i) == 0 {
            continue;
        }
        for report in image_reports(i, profile.face(i)) {
            let rc = unsafe {
                IOHIDDeviceSetReport(device, 1, 2, report.as_ptr(), report.len() as isize)
            };
            if rc != 0 {
                eprintln!("key {} image: HID {rc:#x}; reconnect the deck", i + 1);
                return false;
            }
        }
    }
    true
}

impl Controller {
    fn repaint(&mut self, changed: u16) {
        if changed != 0
            && let Some(p) = &self.profile
        {
            self.devices
                .retain(|device, _| display(*device, p, changed));
        }
    }

    fn music_state(&mut self, playing: bool) {
        if let Some(profile) = &mut self.profile {
            let changed = profile.music_state(playing);
            self.repaint(changed);
        }
    }
}

// IOKit delivers all three callbacks on the run loop that owns Controller.
extern "C" fn connected(context: Ref, result: i32, _: Ref, device: Ref) {
    if result != 0 {
        eprintln!("could not connect: HID {result:#x}");
        return;
    }
    let ctl = unsafe { &mut *context.cast::<Controller>() };
    if ctl
        .profile
        .as_ref()
        .is_some_and(|p| !display(device, p, u16::MAX))
    {
        return;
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
    let mut redraw = false;
    buttons.update(unsafe { slice::from_raw_parts(data, len as usize) }, |i| {
        if redraw {
            return;
        } // Don't dispatch other edges in this report against a new layout.
        match &mut ctl.profile {
            Some(p) => match p.press(i) {
                Ok(changed) => redraw = changed,
                Err(e) => eprintln!("key {}: {e}", i + 1),
            },
            None => eprintln!("pressed {:02}", i + 1),
        }
    });
    if redraw && let Some(p) = &ctl.profile {
        ctl.repaint(p.changed);
    }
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

pub fn run(profile: Option<Active>) -> Result<(), String> {
    let exclusive = u32::from(profile.is_some());
    let mut ctl = Controller {
        profile,
        devices: HashMap::new(),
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
        let rc = IOHIDManagerOpen(manager, exclusive);
        if rc == 0 {
            // Like the HID callbacks, distributed notifications run on the main run loop.
            // Drop the observer before the controller context goes out of scope.
            let _music = if exclusive != 0 {
                music::Observer::register(context.cast(), c"com.apple.Music.playerInfo")
            } else {
                None
            };
            eprintln!("Waiting for MK.2; Ctrl-C to stop");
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
