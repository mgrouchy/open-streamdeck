use std::ffi::{c_char, c_void};

// Opaque Apple objects. Ownership and callbacks stay in the HID module.
pub(super) type Ref = *mut c_void;
type DeviceCallback = extern "C" fn(Ref, i32, Ref, Ref);
type ReportCallback = extern "C" fn(Ref, i32, Ref, u32, u32, *mut u8, isize);

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub(super) static kCFRunLoopDefaultMode: Ref;
    pub(super) static kCFTypeDictionaryKeyCallBacks: u8;
    pub(super) static kCFTypeDictionaryValueCallBacks: u8;
    pub(super) fn CFDictionaryCreateMutable(
        allocator: Ref,
        capacity: isize,
        keys: *const u8,
        values: *const u8,
    ) -> Ref;
    pub(super) fn CFDictionarySetValue(dictionary: Ref, key: Ref, value: Ref);
    pub(super) fn CFStringCreateWithCString(
        allocator: Ref,
        text: *const c_char,
        encoding: u32,
    ) -> Ref;
    pub(super) fn CFNumberCreate(allocator: Ref, kind: isize, value: *const i32) -> Ref;
    pub(super) fn CFNotificationCenterGetDistributedCenter() -> Ref;
    pub(super) fn CFNotificationCenterAddObserver(
        center: Ref,
        observer: Ref,
        callback: extern "C" fn(Ref, Ref, Ref, Ref, Ref),
        name: Ref,
        object: Ref,
        behavior: isize,
    );
    pub(super) fn CFNotificationCenterRemoveObserver(
        center: Ref,
        observer: Ref,
        name: Ref,
        object: Ref,
    );
    pub(super) fn CFDictionaryGetValue(dictionary: Ref, key: Ref) -> Ref;
    pub(super) fn CFGetTypeID(object: Ref) -> usize;
    pub(super) fn CFStringGetTypeID() -> usize;
    pub(super) fn CFStringGetCString(
        string: Ref,
        buf: *mut c_char,
        size: isize,
        encoding: u32,
    ) -> u8;
    pub(super) fn CFSetGetCount(set: Ref) -> isize;
    pub(super) fn CFRunLoopGetCurrent() -> Ref;
    pub(super) fn CFRunLoopRun();
    pub(super) fn CFRelease(object: Ref);
}

// libSystem. The main dispatch queue drains on the main run loop.
unsafe extern "C" {
    pub(super) static _dispatch_main_q: u8;
    pub(super) static _dispatch_source_type_signal: u8;
    pub(super) static _dispatch_source_type_read: u8;
    pub(super) fn dispatch_source_set_cancel_handler_f(source: Ref, handler: extern "C" fn(Ref));
    pub(super) fn dispatch_source_cancel(source: Ref);
    pub(super) fn dispatch_release(object: Ref);
    pub(super) fn dispatch_source_create(
        kind: *const u8,
        handle: usize,
        mask: usize,
        queue: *const u8,
    ) -> Ref;
    pub(super) fn dispatch_set_context(object: Ref, context: Ref);
    pub(super) fn dispatch_source_set_event_handler_f(source: Ref, handler: extern "C" fn(Ref));
    pub(super) fn dispatch_resume(object: Ref);
    pub(super) fn signal(signal: i32, handler: usize) -> usize;
    pub(super) fn kill(pid: i32, signal: i32) -> i32;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    pub(super) fn IOHIDManagerCreate(allocator: Ref, options: u32) -> Ref;
    pub(super) fn IOHIDManagerSetDeviceMatching(manager: Ref, filter: Ref);
    pub(super) fn IOHIDManagerCopyDevices(manager: Ref) -> Ref;
    pub(super) fn IOHIDManagerRegisterDeviceMatchingCallback(
        manager: Ref,
        callback: DeviceCallback,
        context: Ref,
    );
    pub(super) fn IOHIDManagerRegisterDeviceRemovalCallback(
        manager: Ref,
        callback: DeviceCallback,
        context: Ref,
    );
    pub(super) fn IOHIDManagerRegisterInputReportCallback(
        manager: Ref,
        callback: ReportCallback,
        context: Ref,
    );
    pub(super) fn IOHIDManagerScheduleWithRunLoop(manager: Ref, run_loop: Ref, mode: Ref);
    pub(super) fn IOHIDManagerUnscheduleFromRunLoop(manager: Ref, run_loop: Ref, mode: Ref);
    pub(super) fn IOHIDManagerOpen(manager: Ref, options: u32) -> i32;
    pub(super) fn IOHIDManagerClose(manager: Ref, options: u32) -> i32;
    pub(super) fn IOHIDDeviceSetReportWithCallback(
        device: Ref,
        kind: u32,
        id: isize,
        data: *const u8,
        length: isize,
        timeout: f64,
        callback: ReportCallback,
        context: Ref,
    ) -> i32;
    pub(super) fn IOHIDDeviceSetReport(
        device: Ref,
        kind: u32,
        id: isize,
        data: *const u8,
        length: isize,
    ) -> i32;
}
