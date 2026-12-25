//! The phone page of "Add a source": up only while its panel shows.

use super::State;
use crate::companion::{Companion, Received, Words};
use homecraft_ui::app::Link;

pub(super) enum Page {
    Off,
    On(Companion),
    /// Could not start; not retried until the panel opens again.
    Failed,
}

impl State {
    /// Start the phone page when the panel opens, stop it when it closes, and
    /// turn what the phone sends into a question on the TV.
    pub(super) fn sync_page(&mut self) -> bool {
        let want = self.app.add_panel_open();
        match (&self.page, want) {
            (Page::Off, true) => {
                let s = &self.app.strings;
                let words = Words {
                    lang: s.get("add.page_lang").to_owned(),
                    title: s.get("add.page_title").to_owned(),
                    label: s.get("add.page_label").to_owned(),
                    button: s.get("add.page_button").to_owned(),
                    sent: s.get("add.page_sent").to_owned(),
                };
                // Screenshots never open a port on the LAN.
                match Companion::start(!self.persist, words) {
                    Ok(c) => {
                        self.app.set_add_link(Some(Ok(qr(&c.url))));
                        self.page = Page::On(c);
                    }
                    Err(e) => {
                        eprintln!("[add] phone page unavailable: {e}");
                        self.app.set_add_link(Some(Err(e)));
                        self.page = Page::Failed;
                    }
                }
                true
            }
            (Page::On(c), true) => match c.received() {
                Received::Url(url) => {
                    self.app.offer_source(url);
                    true
                }
                Received::Nothing => false,
                // Its time is up with the panel still open: a new code.
                Received::Stopped => {
                    self.page = Page::Off;
                    self.app.set_add_link(None);
                    true
                }
            },
            (Page::Off, false) | (Page::Failed, true) => false,
            (_, false) => {
                self.page = Page::Off;
                self.app.set_add_link(None);
                true
            }
        }
    }
}

/// The phone page's address as a QR code.
fn qr(url: &str) -> Link {
    // Medium correction: a short URL stays a small, easy code.
    let code = qrcodegen::QrCode::encode_text(url, qrcodegen::QrCodeEcc::Medium)
        .expect("a short URL always fits");
    let size = code.size();
    Link {
        url: url.to_owned(),
        size: size as usize,
        dark: (0..size * size)
            .map(|i| code.get_module(i % size, i / size))
            .collect(),
    }
}
