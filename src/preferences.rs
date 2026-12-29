//! The settings screen.

use rune::tok::type_;
use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Button, Kit, SegmentedControl, Switch};

use crate::State;
use crate::load::file_name;
use crate::settings::{self, GROUPS, Group, Theme, all_extensions};
use crate::view::{BAR, notice};
use crate::window::WinId;

pub fn view(s: &State, w: WinId, k: &Kit) -> El {
    let bar = row()
        .key("toolbar")
        .w_full()
        .h(BAR)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .child(text("Settings").font(k.ty.text_small_medium).color(k.c.text_base).grow(1.0))
        .child(Button::new("Done").on_press(move |s: &mut State| s.toggle_settings(w)).build(k).key("done"));
    let page = col().w_full().max_w(620.0).px(24.0).py(20.0).gap(28.0).child(defaults(s, k)).child(looks(s, w, k));
    col()
        .key("settings-page")
        .w_full()
        .h_full()
        .fill(k.c.page)
        .child(bar)
        .child(col().key("scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(col().w_full().items_center().child(page)))
}

fn heading(what: &str, k: &Kit) -> El {
    text(what).font(type_::TITLE).color(k.c.text_base).role("heading")
}

fn defaults(s: &State, k: &Kit) -> El {
    let app = settings::bundle();
    let out = col().key("defaults").w_full().gap(12.0).child(heading("Default app", k));
    let Some(app) = app else {
        return out.child(notice("Run AB+ from its app bundle to change default apps.", k));
    };
    let Some(now) = &s.defaults else {
        return out.child(text("Checking…").font(k.ty.text_small).color(k.c.text_muted));
    };
    let ours = |ext: &str| now.get(ext) == Some(&app);
    let (have, all) = (all_extensions().filter(|e| ours(e)).count(), all_extensions().count());
    let mut out = out
        .child(
            text("Open files in AB+ when you double-click them. macOS may ask you to confirm. You can give the types back to the apps that have them now. The button for all types leaves out code.")
                .font(k.ty.text_small).color(k.c.text_muted).wrap().w_full(),
        );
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
        None => format!("AB+ opens {have} of {all} types."),
    };
    out = out.child(text(state).key("default-state").font(k.ty.text_small).color(k.c.text_base).wrap().w_full().role("status"));
    for (i, Group { name, extensions, .. }) in GROUPS.iter().enumerate() {
        let missing = extensions.iter().filter(|e| !ours(e)).count();
        let mut chips = row().w_full().flex_wrap().gap(6.0);
        for ext in *extensions {
            let other = now.get(*ext).filter(|a| **a != app).map(|a| file_name(a).trim_end_matches(".app").to_owned());
            let help = match &other {
                Some(a) => format!("Opens in {a}"),
                None if ours(ext) => "Opens in AB+".into(),
                None => "No default app".into(),
            };
            let (ink, fill) = if ours(ext) { (k.c.text_base, k.c.surface_raised) } else { (k.c.text_muted, k.c.bg_base) };
            chips =
                chips.child(row().key(*ext).px(8.0).py(3.0).radius(6.0).fill(fill).help(help).child(text(*ext).font(k.ty.text_xsmall).color(ink)));
        }
        out = out.child(
            col()
                .key(format!("group-{i}"))
                .w_full()
                .gap(6.0)
                .child(
                    row().w_full().center_y().gap(8.0).child(text(*name).font(k.ty.text_small_medium).color(k.c.text_base).grow(1.0)).child(
                        Button::new(if missing == 0 { "Set" } else { "Use AB+" })
                            .disabled(s.changing || missing == 0)
                            .on_press(move |s: &mut State| s.become_default(GROUPS[i].extensions.to_vec()))
                            .build(k)
                            .key(format!("default-{i}")),
                    ),
                )
                .child(chips),
        );
    }
    out
}

fn looks(s: &State, w: WinId, k: &Kit) -> El {
    const THEMES: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];
    let picked = THEMES.iter().position(|t| *t == s.settings.theme);
    col()
        .key("looks")
        .w_full()
        .gap(12.0)
        .child(heading("Appearance and files", k))
        .child(
            row().w_full().center_y().child(text("Theme").font(k.ty.text_small).color(k.c.text_base).grow(1.0)).child(
                SegmentedControl::new(&["System".to_owned(), "Light".to_owned(), "Dark".to_owned()], picked)
                    .label("Theme")
                    .fit()
                    .on_pick(|s: &mut State, i, _| {
                        s.settings.theme = THEMES[i];
                        s.save_settings();
                    })
                    .build(k),
            ),
        )
        .child(
            Switch::new(s.settings.hidden)
                .key("hidden")
                .label("Show hidden files")
                .on_toggle(move |s: &mut State| {
                    s.settings.hidden = !s.settings.hidden;
                    s.save_settings();
                    s.refresh(w);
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
