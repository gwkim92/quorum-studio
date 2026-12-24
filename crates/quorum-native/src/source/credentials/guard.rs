//! A fault of the filter ends here. Whoever asks it holds the lock of a project
//! or loads the stored sessions: a panic would lock them all, and the app could
//! not start again. A text that nobody could check counts as one with a secret.
//! It is not shown, and no log repeats it.
use std::{
    cell::Cell,
    io::Write,
    panic::{self, AssertUnwindSafe},
    sync::Once,
    thread,
};

/// Stands for a text that nobody could check.
pub(crate) const UNCHECKED: &str = "비밀값이 있는지 확인하지 못해 내용을 숨겼습니다.";

/// A text that stops the filter, for the tests of those who ask it
#[cfg(test)]
pub(crate) const FAULT: &str = "\u{1}fault of the filter\u{1}";

thread_local!(static CHECKING: Cell<bool> = const { Cell::new(false) });

/// What this work finds out about a text, or else the `safe` answer.
pub(super) fn checked<T>(
    text: &str,
    work: impl FnOnce(&str) -> T,
    safe: impl FnOnce(&str) -> T,
) -> T {
    keep_quiet();
    let before = CHECKING.replace(true);
    // Nothing but the text goes in, so nothing is left half done.
    let done = panic::catch_unwind(AssertUnwindSafe(|| {
        #[cfg(test)]
        assert!(!text.contains(FAULT), "{text}");
        work(text)
    }));
    CHECKING.set(before);
    done.unwrap_or_else(|_| safe(text))
}

/// The sentence below as many empty lines as the text has above its last one.
/// Some leave out the first lines of what they get back.
pub(super) fn unchecked(text: &str) -> String {
    "\n".repeat(text.matches('\n').count()) + UNCHECKED
}

/// The message of a panic can repeat the text, so the log only gets its place.
fn keep_quiet() {
    static ONCE: Once = Once::new();
    // A thread that already fails cannot change what is said about it.
    if thread::panicking() {
        return;
    }
    ONCE.call_once(|| {
        let others = panic::take_hook();
        panic::set_hook(Box::new(move |fault| {
            if !CHECKING.try_with(Cell::get).unwrap_or_default() {
                return others(fault);
            }
            let place = fault.location().map(ToString::to_string);
            let place = place.unwrap_or_default();
            // Nobody may read this log any more, and that is no second fault.
            let _ = writeln!(
                std::io::stderr(),
                "quorum-native source: check for secrets failed at {place}, text hidden"
            );
        }));
    });
}

#[cfg(test)]
mod tests;
