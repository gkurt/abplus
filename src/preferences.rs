//! The settings, which have a tab like files do.

use rune::tok::type_;
use rune::{El, col, el, icon as glyph, row, text};
use rune_kit::{Button, Kit, Switch};

use std::path::PathBuf;

use crate::keys::in_words;
use crate::pane::PaneId;
use crate::settings::{self, GROUPS, Group, all_extensions};
use crate::system::{IS_MACOS, open_address};
use crate::view::{Fades, notice};
use crate::window::WinId;
use crate::{State, access, demo, icons, openin, picker, theme, update};

/// A page of the settings. Long lists have their own, which a card on the main one opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Main,
    Defaults,
    Dialogs,
    Tips,
}

impl Page {
    pub fn name(self) -> &'static str {
        match self {
            Page::Main => "Settings",
            Page::Defaults => "Default apps",
            Page::Dialogs => "Apps that keep the normal dialog",
            Page::Tips => "Keys and tips",
        }
    }
}

pub fn view(s: &State, w: WinId, id: PaneId, page: Page, k: &Kit) -> El {
    // Each page scrolls by itself, so that it starts at its top.
    let scroll = format!("settings-{page:?}");
    let page = match page {
        Page::Main => main(s, w, id, k).key("main"),
        Page::Defaults => defaults(s, k),
        Page::Dialogs => picker::left_out(s, k),
        Page::Tips => tips(k),
    };
    let inside = col().w_full().max_w(620.0).px(24.0).py(20.0).child(page);
    col()
        .key("settings-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(col().key(scroll).w_full().grow(1.0).min_h(0.0).scrolls().child(col().w_full().items_center().child(inside)))
}

/// Leads to another page of the settings.
pub fn card(id: PaneId, page: Page, more: String, k: &Kit) -> El {
    row()
        .key(format!("open-{page:?}"))
        .w_full()
        .px(14.0)
        .py(11.0)
        .gap(10.0)
        .center_y()
        .radius(10.0)
        .fill(k.c.page)
        .border(1.0, k.c.border_muted)
        .hover_fill(k.c.bg_base)
        .role("button")
        .label(format!("{}. {more}", page.name()))
        .child(line(page.name(), &more, k))
        .child(glyph(&icons::CHEVRON, 12.0).color(k.c.text_muted).icon_rotation(-std::f32::consts::FRAC_PI_2).shrink_by(0.0).a11y_hidden())
        .on_press(move |s: &mut State| s.show_settings_page(id, page))
}

fn main(s: &State, w: WinId, id: PaneId, k: &Kit) -> El {
    let mut lists = col().key("lists").w_full().gap(8.0);
    if settings::SETS_DEFAULTS && !demo::is_on() {
        lists = lists.child(card(id, Page::Defaults, defaults_state(s), k));
    }
    lists = lists.child(card(id, Page::Tips, "What single keys, the mouse and ⌥ do".into(), k));
    col()
        .w_full()
        .gap(28.0)
        .child(looks(s, k))
        .child(if IS_MACOS { mac(s, k) } else { tray(s, k) })
        .children((picker::WORKS && !demo::is_on()).then(|| picker::section(s, w, id, k)))
        .child(update::view::section(s, w, k))
        .children((IS_MACOS && !demo::is_on()).then(|| file_access(s, w, k)))
        .children(settings::DEFAULTS_PAGE.map(|page| defaults_page(w, page, k)))
        .child(lists)
}

/// What the mouse and single keys do, which tooltips leave out.
fn tips(k: &Kit) -> El {
    const TIPS: [(&str, &str); 26] = [
        ("F1 or ⇧⌘P", "Open the command menu"),
        ("F", "Full screen, while no text is being edited and the side panel is not in use"),
        ("M", "Maximize or restore. In the player M mutes the sound"),
        ("← and → in the player", "5 seconds back or forward, or 10 with ⇧. Page Up and Page Down go to another chapter"),
        ("Comma and period in the player", "One picture back or forward. With ⇧ they change the speed"),
        ("C, Z and X in the player", "Show or hide the subtitles, and show them earlier or later"),
        ("A, B, L and S in the player", "Another sound track, repeat a part, repeat everything, and save the picture"),
        ("⌥← and ⌥→", "Go back and forward in a panel"),
        ("⇧⌘T", "Reopen the last closed tab"),
        ("Letters in the file tree", "Go to the name that starts with them"),
        ("↑ and ↓ in the file tree", "Select another file and show it in the panel"),
        ("Double-click a tab", "Keep a tab with an italic name. The next opened file replaces it otherwise"),
        ("⌥-click a file or folder", "Open it in a new tab"),
        ("⌘-click or ⇧-click files and folders", "Select several"),
        ("Drag from an icon in the file tree", "Select the rows that the pointer passes"),
        ("⌥-click a viewer in the list", "Open the file in that viewer in a new tab"),
        ("⌥-click a fold in a tree of data", "Fold or unfold everything inside"),
        ("⌥ in the menu of a file", "Change to Copy Path, Move Here, Copy Name, Delete Immediately and Open in New Window"),
        ("Double-click a folder in the file tree", "Show its contents in a panel"),
        ("Click the line beside a folder's contents", "Collapse that folder"),
        ("Double-click a repository", "Show its files in the side panel"),
        ("Drop a folder on a panel", "Show its contents in that panel"),
        ("Drop a folder on the file tree", "Show it in the tree"),
        ("Drag a tab onto a panel", "Show both side by side"),
        ("⇧-drag while drawing on a PDF", "Draw a straight line or a square"),
        ("⇧-click or ⌘-click a page of a PDF", "Choose several pages in the editor"),
    ];
    let one = |(what, does): &(&str, &str)| {
        row()
            .key(format!("tip-{what}"))
            .w_full()
            .gap(12.0)
            .items_start()
            .child(text(in_words(what)).font(k.ty.text_small_medium).color(k.c.text_base).w(220.0).shrink_by(0.0).wrap())
            .child(text(in_words(does)).font(k.ty.text_small).color(k.c.text_muted).grow(1.0).min_w(0.0).wrap())
    };
    col().key("tips").w_full().gap(8.0).children(TIPS.iter().map(one))
}

pub fn heading(what: &str, k: &Kit) -> El {
    text(what).font(type_::TITLE).color(k.c.text_base).role("heading")
}

/// How many types AB+ opens, in a few words.
fn defaults_state(s: &State) -> String {
    match (settings::bundle(), &s.defaults) {
        (None, _) => settings::NOT_INSTALLED.into(),
        (_, None) => "Checking…".into(),
        (app, Some(now)) => {
            let have = all_extensions().filter(|e| now.get(*e) == app.as_ref()).count();
            format!("AB+ opens {have} of {} types", all_extensions().count())
        }
    }
}

fn defaults(s: &State, k: &Kit) -> El {
    let app = settings::bundle();
    let out = col().key("defaults").w_full().gap(12.0);
    let Some(app) = app else {
        return out.child(notice(settings::NOT_INSTALLED, k));
    };
    let Some(now) = &s.defaults else {
        return out.child(text("Checking…").font(k.ty.text_small).color(k.c.text_muted));
    };
    let ours = |ext: &str| now.get(ext) == Some(&app);
    let (have, all) = (all_extensions().filter(|e| ours(e)).count(), all_extensions().count());
    let mut out = out.child(text(settings::ABOUT_DEFAULTS).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full());
    let mut buttons = row().key("buttons").gap(8.0).center_y().child(
        Button::new(if have == all { "AB+ is the default for all types" } else { "Make AB+ the default for all types" })
            .disabled(s.changing || have == all)
            .on_press(|s: &mut State| s.become_default(all_extensions().collect()))
            .build(k)
            .key("default-all"),
    );
    let back = s.restorable().len();
    if back > 0 {
        buttons = buttons.child(
            Button::new("Restore previous apps").disabled(s.changing).on_press(|s: &mut State| s.restore_defaults()).build(k).key("default-restore"),
        );
    }
    out = out.child(buttons);
    let state = match &s.change_result {
        _ if s.changing => "Changing…".into(),
        Some(r) => r.clone(),
        None => defaults_state(s) + ".",
    };
    out = out.child(text(state).key("default-state").font(k.ty.text_small).color(k.c.text_base).wrap().w_full().role("status"));
    let icon = |app: Option<&PathBuf>| match app.and_then(|a| s.app_icons.get(a)) {
        Some(p) => el().size(14.0, 14.0).pixels(p).a11y_hidden(),
        None => el().size(14.0, 14.0).radius(4.0).border(1.0, k.c.border_base).a11y_hidden(),
    };
    for (i, Group { name, extensions, .. }) in GROUPS.iter().enumerate() {
        let have = extensions.iter().filter(|e| ours(e)).count();
        let mut chips = row().w_full().flex_wrap().gap(6.0);
        for ext in *extensions {
            let opens = now.get(*ext);
            let help = match opens {
                Some(a) => format!("Opens in {}", openin::app_name(a)),
                None => "No default app".into(),
            };
            let chip =
                row().key(*ext).h(24.0).pl(5.0).pr(8.0).gap(5.0).center_y().radius(6.0).label(format!("{ext}. {help}")).help(help).child(icon(opens));
            chips = chips.child(if ours(ext) {
                chip.fill(k.alpha(k.c.text_accent, 0.16))
                    .border(1.0, k.alpha(k.c.text_accent, 0.5))
                    .child(text(*ext).font(k.ty.text_xsmall_medium).color(k.c.text_base))
                    .child(glyph(&rune_kit::glyphs::CHECK, 12.0).color(k.c.text_accent).a11y_hidden())
            } else {
                chip.fill(k.c.bg_base).border(1.0, k.c.border_muted).child(text(*ext).font(k.ty.text_xsmall).color(k.c.text_muted))
            });
        }
        let all = have == extensions.len();
        let state = match have {
            0 => "None open in AB+".into(),
            _ if all => "All open in AB+".into(),
            n => format!("{n} of {} open in AB+", extensions.len()),
        };
        let title = row()
            .grow(1.0)
            .gap(8.0)
            .items_baseline()
            .child(text(*name).font(k.ty.text_small_medium).color(k.c.text_base))
            .child(text(state).key("state").font(k.ty.text_xsmall).color(k.c.text_muted));
        let mut head = row().w_full().h(28.0).center_y().gap(8.0).child(title);
        if !all {
            head = head.child(
                Button::new("Use AB+")
                    .disabled(s.changing)
                    .on_press(move |s: &mut State| s.become_default(GROUPS[i].extensions.to_vec()))
                    .build(k)
                    .key(format!("default-{i}")),
            );
        }
        out = out.child(col().key(format!("group-{i}")).w_full().gap(6.0).child(head).child(chips));
    }
    out
}

/// For a system where only its own settings can change the default apps.
fn defaults_page(w: WinId, page: &'static str, k: &Kit) -> El {
    let open = move |s: &mut State| {
        if !open_address(page).is_ok_and(|done| done) {
            s.tell(w, "The settings of the system can't be opened.".into());
        }
    };
    col()
        .key("defaults")
        .w_full()
        .gap(12.0)
        .child(heading("Default app", k))
        .child(text(settings::ABOUT_DEFAULTS).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full())
        .child(row().child(Button::new("Open Settings…").on_press(open).build(k).key("defaults-page")))
}

fn icon_switch(s: &State, label: &str) -> Switch {
    Switch::new(s.settings.menu_bar).label(label).hide_label().on_toggle(|s: &mut State| {
        s.settings.menu_bar = !s.settings.menu_bar;
        s.save_settings();
    })
}

pub fn line(name: &str, more: &str, k: &Kit) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(text(name).font(k.ty.text_small_medium).color(k.c.text_base))
        .child(text(more).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full())
}

/// The icon among those of the system, outside macOS.
fn tray(s: &State, k: &Kit) -> El {
    let more = if s.settings.menu_bar && !s.stays() {
        "This desktop shows no such icons. GNOME needs an extension for them."
    } else {
        "It opens recent files and favorites. AB+ keeps running when its windows are closed."
    };
    col().key("tray").w_full().gap(16.0).child(heading("Tray", k)).child(
        row()
            .key("menu-bar")
            .w_full()
            .gap(10.0)
            .items_start()
            .child(line("Icon in the tray", more, k))
            .child(icon_switch(s, "Icon in the tray").build(k)),
    )
}

/// Where AB+ is on the Mac besides its windows.
fn mac(s: &State, k: &Kit) -> El {
    let finder = if s.in_finder {
        "Right-click files or folders in Finder to open them or their repository in AB+."
    } else {
        "Right-click files or folders in Finder to open them in AB+. macOS leaves this off until you turn on AB+ in the list that opens."
    };
    let has_bundle = settings::bundle().is_some();
    col()
        .key("mac")
        .w_full()
        .gap(16.0)
        .child(heading("Menu bar and Finder", k))
        .child(
            row()
                .key("menu-bar")
                .w_full()
                .gap(10.0)
                .items_start()
                .child(line(
                    "Icon in the menu bar",
                    "It opens recent files and favorites, and files that you drop on it. AB+ keeps running when its windows are closed.",
                    k,
                ))
                .child(icon_switch(s, "Icon in the menu bar").build(k)),
        )
        .children(has_bundle.then(|| {
            row()
                .key("finder")
                .w_full()
                .gap(10.0)
                .items_start()
                .child(line(if s.in_finder { "AB+ is in Finder's menu" } else { "AB+ in Finder's menu" }, finder, k))
                .child(
                    Button::new(if s.in_finder { "Change…" } else { "Turn on…" })
                        .on_press(|_: &mut State| settings::show_finder_settings())
                        .build(k)
                        .key("finder-menu"),
                )
        }))
}

fn file_access(s: &State, w: WinId, k: &Kit) -> El {
    let (state, more) = if s.full_access {
        ("AB+ has full access", "It can read every file that you can.")
    } else {
        (
            "macOS asks for each folder",
            "With full access, AB+ can read every file that you can, and macOS stops asking. In System Settings choose Full Disk Access, press + under the list and pick AB+ in Applications. Then quit AB+ and open it again.",
        )
    };
    let mark = if s.full_access {
        glyph(&rune_kit::glyphs::CHECK, 16.0).color(k.c.text_accent)
    } else {
        glyph(&rune_kit::glyphs::LOCK, 16.0).color(k.c.text_muted)
    };
    col().key("access").w_full().gap(12.0).child(heading("File access", k)).child(
        row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(row().h(20.0).center_y().child(mark.a11y_hidden()))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(state).key("state").font(k.ty.text_small_medium).color(k.c.text_base).role("status"))
                    .child(text(more).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full()),
            )
            .child(
                Button::new(if s.full_access { "Change…" } else { "Allow full access…" })
                    .on_press(move |s: &mut State| {
                        if let Err(e) = access::open_settings() {
                            s.win_mut(w).files.error = Some(e);
                        }
                    })
                    .build(k)
                    .key("full-access"),
            ),
    )
}

fn looks(s: &State, k: &Kit) -> El {
    col()
        .key("looks")
        .w_full()
        .gap(12.0)
        .child(heading("Appearance and files", k))
        .child(theme::view::choice(s, k))
        .child(
            Switch::new(s.settings.hidden)
                .key("hidden")
                .label("Show hidden files")
                .on_toggle(move |s: &mut State| {
                    s.show_hidden(!s.settings.hidden);
                })
                .build(k),
        )
        .child(
            Switch::new(s.settings.reopen)
                .key("reopen")
                .label("Reopen tabs and windows at the next start")
                .on_toggle(|s: &mut State| {
                    s.settings.reopen = !s.settings.reopen;
                    s.save_settings();
                })
                .build(k),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lists_have_pages_that_lead_back() {
        let mut s = State::new();
        let w = s.windows[0].id;
        s.open_settings(w);
        let id = s.focused(w);
        let page = |s: &State| s.pane(id).map(|p| (p.page, p.above()));
        assert_eq!(page(&s), Some((Page::Main, None)));
        s.show_settings_page(id, Page::Tips);
        assert_eq!(page(&s), Some((Page::Tips, Some("Settings"))));
        s.back(id);
        assert_eq!(page(&s), Some((Page::Main, None)));
    }
}
