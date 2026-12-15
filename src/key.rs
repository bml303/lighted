//! A key pressed or let go of, as lighted needs it.
//!
//! winit's `KeyEvent` has a field of its own that only winit can fill in,
//! so nothing else can make one: a test could not press a key. `KeyPress`
//! holds what lighted reads of it, and is made from a `KeyEvent` where the
//! window's events come in (`Application::window_event`), and by tests.

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, KeyLocation, PhysicalKey, SmolStr};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeyPress {
    /// The key's place on the keyboard, whatever the layout.
    pub(crate) physical_key: PhysicalKey,
    /// What the key is in the layout, with the modifiers held.
    pub(crate) logical_key: Key,
    /// The key as it would be without the modifiers: on a Mac without
    /// Option (Option+S is ß, the key is still S), on Windows without
    /// AltGr. (winit's `key_without_modifiers`, which is there on those
    /// two only; elsewhere this is `logical_key`.)
    pub(crate) plain_key: Key,
    /// The text the key types, if it types any.
    pub(crate) text: Option<SmolStr>,
    pub(crate) location: KeyLocation,
    pub(crate) state: ElementState,
    /// Held down long enough to repeat.
    pub(crate) repeat: bool,
}

impl From<KeyEvent> for KeyPress {
    fn from(event: KeyEvent) -> Self {
        #[cfg(any(target_os = "macos", windows))]
        let plain_key = {
            use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
            event.key_without_modifiers()
        };
        #[cfg(not(any(target_os = "macos", windows)))]
        let plain_key = event.logical_key.clone();
        Self {
            physical_key: event.physical_key,
            logical_key: event.logical_key,
            plain_key,
            text: event.text,
            location: event.location,
            state: event.state,
            repeat: event.repeat,
        }
    }
}
