//! Get Language Pack…: the packs there are, in the palette, and the one
//! picked downloaded and in use at once (see `pack_source`).

use crate::app::Application;
use crate::language_pack;
use crate::pack_source::{self, Offer};
use crate::view::palette::PaletteMode;

/// What a thread found out about packs.
pub(crate) enum News {
    /// The packs there are, or why that is not known.
    Offers(Result<Vec<Offer>, String>),
    /// A pack was installed, or why not.
    Installed(Offer, Result<(), String>),
}

/// How the palette lists `offer`, given the version that is installed.
fn shown(offer: &Offer, installed: Option<&str>) -> String {
    match installed {
        None => offer.brings.clone(),
        Some(version) if version == offer.version => format!("{}  (installed)", offer.brings),
        Some(version) => {
            let update = format!("installed: {version}, there is {}", offer.version);
            format!("{}  ({update})", offer.brings)
        }
    }
}

impl Application {
    /// Get Language Pack…: list the packs there are to download.
    pub(crate) fn offer_language_packs(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let mode = PaletteMode::Packs {
            offers: Vec::new(),
            shown: Vec::new(),
            loading: true,
        };
        state.open_palette(mode, String::new());
        let address = self.pack_source.clone();
        self.packs_aside(move || News::Offers(pack_source::offers(&address)));
    }

    /// Download the pack `offer` and use it.
    pub(crate) fn get_language_pack(&mut self, offer: Offer) {
        if self.pack_busy {
            self.notify("A language pack is still being downloaded".to_string());
            return;
        }
        let Some(dir) = language_pack::packs_dir() else {
            self.notify("There is no config folder to put language packs in".to_string());
            return;
        };
        self.notify(format!("Getting {}…", offer.brings));
        let address = self.pack_source.clone();
        self.pack_busy = self.packs_aside(move || {
            let got = pack_source::get(&address, &dir, &offer);
            News::Installed(offer, got)
        });
    }

    /// Run `work` on a thread; `drain_packs` gets what comes of it.
    /// Whether there is a thread.
    fn packs_aside(&mut self, work: impl FnOnce() -> News + Send + 'static) -> bool {
        let (tx, wake) = (self.pack_tx.clone(), self.lsp_wakeup.clone());
        let started = std::thread::Builder::new()
            .name("packs".into())
            .spawn(move || {
                let _ = tx.send(work());
                if let Some(wake) = wake {
                    let _ = wake.send_event(());
                }
            });
        if let Err(err) = &started {
            self.notify(format!("Language packs: {err}"));
        }
        started.is_ok()
    }

    /// What the threads found out (woken by `user_event`).
    pub(crate) fn drain_packs(&mut self) {
        while let Ok(news) = self.pack_rx.try_recv() {
            match news {
                News::Offers(offers) => self.packs_offered(offers),
                News::Installed(offer, got) => {
                    self.pack_busy = false;
                    match got {
                        Ok(()) => {
                            self.packs_changed();
                            self.notify(format!("{} is installed", offer.brings));
                        }
                        Err(why) => self.notify(format!("Could not get {}: {why}", offer.brings)),
                    }
                }
            }
        }
    }

    /// The list is there: the palette takes it, if it still waits for it.
    fn packs_offered(&mut self, found: Result<Vec<Offer>, String>) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let Some(PaletteMode::Packs {
            offers,
            shown: rows,
            loading: loading @ true,
        }) = state.palette.as_mut().map(|palette| &mut palette.mode)
        else {
            return;
        };
        match found {
            Ok(found) => {
                let dir = language_pack::packs_dir();
                *rows = found
                    .iter()
                    .map(|offer| {
                        let dir = dir.as_deref();
                        let version =
                            dir.and_then(|dir| pack_source::installed_version(dir, &offer.id));
                        shown(offer, version.as_deref())
                    })
                    .collect();
                (*offers, *loading) = (found, false);
                state.palette_refresh();
            }
            Err(why) => {
                state.close_palette();
                self.notify(format!("Could not look for language packs: {why}"));
            }
        }
    }

    /// The packs in the config folder are others now: read them, color
    /// what is open by them, and start their language servers.
    fn packs_changed(&mut self) {
        language_pack::load();
        self.restyle();
        // (The settings may name a server for a language new to lighted.)
        self.load_settings(false);
        let servers = self.settings.servers.clone();
        self.set_servers(&servers);
        self.ensure_lsp();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_is_listed_with_what_is_installed() {
        let offer = pack_source::toy::offer("zig", "0.4.2", b"");
        assert_eq!(shown(&offer, None), "ZIG");
        assert_eq!(shown(&offer, Some("0.4.2")), "ZIG  (installed)");
        assert_eq!(
            shown(&offer, Some("0.4.1")),
            "ZIG  (installed: 0.4.1, there is 0.4.2)"
        );
    }
}
