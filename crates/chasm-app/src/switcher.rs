//! The profile switcher: the row of profiles near the sidebar's foot, and
//! the menu over it that picks whose projects and sessions the window shows.
//! Neither shows with fewer than two profiles.

use chasm_protocol::{Availability, ProfileRow};
use chasm_ui::float::Floats as _;
use chasm_ui::tip::Beside as _;
use gpui::{
    App, ClickEvent, Context, Div, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    MouseButton, Rems, Rgba, SharedString, Stateful, Window, div, prelude::*,
};

use crate::icons::{Icon, icon};
use crate::paths::tilde;
use crate::sidebar::{OnEvent, SidebarEvent, SidebarModel};
use crate::style;
use crate::style::Typed as _;
use crate::titlebar;

/// The switcher's key context: while it has the keys, no shortcut runs.
pub const KEY_CONTEXT: &str = "ProfileSwitcher";

/// One profile as the switcher lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub label: String,
    /// `#rrggbb`.
    pub color: String,
    /// Its roots, `~` for the home directory.
    pub roots: Vec<String>,
    /// Its agents waiting on the user.
    pub needs: usize,
    /// Its agents not archived.
    pub live: usize,
    /// What its row's tooltip says.
    pub tip: String,
}

impl Entry {
    /// How many of its agents wait on the user, or while none does, how
    /// many there are.
    fn count(&self) -> String {
        match self.needs {
            0 => format!("{} live", self.live),
            1 => "1 needs you".to_owned(),
            n => format!("{n} need you"),
        }
    }
}

/// The profiles of `all`, every profile's rows, as the switcher lists
/// them.
pub fn entries(all: &SidebarModel) -> Vec<Entry> {
    (all.profiles.iter())
        .map(|p| {
            let (needs, live) = all.counts(&p.id);
            Entry {
                id: p.id.clone(),
                label: p.label.clone(),
                color: p.color.clone(),
                roots: p.roots.iter().map(|r| tilde(r)).collect(),
                needs,
                live,
                tip: tip(p),
            }
        })
        .collect()
}

/// Where profile `p`'s projects are, and the harnesses it can't start.
fn tip(p: &ProfileRow) -> String {
    let mut tip = match p.roots.as_slice() {
        [] => "Projects outside every other profile's directories.".to_owned(),
        roots => {
            let roots: Vec<_> = roots.iter().map(|r| tilde(r)).collect();
            format!("Projects under {}.", roots.join(", "))
        }
    };
    for h in &p.harnesses {
        match &h.availability {
            Availability::Unavailable { reason } => {
                tip.push_str(&format!(" {}: {reason}.", h.harness.display_name()));
            }
            Availability::SignedOut { .. } => {
                tip.push_str(&format!(" {}: not signed in.", h.harness.display_name()));
            }
            Availability::Ready {} | Availability::Missing { .. } => {}
        }
    }
    tip
}

/// Which row is highlighted, of `len` rows with `active`'s the current.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitcherState {
    len: usize,
    pub active: usize,
    pub highlighted: usize,
}

impl SwitcherState {
    /// The next profile highlighted first, so opening it and confirming
    /// flips between two.
    pub fn new(len: usize, active: usize) -> Self {
        let len = len.max(1);
        Self {
            len,
            active,
            highlighted: (active + 1) % len,
        }
    }

    /// None of `len` rows current, `highlighted`'s highlighted.
    pub fn asking(len: usize, highlighted: usize) -> Self {
        let len = len.max(1);
        Self {
            len,
            active: len,
            highlighted: highlighted % len,
        }
    }

    pub fn next(&mut self) {
        self.highlighted = (self.highlighted + 1) % self.len;
    }

    pub fn prev(&mut self) {
        self.highlighted = (self.highlighted + self.len - 1) % self.len;
    }

    pub fn hover(&mut self, at: usize) {
        if at < self.len {
            self.highlighted = at;
        }
    }
}

/// What the menu asks of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitcherEvent {
    /// Show profile `id`'s rows; the key that chose it, if a key did.
    Chose(String, Option<&'static str>),
    Dismissed(Option<&'static str>),
}

/// The open menu, which has the keys.
pub struct Switcher {
    focus: FocusHandle,
    entries: Vec<Entry>,
    state: SwitcherState,
    /// How far its lower edge is from the window's.
    bottom: Rems,
    /// The directory it chooses a profile for, `~` for the home
    /// directory, rather than the profile to show.
    asking: Option<String>,
    /// The machine whose profiles they are, as "on two-a", if there are
    /// several.
    machine: Option<String>,
}

impl Switcher {
    /// The menu with `active`'s row current; or, `asking` for a
    /// directory, with none current and `active`'s highlighted.
    pub fn new(
        entries: Vec<Entry>,
        active: &str,
        asking: Option<&str>,
        bottom: Rems,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let at = entries.iter().position(|e| e.id == active).unwrap_or(0);
        let state = match asking {
            Some(_) => SwitcherState::asking(entries.len(), at),
            None => SwitcherState::new(entries.len(), at),
        };
        Self {
            focus,
            state,
            entries,
            bottom,
            asking: asking.map(tilde),
            machine: None,
        }
    }

    /// Says that the profiles are those `machine`, as "on two-a".
    pub fn on_machine(mut self, machine: Option<String>) -> Self {
        self.machine = machine;
        self
    }

    /// What the menu says above the profiles to show.
    fn heading(&self) -> Option<String> {
        let machine = self.machine.as_ref().filter(|_| self.asking.is_none())?;
        Some(format!("Profiles {machine}"))
    }

    /// Moves the highlight to the next profile, as ⌃P does while open.
    pub fn next(&mut self, cx: &mut Context<Self>) {
        self.state.next();
        cx.notify();
    }

    /// Lists `entries` instead, the same profile highlighted if it is
    /// still listed.
    pub fn set_entries(&mut self, entries: Vec<Entry>, cx: &mut Context<Self>) {
        if entries == self.entries {
            return;
        }
        let id = |at: usize| self.entries.get(at).map(|e| e.id.clone());
        let (active, highlighted) = (id(self.state.active), id(self.state.highlighted));
        let at = |id: Option<String>| entries.iter().position(|e| Some(&e.id) == id.as_ref());
        let mut state = match self.asking {
            Some(_) => SwitcherState::asking(entries.len(), 0),
            None => SwitcherState::new(entries.len(), at(active).unwrap_or(0)),
        };
        if let Some(h) = at(highlighted) {
            state.hover(h);
        }
        self.state = state;
        self.entries = entries;
        cx.notify();
    }

    fn choose(&mut self, at: usize, key: Option<&'static str>, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.get(at) {
            cx.emit(SwitcherEvent::Chose(entry.id.clone(), key));
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let k = &event.keystroke;
        let m = k.modifiers;
        let plain = !m.control && !m.alt && !m.platform && !m.shift;
        match k.key.as_str() {
            "p" if m.control && !m.alt && !m.platform => self.next(cx),
            "n" if m.control && !m.alt && !m.platform => self.next(cx),
            "down" if plain => self.next(cx),
            "up" if plain => {
                self.state.prev();
                cx.notify();
            }
            "enter" if plain => self.choose(self.state.highlighted, Some("enter"), cx),
            "escape" => cx.emit(SwitcherEvent::Dismissed(Some("escape"))),
            _ => {}
        }
    }

    fn row(&self, at: usize, entry: &Entry, cx: &mut Context<Self>) -> Stateful<Div> {
        let current = at == self.state.active;
        let highlighted = at == self.state.highlighted;
        let count = if self.asking.is_some() {
            div()
        } else if entry.needs > 0 {
            div()
                .flex()
                .items_center()
                .gap(style::r(5.))
                .text_color(style::wait())
                .child(dot(style::wait(), 6.))
                .child(SharedString::from(entry.count()))
        } else {
            div()
                .text_color(style::faint())
                .child(SharedString::from(entry.count()))
        };
        let end = div()
            .flex_none()
            .w(style::r(20.))
            .flex()
            .justify_end()
            .when(current, |d| {
                d.child(icon(Icon::Check, style::icon::I12).text_color(style::muted()))
            })
            .when(!current && highlighted, |d| d.child(keycap("↵")));
        let tip = SharedString::from(entry.tip.clone());
        div()
            .id(("profile", at))
            .h(style::r(44.))
            .flex_none()
            .flex()
            .items_center()
            .gap(style::r(10.))
            .pl(style::r(10.))
            .pr(style::r(8.))
            .rounded(style::radius::R6)
            .cursor_pointer()
            .when(highlighted, |d| d.bg(style::sel()))
            .tooltip_beside(move |_, cx| crate::tooltip::text(tip.clone(), cx))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.state.highlighted != at {
                    this.state.hover(at);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.choose(at, None, cx)))
            .child(dot(color(&entry.color), 8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .ty(style::ty::LABEL)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if current || highlighted {
                                style::text()
                            } else {
                                style::text2()
                            })
                            .child(SharedString::from(entry.label.clone())),
                    )
                    .when(!entry.roots.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .ty(style::ty::MICRO.mono())
                                .text_color(style::faint())
                                .child(SharedString::from(entry.roots.join("  "))),
                        )
                    }),
            )
            .child(count.flex_none().ty(style::ty::CAPTION).whitespace_nowrap())
            .child(end)
    }
}

impl EventEmitter<SwitcherEvent> for Switcher {}

impl Focusable for Switcher {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = (self.entries.iter().enumerate())
            .map(|(at, e)| self.row(at, e, cx))
            .collect();
        // In a short window the rows scroll in what the rest leaves them.
        let room = titlebar::content_bounds(window).size.height
            - (self.bottom + style::r(8.)).to_pixels(window.rem_size());
        div()
            .id("profile-switcher-backdrop")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .occlude()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(SwitcherEvent::Dismissed(None))),
            )
            .child(
                div()
                    .id("profile-switcher")
                    .occlude()
                    .absolute()
                    .bottom(self.bottom)
                    .left(style::space::S8)
                    .w(style::r(272.))
                    .max_h(room)
                    .flex()
                    .flex_col()
                    .bg(style::panel2())
                    .border_1()
                    .border_color(style::edge())
                    .rounded(style::radius::R9)
                    .shadow(switcher_shadows())
                    .floats()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(self.heading().map(|heading| {
                        div()
                            .flex_none()
                            .px(style::r(13.))
                            .pt(style::r(9.))
                            .truncate()
                            .ty(style::ty::CAPTION)
                            .text_color(style::muted())
                            .child(SharedString::from(heading))
                    }))
                    .children(self.asking.as_ref().map(|path| {
                        let place = match &self.machine {
                            Some(machine) => format!("{path} {machine}"),
                            None => path.clone(),
                        };
                        div()
                            .flex_none()
                            .px(style::r(13.))
                            .pt(style::r(10.))
                            .pb(style::r(4.))
                            .flex()
                            .flex_col()
                            .gap(style::r(2.))
                            .child(
                                div()
                                    .ty(style::ty::LABEL)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(style::text())
                                    .child("Which profile's accounts?"),
                            )
                            .child(
                                div()
                                    .ty(style::ty::CAPTION)
                                    .text_color(style::faint())
                                    .child(SharedString::from(format!(
                                        "No profile's directories hold {place}. Agents and \
                                         shells there will use the profile you choose."
                                    ))),
                            )
                    }))
                    .child(chasm_ui::scroll_edges::shaded(
                        div()
                            .id("profile-rows")
                            .p(style::r(5.))
                            .flex()
                            .flex_col()
                            .gap(style::r(2.))
                            .max_h(style::r(320.))
                            .overflow_y_scroll()
                            .children(rows),
                    ))
                    .child(
                        div()
                            .flex_none()
                            .px(style::r(13.))
                            .py(style::r(7.))
                            .border_t_1()
                            .border_color(style::border())
                            .ty(style::ty::CAPTION)
                            .text_color(style::faint())
                            .whitespace_nowrap()
                            .child(chasm_editor::by_platform!(
                                "⌃P next   ↑ ↓ move   esc close",
                                "Ctrl+P next   ↑ ↓ move   esc close"
                            )),
                    ),
            )
    }
}

/// What the indicator shows: the profiles, one of them in view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndicatorState {
    pub entries: Vec<Entry>,
    pub active: usize,
    /// Whether the menu is open.
    pub open: bool,
    /// The machine whose profiles they are, as "on two-a", if there are
    /// several.
    pub machine: Option<String>,
}

impl IndicatorState {
    /// The indicator of `all`'s profiles with `active`'s shown, if there
    /// are profiles to switch between.
    pub fn of(all: &SidebarModel, active: Option<&str>, open: bool) -> Option<Self> {
        let active = active.filter(|_| all.multi())?;
        Some(Self {
            active: all.profiles.iter().position(|p| p.id == active)?,
            entries: entries(all),
            open,
            machine: None,
        })
    }

    /// What the tooltip of `entry` says: its name, its machine and how many
    /// agents it has.
    fn tip(&self, entry: &Entry) -> String {
        match &self.machine {
            Some(machine) => format!("{} {machine} · {}", entry.label, entry.count()),
            None => format!("{} · {}", entry.label, entry.count()),
        }
    }
}

/// The indicator's height.
pub const INDICATOR: f32 = 30.;

/// The sidebar's row of profiles: the name of the one shown, which opens
/// the menu, and a dot for each other, which switches to it. An amber
/// badge on a dot says an agent waits there.
pub fn indicator(state: &IndicatorState, on_event: &OnEvent) -> Div {
    div()
        .w_full()
        .h(style::r(INDICATOR))
        .px(style::r(8.))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .children((state.entries.iter().enumerate()).map(|(at, entry)| {
            let tip = state.tip(entry);
            match at == state.active {
                true => shown_profile(entry, tip, state.open, on_event.clone()),
                false => other_profile(entry, tip, on_event.clone()),
            }
        }))
}

fn shown_profile(entry: &Entry, tip: String, open: bool, on_event: OnEvent) -> Stateful<Div> {
    let tip = format!("{tip}. Click to switch");
    div()
        .id("profile-shown")
        .debug_selector(|| "profile-shown".to_owned())
        .children(crate::dev_control::maybe_target(|| "profile-shown"))
        .relative()
        // Its name gives way before the dots do.
        .flex_shrink(100.)
        .min_w(style::r(56.))
        .h(style::r(22.))
        .px(style::r(7.))
        .flex()
        .items_center()
        .justify_center()
        .gap(style::r(7.))
        .rounded(style::radius::R6)
        .cursor_pointer()
        .when(open, |d| d.bg(style::sel()))
        .when(!open, |d| {
            d.hover(|s| s.bg(style::hover()))
                .active(|s| s.bg(style::press()))
        })
        .tooltip_beside(move |_, cx| {
            crate::tooltip::command(tip.clone(), crate::prefix::Cmd::SwitchProfile, cx)
        })
        .on_click(move |_: &ClickEvent, window, cx| {
            on_event(SidebarEvent::ToggleProfileSwitcher, window, cx)
        })
        .child(dot(color(&entry.color), 7.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .ty(style::ty::LABEL)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(style::text())
                .child(SharedString::from(entry.label.clone())),
        )
}

fn other_profile(entry: &Entry, tip: String, on_event: OnEvent) -> Stateful<Div> {
    let id = SharedString::from(format!("profile-dot-{}", entry.id));
    let selector = id.clone();
    let profile = entry.id.clone();
    let own = color(&entry.color);
    // A 5px dot on an 8px disc of the button's colour, which cuts it out of
    // the profile's own.
    let badge = (entry.needs > 0).then(|| {
        div()
            .id("badge")
            .absolute()
            .top(style::r(-4.5))
            .right(style::r(-4.5))
            .size(style::r(8.))
            .rounded_full()
            .bg(style::panel())
            .group_hover(id.clone(), |s| s.bg(style::hover()))
            .group_active(id.clone(), |s| s.bg(style::press()))
            .flex()
            .items_center()
            .justify_center()
            .child(dot(style::wait(), 5.))
    });
    div()
        .id(id.clone())
        .debug_selector(move || selector.to_string())
        .children(crate::dev_control::maybe_target(|| id.clone()))
        .group(id.clone())
        .w(style::r(22.))
        .min_w(style::r(12.))
        .h(style::r(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(style::radius::R6)
        .cursor_pointer()
        .hover(|s| s.bg(style::hover()))
        .active(|s| s.bg(style::press()))
        .tooltip_beside(move |_, cx| crate::tooltip::text(tip.clone(), cx))
        .on_click(move |_: &ClickEvent, window, cx| {
            on_event(SidebarEvent::SwitchProfile(profile.clone()), window, cx)
        })
        .child(
            dot(style::alpha(own, 0.5), 7.)
                .relative()
                .group_hover(id, move |s| s.bg(own))
                .children(badge),
        )
}

/// The dot and label of `profile`, for a row of a profile other than
/// the one `shown`; `None` for the shown profile's, an unknown one's, or
/// with fewer than two profiles.
pub fn mark(all: &SidebarModel, shown: Option<&str>, profile: Option<&str>) -> Option<Div> {
    let profile = all
        .profile(profile?)
        .filter(|p| all.multi() && Some(p.id.as_str()) != shown)?;
    Some(
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(style::r(4.))
            .child(dot(color(&profile.color), 6.))
            .child(SharedString::from(profile.label.clone())),
    )
}

/// The toggle that adds the other profiles' rows to a list of the shown
/// profile's, accented while on.
pub fn all_profiles_toggle(
    id: &'static str,
    on: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(style::r(24.))
        .px(style::r(8.))
        .flex()
        .items_center()
        .rounded(style::radius::R6)
        .border_1()
        .ty(style::ty::LABEL)
        .cursor_pointer()
        .when(on, |d| {
            d.bg(style::alpha(style::accent(), 0.14))
                .border_color(style::alpha(style::accent(), 0.4))
                .text_color(style::accent())
        })
        .when(!on, |d| {
            d.border_color(style::border())
                .text_color(style::muted())
                .hover(|s| s.bg(style::hover()).text_color(style::text()))
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_: &ClickEvent, window, cx| on_click(window, cx))
        .child("All profiles")
}

fn dot(color: Rgba, size: f32) -> Div {
    div()
        .flex_none()
        .size(style::r(size))
        .rounded_full()
        .bg(color)
}

fn keycap(key: &'static str) -> Div {
    div()
        .min_w(style::r(17.))
        .px(style::r(4.))
        .flex()
        .justify_center()
        .rounded(style::radius::R4)
        .border_1()
        .border_color(style::edge())
        .bg(style::panel2())
        .ty(style::ty::MICRO)
        .font_weight(FontWeight::MEDIUM)
        .text_color(style::muted())
        .child(key)
}

/// The profile switcher's drop shadows, matching GPUI's `shadow_lg` geometry
/// while following the active colour scheme.
fn switcher_shadows() -> Vec<gpui::BoxShadow> {
    chasm_ui::shadow_lg()
}

/// A profile's `#rrggbb`, or the accent if it can't be read.
fn color(hex: &str) -> Rgba {
    hex.strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .map_or_else(style::accent, gpui::rgb)
}
