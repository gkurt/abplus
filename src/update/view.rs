//! What shows of an update: a strip at the bottom of a window, and a part of the settings.

use std::sync::atomic::Ordering;

use rune::{El, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, Markdown, Switch};

use super::{OWNER, REPO, Release, Stage, Updates, VERSION};
use crate::State;
use crate::preferences::heading;
use crate::view::{Fades, bytes};
use crate::window::WinId;

impl Updates {
    fn says(&self) -> String {
        match &self.stage {
            Stage::Quiet => String::new(),
            Stage::Checking => "Checking for updates…".into(),
            Stage::Newest => format!("AB+ {VERSION} is the newest version."),
            Stage::Found(r) => format!("AB+ {} is available.", r.version),
            Stage::Getting(r) => {
                let (done, total) = (self.progress.done.load(Ordering::Relaxed), self.progress.total.load(Ordering::Relaxed));
                let how = match total {
                    0 => String::new(),
                    _ if done >= total => " Checking it…".into(),
                    _ => format!(" {} of {}.", bytes(done as usize), bytes(total as usize)),
                };
                format!("Downloading AB+ {}.{how} AB+ restarts when it is ready.", r.version)
            }
            Stage::Ready(r) => format!("AB+ {} is ready.", r.version),
            Stage::ByHand(r) => format!("AB+ {} is available, but this copy can't replace itself in its folder.", r.version),
            Stage::Placed(v) => format!("AB+ {v} is installed. Quit AB+ and open it again to use it."),
            Stage::Failed(why) => why.clone(),
        }
    }

    fn release(&self) -> Option<&Release> {
        match &self.stage {
            Stage::Found(r) | Stage::Getting(r) | Stage::Ready(r) | Stage::ByHand(r) => Some(r),
            _ => None,
        }
    }
}

impl State {
    /// The window with the strip. When it has closed, another one shows it.
    fn has_update_strip(&self, w: WinId) -> bool {
        let Some(at) = self.updates.win.filter(|_| self.updates.stage != Stage::Quiet) else { return false };
        let open = self.windows.iter().any(|w| w.id == at);
        w == if open { at } else { self.windows.first().map_or(0, |w| w.id) }
    }
}

pub fn strip(s: &State, w: WinId, k: &Kit) -> Option<El> {
    let u = &s.updates;
    if !s.has_update_strip(w) {
        return None;
    }
    let button = |name: &str, key: &'static str, press: fn(&mut State, &mut Tx)| Button::new(name).on_press(press).build(k).key(key);
    let main = |name: &str, key: &'static str, press: fn(&mut State, &mut Tx)| {
        Button::new(name).variant(ButtonVariant::Submit).on_press(press).build(k).key(key)
    };
    let mut buttons = Vec::new();
    let notes = u.release().map(|r| r.notes.trim()).filter(|n| !n.is_empty());
    if notes.is_some() {
        buttons.push(
            Button::new("What's new")
                .variant(ButtonVariant::Ghost)
                .pressed(u.notes)
                .on_press(|s: &mut State| s.updates.notes = !s.updates.notes)
                .build(k)
                .key("update-notes"),
        );
    }
    let skip = || {
        let skip = Button::new("Skip").help("Do not offer this version again");
        skip.on_press(|s: &mut State| s.skip_update()).build(k).key("update-skip")
    };
    match u.stage {
        Stage::Found(_) => buttons.extend([skip(), main("Install and restart", "update-install", |s, _| s.install_update())]),
        Stage::ByHand(_) => buttons.extend([skip(), main("Open GitHub", "update-page", |s, _| s.open_releases())]),
        Stage::Getting(_) => buttons.push(button("Cancel", "update-cancel", |s, _| s.stop_update())),
        Stage::Ready(_) => buttons.push(main("Restart AB+", "update-restart", |s, tx| s.restart_for_update(tx))),
        _ => {}
    }
    if !matches!(u.stage, Stage::Getting(_)) {
        let close = IconButton::new(k.glyph.close).variant(IconButtonVariant::Ghost).help("Hide");
        buttons.push(close.on_press(|s: &mut State| s.hide_update()).build(k).key("update-hide"));
    }
    let says = text(u.says()).key("update-says").font(k.ty.text_small).color(k.c.text_base).wrap().grow(1.0).min_w(160.0).role("status");
    let line = row()
        .w_full()
        .px(12.0)
        .py(7.0)
        .gap(12.0)
        .center_y()
        .child(says)
        .child(row().key("update-buttons").shrink_by(0.0).gap(8.0).center_y().children(buttons));
    let notes = notes.filter(|_| u.notes).map(|n| {
        col()
            .key("update-text")
            .w_full()
            .max_h(220.0)
            .px(12.0)
            .pt(10.0)
            .scrolls()
            .child(col().w_full().max_w(720.0).child(Markdown::new(n).style(crate::theme::markdown(k)).selectable(true).build(k)))
    });
    let edge = el().w_full().h(1.0).shrink_by(0.0).fill(k.c.border_base);
    Some(col().key("update").w_full().shrink_by(0.0).fill(k.c.bg_base).child(edge).children(notes).child(line))
}

impl State {
    fn open_releases(&mut self) {
        let Some(w) = self.updates.win else { return };
        self.open_page(w, format!("https://github.com/{OWNER}/{REPO}/releases/latest"));
    }
}

/// The part of the settings.
pub fn section(s: &State, w: WinId, k: &Kit) -> El {
    let u = &s.updates;
    let small = |what: String| text(what).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full();
    let name = |what: String| text(what).font(k.ty.text_small_medium).color(k.c.text_base);
    let off = u.off();
    let says = match off {
        Some(why) => why.to_owned(),
        None => u.says(),
    };
    let hidden = u.release().is_some() && !s.has_update_strip(w);
    let button = if hidden {
        Button::new("Show update").on_press(move |s: &mut State| s.updates.win = Some(w))
    } else {
        Button::new("Check now").disabled(off.is_some() || u.is_working() || matches!(u.stage, Stage::Ready(_))).on_press(move |s: &mut State| {
            s.ask_for_update(w, true);
        })
    };
    let version = col().grow(1.0).min_w(0.0).gap(2.0).child(name(format!("AB+ {VERSION}")));
    let version = version.children((!says.is_empty()).then(|| small(says).key("update-state").role("status")));
    let out = col()
        .key("updates")
        .w_full()
        .gap(16.0)
        .child(heading("Updates", k))
        .child(row().key("update-version").w_full().gap(10.0).items_start().child(version).child(button.build(k).key("update-check")));
    if off.is_some() {
        return out;
    }
    let more = "Once a day AB+ asks github.com for its newest version. The request says nothing about you or your files.";
    let auto = Switch::new(s.settings.updates).label("Check for updates automatically").hide_label().on_toggle(|s: &mut State| {
        s.settings.updates = !s.settings.updates;
        s.save_settings();
    });
    out.child(
        row()
            .key("update-auto")
            .w_full()
            .gap(10.0)
            .items_start()
            .child(col().grow(1.0).min_w(0.0).gap(2.0).child(name("Check for updates automatically".into())).child(small(more.into())))
            .child(auto.build(k)),
    )
}
