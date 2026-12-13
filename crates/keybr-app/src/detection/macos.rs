//! Read only the keyboard type on key downs delivered to our own application.
use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask};
use objc2_core_graphics::{CGEvent, CGEventField};
use std::{cell::Cell, ptr::NonNull, rc::Rc, sync::OnceLock};

// This hardware property is fixed for the life of a MacBook. Look it up on the
// scan worker once instead of hard-coding an Apple keyboard generation.
pub fn builtin_type() -> Option<i64> {
    static KIND: OnceLock<Option<i64>> = OnceLock::new();
    *KIND.get_or_init(|| {
        let output = std::process::Command::new("/usr/sbin/ioreg")
            .args(["-r", "-c", "AppleHIDKeyboardEventDriverV2", "-l", "-w0"])
            .output()
            .ok()?;
        let text = std::str::from_utf8(&output.stdout).ok()?;
        if !output.status.success() || !text.contains("\"Built-In\" = Yes") {
            return None;
        }
        let (_, tail) = text.split_once("\"HIDSubinterfaceID\"=")?;
        tail.split([',', '}'])
            .next()?
            .parse()
            .ok()
            .filter(|&v| v > 0)
    })
}

pub struct Monitor {
    token: Retained<AnyObject>,
    last_type: Rc<Cell<Option<i64>>>,
}

fn keyboard_type(event: &NSEvent) -> Option<i64> {
    let cg = event.CGEvent()?;
    let kind = CGEvent::integer_value_field(Some(&cg), CGEventField::KeyboardEventKeyboardType);
    (kind > 0).then_some(kind)
}

impl Monitor {
    pub fn install() -> Option<Self> {
        let _main = MainThreadMarker::new()?;
        let last_type = Rc::new(Cell::new(None));
        let slot = last_type.clone();
        let handler = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: AppKit lends the live event for the duration of the local handler.
            slot.set(keyboard_type(unsafe { event.as_ref() }));
            event.as_ptr()
        });
        // SAFETY: AppKit copies the block, runs it on the main thread and receives
        // the original event unchanged. No global monitor or input permissions.
        let token = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &handler)
        }?;
        Some(Self { token, last_type })
    }

    pub fn take(&self) -> Option<i64> {
        self.last_type.take()
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: this token belongs to our local monitor and is removed once.
        unsafe { NSEvent::removeMonitor(&self.token) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appkit_preserves_keyboard_source_type() {
        for kind in [40, 92, 40] {
            let cg = CGEvent::new_keyboard_event(None, 0, true).unwrap();
            CGEvent::set_integer_value_field(
                Some(&cg),
                CGEventField::KeyboardEventKeyboardType,
                kind,
            );
            let event = NSEvent::eventWithCGEvent(&cg).unwrap();
            assert_eq!(keyboard_type(&event), Some(kind));
        }
    }
}
