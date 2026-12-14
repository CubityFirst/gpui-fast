// AppKit file drags can start outside MacWindow::start_external_drag.
// Invalidate the last mouse move before dispatch so it cannot replay after exit.
pub(crate) fn invalidate_on_entry(counter: &mut usize, state: Option<bool>) {
    if state == Some(true) {
        *counter = counter.wrapping_add(1);
    }
}

pub(crate) fn can_replay(counter: usize, drag_id: usize, native_drag: bool) -> bool {
    counter == drag_id && !native_drag
}

#[cfg(test)]
mod tests {
    use super::{can_replay, invalidate_on_entry};

    #[test]
    fn native_drag_cancels_replay_even_after_exit() {
        let mut counter = 7;
        assert!(can_replay(counter, 7, false));
        invalidate_on_entry(&mut counter, Some(true));
        assert!(!can_replay(counter, 7, true));
        assert!(!can_replay(counter, counter, true));
        invalidate_on_entry(&mut counter, None);
        invalidate_on_entry(&mut counter, Some(false));
        assert!(!can_replay(counter, 7, false));
        assert!(can_replay(counter, 8, false));
    }
}
