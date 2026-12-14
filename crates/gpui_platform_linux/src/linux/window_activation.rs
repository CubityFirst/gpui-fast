//! ShareX patch (ShareX-Rust #1427): bring a window forward with an xdg-activation token that another process made.
//!
//! GPUI's `activate_window` on Wayland asks the compositor for a token with the serial of the last input event this
//! process saw. A program that has none (a second copy of an app, told to show its window by a program the user just
//! used) gets that request refused by compositors such as sway, and its window stays behind. The program that started
//! the second copy has the user's input: the compositor, or the launcher, hands it a token in `XDG_ACTIVATION_TOKEN`,
//! and the second copy can pass that token on to the running one. An app that has such a token calls [`activate`],
//! which sends `xdg_activation_v1.activate(token, surface)`, as GPUI does for its own startup token.
//!
//! - Wayland: the request is made when the compositor has `xdg_activation_v1`.
//! - X11: nothing happens. The window manager decides from the X server's own timestamps.
//!
//! The token comes from another process, so the hook takes only a plausible one: not empty, at most
//! [`MAX_TOKEN_LEN`] bytes, printable ASCII. It never logs the token.

use std::{cell::RefCell, rc::Rc};

use crate::linux::external_drop::DropWindow;

/// The longest token the hook passes on, in bytes. Compositors make tokens of a few dozen characters.
pub const MAX_TOKEN_LEN: usize = 512;

/// Whether `token` can be an xdg-activation token: not empty, at most [`MAX_TOKEN_LEN`] bytes, printable ASCII
/// (`0x21` to `0x7e`, no space).
pub fn is_plausible_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= MAX_TOKEN_LEN && token.bytes().all(|b| b.is_ascii_graphic())
}

type Activator = Rc<dyn Fn(DropWindow, &str) -> bool>;

thread_local! {
    static ACTIVATOR: RefCell<Option<Activator>> = const { RefCell::new(None) };
}

/// Set by the Wayland client when it connects. The X11 client sets none.
#[cfg_attr(not(feature = "wayland"), allow(dead_code))]
pub(crate) fn register(activator: impl Fn(DropWindow, &str) -> bool + 'static) {
    ACTIVATOR.set(Some(Rc::new(activator)));
}

/// Asks the compositor to bring `window` forward with `token`. Call it on the main thread. Returns false, and does
/// nothing, when the token is not plausible, on X11, when the compositor has no `xdg_activation_v1`, or when the
/// window isn't one of the platform's. True means the request was sent; the compositor may still refuse it, as it
/// may refuse a token it did not make.
pub fn activate(window: DropWindow, token: &str) -> bool {
    if !is_plausible_token(token) {
        return false;
    }
    let activator = ACTIVATOR.with_borrow(|a| a.clone());
    activator.is_some_and(|activate| activate(window, token))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn plausible_tokens_are_short_printable_ascii() {
        assert!(is_plausible_token("a1b2c3-d4_e5"));
        assert!(is_plausible_token(&"x".repeat(MAX_TOKEN_LEN)));
        assert!(!is_plausible_token(""));
        assert!(!is_plausible_token(&"x".repeat(MAX_TOKEN_LEN + 1)));
        assert!(!is_plausible_token("with space"));
        assert!(!is_plausible_token("tab\there"));
        assert!(!is_plausible_token("line\nbreak"));
        assert!(!is_plausible_token("nul\0byte"));
        assert!(!is_plausible_token("caf\u{e9}"));
        assert!(!is_plausible_token("\u{7f}"));
    }

    #[test]
    fn only_plausible_tokens_reach_the_activator() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let window = DropWindow::Wayland(7);
        // No activator (X11, or no client yet): nothing happens.
        ACTIVATOR.set(None);
        assert!(!activate(window, "token"));

        let s = seen.clone();
        register(move |w, t| {
            s.borrow_mut().push((w, t.to_string()));
            true
        });
        assert!(activate(window, "token"));
        assert!(!activate(window, ""));
        assert!(!activate(window, "bad token"));
        assert!(!activate(window, &"x".repeat(MAX_TOKEN_LEN + 1)));
        assert_eq!(seen.borrow().as_slice(), [(window, "token".to_string())]);

        // The activator's own answer is passed on.
        let refused = Rc::new(Cell::new(0));
        let r = refused.clone();
        register(move |_, _| {
            r.set(r.get() + 1);
            false
        });
        assert!(!activate(window, "token"));
        assert_eq!(refused.get(), 1);
        ACTIVATOR.set(None);
    }
}
