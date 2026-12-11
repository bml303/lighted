//! The Mac's menu bar (macOS only): lighted's menus at the top of the
//! screen, where a Mac has them, instead of in the window. They are built
//! from the same list as the menus in the window (`view::menu::MENUS`),
//! with an app menu (About, Settings, Hide, Quit) and a Window menu in
//! front and behind, as every Mac app has.
//!
//! A shortcut shown in the menu is one the menu takes: macOS gives a Cmd
//! key to the menu bar before the window sees it. So only the keys with
//! Cmd are shown there (Ctrl and Option keys stay the window's, for the
//! terminal and for typing), and `menu_command` does what the key would
//! have done in the window.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use muda::accelerator::{Key, KeyAccelerator, Modifiers, NamedKey};
use muda::{AboutMetadata, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use winit::event_loop::EventLoopProxy;
use winit::keyboard::KeyCode;

use crate::app::Application;
use crate::command::{Chord, ChordKey, Command, Keymap};
use crate::view::menu::MENUS;

/// Commands that are in the app menu on a Mac, not in the File menu.
const IN_APP_MENU: &[Command] = &[Command::OpenSettings, Command::OpenKeymap, Command::Quit];

/// Have the menu bar's clicks (and shortcuts) come to the event loop:
/// what was chosen goes into the returned channel, and the loop is woken.
pub(crate) fn listen(wakeup: EventLoopProxy<()>) -> Receiver<MenuId> {
    let (tx, rx) = channel();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if tx.send(event.id).is_ok() {
            let _ = wakeup.send_event(());
        }
    })));
    rx
}

/// Build the menu bar from the menus and the keymap's shortcuts, and make
/// it the app's. (It is the app's for as long as the returned `Menu` is
/// kept.)
pub(crate) fn install(keymap: &Keymap) -> Menu {
    let menu = Menu::new();
    let _ = menu.append(&app_menu(keymap));
    for def in MENUS {
        let submenu = Submenu::new(def.title, true);
        for &command in def.items {
            if !IN_APP_MENU.contains(&command) {
                let _ = submenu.append(&item(command, keymap));
            }
        }
        let _ = menu.append(&submenu);
    }
    let window = Submenu::new("Window", true);
    let _ = window.append_items(&[
        &PredefinedMenuItem::minimize(None),
        &PredefinedMenuItem::maximize(Some("Zoom")),
        &PredefinedMenuItem::fullscreen(None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::bring_all_to_front(None),
    ]);
    let _ = menu.append(&window);
    menu.init_for_nsapp();
    window.set_as_windows_menu_for_nsapp();
    menu
}

/// The menu named after the app: About, Settings, the system's Services
/// and Hide items, and Quit. (Quit is lighted's own, which asks about
/// unsaved changes; the system's would not.)
fn app_menu(keymap: &Keymap) -> Submenu {
    let about = AboutMetadata {
        name: Some("lighted".to_string()),
        version: Some(env!("CARGO_PKG_VERSION").to_string()),
        comments: Some(env!("CARGO_PKG_DESCRIPTION").to_string()),
        ..Default::default()
    };
    let app = Submenu::new("lighted", true);
    let _ = app.append_items(&[
        &PredefinedMenuItem::about(Some("About lighted"), Some(about)),
        &PredefinedMenuItem::separator(),
        &item(Command::OpenSettings, keymap),
        &item(Command::OpenKeymap, keymap),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::services(None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::hide(Some("Hide lighted")),
        &PredefinedMenuItem::hide_others(None),
        &PredefinedMenuItem::show_all(None),
        &PredefinedMenuItem::separator(),
        &item(Command::Quit, keymap),
    ]);
    app
}

/// A menu item running `command`, with its shortcut if it has one with
/// Cmd. (Its id is the command's name.)
fn item(command: Command, keymap: &Keymap) -> MenuItem {
    let title = match command {
        Command::Quit => "Quit lighted",
        Command::OpenSettings => "Settings…",
        _ => command.title(),
    };
    let shortcut = keymap
        .chords_for(command)
        .find(|chord| chord.cmd)
        .and_then(accelerator);
    let item = MenuItem::with_id(command.name(), title, true, None);
    let _ = item.set_key_accelerator(shortcut);
    item
}

/// A chord as the menu bar's shortcut, if the menu can show its key.
fn accelerator(chord: Chord) -> Option<KeyAccelerator> {
    let mut mods = Modifiers::empty();
    for (held, modifier) in [
        (chord.cmd, Modifiers::META),
        (chord.ctrl, Modifiers::CONTROL),
        (chord.alt, Modifiers::ALT),
        (chord.shift, Modifiers::SHIFT),
    ] {
        if held {
            mods |= modifier;
        }
    }
    let key = match chord.key {
        ChordKey::Char(c) => Key::Character(c.to_string()),
        ChordKey::Code(code) => named_key(code)?,
    };
    Some(KeyAccelerator::new(mods, key))
}

/// The menu bar's name for a key the keymap names by its place.
fn named_key(code: KeyCode) -> Option<Key> {
    use KeyCode::*;
    Some(Key::Named(match code {
        Enter | NumpadEnter => NamedKey::Enter,
        Tab => NamedKey::Tab,
        Space => return Some(Key::Character(" ".into())),
        Backspace => NamedKey::Backspace,
        Delete => NamedKey::Delete,
        Escape => NamedKey::Escape,
        ArrowLeft => NamedKey::ArrowLeft,
        ArrowRight => NamedKey::ArrowRight,
        ArrowUp => NamedKey::ArrowUp,
        ArrowDown => NamedKey::ArrowDown,
        Home => NamedKey::Home,
        End => NamedKey::End,
        PageUp => NamedKey::PageUp,
        PageDown => NamedKey::PageDown,
        F1 => NamedKey::F1,
        F2 => NamedKey::F2,
        F3 => NamedKey::F3,
        F4 => NamedKey::F4,
        F5 => NamedKey::F5,
        F6 => NamedKey::F6,
        F7 => NamedKey::F7,
        F8 => NamedKey::F8,
        F9 => NamedKey::F9,
        F10 => NamedKey::F10,
        F11 => NamedKey::F11,
        F12 => NamedKey::F12,
        _ => return None,
    }))
}

impl Application {
    /// Run what was chosen in the menu bar since the last time.
    pub(crate) fn drain_menu(&mut self) {
        let chosen: Vec<MenuId> = match &self.menu_events {
            Some(events) => events.try_iter().collect(),
            None => return,
        };
        for id in chosen {
            if let Some(command) = Command::from_name(id.as_ref()) {
                self.menu_command(command);
            }
        }
    }

    /// A command from the menu bar: clicked, or its shortcut pressed
    /// (which macOS gives to the menu, not to the window). It does what
    /// the key would do in the window: nothing while lighted asks about
    /// unsaved changes, only the palette's own shortcuts while the palette
    /// is open, and in the terminal copying and pasting are the
    /// terminal's.
    fn menu_command(&mut self, command: Command) {
        if self.prompt.is_some() {
            return;
        }
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let palette = state.palette.is_some();
        let terminal = state.terminal.open && state.terminal.focused;
        if state.notice.take().is_some() {
            state.window.request_redraw();
        }
        if palette {
            self.palette_command(command);
            return;
        }
        self.close_hover();
        match command {
            Command::Copy if terminal => {
                self.copy_terminal_selection();
            }
            Command::Paste if terminal => self.paste_into_terminal(),
            _ => self.run_command(command),
        }
    }
}
