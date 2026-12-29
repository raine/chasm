//! A swipe sideways over the sidebar's rows switches profile. The page of
//! the profile shown follows the fingers, with the next one's beside it: a
//! picture, as only the profile shown has rows that act. It stays until
//! chasmd shows that profile, whose rows then take its place.

use std::collections::HashMap;

use chasm_ui::swipe::{Packet, Side, Swipe};
use gpui::{
    Bounds, DispatchPhase, Div, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, LayoutId, Pixels, ScrollDelta, ScrollEvent, SharedString, Stateful,
    TouchPhase,
};

use super::*;

/// The page of the profile shown, and the one a swipe brings beside it.
#[derive(Default)]
pub(super) struct Pages {
    /// The profile whose page it is.
    pub shown: Option<String>,
    swipe: Swipe,
    /// The profile a swipe let go of waits for.
    swiping_to: Option<String>,
    pub beside: Option<Beside>,
    /// How the profiles shown before were left.
    as_left: HashMap<String, AsLeft>,
}

/// What only a profile's `Workspace` says of its rows.
#[derive(Clone, Default)]
struct AsLeft {
    folds: Folds,
    worktree: Option<WorktreeRef>,
    selected: Option<Selection>,
}

/// Another profile's page beside the one shown: the one a swipe brings
/// in, or the one left behind as it slides off.
pub(super) struct Beside {
    profile: String,
    list: ListState,
    listed: Listed,
    inputs: SidebarInputs,
}

impl Beside {
    fn new(
        profile: &str,
        left: AsLeft,
        shell: &Shell,
        inputs: &SidebarInputs,
        dismiss: Rc<dyn Fn(&mut App)>,
        cx: &App,
    ) -> Self {
        let model = Rc::new(shell.all.scoped_with(profile, None));
        let order = SidebarOrder {
            held: None,
            ..inputs.order.clone()
        };
        let (rev, _, _, strays, _, _, busy, compact, _) = shell.list_key(cx);
        let (folds, worktree) = (left.folds.clone(), left.worktree.clone());
        let automation = (left.selected)
            .filter(|s| matches!(s, Selection::Automation { .. }))
            .and_then(|page| model.project_of(page).cloned());
        let key = (
            rev,
            folds,
            worktree,
            strays,
            order.clone(),
            None,
            busy,
            compact,
            automation,
        );
        let landed = sidebar::merge::landed(&model, shell.host.id());
        let listed = build_listed_of(model, key, shell, cx).under_automations();
        let list = rows_list(dismiss);
        list.splice(0..0, listed.keys.len());
        Self {
            profile: profile.to_owned(),
            list: list.with_uniform_item_height(px(ROW_HINT) * chasm_ui::theme::zoom(cx)),
            listed,
            inputs: SidebarInputs {
                folds: left.folds,
                worktree: left.worktree,
                selected: left.selected,
                order,
                landed,
                ..picture(inputs.clone())
            },
        }
    }

    /// The page, `offset` from beside the one shown.
    pub fn render(
        &self,
        offset: f32,
        hooks: &peek::Hooks,
        now_ms: i64,
        idle_stop: sidebar::IdleStop,
        cx: &App,
    ) -> Stateful<Div> {
        let on_event: sidebar::OnEvent = Rc::new(|_, _, _| {});
        let rows = Rows {
            port_hint: Rc::new(|_, _, _| String::new()),
            listing: self.listed.listing.clone(),
            items: self.listed.items.clone(),
            hooks: peek::Hooks {
                shown: None,
                ..hooks.clone()
            },
            on_event: on_event.clone(),
            now_ms,
            idle_stop,
            inputs: self.inputs.clone(),
            reveal: None,
            handover: None,
        };
        let list = sidebar::list_style(list(self.list.clone(), move |ix, window, _| {
            rows.row(ix, window)
        }));
        let attention = &self.listed.listing.borrow_dependent().attention;
        let page = sidebar::picture_page(attention, list.into_any_element(), cx)
            .child(chasm_ui::scroll_edges::scroll_edges(
                "shell-sidebar-view-edges",
                &self.list,
            ))
            .child(div().absolute().inset_0().occlude());
        let side = if offset > 0. { -1. } else { 1. };
        lay_out(page, Some(&self.profile), side, offset)
    }
}

/// `inputs` without what the pointer and the keys do to the rows shown.
fn picture(inputs: SidebarInputs) -> SidebarInputs {
    SidebarInputs {
        chosen: Vec::new(),
        chosen_worktrees: Vec::new(),
        peek: None,
        drop: None,
        worktree_drop: None,
        tab_drop: None,
        renaming: None,
        github_open: None,
        ..inputs
    }
}

/// Lays `profile`'s `page` out `side` pages and `offset` from the middle.
/// Its id is the profile's, so what its elements keep, such as fades, goes
/// along when it changes sides.
pub(super) fn lay_out(page: Div, profile: Option<&str>, side: f32, offset: f32) -> Stateful<Div> {
    let id = format!("sidebar-page-{}", profile.unwrap_or_default());
    let selector = id.clone();
    page.id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .absolute()
        .top_0()
        .left(relative(side))
        .ml(px(offset))
        .size_full()
}

impl SidebarView {
    /// Takes the page of the profile `shell` shows now, if it is another:
    /// the one beside, if the swipe went on to it. Returns whether the
    /// profile changed.
    pub(super) fn follow_profile(&mut self, shell: &Shell, cx: &App) -> bool {
        if self.pages.shown == shell.profile {
            return false;
        }
        *self.bounce.borrow_mut() = Bounce::default();
        let last = std::mem::replace(&mut self.pages.shown, shell.profile.clone());
        let drawn = last.zip(self.measured.take().map(picture));
        if let Some((last, inputs)) = &drawn {
            let left = AsLeft {
                folds: inputs.folds.clone(),
                worktree: inputs.worktree.clone(),
                selected: inputs.selected,
            };
            self.pages.as_left.insert(last.clone(), left);
        }
        self.handover = None;
        let swiping_to = self.pages.swiping_to.take();
        let beside = self.pages.beside.take();
        let shown = self.pages.shown.as_deref();
        let swiped = shown.is_some() && swiping_to.as_deref() == shown;
        let Some((profile, inputs)) = drawn.filter(|_| swiped) else {
            self.pages.swipe.rest(cx.background_executor().now());
            return true;
        };
        let (list, listed) = match beside.filter(|b| Some(b.profile.as_str()) == shown) {
            Some(beside) => (beside.list, Some(beside.listed)),
            None => (rows_list(self.dismiss_cards.clone()), None),
        };
        self.attention_line = listed.as_ref().is_some_and(|listed| {
            let attention = &listed.listing.borrow_dependent().attention;
            attention.needs_you + attention.unread > 0
        });
        let list = std::mem::replace(&mut self.list, list);
        let listed = std::mem::replace(&mut self.listed, listed);
        self.pages.beside = listed.map(|listed| Beside {
            profile,
            list,
            listed,
            inputs,
        });
        self.pages.swipe.arrived();
        true
    }

    /// Moves the page on, and has the one it uncovers beside it. Returns
    /// how far off its place it is.
    pub(super) fn move_page(
        &mut self,
        shell: &Shell,
        inputs: &SidebarInputs,
        window: &mut Window,
        cx: &App,
    ) -> f32 {
        let now = cx.background_executor().now();
        let Pages {
            swipe,
            swiping_to,
            beside,
            as_left,
            ..
        } = &mut self.pages;
        if inputs.still && !swipe.held() {
            swipe.rest(now);
            *swiping_to = None;
        }
        if swipe.step(now) {
            window.request_animation_frame();
        }
        let offset = if inputs.still { 0. } else { swipe.offset() };
        let side = match offset {
            0. if swipe.held() && !inputs.still => return offset,
            0. => None,
            _ if offset < 0. => Some(Side::Next),
            _ => Some(Side::Previous),
        };
        let profile =
            side.and_then(|side| swiping_to.as_deref().or_else(|| shell.profile_beside(side)));
        if beside.as_ref().map(|b| b.profile.as_str()) != profile {
            let dismiss = self.dismiss_cards.clone();
            *beside = profile.map(|profile| {
                let left = as_left.get(profile).cloned().unwrap_or_default();
                Beside::new(profile, left, shell, inputs, dismiss.clone(), cx)
            });
        }
        offset
    }

    /// How far off its place the page is, and whose is beside it.
    #[cfg(test)]
    pub fn page_at(&self) -> (f32, Option<&str>) {
        let beside = self.pages.beside.as_ref();
        (
            self.pages.swipe.offset(),
            beside.map(|b| b.profile.as_str()),
        )
    }

    /// Lets a page that went for a switch come back.
    pub(super) fn page_back(&mut self, cx: &mut Context<Self>) {
        if self.pages.swiping_to.take().is_some() {
            self.pages.swipe.back(cx.background_executor().now());
            cx.notify();
        }
    }

    /// Wraps the pages so its scroll listener runs before `ListBounce` while
    /// its hitbox sits above `Beside`'s occlusion.
    pub(super) fn swipe_area(this: WeakEntity<Self>, child: impl IntoElement) -> impl IntoElement {
        SwipeArea {
            this,
            child: child.into_any_element(),
        }
    }

    /// Handles a packet of the trackpad, `over` the pages or not. Returns
    /// whether it was a swipe's.
    fn swiped(
        &mut self,
        event: &ScrollEvent,
        over: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        let (ScrollDelta::Pixels(delta), Some(shell)) = (event.delta, self.shell.upgrade()) else {
            return false;
        };
        let now = cx.background_executor().now();
        let Pages {
            swipe, swiping_to, ..
        } = &mut self.pages;
        let held = swipe.held();
        // Fingers that hold the page keep it wherever the pointer goes.
        if !over && (!held || event.touch_phase == TouchPhase::Started) {
            swipe.forget(now);
            if held {
                cx.notify();
            }
            return false;
        }
        // Leave a vertically stretched list to its rubber band until it settles.
        if !held && self.bounce.borrow().offset() != 0. {
            swipe.forget(now);
            return false;
        }
        let sides = (shell.read(cx).swipe_sides(cx)).filter(|_| swiping_to.is_none());
        let packet = swipe.packet(delta, event.touch_phase, width, sides, now);
        if held || swipe.held() {
            cx.notify();
        }
        if !held && swipe.held() {
            *self.bounce.borrow_mut() = Bounce::default();
            (self.dismiss_cards)(cx);
        }
        if let Packet::Released(Some(side)) = packet {
            *swiping_to = shell.update(cx, |shell, cx| {
                let profile = shell.profile_beside(side)?.to_owned();
                shell.choose_profile(&profile, cx);
                shell.switch_pending().then_some(profile)
            });
            if swiping_to.is_none() {
                swipe.back(now);
            }
        }
        packet != Packet::Passed
    }
}

/// Wraps the pages container so horizontal swipes intercept scroll packets
/// before [`ListBounce`], while its hitbox stays above [`Beside`]'s occlusion.
struct SwipeArea {
    this: WeakEntity<SidebarView>,
    child: AnyElement,
}

impl Element for SwipeArea {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.child.prepaint(window, cx);
        // Inserted after the pages so `Beside`'s occlusion doesn't cover it
        // while floating menus painted later still do.
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let hitbox = hitbox.id;
        let this = self.this.clone();
        // Registered before the pages paint so `Swipe` sees scroll packets
        // before `ListBounce` consumes the gesture's start and end.
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let over = hitbox.should_handle_scroll(window);
            let width = f32::from(bounds.size.width);
            let taken = this.update(cx, |this, cx| this.swiped(event, over, width, cx));
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        self.child.paint(window, cx);
    }
}
