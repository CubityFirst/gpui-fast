//! ShareX patch (ShareX-Rust #436): drags from other programs that carry no files but a type the app asked for, such
//! as text.
//!
//! GPUI reports dropped files only (`FileDropEvent` with `ExternalPaths`), and that event lives in `gpui` itself, so a
//! new kind of drop can't go through it without changing `gpui` too. An app that wants more calls [`set_handler`] once
//! with the MIME types it takes, in the order it prefers them, and the windows that take them. When a drag over one of
//! those windows offers no file list (`text/uri-list`), or a file list with no local files in it (a link dragged from a
//! browser), and it offers one of those types, the platform reads the first one of them it offers and hands the drag
//! to the handler instead of to GPUI: GPUI sees no `FileDropEvent` for it at all. Drags with local files go to GPUI as
//! before. With no handler set, nothing changes.
//!
//! The handler hears of a drag once its data has been read ([`ExternalDropEvent::Entered`]). A drop that comes before
//! that waits for the data, and the handler then gets `Entered` and `Dropped` one after the other. When the data
//! can't be read (the source failed, took over 5 seconds or sent over 64 MiB), the handler hears nothing and the drop
//! is refused. (ShareX patch: #254: data sent in parts on X11, `INCR`, is read.)
//!
//! ShareX patch: #1255: an app that wants a second type as well, such as an image dragged from a browser with its link,
//! names it with [`set_handler_with_extra`]. The drag is still taken only for one of the handler's own types; the first
//! extra type it offers is read after that one, and comes with it (`extra`). When the extra type can't be read, the
//! drag comes without it.
//!
//! ShareX patch: #1384: a drop still waiting for its data when a newer drag comes over a window is not lost. When its
//! data comes after the newer drag's, the handler hears of it as [`ExternalDropEvent::LateDrop`], on its own.
//!
//! The handler runs on the main thread, inside the platform's event dispatch, so it must not call back into GPUI;
//! queue the event and handle it from a task.

use std::{cell::RefCell, rc::Rc};

use gpui::{ExternalPaths, FileDropEvent, Pixels, Point};

/// The window a drag is over, as its raw window handle names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DropWindow {
    /// The X11 window id (`XcbWindowHandle::window`).
    X11(u32),
    /// The `wl_surface` pointer (`WaylandWindowHandle::surface`).
    Wayland(usize),
}

/// What happens to a drag the handler takes, with the pointer in the window's logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum ExternalDropEvent {
    /// The drag came over the window. `data` is what it carries as `mime_type`, the first of the handler's types it
    /// offers. `extra` is the first of the handler's extra types it offers, with its data, when it could be read and
    /// isn't empty.
    Entered { position: Point<Pixels>, mime_type: String, data: Vec<u8>, extra: Option<(String, Vec<u8>)> }, // ShareX patch: #1255 (extra)
    /// The pointer moved over the window.
    Moved { position: Point<Pixels> },
    /// The drag left the window or was cancelled.
    Exited,
    /// The drag was dropped on the window.
    Dropped { position: Point<Pixels> },
    /// ShareX patch: #1384: a drop of an earlier drag, whose data came only after a newer drag had come over a window.
    /// It stands alone: no `Entered` comes before it and no `Dropped` after it, and the drag that is over a window now,
    /// if the handler has one, goes on as it was.
    LateDrop {
        position: Point<Pixels>,
        mime_type: String,
        data: Vec<u8>,
        extra: Option<(String, Vec<u8>)>,
    },
}

// ShareX patch: #1384
/// Gives GPUI the files of an earlier drag, dropped before its file list had come, when the list comes. GPUI has one
/// file drag for all its windows, so a newer one it already holds (`newer`: its window, position and files) leaves for
/// the drop and comes back after it. `send` hands an event to a window.
pub(crate) fn late_file_drop<W>(
    (window, position, paths): (W, Point<Pixels>, ExternalPaths),
    newer: Option<(W, Point<Pixels>, ExternalPaths)>,
    mut send: impl FnMut(&W, FileDropEvent),
) {
    if let Some((newer_window, ..)) = &newer {
        send(newer_window, FileDropEvent::Exited);
    }
    send(&window, FileDropEvent::Entered { position, paths });
    send(&window, FileDropEvent::Submit { position });
    if let Some((window, position, paths)) = newer {
        send(&window, FileDropEvent::Entered { position, paths });
    }
}

type Callback = Rc<dyn Fn(DropWindow, ExternalDropEvent)>;
type Accepts = Rc<dyn Fn(DropWindow) -> bool>;

struct Handler {
    mime_types: Vec<String>,
    extra_types: Vec<String>, // ShareX patch: #1255
    accepts: Accepts,
    callback: Callback,
}

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

/// Takes drags with no local files that offer one of `mime_types` (in the order the app prefers them), over the
/// windows `accepts` says yes to, and replaces the handler set before. Call it on the main thread. `accepts` is asked
/// when a drag comes over a window; a drag over a window it says no to goes to GPUI as before.
pub fn set_handler(
    mime_types: Vec<String>,
    accepts: impl Fn(DropWindow) -> bool + 'static,
    handler: impl Fn(DropWindow, ExternalDropEvent) + 'static,
) {
    set_handler_with_extra(mime_types, Vec::new(), accepts, handler); // ShareX patch: #1255
}

// ShareX patch: #1255
/// [`set_handler`], and reads the first of `extra_types` (in the order the app prefers them) the drag offers as well,
/// after the handler's type: [`ExternalDropEvent::Entered`] has it as `extra`. A drag that offers only extra types is
/// not taken.
pub fn set_handler_with_extra(
    mime_types: Vec<String>,
    extra_types: Vec<String>,
    accepts: impl Fn(DropWindow) -> bool + 'static,
    handler: impl Fn(DropWindow, ExternalDropEvent) + 'static,
) {
    HANDLER.set(Some(Handler { mime_types, extra_types, accepts: Rc::new(accepts), callback: Rc::new(handler) }));
}

/// Gives such drags back to GPUI, which ignores them.
pub fn clear_handler() {
    HANDLER.set(None);
}

/// The handler's types when it takes drags over `window`, in the order it prefers them; empty otherwise. Call it with
/// no platform borrow held: it calls the app's `accepts`.
///
/// ShareX patch: #1255: with its extra types, the second list (empty when it takes no drags over `window`).
pub(crate) fn wanted_types(window: DropWindow) -> (Vec<String>, Vec<String>) {
    let Some((mime_types, extra_types, accepts)) =
        HANDLER.with_borrow(|h| h.as_ref().map(|h| (h.mime_types.clone(), h.extra_types.clone(), h.accepts.clone())))
    else {
        return (Vec::new(), Vec::new());
    };
    if accepts(window) { (mime_types, extra_types) } else { (Vec::new(), Vec::new()) }
}

// ShareX patch: #1255
/// The first of `wanted` that `offered` has.
pub(crate) fn first_offered(wanted: &[String], offered: &[String]) -> Option<String> {
    wanted.iter().find(|t| offered.contains(t)).cloned()
}

/// Hands an event to the handler, if there is one. The handler is called with no borrow held.
pub(crate) fn emit(window: DropWindow, event: ExternalDropEvent) {
    let callback = HANDLER.with_borrow(|h| h.as_ref().map(|h| h.callback.clone()));
    if let Some(callback) = callback {
        callback(window, event);
    }
}

/// Local file paths from a `text/uri-list` (RFC 2483): trims each line, skips `#` comments, parses each URL and
/// requires the `file` scheme before calling `to_file_path()` (on Unix `url::Url::to_file_path` does not check the
/// scheme), and rejects paths with interior NUL bytes.
pub(crate) fn local_file_paths(uri_list: &str) -> impl Iterator<Item = std::path::PathBuf> + '_ {
    uri_list.lines().filter_map(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let url = url::Url::parse(line).ok()?;
        if url.scheme() != "file" {
            return None;
        }
        let path = url.to_file_path().ok()?;
        if path.as_os_str().as_encoded_bytes().contains(&0) {
            return None;
        }
        Some(path)
    })
}

/// Whether a `text/uri-list` holds no local file. Such a drag goes to the handler when it offers one of its types.
pub(crate) fn has_no_local_file(uri_list: &str) -> bool {
    local_file_paths(uri_list).next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn the_first_wanted_type_offered_wins() {
        let w = DropWindow::Wayland(1);
        clear_handler();
        assert!(wanted_types(w).0.is_empty());
        let types = vec!["text/plain;charset=utf-8".into(), "UTF8_STRING".into(), "text/plain".into()];
        set_handler(types, |w| w == DropWindow::Wayland(1), |_, _| {});
        let offered = |t: &str| t == "text/plain" || t == "UTF8_STRING";
        assert_eq!(wanted_types(w).0.into_iter().find(|t| offered(t)), Some("UTF8_STRING".into()));
        assert!(!wanted_types(w).0.iter().any(|t| t == "image/png"));
        assert!(wanted_types(w).1.is_empty());
        clear_handler();
    }

    #[test]
    fn only_windows_the_handler_accepts_take_drags() {
        set_handler(vec!["text/plain".into()], |w| w == DropWindow::X11(7), |_, _| {});
        assert_eq!(wanted_types(DropWindow::X11(7)).0, ["text/plain"]);
        assert!(wanted_types(DropWindow::X11(8)).0.is_empty());
        clear_handler();
    }

    // ShareX patch: #1255
    #[test]
    fn extra_types_come_with_the_handler_and_in_its_order() {
        let types = vec!["text/plain".to_string()];
        let extra = vec!["image/png".to_string(), "image/jpeg".to_string()];
        set_handler_with_extra(types.clone(), extra.clone(), |w| w == DropWindow::X11(7), |_, _| {});
        assert_eq!(wanted_types(DropWindow::X11(7)), (types, extra.clone()));
        assert_eq!(wanted_types(DropWindow::X11(8)), (vec![], vec![]));
        let offered = ["image/jpeg".to_string(), "text/plain".into(), "image/png".into()];
        assert_eq!(first_offered(&extra, &offered).as_deref(), Some("image/png"));
        assert_eq!(first_offered(&extra, &offered[..2]).as_deref(), Some("image/jpeg"));
        assert_eq!(first_offered(&extra, &offered[1..2]), None);
        clear_handler();
        assert_eq!(wanted_types(DropWindow::X11(7)), (vec![], vec![]));
    }

    #[test]
    fn events_reach_the_handler() {
        let seen = Rc::new(Cell::new(0));
        let s = seen.clone();
        set_handler(vec![], |_| true, move |w, e| {
            assert_eq!((w, e), (DropWindow::X11(7), ExternalDropEvent::Exited));
            s.set(s.get() + 1);
        });
        emit(DropWindow::X11(7), ExternalDropEvent::Exited);
        clear_handler();
        emit(DropWindow::X11(7), ExternalDropEvent::Exited);
        assert_eq!(seen.get(), 1);
    }

    // ShareX patch: #1384
    #[test]
    fn a_late_file_drop_takes_the_newer_drag_out_and_puts_it_back() {
        let files =
            |name: &str| ExternalPaths([std::path::PathBuf::from(name)].into_iter().collect());
        let position = Point::default();
        let sent = |newer| {
            let mut sent = Vec::new();
            late_file_drop(("old", position, files("/a")), newer, |w, e| {
                sent.push((*w, e))
            });
            sent
        };
        let old = [
            (
                "old",
                FileDropEvent::Entered {
                    position,
                    paths: files("/a"),
                },
            ),
            ("old", FileDropEvent::Submit { position }),
        ];
        assert_eq!(format!("{:?}", sent(None)), format!("{old:?}"));
        let [entered, submit] = old;
        let around = [
            ("new", FileDropEvent::Exited),
            entered,
            submit,
            (
                "new",
                FileDropEvent::Entered {
                    position,
                    paths: files("/b"),
                },
            ),
        ];
        assert_eq!(
            format!("{:?}", sent(Some(("new", position, files("/b"))))),
            format!("{around:?}")
        );
    }

    #[test]
    fn uri_lists_without_local_files() {
        assert!(has_no_local_file("https://example.com/a.png\r\n"));
        assert!(has_no_local_file(""));
        assert!(has_no_local_file(
            "http://localhost/tmp/a.png\r\nhttps://localhost:8080/tmp/a.png?q=1\r\nsftp:///tmp/a.png\r\nfile://remote.example/tmp/a.png\r\n"
        ));
        assert!(!has_no_local_file("# comment\r\nfile:///tmp/a.png\r\n"));
        assert!(!has_no_local_file("https://example.com/\nfile:///tmp/a%20b.png"));
    }

    #[test]
    fn local_file_paths_requires_file_scheme_and_rejects_nuls() {
        let rejected = [
            "http://localhost/tmp/a.png",
            "https://localhost:8080/tmp/a.png?q=1",
            "sftp:///tmp/a.png",
            "file://remote.example/tmp/a.png",
            "file:///tmp/a%00b.png",
            "file:///tmp/a\0b.png",
            "# file:///tmp/a.png",
            "   # file:///tmp/a.png",
        ];
        for line in rejected {
            let paths: Vec<_> = local_file_paths(line).collect();
            assert!(paths.is_empty(), "expected no path for {line:?}, got {paths:?}");
            assert!(has_no_local_file(line), "expected has_no_local_file for {line:?}");
        }

        let paths: Vec<_> = local_file_paths(
            "  # comment\r\n  file:///tmp/a.png  \r\nfile://localhost/tmp/a.png\nfile:///tmp/a%20b.png\r\n",
        )
        .collect();
        assert_eq!(
            paths,
            vec![
                std::path::PathBuf::from("/tmp/a.png"),
                std::path::PathBuf::from("/tmp/a.png"),
                std::path::PathBuf::from("/tmp/a b.png"),
            ]
        );
    }
}
