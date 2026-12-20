//! Hears from macOS when this host sleeps and wakes (issue #8).

use crate::host_agent::log;
use std::ffi::c_void;
use std::ptr::null_mut;

/// `IOServiceInterestCallback`
type Callback = extern "C" fn(*mut c_void, u32, u32, *mut c_void);

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IORegisterForSystemPower(
        context: *mut c_void,
        port: *mut *mut c_void,
        callback: Callback,
        notifier: *mut u32,
    ) -> u32;
    fn IONotificationPortGetRunLoopSource(port: *mut c_void) -> *mut c_void;
    fn IOAllowPowerChange(root_port: u32, id: isize) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopAddSource(run_loop: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopRun();
}

// From IOKit/IOMessage.h.
const CAN_SLEEP: u32 = 0xe000_0270;
const WILL_SLEEP: u32 = 0xe000_0280;
const WILL_NOT_SLEEP: u32 = 0xe000_0290;
const HAS_POWERED_ON: u32 = 0xe000_0300;
const WILL_POWER_ON: u32 = 0xe000_0320;

struct Watch<'a> {
    root_port: u32,
    going_to_sleep: &'a dyn Fn(),
    awake: &'a dyn Fn(),
}

/// Calls `going_to_sleep` before each sleep, which waits until it returns or macOS's own limit
/// (30 s) is over, and `awake` once the Mac is fully on. A dark wake is not "on": Apple says that
/// macOS does not report it. Returns only if macOS cannot be heard.
pub fn watch(going_to_sleep: impl Fn(), awake: impl Fn()) -> String {
    let mut watch = Watch {
        root_port: 0,
        going_to_sleep: &going_to_sleep,
        awake: &awake,
    };
    let context: *mut Watch = &mut watch;
    let (mut port, mut notifier) = (null_mut(), 0);
    // SAFETY: `watch` lives until the run loop ends, and messages come only while it runs, on this
    // thread.
    unsafe {
        let root_port =
            IORegisterForSystemPower(context.cast(), &mut port, on_message, &mut notifier);
        if root_port == 0 {
            return "cannot hear from macOS when this host sleeps".into();
        }
        (*context).root_port = root_port;
        let source = IONotificationPortGetRunLoopSource(port);
        CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopDefaultMode);
        CFRunLoopRun();
    }
    "the connection to macOS's power messages ended".into()
}

extern "C" fn on_message(context: *mut c_void, _: u32, message: u32, id: *mut c_void) {
    // SAFETY: `watch` passed this pointer, and only reads it once the run loop runs.
    let watch = unsafe { &*context.cast::<Watch>() };
    if handle(message, watch.going_to_sleep, watch.awake) {
        // SAFETY: a plain call with the message's own number.
        let result = unsafe { IOAllowPowerChange(watch.root_port, id as isize) };
        if result != 0 {
            log(format!("macOS did not take the answer: {result:#x}"));
        }
    }
}

/// True = macOS waits for an answer. The answer is always "go on": the agent never prevents a sleep.
fn handle(message: u32, going_to_sleep: &dyn Fn(), awake: &dyn Fn()) -> bool {
    let name = match message {
        CAN_SLEEP => "can sleep",
        WILL_SLEEP => "will sleep",
        WILL_NOT_SLEEP => "will not sleep",
        WILL_POWER_ON => "will power on",
        HAS_POWERED_ON => "has powered on",
        _ => "other",
    };
    log(format!("macOS: {name} ({message:#x})"));
    match message {
        WILL_SLEEP => going_to_sleep(),
        HAS_POWERED_ON => awake(),
        _ => {}
    }
    matches!(message, CAN_SLEEP | WILL_SLEEP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn only_a_real_sleep_sends_the_notice_and_only_fully_on_ends_it() {
        let calls = RefCell::new(Vec::new());
        let answered = [
            CAN_SLEEP,
            WILL_NOT_SLEEP,
            CAN_SLEEP,
            WILL_SLEEP,
            WILL_POWER_ON,
            HAS_POWERED_ON,
        ]
        .map(|message| {
            handle(message, &|| calls.borrow_mut().push("notice"), &|| {
                calls.borrow_mut().push("awake")
            })
        });
        assert_eq!(answered, [true, false, true, true, false, false]);
        assert_eq!(*calls.borrow(), ["notice", "awake"]);
    }
}
