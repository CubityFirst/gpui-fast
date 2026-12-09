//! Files dragged in from another app are pointer input.
//!
//! `dispatch_event` sets the input modality from the raw event, before a
//! `FileDrop` is turned into the mouse events that drive the drag. After a key
//! press the modality therefore stayed `Keyboard`. Hover is off in that
//! modality, and the synthesized `MouseMove` and `MouseUp` are hover-gated, so
//! `on_drop` never fired.

use crate::{FileDropEvent, PlatformInput};

/// Whether `event` is a file drag that is in the window or being dropped.
/// `Exited` and `Ended` carry no position and leave the modality alone.
pub(crate) fn is_pointer_input(event: &PlatformInput) -> bool {
    matches!(
        event,
        PlatformInput::FileDrop(
            FileDropEvent::Entered { .. }
                | FileDropEvent::Pending { .. }
                | FileDropEvent::Submit { .. }
        )
    )
}
