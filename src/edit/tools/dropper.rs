//! Picks a colour from anywhere on the screen, with the loupe of macOS. Linux and Windows have none that AB+ uses.

use std::ffi::{c_int, c_void};
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::Waker;

pub const WORKS: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn ab_pick_colour(done: extern "C" fn(*mut c_void, c_int), context: *mut c_void);
}

type Asker = (Sender<Option<u32>>, Waker);

extern "C" fn done(context: *mut c_void, rgb: c_int) {
    // SAFETY: it is the box made below, and the loupe answers once.
    let (send, waker) = *unsafe { Box::from_raw(context.cast::<Asker>()) };
    // Nobody waits for it when the editor was closed.
    let _ = send.send(u32::try_from(rgb).ok());
    waker();
}

/// Shows the loupe. What is picked comes later, or `None`.
pub fn pick(waker: Waker) -> Receiver<Option<u32>> {
    let (send, receive) = channel();
    let context = Box::into_raw(Box::new((send, waker) as Asker)).cast();
    #[cfg(target_os = "macos")]
    // SAFETY: AppKit's thread is the one that handles presses.
    unsafe {
        ab_pick_colour(done, context);
    }
    #[cfg(not(target_os = "macos"))]
    done(context, -1);
    receive
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn an_answer_reaches_the_editor() {
        for (rgb, expected) in [(0xc8102e, Some(0xc8102e_u32)), (-1, None)] {
            let (send, receive) = channel();
            let waker: Waker = Arc::new(|| {});
            done(Box::into_raw(Box::new((send, waker) as Asker)).cast(), rgb);
            assert_eq!(receive.try_recv(), Ok(expected));
        }
    }
}
