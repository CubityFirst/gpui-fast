//! `fast::file_drop`: a file drop after a key press still reaches `on_drop`.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use crate::{
    AppContext, Context, ExternalPaths, FileDropEvent, InputEvent, InteractiveElement, IntoElement,
    KeyDownEvent, Keystroke, Render, Styled, TestAppContext, Window, div, point, px,
};

struct DropTarget(Rc<RefCell<Vec<PathBuf>>>);

impl Render for DropTarget {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let drops = self.0.clone();
        div()
            .id("drop-target")
            .size_full()
            .on_drop(move |paths: &ExternalPaths, _, _| {
                drops.borrow_mut().extend(paths.paths().iter().cloned())
            })
    }
}

fn key_press() -> crate::PlatformInput {
    KeyDownEvent {
        keystroke: Keystroke::parse("down").expect("valid keystroke"),
        is_held: false,
        prefer_character_input: false,
    }
    .to_platform_input()
}

#[crate::test]
fn file_drop_after_a_key_press_is_pointer_input_and_fires_on_drop(cx: &mut TestAppContext) {
    let drops = Rc::new(RefCell::new(Vec::new()));
    let window = cx.add_window({
        let drops = drops.clone();
        move |_, _| DropTarget(drops)
    });
    let position = point(px(30.), px(30.));
    let path = PathBuf::from("/tmp/dropped-after-key");

    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        window.dispatch_event(key_press(), cx);
        assert!(window.last_input_was_keyboard());

        for (event, expected_drops) in [
            (
                FileDropEvent::Entered {
                    position,
                    paths: ExternalPaths([path.clone()].into_iter().collect()),
                },
                0,
            ),
            (FileDropEvent::Pending { position }, 0),
            (FileDropEvent::Submit { position }, 1),
        ] {
            window.dispatch_event(event.to_platform_input(), cx);
            assert!(!window.last_input_was_keyboard());
            assert_eq!(drops.borrow().len(), expected_drops);
        }
        assert_eq!(drops.borrow().as_slice(), std::slice::from_ref(&path));
    })
    .unwrap();
}

#[crate::test]
fn file_drop_exit_and_end_keep_keyboard_modality(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| DropTarget(Rc::default()));

    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        window.dispatch_event(key_press(), cx);
        window.dispatch_event(FileDropEvent::Exited.to_platform_input(), cx);
        assert!(window.last_input_was_keyboard());
        window.dispatch_event(FileDropEvent::Ended.to_platform_input(), cx);
        assert!(window.last_input_was_keyboard());
    })
    .unwrap();
}
