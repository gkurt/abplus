//! Choosing files for the dialogs of other apps, in a window of AB+ that opens by itself. An experiment, and only on macOS.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

#[cfg(target_os = "macos")]
#[path = "picker/macos.rs"]
mod native;
#[cfg(not(target_os = "macos"))]
#[path = "picker/other.rs"]
mod native;

use std::path::{Path, PathBuf};
use std::sync::Once;

use rune::{El, Key, KeyEvent, Tx, col, icon as glyph, row, text};
use rune_kit::{Button, ButtonVariant, Kit, Switch};

use crate::files::id;
use crate::load::file_name;
use crate::pane::{Pane, PaneId};
use crate::preferences::{Page, card, heading, line};
use crate::repo::act::short_path;
use crate::system::open_address;
use crate::window::{Place, SIZE, WinId};
use crate::{Done, State, archive, demo};

pub use native::WORKS;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Open,
    Save,
}

/// A dialog of another app.
#[derive(Clone, Debug)]
pub struct Dialog {
    pub id: u64,
    pub kind: Kind,
    pub app: String,
    pub bundle: String,
    /// Its place and size on the screen, in points from the top left.
    pub at: [f64; 4],
    /// It can take a folder.
    pub folders: bool,
}

/// What a window that chooses a file for a dialog has.
pub struct Picking {
    dialog: Dialog,
    item: Option<Item>,
    /// What was chosen in the tree and in the panel before, to see which one the person used last.
    seen: [Option<Item>; 2],
    /// The choice is on its way to the dialog.
    giving: bool,
    error: Option<String>,
    /// The window has come to the front.
    shown: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub dir: bool,
}

/// An app that keeps its own dialogs.
#[derive(Clone, PartialEq, Debug)]
pub struct Left {
    pub bundle: String,
    pub name: String,
}

impl Left {
    pub fn parse(text: &str) -> Option<Left> {
        let (bundle, name) = text.split_once('\t')?;
        Some(Left { bundle: bundle.into(), name: name.into() })
    }

    pub fn print(&self) -> String {
        format!("{}\t{}", self.bundle, self.name.replace(['\n', '\t'], " "))
    }
}

impl Picking {
    fn new(dialog: Dialog) -> Picking {
        Picking { dialog, item: None, seen: [None, None], giving: false, error: None, shown: false }
    }

    fn saves(&self) -> bool {
        self.dialog.kind == Kind::Save
    }

    /// Takes what was chosen last, in the tree or in the panel.
    fn follow(&mut self, tree: Option<Item>, panel: Option<Item>) -> bool {
        let now = [tree, panel];
        if now == self.seen {
            return false;
        }
        let [tree, panel] = &now;
        // The tree goes to what the panel shows, so that the panel has the word unless only the tree has changed.
        self.item = if panel != &self.seen[1] || tree.is_none() { panel.clone().or(tree.clone()) } else { tree.clone() };
        self.seen = now;
        self.error = None;
        true
    }

    /// What goes to the dialog. One for saving takes the folder of a file.
    fn choice(&self) -> Option<Item> {
        let item = self.item.clone()?;
        if self.saves() && !item.dir {
            return Some(Item { path: item.path.parent()?.to_owned(), dir: true });
        }
        Some(item)
    }

    /// Return opens a folder, except where a folder is wanted.
    fn takes_return(&self) -> bool {
        self.choice().is_some_and(|c| !c.dir || self.saves() || self.dialog.folders)
    }

    fn title(&self) -> String {
        let app = &self.dialog.app;
        match self.dialog.kind {
            Kind::Save => format!("Choose a folder to save in for {app}"),
            Kind::Open if self.dialog.folders => format!("Choose a file or folder for {app}"),
            Kind::Open => format!("Choose a file for {app}"),
        }
    }

    fn says(&self) -> String {
        let Some(choice) = self.choice() else { return "Nothing is selected.".into() };
        let name = file_name(&choice.path);
        match self.dialog.kind {
            _ if self.giving => format!("“{name}” goes to {}…", self.dialog.app),
            Kind::Save => format!("The dialog goes to “{name}”. You give the name and save there."),
            Kind::Open => short_path(&choice.path),
        }
    }
}

impl State {
    /// Watches for dialogs, or stops, as the settings and macOS's permission say.
    pub fn watch_dialogs(&mut self) {
        if !WORKS || demo::is_on() || cfg!(any(test, feature = "tooling")) {
            return;
        }
        static CHANGES: Once = Once::new();
        let on = self.settings.dialogs;
        if on {
            CHANGES.call_once(native::on_change);
        }
        self.dialogs_allowed = on && native::allowed();
        let skip: Vec<&str> = self.settings.own_dialogs.iter().map(|l| l.bundle.as_str()).collect();
        native::watch(self.dialogs_allowed, &skip);
    }

    pub fn dialog_found(&mut self, dialog: Dialog, tx: &mut Tx) {
        if !self.settings.dialogs || self.quitting {
            return;
        }
        let at = native::place(dialog.at, SIZE);
        let w = self.open_window(None, Place::Frame(at), tx);
        self.win_mut(w).picking = Some(Picking::new(dialog));
    }

    fn come_to_front(&self, w: WinId) {
        self.raise(w);
        self.work(move || {
            native::come_to_front();
            Done::Told { win: w, result: Ok(()) }
        });
    }

    pub fn dialog_told(&mut self, dialog: u64, folders: bool) {
        if let Some(p) = self.windows.iter_mut().filter_map(|w| w.picking.as_mut()).find(|p| p.dialog.id == dialog) {
            p.dialog.folders = folders;
        }
    }

    /// A dialog has closed, so there is nothing to choose for.
    pub fn dialog_gone(&mut self, dialog: u64) {
        let found = self.windows.iter().find(|w| w.picking.as_ref().is_some_and(|p| p.dialog.id == dialog)).map(|w| w.id);
        if let Some(w) = found {
            self.end_picking(w);
        }
    }

    /// Closes the window, or leaves it as one like the others when something in it is not saved.
    fn end_picking(&mut self, w: WinId) {
        let unsaved = self.win(w).tabs.iter().flat_map(|t| t.layout.panes()).any(|id| self.pane(*id).is_some_and(Pane::unsaved));
        let win = self.win_mut(w);
        win.picking = None;
        win.closing = !unsaved;
        self.close_emptied();
    }

    /// Gives the dialog back to the person. The window of the picker has closed or is about to.
    fn leave_dialog(&self, w: WinId, dialog: u64) {
        self.work(move || {
            native::leave(dialog);
            Done::Told { win: w, result: Ok(()) }
        });
    }

    /// The window of a picker closes in some other way.
    pub fn picker_closed(&self, picking: Option<Picking>) {
        if let Some(p) = picking.filter(|p| !p.giving) {
            self.leave_dialog(0, p.dialog.id);
        }
    }

    fn use_normal(&mut self, w: WinId) {
        let Some(p) = self.win(w).picking.as_ref().filter(|p| !p.giving) else { return };
        self.leave_dialog(w, p.dialog.id);
        self.end_picking(w);
    }

    fn always_normal(&mut self, w: WinId) {
        let Some(p) = &self.win(w).picking else { return };
        let left = Left { bundle: p.dialog.bundle.clone(), name: p.dialog.app.clone() };
        self.settings.own_dialogs.retain(|l| l.bundle != left.bundle);
        self.settings.own_dialogs.push(left);
        self.save_settings();
        self.use_normal(w);
        self.watch_dialogs();
    }

    fn give_choice(&mut self, w: WinId) {
        let Some(choice) = self.win(w).picking.as_ref().filter(|p| !p.giving).and_then(Picking::choice) else { return };
        let edited = self.panes.iter().any(|p| p.unsaved() && p.path() == Some(&choice.path));
        let Some(p) = &mut self.win_mut(w).picking else { return };
        if edited {
            p.error = Some(format!("“{}” has edits that are not saved. Save them first.", file_name(&choice.path)));
            return;
        }
        (p.giving, p.error) = (true, None);
        let dialog = p.dialog.id;
        self.work(move || Done::Given { win: w, result: native::give(dialog, &choice.path, choice.dir) });
    }

    /// The dialog has taken the choice, or not.
    pub fn given(&mut self, w: WinId, result: Result<(), String>) {
        let Some(p) = &mut self.win_mut(w).picking else { return };
        p.giving = false;
        match result {
            Ok(()) => self.end_picking(w),
            Err(why) => {
                p.error = Some(why);
                self.come_to_front(w);
            }
        }
    }

    /// Gives a file to the dialog that this window is for. Returns whether there is one.
    pub fn pick(&mut self, w: WinId, path: &Path) -> bool {
        let Some(p) = &mut self.win_mut(w).picking else { return false };
        p.item = Some(Item { path: path.to_owned(), dir: false });
        self.give_choice(w);
        true
    }

    /// Runs before each frame. Returns whether the choice has changed.
    pub fn keep_picking(&mut self, w: WinId) -> bool {
        let Some(p) = &mut self.win_mut(w).picking else { return false };
        // The window has to be there first.
        if !std::mem::replace(&mut p.shown, true) {
            self.come_to_front(w);
        }
        let files = &self.win(w).files;
        let entry = files.tree.cursor().and_then(|at| files.entries.iter().find(|e| id(&e.path) == at));
        let tree = entry.map(|e| Item { path: e.path.clone(), dir: e.dir });
        let panel = self.item_in_front(w);
        self.win_mut(w).picking.as_mut().is_some_and(|p| p.follow(tree, panel))
    }

    /// What the panel in use shows, or what is chosen in its folder.
    fn item_in_front(&self, w: WinId) -> Option<Item> {
        if let Some((path, dir)) = self.chosen_in_front(w) {
            return Some(Item { path, dir });
        }
        let p = self.pane(self.focused(w)).filter(|p| p.with.is_none())?;
        // What comes out of an archive is gone when AB+ quits.
        let path = p.path().filter(|p| archive::origin(p).is_none())?;
        Some(Item { path: path.clone(), dir: p.open.as_ref().map_or_else(|| path.is_dir(), |o| o.path.is_dir()) })
    }
}

/// The keys that nothing in the window has taken.
pub fn on_key(s: &mut State, w: WinId, ev: &KeyEvent) -> bool {
    let Some(p) = &s.win(w).picking else { return false };
    match ev.key {
        Key::Escape => s.use_normal(w),
        Key::Enter if p.takes_return() => s.give_choice(w),
        _ => return false,
    }
    true
}

/// The strip at the bottom of a window that chooses for a dialog.
pub fn strip(s: &State, w: WinId, k: &Kit) -> Option<El> {
    let p = s.win(w).picking.as_ref()?;
    let app = &p.dialog.app;
    let says = text(p.says()).key("picker-says").font(k.ty.text_small).color(k.c.text_muted).w_full().truncate_middle().role("status");
    let error =
        p.error.as_ref().map(|e| text(e.clone()).key("picker-error").font(k.ty.text_small).color(k.c.danger.fg).wrap().w_full().role("alert"));
    let about = col()
        .grow(1.0)
        .min_w(200.0)
        .gap(2.0)
        .child(text(p.title()).key("picker-title").font(k.ty.body_medium).color(k.c.text_base).w_full().truncate())
        .child(error.unwrap_or(says));
    let always = Button::new(format!("Always use the normal dialog in {app}")).variant(ButtonVariant::Ghost).disabled(p.giving);
    let normal = Button::new("Use the normal dialog").shortcut("esc").disabled(p.giving);
    let choose = Button::new(if p.saves() { "Use this folder" } else { "Choose" }).variant(ButtonVariant::Submit);
    let buttons = row()
        .key("picker-buttons")
        .gap(8.0)
        .center_y()
        .child(always.on_press(move |s: &mut State| s.always_normal(w)).build(k).key("picker-always"))
        .child(normal.on_press(move |s: &mut State| s.use_normal(w)).build(k).key("picker-normal"))
        .child(choose.disabled(p.giving || p.choice().is_none()).on_press(move |s: &mut State| s.give_choice(w)).build(k).key("picker-choose"));
    let line = row().w_full().flex_wrap().px(14.0).py(10.0).gap(12.0).center_y().child(about).child(buttons);
    let edge = rune::el().w_full().h(1.0).shrink_by(0.0).fill(k.alpha(k.c.text_accent, 0.5));
    Some(
        col()
            .key("picker")
            .w_full()
            .shrink_by(0.0)
            .fill(k.c.bg_base)
            .child(edge)
            .child(col().w_full().fill(k.alpha(k.c.text_accent, 0.08)).child(line)),
    )
}

/// The part of the settings.
pub fn section(s: &State, w: WinId, id: PaneId, k: &Kit) -> El {
    let small = |what: &str| text(what.to_owned()).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full();
    let mark = row()
        .key("experimental")
        .h(20.0)
        .px(7.0)
        .center_y()
        .radius(10.0)
        .fill(k.alpha(k.c.text_accent, 0.14))
        .child(text("Experimental").font(k.ty.text_xsmall_medium).color(k.c.text_accent));
    let stays = if s.settings.menu_bar {
        "It works while AB+ is running, also without a window."
    } else {
        "It works only while AB+ is running. With its icon in the menu bar, AB+ keeps running when its windows are closed."
    };
    let more = format!(
        "When another app shows a dialog to open or save a file, a window of AB+ opens over it. The file that you choose there goes to the dialog. {stays}"
    );
    let switch = Switch::new(s.settings.dialogs).label("Choose files for other apps in AB+").hide_label().on_toggle(|s: &mut State| {
        s.settings.dialogs = !s.settings.dialogs;
        s.save_settings();
        s.watch_dialogs();
    });
    let out = col().key("dialogs").w_full().gap(16.0).child(row().gap(8.0).center_y().child(heading("Dialogs of other apps", k)).child(mark)).child(
        row().key("dialogs-on").w_full().gap(10.0).items_start().child(line("Choose files for other apps in AB+", &more, k)).child(switch.build(k)),
    );
    if !s.settings.dialogs {
        return out;
    }
    let limits = "For opening, it chooses one file or folder. For several files, press “Use the normal dialog”. An app doesn't say which files it wants, so the dialog can take one that the app can't open. For saving, it takes the dialog to a folder, \
                  and you give the name and save in the dialog. Some apps have dialogs of their own, which stay as they are.";
    let out = out.child(permission(s, w, k)).child(small(limits).key("dialogs-limits"));
    let names: Vec<&str> = s.settings.own_dialogs.iter().map(|l| &*l.name).collect();
    if names.is_empty() { out } else { out.child(card(id, Page::Dialogs, names.join(", "), k)) }
}

/// The page with the apps that keep the normal dialog.
pub fn left_out(s: &State, k: &Kit) -> El {
    let none = s.settings.own_dialogs.is_empty().then(|| text("No app is in this list.").font(k.ty.text_small).color(k.c.text_muted));
    let left = s.settings.own_dialogs.iter().map(|l| {
        let bundle = l.bundle.clone();
        let again = Button::new("Use AB+").on_press(move |s: &mut State| {
            s.settings.own_dialogs.retain(|l| l.bundle != bundle);
            s.save_settings();
            s.watch_dialogs();
        });
        let name = text(l.name.clone()).font(k.ty.text_small).color(k.c.text_base).grow(1.0).min_w(0.0).truncate();
        row().key(format!("left-{}", l.bundle)).w_full().h(32.0).gap(8.0).center_y().child(name).child(again.build(k).key("again"))
    });
    col().key("dialogs-left").w_full().gap(4.0).children(none).children(left)
}

fn permission(s: &State, w: WinId, k: &Kit) -> El {
    let allowed = s.dialogs_allowed;
    let state = if allowed { "macOS allows this" } else { "macOS doesn't allow this yet" };
    let what = "It needs the Accessibility permission. With it, AB+ reads whether a window of the app in front is a file dialog, where it is, and the name of that app. \
                In the dialog it finds the fields and buttons, enters the path that you choose, and presses Open. It reads nothing else in other apps.";
    let how = "Until then no app is watched. In System Settings turn on AB+ under Accessibility. If it is not in the list, press + under the list and pick AB+ in Applications.";
    let more = if allowed { what.to_owned() } else { format!("{what} {how}") };
    let mark = if allowed {
        glyph(&rune_kit::glyphs::CHECK, 16.0).color(k.c.text_accent)
    } else {
        glyph(&rune_kit::glyphs::LOCK, 16.0).color(k.c.text_muted)
    };
    let open = move |s: &mut State| {
        if !s.dialogs_allowed {
            native::ask();
        }
        let page = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Accessibility";
        if !open_address(page).is_ok_and(|done| done) {
            s.tell(w, "System Settings didn't open.".into());
        }
    };
    row()
        .key("dialogs-permission")
        .w_full()
        .gap(10.0)
        .items_start()
        .child(row().h(20.0).center_y().child(mark.a11y_hidden()))
        .child(line(state, &more, k).key("dialogs-state").role("status"))
        .child(Button::new(if allowed { "Change…" } else { "Open System Settings…" }).on_press(open).build(k).key("dialogs-allow"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog(kind: Kind) -> Dialog {
        Dialog { id: 1, kind, app: "Mail".into(), bundle: "com.example.mail".into(), at: [0.0; 4], folders: false }
    }

    fn item(path: &str, dir: bool) -> Option<Item> {
        Some(Item { path: path.into(), dir })
    }

    #[test]
    fn what_was_selected_last_is_chosen() {
        let mut p = Picking::new(dialog(Kind::Open));
        p.follow(item("/a", true), None);
        assert_eq!(p.choice(), item("/a", true));
        p.follow(item("/a", true), item("/a/b.txt", false));
        assert_eq!(p.choice(), item("/a/b.txt", false));
        // The tree goes to the file after it, and then the person selects a folder there.
        p.follow(item("/a/b.txt", false), item("/a/b.txt", false));
        assert_eq!(p.choice(), item("/a/b.txt", false));
        p.follow(item("/c", true), item("/a/b.txt", false));
        assert_eq!(p.choice(), item("/c", true));
        assert!(!p.takes_return(), "Return opens the folder");
        p.dialog.folders = true;
        assert!(p.takes_return());
        assert!(!p.follow(item("/c", true), item("/a/b.txt", false)), "nothing has changed");
    }

    #[test]
    fn a_dialog_that_saves_gets_only_a_folder() {
        let mut p = Picking::new(dialog(Kind::Save));
        assert_eq!(p.choice(), None);
        p.follow(None, item("/a/b.txt", false));
        assert_eq!(p.choice(), item("/a", true));
        assert!(p.takes_return());
    }

    #[test]
    fn windows_for_dialogs_are_not_in_the_session() {
        let mut s = State::new();
        let w = s.windows[0].id;
        s.win_mut(w).picking = Some(Picking::new(dialog(Kind::Open)));
        assert!(!s.show_open(w, Path::new("/none")));
        s.dialog_gone(2);
        assert!(s.win(w).picking.is_some(), "another dialog");
        s.dialog_gone(1);
        assert!(s.win(w).picking.is_none() && s.win(w).closing);
    }
}
