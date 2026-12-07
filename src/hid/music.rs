use super::{Controller, ffi::*};
use std::{ffi::CStr, ptr};

const UTF8: u32 = 0x08000100;
const DELIVER_IMMEDIATELY: isize = 4;

pub(super) struct Observer {
    controller: *mut Controller,
    center: Ref,
    name: Ref,
    state_key: Ref,
}

impl Observer {
    // The controller and observer must outlive every callback on the main run loop.
    pub(super) unsafe fn register(
        controller: *mut Controller,
        notification: &CStr,
    ) -> Option<Box<Self>> {
        unsafe {
            let center = CFNotificationCenterGetDistributedCenter();
            if center.is_null() {
                return None;
            }
            let name = CFStringCreateWithCString(ptr::null_mut(), notification.as_ptr(), UTF8);
            if name.is_null() {
                return None;
            }
            let state_key =
                CFStringCreateWithCString(ptr::null_mut(), c"Player State".as_ptr(), UTF8);
            if state_key.is_null() {
                CFRelease(name);
                return None;
            }
            let mut observer = Box::new(Self {
                controller,
                center,
                name,
                state_key,
            });
            CFNotificationCenterAddObserver(
                center,
                (&raw mut *observer).cast(),
                received,
                name,
                ptr::null_mut(),
                DELIVER_IMMEDIATELY,
            );
            Some(observer)
        }
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        unsafe {
            CFNotificationCenterRemoveObserver(
                self.center,
                (&raw mut *self).cast(),
                self.name,
                ptr::null_mut(),
            );
            CFRelease(self.state_key);
            CFRelease(self.name);
        }
    }
}

extern "C" fn received(_: Ref, context: Ref, _: Ref, _: Ref, info: Ref) {
    if info.is_null() {
        return;
    }
    unsafe {
        let observer = &*context.cast::<Observer>();
        let value = CFDictionaryGetValue(info, observer.state_key);
        if value.is_null() || CFGetTypeID(value) != CFStringGetTypeID() {
            return;
        }
        let mut buf = [0; 16];
        if CFStringGetCString(value, buf.as_mut_ptr(), buf.len() as isize, UTF8) == 0 {
            return;
        }
        let playing = match CStr::from_ptr(buf.as_ptr()).to_bytes() {
            b"Playing" => true,
            b"Paused" | b"Stopped" => false,
            _ => return,
        };
        (*observer.controller).music_state(playing);
    }
}
