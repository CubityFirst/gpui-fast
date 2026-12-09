//! Windows opened with `focus: false` do not take the keyboard when mapped.
//!
//! X11 never read `WindowOptions::focus`, so such a window was mapped like any
//! other and the window manager focused it. EWMH says a window whose
//! `_NET_WM_USER_TIME` is 0 at map time should not take the focus.
//! `WM_HINTS.input` stays true, so a click still focuses it. A pop-up is
//! override-redirect: the window manager never sees it, so it is left alone.
//!
//! `activate` sends `_NET_ACTIVE_WINDOW` with `CurrentTime`, and a window
//! manager that judges such a request by the target's own user time (KWin does)
//! would read the 0 as "never focus it" and refuse. So the property is deleted
//! before the first activation, and the request is then judged like the one for
//! any other window.

use anyhow::Context as _;
use gpui::WindowKind;
use gpui_util::ResultExt as _;
use x11rb::{
    protocol::xproto::{self, AtomEnum, ConnectionExt as _, PropMode},
    wrapper::ConnectionExt as _,
    xcb_ffi::XCBConnection,
};

use crate::linux::{X11WindowStatePtr, check_reply};

/// The atom of a window's `_NET_WM_USER_TIME`, while the window still has the
/// 0 it was created with.
pub(crate) struct UserTime(Option<xproto::Atom>);

impl UserTime {
    /// Sets the property on a window that must not take the focus when it is
    /// mapped. Call it before the window is mapped.
    pub(crate) fn before_map(
        xcb: &XCBConnection,
        x_window: xproto::Window,
        focus: bool,
        kind: &WindowKind,
    ) -> anyhow::Result<Self> {
        let Some(user_time) = initial_user_time(focus, kind) else {
            return Ok(Self(None));
        };
        let atom = xcb
            .intern_atom(false, b"_NET_WM_USER_TIME")
            .context("X11 InternAtom for _NET_WM_USER_TIME failed.")?
            .reply()
            .context("X11 InternAtom for _NET_WM_USER_TIME failed.")?
            .atom;
        check_reply(
            || "X11 ChangeProperty for _NET_WM_USER_TIME failed.",
            xcb.change_property32(
                PropMode::REPLACE,
                x_window,
                atom,
                AtomEnum::CARDINAL,
                &[user_time],
            ),
        )?;
        Ok(Self(Some(atom)))
    }

    /// The property to delete before an activation: `Some` once for a window
    /// that was given the 0, `None` for every other window and later call.
    fn take(&mut self) -> Option<xproto::Atom> {
        self.0.take()
    }
}

/// Deletes the zero user time, if the window still has it.
pub(crate) fn before_activate(window: &X11WindowStatePtr) {
    let atom = window.state.borrow_mut().fast_user_time.take();
    if let Some(atom) = atom {
        check_reply(
            || "X11 DeleteProperty for _NET_WM_USER_TIME failed.",
            window.xcb.delete_property(window.x_window, atom),
        )
        .log_err();
    }
}

/// The `_NET_WM_USER_TIME` a new window starts with, or `None` to leave the
/// property unset.
fn initial_user_time(focus: bool, kind: &WindowKind) -> Option<u32> {
    (!focus && *kind != WindowKind::PopUp).then_some(0)
}

#[cfg(test)]
mod tests {
    use super::{UserTime, WindowKind, initial_user_time};

    #[test]
    fn unfocused_windows_start_with_a_zero_user_time() {
        for kind in [WindowKind::Normal, WindowKind::Floating, WindowKind::Dialog] {
            assert_eq!(initial_user_time(false, &kind), Some(0), "{kind:?}");
        }
    }

    #[test]
    fn focused_windows_and_pop_ups_leave_the_user_time_unset() {
        for kind in [
            WindowKind::Normal,
            WindowKind::Floating,
            WindowKind::Dialog,
            WindowKind::PopUp,
        ] {
            assert_eq!(initial_user_time(true, &kind), None, "{kind:?}");
        }
        assert_eq!(initial_user_time(false, &WindowKind::PopUp), None);
    }

    #[test]
    fn the_zeroed_user_time_is_deleted_once_and_only_when_it_was_set() {
        let mut zeroed = UserTime(Some(1));
        assert_eq!(zeroed.take(), Some(1));
        assert_eq!(zeroed.take(), None);
        assert_eq!(UserTime(None).take(), None);
    }
}
