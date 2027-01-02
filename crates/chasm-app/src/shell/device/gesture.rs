//! Fingers on the device, from the pointer, the scroll wheel and the
//! trackpad.
//!
//! A device takes two fingers at most, and one gesture has them at a time:
//! a press, a scroll or a pinch. Starting one ends the other.

use std::time::{Duration, Instant};

use chasm_device_protocol::{Edge, InputEvent, Point, TouchPhase};

use super::geometry::Shape;

/// After its fingers left the trackpad, a scroll goes on by momentum, whose
/// steps come closer together than this. The device has momentum of its own.
const COAST: Duration = Duration::from_millis(150);
/// A wheel has turned once this long passed since its last notch.
const WHEEL_REST: Duration = Duration::from_millis(80);
/// How often a wheel's finger moves: each of the device's frames.
const FRAME: Duration = Duration::from_millis(16);
/// iOS takes a finger's first step, if it is about this long, to tell that it
/// scrolls, and scrolls by the steps after it only.
const SLOP: f32 = 11.;
/// What of the way left a wheel's finger goes in a frame, and the least. A
/// notch taken in one step would be thrown on by the momentum of that step.
const EASE: f32 = 0.25;
const LEAST_STEP: f32 = 1.;
/// The most it goes in a frame, and the most the trackpad's does: about as
/// fast as a hand is on glass.
const MOST_STEP: f32 = 40.;
const MOST_SWIPE: f32 = 80.;
/// A trackpad's finger goes down once it has this far to go. Fingers that
/// only rest there move less, and which way they went isn't known before.
const LEAST_SWIPE: f32 = 3.;
/// The furthest it is behind the hand. What is beyond that is left out, for
/// the device not to scroll on long after the hand stopped.
const MOST_BEHIND: f32 = 400.;
/// How much of the screen a scroll's finger has before it as it goes down.
/// It goes down further back than the pointer is if need be, but not by more,
/// or it would scroll something else.
const ROOM: f32 = 1. / 3.;
/// How far from the screen's edges a scroll or pinch keeps its fingers, in
/// points: a finger nearer could start one of the system's own gestures.
const INSET: f32 = 30.;
/// How far apart a pinch's fingers start, as a share of the screen's short
/// side, and the nearest they come.
const PINCH_START: f32 = 0.35;
const PINCH_LEAST: f32 = 40.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Gesture {
    None,
    Press {
        /// A second finger mirrors the first around the screen's centre.
        mirrored: bool,
    },
    Scroll {
        /// Where the pointer is.
        at: Point,
        stroke: Stroke,
    },
    Pinch {
        center: Point,
        apart: f32,
    },
}

/// What the finger of a scroll has yet to do, which is down once it has some
/// way to go.
///
/// The device reads its fingers once a frame. One that goes down and up with
/// no move read in between has tapped, so it moves a frame after it went down
/// and isn't lifted before that.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stroke {
    /// Of a wheel, which comes in notches and doesn't say when it is over.
    /// The finger eases to where it goes and rests there, so that nothing is
    /// thrown on. One of a trackpad goes as the hand does.
    wheel: bool,
    /// The hand has left the trackpad.
    ended: bool,
    left: Point,
    /// How far it went.
    gone: f32,
    /// It has yet to take the step that iOS tells a scroll by.
    slop: bool,
    /// That step was its last.
    fresh: bool,
    /// When it last went down or moved.
    moved: Instant,
    /// When it last moved or was turned.
    last: Instant,
}

impl Stroke {
    fn new(wheel: bool, now: Instant) -> Self {
        Self {
            wheel,
            ended: false,
            left: Point::default(),
            gone: 0.,
            slop: true,
            fresh: false,
            moved: now,
            last: now,
        }
    }

    /// The device may not have read a move of it yet.
    fn is_new(&self) -> bool {
        self.slop || self.fresh
    }
}

/// What the scroll event says of its gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Started,
    Moved,
    Ended,
}

impl From<gpui::TouchPhase> for Phase {
    fn from(phase: gpui::TouchPhase) -> Self {
        match phase {
            gpui::TouchPhase::Started => Self::Started,
            gpui::TouchPhase::Moved => Self::Moved,
            gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled => Self::Ended,
        }
    }
}

pub(super) struct Gestures {
    gesture: Gesture,
    /// Where each finger that is down is.
    down: [Option<Point>; 2],
    /// Fingers rest on the trackpad.
    scrolling: bool,
    /// The current trackpad scroll started without control and stays ignored
    /// until it ends.
    ignored_scroll: bool,
    /// The current pinch started without control and stays ignored until it
    /// ends.
    ignored_pinch: bool,
    /// Until when what comes is momentum.
    coasting: Option<Instant>,
    out: Vec<InputEvent>,
}

impl Default for Gestures {
    fn default() -> Self {
        Self {
            gesture: Gesture::None,
            down: [None; 2],
            scrolling: false,
            ignored_scroll: false,
            ignored_pinch: false,
            coasting: None,
            out: Vec::new(),
        }
    }
}

impl Gestures {
    /// What the device is to get, since this was last asked.
    pub fn take(&mut self) -> Vec<InputEvent> {
        std::mem::take(&mut self.out)
    }

    pub fn pressed(&self) -> bool {
        matches!(self.gesture, Gesture::Press { .. })
    }

    pub fn press(&mut self, at: Point, mirrored: bool, shape: Shape) {
        self.lift();
        self.gesture = Gesture::Press { mirrored };
        let edge = (!mirrored).then(|| shape.edge(at)).flatten();
        let at = shape.clamp(at, 0.);
        self.touch(0, at, edge);
        if mirrored {
            self.touch(1, mirror(at, shape), None);
        }
    }

    pub fn drag(&mut self, at: Point, shape: Shape) {
        let Gesture::Press { mirrored } = self.gesture else {
            return;
        };
        let at = shape.clamp(at, 0.);
        self.touch(0, at, None);
        if mirrored {
            self.touch(1, mirror(at, shape), None);
        }
    }

    pub fn release(&mut self) {
        if self.pressed() {
            self.lift();
        }
    }

    /// Moves what is under `at` by `delta`. `notched` is a wheel's.
    /// When `allowed` is false, no new scroll is started (and any scroll
    /// under way stays ignored until it and its momentum finish), but the
    /// end of a scroll that did start still lifts its finger.
    #[allow(clippy::too_many_arguments)]
    pub fn scroll(
        &mut self,
        at: Point,
        delta: Point,
        phase: Phase,
        notched: bool,
        now: Instant,
        shape: Shape,
        allowed: bool,
    ) {
        if self.pressed() {
            return;
        }
        match phase {
            Phase::Started => {
                self.scrolling = true;
                self.coasting = None;
                if !allowed {
                    self.ignored_scroll = true;
                    return;
                }
                self.ignored_scroll = false;
                match &mut self.gesture {
                    // Lifted now it would tap. It goes on with this scroll.
                    Gesture::Scroll { stroke, .. } if stroke.is_new() => {
                        stroke.wheel = false;
                        stroke.ended = false;
                    }
                    _ => self.lift(),
                }
            }
            Phase::Ended => {
                let was_ignored = self.ignored_scroll;
                self.scrolling = false;
                self.ignored_scroll = false;
                self.coasting = Some(now + COAST);
                if was_ignored {
                    return;
                }
                if allowed {
                    return self.end_scroll(now);
                }
                if matches!(self.gesture, Gesture::Scroll { .. }) {
                    self.lift();
                }
                return;
            }
            Phase::Moved => {}
        }
        if self.ignored_scroll {
            return;
        }
        if delta == Point::default() || !delta.is_finite() {
            return;
        }
        let wheel = notched || !self.scrolling;
        if wheel && !notched {
            if self.coasting.is_some_and(|until| now < until) {
                self.coasting = Some(now + COAST);
                return;
            }
            self.coasting = None;
        }
        if !allowed {
            // Any scroll or momentum seen without control stays ignored if
            // control is gained before it finishes.
            if self.scrolling {
                self.ignored_scroll = true;
            } else if !notched {
                self.coasting = Some(now + COAST);
            }
            return;
        }
        let (at, mut stroke) = match self.gesture {
            Gesture::Scroll { at, stroke } if stroke.wheel == wheel => (at, stroke),
            _ => {
                self.lift();
                (at, Stroke::new(wheel, now))
            }
        };
        let keeps_up = !wheel && !stroke.is_new() && stroke.left == Point::default();
        stroke.left = Point::new(stroke.left.x + delta.x, stroke.left.y + delta.y);
        stroke.last = now;
        let left = length(stroke.left);
        if !wheel && left > MOST_BEHIND {
            stroke.left = scaled(stroke.left, MOST_BEHIND / left);
        }
        self.gesture = Gesture::Scroll { at, stroke };
        if self.down[0].is_none() {
            self.put_down(now, shape);
        } else if keeps_up {
            self.step(now, shape);
        }
    }

    /// The hand has left the trackpad.
    fn end_scroll(&mut self, now: Instant) {
        let Gesture::Scroll { stroke, .. } = &mut self.gesture else {
            return;
        };
        let left = length(stroke.left);
        if self.down[0].is_none() || (!stroke.is_new() && left == 0.) {
            return self.lift();
        }
        stroke.ended = true;
        // The step a scroll is told by is faster than the hand was, and would
        // throw one that is hardly longer far on.
        if stroke.gone + left < SLOP * 2. {
            stroke.wheel = true;
            stroke.last = now;
        }
    }

    /// Puts the finger of a scroll down, if it has some way to go.
    fn put_down(&mut self, now: Instant, shape: Shape) {
        let Gesture::Scroll { at, mut stroke } = self.gesture else {
            return;
        };
        if !stroke.wheel && length(stroke.left) < LEAST_SWIPE {
            return;
        }
        self.touch(0, with_room(at, stroke.left, shape), None);
        stroke.slop = true;
        stroke.fresh = false;
        stroke.moved = now;
        self.gesture = Gesture::Scroll { at, stroke };
    }

    /// Moves the finger of a scroll on by a frame, or lifts it once it is
    /// where it goes. When to ask again, if it has more to do by itself.
    pub fn tick(&mut self, now: Instant, shape: Shape) -> Option<Duration> {
        let Gesture::Scroll { stroke, .. } = self.gesture else {
            return None;
        };
        self.down[0]?;
        // A step the device gets in one frame with the one before counts as a
        // part of it, and the first one must be known as such.
        let pause = match stroke.wheel {
            true if stroke.fresh => FRAME * 2,
            true if !stroke.slop => Duration::ZERO,
            _ => FRAME,
        };
        let since = now.saturating_duration_since(stroke.moved);
        if let Some(wait) = pause.checked_sub(since).filter(|d| !d.is_zero()) {
            return Some(wait);
        }
        if stroke.left != Point::default() {
            self.step(now, shape);
            return self.down[0].map(|_| FRAME);
        }
        if stroke.wheel {
            let rested = now.saturating_duration_since(stroke.last);
            let more = WHEEL_REST.checked_sub(rested).filter(|d| !d.is_zero());
            if more.is_some() {
                return more;
            }
        }
        if stroke.wheel || stroke.ended {
            self.lift();
        }
        None
    }

    /// Has the finger of a scroll take its next step.
    fn step(&mut self, now: Instant, shape: Shape) {
        let (Gesture::Scroll { at, mut stroke }, Some(from)) = (self.gesture, self.down[0]) else {
            return;
        };
        let left = length(stroke.left);
        let step = match (stroke.slop, stroke.wheel) {
            (true, _) => SLOP,
            (_, true) => (left * EASE).clamp(LEAST_STEP, MOST_STEP).min(left),
            (_, false) => left.min(MOST_SWIPE),
        };
        let part = scaled(stroke.left, step / left);
        let to = Point::new(from.x + part.x, from.y + part.y);
        let within = shape.clamp(to, INSET);
        // Along an edge it goes on, whichever way it strays.
        let has_room = match part.x.abs() > part.y.abs() {
            true => within.x == to.x,
            false => within.y == to.y,
        };
        if !has_room {
            if stroke.ended && !stroke.wheel {
                // It is thrown on from here.
                self.touch(0, within, None);
                return self.lift();
            }
            // It goes on from further back.
            self.up(0);
            return self.put_down(now, shape);
        }
        self.touch(0, within, None);
        if !stroke.slop {
            stroke.gone += step;
            stroke.left = match step == left {
                true => Point::default(),
                false => Point::new(stroke.left.x - part.x, stroke.left.y - part.y),
            };
        }
        stroke.fresh = stroke.slop;
        stroke.slop = false;
        stroke.moved = now;
        stroke.last = now;
        self.gesture = Gesture::Scroll { at, stroke };
    }

    /// Spreads two fingers around `at` by `delta` of how far apart they are.
    /// When `allowed` is false, no new pinch is started, but the end of a
    /// pinch that did start still lifts its fingers.
    pub fn pinch(&mut self, at: Point, delta: f32, phase: Phase, shape: Shape, allowed: bool) {
        if self.pressed() || !delta.is_finite() {
            return;
        }
        match phase {
            Phase::Started => {
                self.ignored_pinch = !allowed;
                if !allowed {
                    return;
                }
            }
            Phase::Ended => {
                self.ignored_pinch = false;
                if matches!(self.gesture, Gesture::Pinch { .. }) {
                    self.lift();
                }
                return;
            }
            Phase::Moved => {
                if self.ignored_pinch {
                    return;
                }
                if !allowed {
                    self.ignored_pinch = true;
                    return;
                }
            }
        }
        let start = shape.short() * PINCH_START;
        // Room for the fingers beside each other, as far as they go.
        let reach = |center: Point| {
            let side = center.x.min(shape.width - center.x) - INSET / 2.;
            side.max(0.) * 2.
        };
        let (center, apart) = match self.gesture {
            Gesture::Pinch { center, apart } => (center, apart),
            _ => {
                if delta == 0. {
                    return;
                }
                self.lift();
                let center = shape.clamp(at, INSET + start / 2.);
                self.spread(center, start);
                (center, start)
            }
        };
        let most = reach(center);
        let mut to = apart * (1. + delta).max(0.1);
        if to > most || to < PINCH_LEAST {
            // Out of room: the fingers go on from where there is some.
            self.lift();
            let again = if to > most { PINCH_LEAST * 1.5 } else { most };
            self.spread(center, again);
            to = (again * (1. + delta).max(0.1)).clamp(PINCH_LEAST, most.max(PINCH_LEAST));
        }
        self.gesture = Gesture::Pinch { center, apart: to };
        self.spread(center, to);
    }

    /// Lifts every finger where it is.
    pub fn lift(&mut self) {
        self.up(0);
        self.up(1);
        self.gesture = Gesture::None;
    }

    /// Takes every finger off without completing what it was at.
    pub fn cancel(&mut self) {
        for finger in 0..2 {
            self.end(finger, TouchPhase::Cancel);
        }
        self.gesture = Gesture::None;
        self.scrolling = false;
    }

    /// Drops any active gesture whose fingers the shim has already lifted,
    /// while keeping trackpad scroll/momentum state so an ongoing swipe or
    /// its momentum cannot start a new scroll if control returns.
    pub fn drop_active(&mut self) {
        self.gesture = Gesture::None;
        self.down = [None; 2];
        self.out.clear();
        if self.scrolling {
            self.ignored_scroll = true;
        }
    }

    /// Forgets the fingers, on a device that has none of them any more.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    fn spread(&mut self, center: Point, apart: f32) {
        self.touch(0, Point::new(center.x - apart / 2., center.y), None);
        self.touch(1, Point::new(center.x + apart / 2., center.y), None);
    }

    fn touch(&mut self, finger: usize, at: Point, edge: Option<Edge>) {
        let phase = match self.down[finger].replace(at) {
            Some(was) if was == at => return,
            Some(_) => TouchPhase::Move,
            None => TouchPhase::Down,
        };
        self.push(finger, phase, at, edge);
    }

    fn up(&mut self, finger: usize) {
        self.end(finger, TouchPhase::Up);
    }

    fn end(&mut self, finger: usize, phase: TouchPhase) {
        if let Some(at) = self.down[finger].take() {
            self.push(finger, phase, at, None);
        }
    }

    fn push(&mut self, finger: usize, phase: TouchPhase, at: Point, edge: Option<Edge>) {
        self.out.push(InputEvent::Touch {
            finger: finger as u8,
            phase,
            at,
            edge,
        });
    }
}

fn length(of: Point) -> f32 {
    of.x.hypot(of.y)
}

fn scaled(of: Point, by: f32) -> Point {
    Point::new(of.x * by, of.y * by)
}

/// The place nearest to `at` from where a finger has [`ROOM`] to go `toward`.
fn with_room(at: Point, toward: Point, shape: Shape) -> Point {
    let back = |at: f32, toward: f32, side: f32| match toward < 0. {
        true => at.max(INSET + side * ROOM),
        false => at.min(side - INSET - side * ROOM),
    };
    let at = shape.clamp(at, INSET);
    match toward.x.abs() > toward.y.abs() {
        true => Point::new(back(at.x, toward.x, shape.width), at.y),
        false => Point::new(at.x, back(at.y, toward.y, shape.height)),
    }
}

fn mirror(at: Point, shape: Shape) -> Point {
    let center = shape.center();
    Point::new(center.x * 2. - at.x, center.y * 2. - at.y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use TouchPhase::*;

    const PHONE: Shape = Shape::PHONE;

    fn at(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn taken(g: &mut Gestures) -> Vec<(u8, TouchPhase, f32, f32)> {
        g.take()
            .into_iter()
            .map(|e| match e {
                InputEvent::Touch {
                    finger, phase, at, ..
                } => (finger, phase, at.x, at.y),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// Every finger goes down once, moves only while down, and is lifted.
    fn well_formed(events: &[(u8, TouchPhase, f32, f32)]) {
        let mut down = [false; 2];
        for &(finger, phase, x, y) in events {
            let finger = &mut down[usize::from(finger)];
            assert_eq!(*finger, phase != Down, "{events:?}");
            *finger = matches!(phase, Down | Move);
            assert!((0. ..=PHONE.width).contains(&x) && (0. ..=PHONE.height).contains(&y));
        }
        assert_eq!(down, [false; 2], "{events:?}");
    }

    #[test]
    fn a_press_follows_the_pointer_and_stays_on_the_screen() {
        let mut g = Gestures::default();
        g.press(at(100., 200.), false, PHONE);
        g.drag(at(110., 200.), PHONE);
        g.drag(at(110., 200.), PHONE);
        g.drag(at(500., -40.), PHONE);
        g.release();
        g.drag(at(1., 1.), PHONE);
        assert_eq!(
            taken(&mut g),
            [
                (0, Down, 100., 200.),
                (0, Move, 110., 200.),
                (0, Move, 402., 0.),
                (0, Up, 402., 0.),
            ]
        );
    }

    #[test]
    fn a_mirrored_press_has_two_fingers_around_the_centre() {
        let mut g = Gestures::default();
        g.press(at(101., 337.), true, PHONE);
        g.release();
        let events = taken(&mut g);
        assert_eq!(events[1], (1, Down, 301., 537.));
        well_formed(&events);
    }

    /// What the device gets of a scroll at `y` that says each of `told` at its
    /// millisecond, and when.
    fn played(y: f32, told: &[(u64, Phase, f32)]) -> Vec<(u64, TouchPhase, f32)> {
        let mut g = Gestures::default();
        let start = Instant::now();
        let mut due = None;
        let mut events = Vec::new();
        for ms in 0..5000 {
            let now = start + Duration::from_millis(ms);
            for (_, phase, dy) in told.iter().filter(|(at, ..)| *at == ms) {
                g.scroll(at(200., y), at(0., *dy), *phase, false, now, PHONE, true);
                due = Some(now);
            }
            if due.is_some_and(|due| due <= now) {
                due = g.tick(now, PHONE).map(|wait| now + wait);
            }
            events.extend(taken(&mut g).into_iter().map(|(_, p, _, y)| (ms, p, y)));
        }
        well_formed(&(events.iter().map(|&(_, p, y)| (0, p, 200., y))).collect::<Vec<_>>());
        // A finger that has not been seen to move has tapped.
        for (n, (ms, phase, _)) in events.iter().enumerate() {
            if *phase == Down {
                let (moved, next, _) = events[n + 1];
                assert!(next == Move && moved >= ms + 16, "{events:?}");
                let (after, ..) = events[n + 2];
                assert!(after >= moved + 16, "{events:?}");
            }
        }
        events
    }

    /// `steps` of `dy` on a trackpad, `every` so many milliseconds.
    fn swipe(steps: u64, every: u64, dy: f32) -> Vec<(u64, Phase, f32)> {
        let mut told = vec![(0, Phase::Started, 0.)];
        told.extend((1..=steps).map(|n| (n * every, Phase::Moved, dy)));
        told.push((steps * every + 1, Phase::Ended, 0.));
        // Momentum, which is the device's to have.
        told.extend((1..30).map(|n| (steps * every + n * 16, Phase::Moved, dy)));
        told
    }

    /// How far the moves went, but for each finger's first.
    fn scrolled(events: &[(u64, TouchPhase, f32)]) -> f32 {
        (events.windows(2))
            .filter(|pair| pair[0].1 == Move && pair[1].1 != Down)
            .map(|pair| pair[1].2 - pair[0].2)
            .sum()
    }

    #[test]
    fn a_scroll_moves_one_finger_and_leaves_momentum_to_the_device() {
        let events = played(400., &swipe(20, 8, -10.));
        assert_eq!(events[..2], [(8, Down, 400.), (24, Move, 389.)]);
        assert_eq!(events.iter().filter(|e| e.1 == Down).count(), 1);
        assert!((scrolled(&events) + 200.).abs() < 0.1, "{events:?}");
        // It is lifted with the hand, at the speed it had.
        let [.., (moved, Move, _), (lifted, Up, _)] = events[..] else {
            panic!("{events:?}")
        };
        assert_eq!((moved, lifted), (160, 161));
    }

    #[test]
    fn a_brisk_scroll_by_an_edge_never_taps() {
        for (y, dy) in [
            (105., -57.),
            (770., 57.),
            (5., -57.),
            (870., 57.),
            (400., -57.),
        ] {
            for steps in 1..=12 {
                let events = played(y, &swipe(steps, 16, dy));
                let want = steps as f32 * dy;
                let got = scrolled(&events);
                // What there is no room for after the hand left is thrown.
                assert!(got / want > 0.7, "{y} {steps}: {got} of {want}");
                assert!(events.last().unwrap().0 < steps * 16 + 100, "{events:?}");
            }
        }
    }

    #[test]
    fn a_hand_that_only_rests_on_the_trackpad_touches_nothing() {
        assert_eq!(played(400., &swipe(2, 8, -1.)), []);
    }

    #[test]
    fn a_short_scroll_is_not_thrown() {
        let events = played(400., &swipe(2, 8, -4.));
        assert!((scrolled(&events) + 8.).abs() < 0.1, "{events:?}");
        let [.., (moved, Move, _), (lifted, Up, _)] = events[..] else {
            panic!("{events:?}")
        };
        assert!(lifted - moved >= 80, "{events:?}");
    }

    #[test]
    fn a_scroll_right_after_another_never_taps() {
        for pause in 1..60 {
            let mut told = swipe(2, 8, -20.);
            told.truncate(4);
            let again = told.clone().into_iter();
            told.extend(again.map(|(ms, phase, dy)| (ms + 17 + pause, phase, dy)));
            played(400., &told);
        }
    }

    #[test]
    fn a_long_scroll_takes_the_finger_back_before_the_edge() {
        let events = played(60., &swipe(80, 16, -25.));
        assert!(events.iter().filter(|e| e.1 == Down).count() > 3);
        assert!(events.iter().all(|e| e.2 >= INSET));
        assert!((scrolled(&events) + 2000.).abs() < 90., "{events:?}");
    }

    /// Every tick until the wheel's finger is lifted.
    fn run_down(g: &mut Gestures, mut now: Instant) {
        for _ in 0..10_000 {
            match g.tick(now, PHONE) {
                Some(next) => now += next,
                None => return,
            }
        }
        panic!("the wheel never rests");
    }

    fn notch(g: &mut Gestures, y: f32, delta: f32, now: Instant) {
        g.scroll(
            at(200., y),
            at(0., delta),
            Phase::Moved,
            true,
            now,
            PHONE,
            true,
        );
    }

    #[test]
    fn notches_add_up_in_one_touch() {
        let mut g = Gestures::default();
        let now = Instant::now();
        for i in 0..3 {
            let now = now + FRAME * i;
            notch(&mut g, 500., -32., now);
            g.tick(now, PHONE);
        }
        run_down(&mut g, now);
        let events = taken(&mut g);
        well_formed(&events);
        assert_eq!(events.iter().filter(|e| e.1 == Down).count(), 1);
        assert!((events.last().unwrap().3 - (500. - 96. - SLOP)).abs() < 0.01);
    }

    #[test]
    fn a_wheel_scrolls_as_far_as_it_turned_from_any_place() {
        for (y, delta) in [(5., -400.), (400., -900.), (870., 700.), (870., -300.)] {
            let mut g = Gestures::default();
            let now = Instant::now();
            notch(&mut g, y, delta, now);
            run_down(&mut g, now);
            let events = taken(&mut g);
            well_formed(&events);
            let mut scrolled = 0.;
            for pair in events.windows(2) {
                if pair[1].1 == Move && pair[0].1 == Move {
                    scrolled += pair[1].3 - pair[0].3;
                }
            }
            assert!((scrolled - delta).abs() < 0.1, "{y} {delta}: {scrolled}");
        }
    }

    #[test]
    fn a_pinch_goes_on_past_the_room_there_is() {
        for delta in [0.1, -0.1] {
            let mut g = Gestures::default();
            g.pinch(at(20., 20.), 0., Phase::Started, PHONE, true);
            assert_eq!(g.take(), []);
            for _ in 0..60 {
                g.pinch(at(20., 20.), delta, Phase::Moved, PHONE, true);
            }
            g.pinch(at(20., 20.), 0., Phase::Ended, PHONE, true);
            let events = taken(&mut g);
            well_formed(&events);
            assert!(events.iter().filter(|e| e.1 == Down).count() > 2);
        }
    }

    #[test]
    fn one_gesture_ends_the_other_and_a_press_has_precedence() {
        let mut g = Gestures::default();
        let now = Instant::now();
        g.scroll(
            at(200., 400.),
            at(0., 0.),
            Phase::Started,
            false,
            now,
            PHONE,
            true,
        );
        g.scroll(
            at(200., 400.),
            at(0., 9.),
            Phase::Moved,
            false,
            now,
            PHONE,
            true,
        );
        g.pinch(at(200., 400.), 0.1, Phase::Started, PHONE, true);
        g.press(at(50., 50.), false, PHONE);
        g.scroll(
            at(200., 400.),
            at(0., 9.),
            Phase::Moved,
            false,
            now,
            PHONE,
            true,
        );
        g.pinch(at(200., 400.), 0.1, Phase::Moved, PHONE, true);
        g.cancel();
        let events = taken(&mut g);
        well_formed(&events);
        assert_eq!(events.last(), Some(&(0, Cancel, 50., 50.)));
    }

    #[test]
    fn scroll_and_pinch_do_nothing_without_control() {
        let mut g = Gestures::default();
        let now = Instant::now();
        g.scroll(
            at(200., 400.),
            at(0., 0.),
            Phase::Started,
            false,
            now,
            PHONE,
            false,
        );
        g.scroll(
            at(200., 400.),
            at(0., -30.),
            Phase::Moved,
            false,
            now + Duration::from_millis(8),
            PHONE,
            false,
        );
        g.scroll(
            at(200., 400.),
            at(0., 0.),
            Phase::Ended,
            false,
            now + Duration::from_millis(16),
            PHONE,
            false,
        );
        g.scroll(
            at(200., 400.),
            at(0., -32.),
            Phase::Moved,
            true,
            now + Duration::from_millis(32),
            PHONE,
            false,
        );
        g.pinch(at(200., 400.), 0., Phase::Started, PHONE, false);
        g.pinch(at(200., 400.), 0.2, Phase::Moved, PHONE, false);
        g.pinch(at(200., 400.), 0., Phase::Ended, PHONE, false);
        assert_eq!(g.take(), []);
        assert_eq!(g.tick(now + Duration::from_millis(64), PHONE), None);
    }

    #[test]
    fn scroll_or_pinch_under_way_and_momentum_stay_ignored_when_control_is_gained() {
        let mut g = Gestures::default();
        let start = Instant::now();
        // Trackpad swipe begins without control.
        g.scroll(
            at(200., 400.),
            at(0., 0.),
            Phase::Started,
            false,
            start,
            PHONE,
            false,
        );
        g.scroll(
            at(200., 400.),
            at(0., -20.),
            Phase::Moved,
            false,
            start + Duration::from_millis(8),
            PHONE,
            false,
        );
        // Control is gained mid-swipe: remaining moves and momentum still do nothing.
        g.scroll(
            at(200., 400.),
            at(0., -20.),
            Phase::Moved,
            false,
            start + Duration::from_millis(16),
            PHONE,
            true,
        );
        g.scroll(
            at(200., 400.),
            at(0., 0.),
            Phase::Ended,
            false,
            start + Duration::from_millis(24),
            PHONE,
            true,
        );
        g.scroll(
            at(200., 400.),
            at(0., -20.),
            Phase::Moved,
            false,
            start + Duration::from_millis(40),
            PHONE,
            true,
        );
        assert_eq!(g.take(), []);

        // A new scroll after control is gained works immediately.
        g.scroll(
            at(200., 400.),
            at(0., 0.),
            Phase::Started,
            false,
            start + Duration::from_millis(50),
            PHONE,
            true,
        );
        g.scroll(
            at(200., 400.),
            at(0., -20.),
            Phase::Moved,
            false,
            start + Duration::from_millis(58),
            PHONE,
            true,
        );
        assert!(!g.take().is_empty());
        g.scroll(
            at(200., 400.),
            at(0., 0.),
            Phase::Ended,
            false,
            start + Duration::from_millis(66),
            PHONE,
            true,
        );
        g.lift();
        let _ = g.take();

        // Momentum seen without `Started` (e.g. cursor moved onto screen) stays ignored
        // after control is gained, while a notched wheel still works right away.
        let mut g = Gestures::default();
        let t = start + Duration::from_secs(1);
        g.scroll(
            at(200., 400.),
            at(0., -20.),
            Phase::Moved,
            false,
            t,
            PHONE,
            false,
        );
        g.scroll(
            at(200., 400.),
            at(0., -20.),
            Phase::Moved,
            false,
            t + Duration::from_millis(16),
            PHONE,
            true,
        );
        assert_eq!(g.take(), []);
        g.scroll(
            at(200., 400.),
            at(0., -32.),
            Phase::Moved,
            true,
            t + Duration::from_millis(20),
            PHONE,
            true,
        );
        assert!(!g.take().is_empty());
        g.lift();
        let _ = g.take();

        // Pinch started without control stays ignored if control is gained mid-pinch.
        g.pinch(at(200., 400.), 0., Phase::Started, PHONE, false);
        g.pinch(at(200., 400.), 0.2, Phase::Moved, PHONE, true);
        g.pinch(at(200., 400.), 0., Phase::Ended, PHONE, true);
        assert_eq!(g.take(), []);
    }

    #[test]
    fn end_of_started_scroll_or_pinch_still_lifts_without_control() {
        let mut g = Gestures::default();
        let now = Instant::now();
        g.scroll(
            at(200., 400.),
            at(0., 0.),
            Phase::Started,
            false,
            now,
            PHONE,
            true,
        );
        g.scroll(
            at(200., 400.),
            at(0., -20.),
            Phase::Moved,
            false,
            now + Duration::from_millis(8),
            PHONE,
            true,
        );
        let down = taken(&mut g);
        assert_eq!(down.len(), 1);
        assert_eq!(down[0].1, Down);
        // Control is gone when Ended arrives: the finger must still lift.
        g.scroll(
            at(200., 400.),
            at(0., 0.),
            Phase::Ended,
            false,
            now + Duration::from_millis(16),
            PHONE,
            false,
        );
        let up = taken(&mut g);
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].1, Up);

        // Same for pinch.
        g.pinch(at(200., 400.), 0., Phase::Started, PHONE, true);
        g.pinch(at(200., 400.), 0.2, Phase::Moved, PHONE, true);
        let _ = g.take();
        g.pinch(at(200., 400.), 0., Phase::Ended, PHONE, false);
        let up = taken(&mut g);
        assert_eq!(up.len(), 2);
        assert!(up.iter().all(|(_, phase, ..)| *phase == Up));
    }
}
