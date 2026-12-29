//! Rubber band at the ends of a list, as `NSScrollView` does it. The list
//! keeps its clamped position; only its painted content moves past an edge.
//!
//! Copied from aven (`crates/aven-desktop/src/bounce.rs`); see
//! `VENDORED.md`. The gesture handling and physics are adapted from
//! `gpui-base`'s `scroll_bounce` and `overscroll` modules (Apache-2.0).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, ContentMask, DispatchPhase, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, ListState, OngoingScroll,
    Pixels, ScrollDelta, ScrollEvent, TouchPhase, Window, point, px,
};

/// Fraction of scroll travel the stretched edge follows at first.
const TRACKING: f32 = 0.075;
/// How far the edge can go past its end, stretched or thrown.
const MAX_STRETCH: f32 = 36.;
/// Undamped angular frequency of the critically damped return.
const OMEGA: f32 = 12.5;

/// A pause without packets that ends a gesture. Momentum arrives once per
/// frame with no phase of its own, so a pause marks the end of its stream.
pub(crate) const GESTURE_GAP: Duration = Duration::from_millis(250);

/// The fraction of the content's speed the edge carries when the content runs
/// into it or a finger lets go of it.
const CARRY: f32 = 0.31;

/// A finger that sends nothing for this long before lifting has stopped: it
/// lets go of the edge with no speed.
const STILL: Duration = Duration::from_millis(50);

/// The interval assumed for the first packet of a stream.
const FRAME: f32 = 1. / 60.;

/// How far back the stream's speed is read. Packets carry no timestamp, so a
/// slow frame hands over several at once; read over a span, their distance
/// still spreads over the time they took.
const SPEED_SPAN: Duration = Duration::from_millis(50);

/// How near its end a gpui list's scrollbar offset counts as the end.
const END_SNAP: f32 = 1.;

/// The most a packet's unused part can be and still be rounding.
const ROUNDING: f32 = 0.01;

/// The largest outward speed, at most `speed`, that lets an edge at `position`
/// go no farther out than `MAX_STRETCH`.
fn limit_throw(position: f32, speed: f32) -> f32 {
    let peak = |speed: f32| {
        if speed <= OMEGA * position {
            position
        } else {
            speed / OMEGA * (OMEGA * position / speed - 1.).exp()
        }
    };
    if peak(speed) <= MAX_STRETCH {
        return speed;
    }
    let (mut low, mut high) = (0., speed);
    for _ in 0..24 {
        let mid = (low + high) / 2.;
        if peak(mid) <= MAX_STRETCH {
            low = mid;
        } else {
            high = mid;
        }
    }
    low
}

/// The stretch past an edge and its return.
#[derive(Default)]
struct Physics {
    position: f32,
    velocity: f32,
    dragging: bool,
    extent: f32,
}

impl Physics {
    fn is_moving(&self) -> bool {
        !self.dragging && (self.position != 0. || self.velocity != 0.)
    }

    fn offset(&self) -> f32 {
        if self.dragging {
            let extent = self.extent.max(1.);
            let stretch = self.position * TRACKING / (1. + TRACKING * self.position.abs() / extent);
            // Follows the stretch closely at first, then eases into the limit.
            MAX_STRETCH * (stretch / MAX_STRETCH).tanh()
        } else {
            self.position
        }
    }

    fn begin(&mut self, extent: f32) {
        let offset = self.offset();
        // A displaced edge keeps the extent it was stretched under, so the
        // finger lands where the edge is even if the viewport has resized.
        if offset == 0. || self.extent <= 0. {
            self.extent = extent.max(1.);
        }
        // Invert the curves so grabbing a returning edge is continuous.
        let stretch = MAX_STRETCH * (offset / MAX_STRETCH).clamp(-0.999, 0.999).atanh();
        self.position = stretch / (TRACKING * (1. - stretch.abs() / self.extent).max(0.01));
        self.velocity = 0.;
        self.dragging = true;
    }

    /// Applies finger travel and returns the part that crosses back over the
    /// edge into the content.
    fn pull(&mut self, delta: f32) -> f32 {
        let previous = self.position;
        let next = previous + delta;
        if previous != 0. && previous.signum() != next.signum() {
            self.position = 0.;
            next
        } else {
            self.position = next;
            0.
        }
    }

    /// Lets go of the edge: from wherever it is, it returns at full speed and
    /// carries `velocity` outward on the way. Its path is
    /// `(x + velocity * t) * e^(-ωt)`, so it never crosses the boundary.
    fn let_go(&mut self, velocity: f32) {
        self.position = self.offset();
        self.dragging = false;
        let outward = if self.position * velocity >= 0. {
            velocity
        } else {
            0.
        };
        let outward = outward.signum() * limit_throw(self.position.abs(), outward.abs());
        self.velocity = outward - OMEGA * self.position;
    }

    /// Exact critically damped spring integration, independent of refresh rate.
    fn step(&mut self, seconds: f32) -> bool {
        if self.dragging || (self.position == 0. && self.velocity == 0.) {
            return false;
        }
        let decay = (-OMEGA * seconds).exp();
        let c = self.velocity + OMEGA * self.position;
        self.position = (self.position + c * seconds) * decay;
        self.velocity = (self.velocity - OMEGA * c * seconds) * decay;
        if self.position.abs() < 0.1 && self.velocity.abs() < 1. {
            self.position = 0.;
            self.velocity = 0.;
            false
        } else {
            true
        }
    }
}

/// Displacement of a list past its ends, or of a page on its way to its place.
#[derive(Default)]
pub struct Bounce {
    physics: Physics,
    sampled_at: Option<Instant>,
    last_packet_at: Option<Instant>,
    /// When the stream last moved, and how fast, in pixels per second.
    moved_at: Option<Instant>,
    velocity: f32,
    /// The packets that moved within the last `SPEED_SPAN`, and the one before
    /// them, which marks where the span starts.
    moves: Vec<(Instant, f32)>,
    /// A finger rests on the trackpad but has not moved since it touched.
    resting: bool,
    /// The edge already answered the rest of this gesture. The momentum that
    /// follows still scrolls the content back, but no longer moves the edge.
    spent: bool,
    ongoing_scroll: OngoingScroll,
    /// Where the list sits, as last laid out, whatever its stretch.
    bounds: Bounds<Pixels>,
}

impl Bounce {
    /// How far the content is drawn from where it scrolled to. Positive moves
    /// it down, past the top.
    pub fn offset(&self) -> f32 {
        self.physics.offset()
    }

    /// Where the list sits, as last laid out. Its
    /// `ListState::viewport_bounds` move with its stretch instead.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    /// Content let go of `from` past its end at `now`, on its way back.
    pub(crate) fn returning(from: f32, now: Instant) -> Self {
        let mut bounce = Self {
            sampled_at: Some(now),
            ..Self::default()
        };
        bounce.physics.position = from;
        bounce.physics.let_go(0.);
        bounce
    }

    fn start_gesture(&mut self) {
        self.spent = false;
        self.velocity = 0.;
        self.moves.clear();
    }

    /// Tracks the stream's speed from packets that moved.
    fn sample(&mut self, dy: f32, now: Instant) {
        if dy == 0. {
            return;
        }
        if self.moves.last().is_some_and(|&(_, last)| last * dy < 0.) {
            self.moves.clear();
        }
        self.moves.push((now, dy));
        let start = self
            .moves
            .iter()
            .rposition(|&(at, _)| now.saturating_duration_since(at) > SPEED_SPAN)
            .unwrap_or(0);
        self.moves.drain(..start);
        let (first, _) = self.moves[0];
        let seconds = now.saturating_duration_since(first).as_secs_f32();
        self.velocity = if seconds > 0. && self.moves.len() > 1 {
            self.moves[1..].iter().map(|&(_, dy)| dy).sum::<f32>() / seconds
        } else {
            // The first packet, or several handed over at once.
            self.moves.iter().map(|&(_, dy)| dy).sum::<f32>() / FRAME
        };
        self.moved_at = Some(now);
    }

    /// How fast the stream moves, in pixels per second: not at all once the
    /// finger has stopped.
    pub(crate) fn speed(&self, now: Instant) -> f32 {
        let moving = self
            .moved_at
            .is_some_and(|at| now.saturating_duration_since(at) < STILL);
        if moving { self.velocity } else { 0. }
    }

    /// Handles one vertical packet of `dy` over a viewport `extent` tall.
    /// `scroll` moves the content and returns how much of `dy` it used.
    /// Returns whether the stretch changed.
    pub(crate) fn packet(
        &mut self,
        dy: f32,
        phase: TouchPhase,
        extent: f32,
        now: Instant,
        mut scroll: impl FnMut(f32) -> f32,
    ) -> bool {
        let before = self.offset();
        let mut thrown = false;
        let gap = self
            .last_packet_at
            .replace(now)
            .map(|at| now.saturating_duration_since(at))
            .filter(|gap| *gap < GESTURE_GAP);
        // A finger resting on the trackpad sends nothing, however long it
        // holds the edge; only its own `Ended` lets go. A pause ends the rest.
        if gap.is_none() && !self.physics.dragging {
            self.start_gesture();
            self.moved_at = None;
        }
        self.sample(dy, now);
        if phase == TouchPhase::Started {
            // Grab the edge, a returning one included, where it is.
            self.physics.begin(extent);
            self.spent = false;
            self.resting = dy == 0.;
        } else if dy != 0. {
            self.resting = false;
        } else if self.resting && self.physics.dragging {
            // A finger that touches and lifts without moving cancels its
            // gesture, which arrives as a move of nothing.
            self.resting = false;
            self.physics.let_go(0.);
            self.spent = self.offset() != 0.;
            if self.spent {
                self.sampled_at = Some(now);
            }
            return self.physics.is_moving();
        }
        if self.physics.dragging {
            // A stretched edge takes the packet first; only what crosses back
            // over the edge scrolls the content.
            let rest = if self.offset() != 0. {
                self.physics.pull(dy)
            } else {
                dy
            };
            if rest != 0. {
                let unused = rest - scroll(rest);
                if unused.abs() > ROUNDING {
                    self.physics.pull(unused);
                }
            }
            if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                // Only an edge held past its end carries the finger's speed.
                let velocity = if self.offset() != 0. {
                    self.speed(now)
                } else {
                    0.
                };
                self.physics.let_go(velocity * CARRY);
                thrown = true;
                self.spent = self.offset() != 0.;
            }
        } else if self.spent {
            // Momentum after the edge answered: back into the content it
            // scrolls; against the edge it has nothing left to move.
            scroll(dy);
        } else {
            // Momentum or phaseless precise scrolling: when the content runs
            // into the edge it throws the edge as fast as it arrived, once.
            let unused = dy - scroll(dy);
            if unused.abs() > ROUNDING {
                self.physics.let_go(self.velocity * CARRY);
                thrown = true;
                self.spent = true;
            }
        }
        let changed = (thrown && self.physics.is_moving()) || self.offset() != before;
        // Start the clock when the edge starts moving, and again when it is
        // let go; a packet arriving while it moves keeps the time since the
        // last frame.
        if thrown || (changed && self.sampled_at.is_none()) {
            self.sampled_at = Some(now);
        }
        changed
    }

    /// Advances the return to `now`. Returns whether it is still moving.
    pub(crate) fn step(&mut self, now: Instant) -> bool {
        let elapsed = self
            .sampled_at
            .replace(now)
            .map_or(0., |at| now.saturating_duration_since(at).as_secs_f32());
        let moving = self.physics.step(elapsed);
        if !moving {
            self.sampled_at = None;
        }
        moving
    }

    /// Lets go of an edge held by a gesture that something else has taken
    /// over, so that it never sees the gesture end. Returns whether the
    /// edge is now moving back.
    pub fn release(&mut self) -> bool {
        if !self.physics.dragging {
            return false;
        }
        self.resting = false;
        self.physics.let_go(0.);
        self.spent = self.offset() != 0.;
        self.physics.is_moving()
    }

    /// Drops any stretch at once.
    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Where a list scrolled `top` down a range of `max` lands when the content
/// moves by `dy` (positive moves it down), and how much of `dy` it used.
fn scroll_within(top: f32, max: f32, dy: f32) -> (f32, f32) {
    let requested = top - dy;
    let next = requested.clamp(0., max);
    // Only clamping leaves unused input; subtraction can leave a rounding
    // residue inside the list.
    let used = if next == requested { dy } else { top - next };
    (next, used)
}

/// Has a list that scrolled up by `event` leave its end for good, however
/// little it moved: a list following its end would go back to one within
/// `END_SNAP` on its next layout, so a slow swipe would never get away. Call
/// it once the list has handled the event, as a handler around it does.
/// [`ListBounce`] does this itself.
pub fn leave_end(list: &ListState, event: &ScrollEvent, window: &Window) {
    let viewport = list.viewport_bounds().size;
    let delta = event.delta.pixel_delta(window.line_height(), viewport);
    if delta.y <= px(0.) || list.is_following_tail() {
        return;
    }
    let past_snap = list.max_offset_for_scrollbar().y - px(END_SNAP + 0.5);
    if past_snap > px(0.) && -list.scroll_px_offset_for_scrollbar().y > past_snap {
        list.set_offset_from_scrollbar(point(px(0.), -past_snap));
    }
}

/// Wraps a list, takes over its trackpad input and stretches it at both ends.
/// Wheel notches, and every scroll under Reduce Motion, reach the list (or a
/// scroller inside it) as usual and never stretch it.
///
/// A list that measures its rows lazily may look scrolled to its top while
/// rows above are still unmeasured; that false top does not stretch.
///
/// The list's own scroll handler hears only of the scrolling left to the
/// list; [`Self::on_scroll`] hears of the rest.
pub struct ListBounce {
    id: ElementId,
    state: Rc<RefCell<Bounce>>,
    list: ListState,
    on_scroll: Option<ScrollHandler>,
    child: AnyElement,
}

type ScrollHandler = Rc<dyn Fn(&mut Window, &mut App)>;

impl ListBounce {
    pub fn new(
        id: impl Into<ElementId>,
        state: Rc<RefCell<Bounce>>,
        list: ListState,
        child: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            state,
            list,
            on_scroll: None,
            child: child.into_any_element(),
        }
    }

    /// Calls `handler` when trackpad input moves the list or stretches it.
    pub fn on_scroll(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_scroll = Some(Rc::new(handler));
        self
    }
}

impl Element for ListBounce {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
        let offset = {
            let mut state = self.state.borrow_mut();
            if cx.reduce_motion() || self.list.max_offset_for_scrollbar().y <= px(0.) {
                state.reset();
            }
            if state.step(cx.background_executor().now()) {
                window.request_animation_frame();
            }
            state.bounds = bounds;
            state.offset()
        };
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.with_element_offset(point(px(0.), px(offset)), |window| {
                self.child.prepaint(window, cx);
            });
        });
        hitbox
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
        // Registered before the list's own handler, so it runs after it, for
        // what is left to the list below.
        let list = self.list.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, _| {
            if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                leave_end(&list, event, window);
            }
        });
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.child.paint(window, cx);
        });
        let state = self.state.clone();
        let list = self.list.clone();
        let height = f32::from(bounds.size.height);
        let view = window.current_view();
        let on_scroll = self.on_scroll.clone();
        // Registered after the list's rows, so a scroller inside a row that
        // captures the event first keeps it from stretching the list.
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                return;
            }
            let mut state = state.borrow_mut();
            if cx.reduce_motion() || matches!(event.delta, ScrollDelta::Lines(_)) {
                let displaced = state.offset() != 0.;
                state.reset();
                if displaced {
                    cx.notify(view);
                }
                return;
            }
            let mut delta = event
                .delta
                .pixel_delta(window.line_height(), list.viewport_bounds().size);
            state.ongoing_scroll.filter(&mut delta, event.touch_phase);
            if list.max_offset_for_scrollbar().y <= px(0.) {
                state.reset();
                return;
            }
            if delta.x.abs() > delta.y.abs() {
                return;
            }
            let moved = Cell::new(false);
            let scroll = |dy: f32| {
                let max = f32::from(list.max_offset_for_scrollbar().y);
                // At its end the list may report an offset past its range.
                let top = if list.is_following_tail() || list.is_scrolled_to_end() == Some(true) {
                    max
                } else {
                    (-f32::from(list.scroll_px_offset_for_scrollbar().y)).min(max)
                };
                let (mut next, used) = scroll_within(top, max, dy);
                if dy > 0. && next > max - END_SNAP {
                    // The list puts a position this close to its end back at
                    // the end, so leaving the end goes past the snap at once.
                    next = (max - END_SNAP - 0.5).max(0.);
                }
                if next != top {
                    // Reaching the end resumes a list's tail following.
                    list.set_offset_from_scrollbar(point(px(0.), px(-next)));
                    moved.set(true);
                }
                let clamped = used != dy;
                if clamped && next == 0. && list.logical_scroll_top().item_ix != 0 {
                    // Rows above are unmeasured; the next layout measures them.
                    return dy;
                }
                let last = list.item_count().saturating_sub(1);
                if clamped
                    && next == max
                    && !list.is_following_tail()
                    && list.bounds_for_item(last).is_none()
                {
                    // Rows below are unmeasured, as above.
                    return dy;
                }
                used
            };
            let now = cx.background_executor().now();
            let changed = state.packet(f32::from(delta.y), event.touch_phase, height, now, scroll);
            drop(state);
            cx.stop_propagation();
            if changed || moved.get() {
                if let Some(on_scroll) = &on_scroll {
                    on_scroll(window, cx);
                }
                cx.notify(view);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXTENT: f32 = 600.;

    /// Runs the return until it settles; says how long it took and how far
    /// out the edge went.
    fn settle(bounce: &mut Bounce, mut now: Instant) -> (Duration, f32) {
        let start = now;
        let mut peak = bounce.offset().abs();
        while bounce.step(now) {
            peak = peak.max(bounce.offset().abs());
            now += Duration::from_millis(16);
            assert!(now - start < Duration::from_secs(3), "never settles");
        }
        (now - start, peak)
    }

    /// A list at its top: it can only scroll content up (negative `dy`).
    fn at_top(dy: f32) -> f32 {
        scroll_within(0., 1000., dy).1
    }

    #[test]
    fn a_finger_pulling_past_the_top_stretches_and_springs_back() {
        let mut bounce = Bounce::default();
        let mut now = Instant::now();
        bounce.packet(0., TouchPhase::Started, EXTENT, now, at_top);
        for _ in 0..20 {
            now += Duration::from_millis(16);
            assert!(bounce.packet(20., TouchPhase::Moved, EXTENT, now, at_top));
        }
        let stretched = bounce.offset();
        assert!(stretched > 0. && stretched <= MAX_STRETCH, "{stretched}");
        now += Duration::from_millis(16);
        bounce.packet(0., TouchPhase::Ended, EXTENT, now, at_top);
        let (took, peak) = settle(&mut bounce, now);
        assert_eq!(bounce.offset(), 0.);
        assert!(peak <= MAX_STRETCH + 0.5, "{peak}");
        assert!(took < Duration::from_secs(1), "{took:?}");
    }

    #[test]
    fn momentum_into_an_edge_throws_it_once() {
        let mut bounce = Bounce::default();
        let mut now = Instant::now();
        // Momentum packets with no phase of their own, the content at its end.
        assert!(bounce.packet(40., TouchPhase::Moved, EXTENT, now, at_top));
        assert!(bounce.physics.is_moving());
        now += Duration::from_millis(16);
        bounce.step(now);
        let after_first = bounce.offset();
        // The rest of the stream does not throw the edge again.
        assert!(!bounce.packet(38., TouchPhase::Moved, EXTENT, now, at_top));
        assert_eq!(bounce.offset(), after_first);
        let (_, peak) = settle(&mut bounce, now);
        assert!(peak > 0. && peak <= MAX_STRETCH + 0.5, "{peak}");
        assert_eq!(bounce.offset(), 0.);
    }

    #[test]
    fn an_edge_caught_by_a_gesture_taken_elsewhere_still_returns() {
        let mut bounce = Bounce::default();
        let mut now = Instant::now();
        bounce.packet(40., TouchPhase::Moved, EXTENT, now, at_top);
        now += Duration::from_millis(48);
        bounce.step(now);
        assert!(bounce.offset() > 0.);
        // A new gesture catches the returning edge, then a scroller inside
        // the list takes it.
        now += Duration::from_millis(16);
        bounce.packet(0., TouchPhase::Started, EXTENT, now, at_top);
        assert!(!bounce.step(now), "the caught edge moved");
        assert!(bounce.release());
        settle(&mut bounce, now);
        assert_eq!(bounce.offset(), 0.);
        assert!(!bounce.release());
    }

    /// How a list following its end gets its scrolling.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Way {
        Bounced,
        Reduced,
        Plain,
    }

    struct Tail {
        way: Way,
        list: ListState,
        bounce: Rc<RefCell<Bounce>>,
        /// The last row's height, which grows as an agent streams.
        last: f32,
    }

    impl gpui::Render for Tail {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            use gpui::{InteractiveElement as _, ParentElement as _, Styled as _, div};
            let last = self.last;
            let rows = gpui::list(self.list.clone(), move |ix, _, _| {
                let height = if ix == 13 { last } else { 50. };
                div().h(px(height)).w_full().into_any_element()
            })
            .size_full()
            .pb(px(24.));
            let list = self.list.clone();
            match self.way {
                Way::Plain => div()
                    .size_full()
                    .on_scroll(move |event, window, _| leave_end(&list, event, window))
                    .child(rows),
                _ => div().size_full().child(ListBounce::new(
                    "bounce",
                    self.bounce.clone(),
                    list,
                    rows,
                )),
            }
        }
    }

    /// A frame is drawn after each small packet, as on a trackpad.
    #[gpui::test]
    fn a_slow_swipe_leaves_the_end_and_adds_up(cx: &mut gpui::TestAppContext) {
        use gpui::{FollowMode, ListAlignment};
        for way in [Way::Bounced, Way::Reduced, Way::Plain] {
            cx.update(|cx| cx.set_reduce_motion(way == Way::Reduced));
            let (view, mut cx) = cx.add_window_view(|_, _| {
                let list = ListState::new(14, ListAlignment::Bottom, px(600.));
                list.set_follow_mode(FollowMode::Tail);
                Tail {
                    way,
                    list,
                    bounce: Rc::default(),
                    last: 50.,
                }
            });
            let cx = &mut cx;
            cx.simulate_resize(gpui::size(px(400.), px(300.)));
            cx.run_until_parked_with_frame();
            let list = view.read_with(cx, |view, _| view.list.clone());
            let swipe = |cx: &mut gpui::VisualTestContext, dy: f32| {
                cx.simulate_event(ScrollEvent {
                    position: point(px(200.), px(150.)),
                    delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                    touch_phase: TouchPhase::Moved,
                    ..Default::default()
                });
                cx.run_until_parked_with_frame();
            };
            let top = || -f32::from(list.scroll_px_offset_for_scrollbar().y);
            assert!(list.is_following_tail(), "{way:?}");
            // 14 rows, the first growth and the padding, in a window of 300.
            let end = 14. * 50. + 10. + 24. - 300.;
            for n in 0..30 {
                // The last row grows meanwhile.
                view.update(cx, |view, cx| {
                    view.last += 10.;
                    view.list.remeasure_items(13..14);
                    cx.notify();
                });
                let before = if n == 0 { end } else { top() };
                swipe(cx, 0.2 + 0.2 * (n % 5) as f32);
                assert!(!list.is_following_tail(), "{way:?}: packet {n}");
                assert!(top() < before + 10., "{way:?}: packet {n}");
            }
            // The first packet counts for 1.5 px, the others for what they are.
            let moved = end - top();
            assert!((17. ..=20.).contains(&moved), "{way:?}: moved {moved}");
            for _ in 0..40 {
                swipe(cx, -10.);
            }
            assert!(list.is_following_tail(), "{way:?}: back at the end");
        }
    }
}
