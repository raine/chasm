//! Pages side by side, moved between with a sideways swipe of two fingers.
//! [`Swipe`] turns the trackpad's packets into where the page stands and
//! where it goes once the fingers lift; whoever draws the pages asks it.

use std::time::Instant;

use gpui::{Pixels, Point, TouchPhase, px};

use crate::bounce::{Bounce, GESTURE_GAP};

/// How far the fingers go before their gesture has an axis, which it keeps.
const SLOP: Pixels = px(4.);
/// The least speed that makes letting go a flick, in points per second.
const FLICK: f32 = 400.;

/// Which adjacent page a swipe moves to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Previous,
    Next,
}

/// The sides at which the page that shows has another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sides {
    pub previous: bool,
    pub next: bool,
}

/// What became of a packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packet {
    /// It isn't the page's: what is under the pointer scrolls with it.
    Passed,
    /// It moved the page, or is what is left of a gesture that did.
    Taken,
    /// The fingers let go of the page, which goes on to the page at that
    /// side, or springs back.
    Released(Option<Side>),
}

/// What the packets that come are.
#[derive(Clone, Copy, Default)]
enum Gesture {
    /// What is under the pointer scrolls with them.
    #[default]
    Elsewhere,
    /// The fingers went this far by then, too little to tell along which axis.
    Starting(Point<Pixels>, Instant),
    /// They move the page.
    Sideways,
    /// The fingers rest, or macOS cancelled their gesture: it says both with
    /// a move of nothing. The page goes back, until they go on.
    Resting,
    /// The momentum of a gesture that moved it, last heard of then.
    Spent(Instant),
}

/// Where the page stands, moved by the packets of a trackpad.
#[derive(Default)]
pub struct Swipe {
    gesture: Gesture,
    /// Where the page stands, or goes once let go.
    page: f32,
    /// How far off that it is drawn, on its way there.
    spring: Bounce,
}

impl Swipe {
    /// How far the page is drawn from its place. Negative is to the left,
    /// where the next page shows beside it.
    pub fn offset(&self) -> f32 {
        self.page + self.spring.offset()
    }

    /// Handles a packet of `delta` over pages `width` wide, with others at
    /// `sides` of the one that shows; `None` while none may move.
    pub fn packet(
        &mut self,
        delta: Point<Pixels>,
        phase: TouchPhase,
        width: f32,
        sides: Option<Sides>,
        now: Instant,
    ) -> Packet {
        if phase == TouchPhase::Started {
            // The end of the last gesture can go missing.
            self.forget(now);
            if sides.is_some() {
                self.gesture = Gesture::Starting(Point::default(), now);
            }
        }
        let lifted = matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled);
        let (dx, as_phase) = match self.gesture {
            Gesture::Elsewhere => return Packet::Passed,
            Gesture::Starting(_, last) | Gesture::Spent(last)
                if now.saturating_duration_since(last) >= GESTURE_GAP =>
            {
                self.gesture = Gesture::Elsewhere;
                return Packet::Passed;
            }
            Gesture::Starting(before, _) => {
                let travel = before + delta;
                let sideways = travel.x.abs() > travel.y.abs();
                let far = travel.x.abs().max(travel.y.abs()) >= SLOP;
                self.gesture = match (far, sideways) {
                    _ if lifted => Gesture::Elsewhere,
                    (false, _) => Gesture::Starting(travel, now),
                    (true, false) => Gesture::Elsewhere,
                    (true, true) => Gesture::Sideways,
                };
                match self.gesture {
                    Gesture::Sideways => (travel.x, TouchPhase::Started),
                    _ if sideways => return Packet::Taken,
                    _ => return Packet::Passed,
                }
            }
            Gesture::Sideways | Gesture::Resting
                if phase == TouchPhase::Moved && delta == Point::default() =>
            {
                self.back(now);
                self.gesture = Gesture::Resting;
                return Packet::Released(None);
            }
            Gesture::Sideways => (delta.x, TouchPhase::Moved),
            Gesture::Resting => {
                self.gesture = Gesture::Sideways;
                (delta.x, TouchPhase::Started)
            }
            Gesture::Spent(_) => {
                self.gesture = Gesture::Spent(now);
                return Packet::Taken;
            }
        };
        let Some(sides) = sides.filter(|_| phase != TouchPhase::Cancelled) else {
            self.back(now);
            return Packet::Released(None);
        };
        // One page to either side, if there is one: past that it stretches.
        let reach = |there: bool| if there { width } else { 0. };
        let (left, right) = (-reach(sides.next), reach(sides.previous));
        if as_phase == TouchPhase::Started {
            // Caught where it is, on its way to rest or not.
            let offset = self.offset();
            self.page = offset.clamp(left, right);
            self.spring = match offset - self.page {
                0. => Bounce::default(),
                over => Bounce::returning(over, now),
            };
        } else if !(left..=right).contains(&self.page) {
            self.back(now);
            return Packet::Released(None);
        }
        let page = &mut self.page;
        let scroll = |dx: f32| {
            let from = std::mem::replace(page, (*page + dx).clamp(left, right));
            *page - from
        };
        (self.spring).packet(f32::from(dx), as_phase, width, now, scroll);
        if !lifted {
            return Packet::Taken;
        }
        let speed = self.spring.speed(now);
        let goes = match speed.abs() > FLICK {
            true => speed * self.page > 0.,
            false => self.page.abs() > width / 2.,
        };
        let side = goes.then_some(match self.page < 0. {
            true => Side::Next,
            false => Side::Previous,
        });
        let to = match side {
            Some(Side::Next) => -width,
            Some(Side::Previous) => width,
            None => 0.,
        };
        self.let_go(to, now);
        Packet::Released(side)
    }

    /// Whether the fingers hold the page.
    pub fn held(&self) -> bool {
        matches!(self.gesture, Gesture::Sideways)
    }

    fn let_go(&mut self, to: f32, now: Instant) {
        self.spring = Bounce::returning(self.offset() - to, now);
        self.page = to;
        if self.held() {
            self.gesture = Gesture::Spent(now);
        }
    }

    /// The page let go of has gone to its side, and the one there shows in
    /// its place: it comes the rest of the way.
    pub fn arrived(&mut self) {
        self.page = 0.;
    }

    /// Lets the page go back to its place.
    pub fn back(&mut self, now: Instant) {
        self.let_go(0., now);
    }

    /// Drops the gesture, whose packets go elsewhere: a page it holds goes
    /// back.
    pub fn forget(&mut self, now: Instant) {
        if self.held() {
            self.back(now);
        }
        self.gesture = Gesture::Elsewhere;
    }

    /// Puts the page in its place at once.
    pub fn rest(&mut self, now: Instant) {
        self.back(now);
        self.spring = Bounce::default();
    }

    /// Moves a page let go on to `now`. Returns whether it still moves.
    pub fn step(&mut self, now: Instant) -> bool {
        self.spring.step(now)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::point;

    use super::*;

    const WIDTH: f32 = 300.;

    /// Two fingers on a trackpad over one of three pages.
    struct Fingers {
        swipe: Swipe,
        sides: Option<Sides>,
        now: Instant,
    }

    impl Fingers {
        fn over(page: usize) -> Self {
            let mut fingers = Self {
                swipe: Swipe::default(),
                sides: None,
                now: Instant::now(),
            };
            fingers.shows(page);
            fingers
        }

        /// The `page`th of the three shows now.
        fn shows(&mut self, page: usize) {
            self.sides = Some(Sides {
                previous: page > 0,
                next: page < 2,
            });
        }

        fn send(&mut self, x: f32, y: f32, phase: TouchPhase) -> Packet {
            (self.swipe).packet(point(px(x), px(y)), phase, WIDTH, self.sides, self.now)
        }

        fn wait(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }

        fn touch(&mut self) -> Packet {
            self.send(0., 0., TouchPhase::Started)
        }

        /// `times` packets of `x`, a frame apart.
        fn slide(&mut self, x: f32, times: usize) {
            for _ in 0..times {
                self.wait(16);
                self.send(x, 0., TouchPhase::Moved);
            }
        }

        fn lift(&mut self) -> Packet {
            self.send(0., 0., TouchPhase::Ended)
        }

        /// Lifts after holding still, so the release has no speed.
        fn hold_and_lift(&mut self) -> Packet {
            self.wait(200);
            self.lift()
        }

        /// Draws frames until the page moves no more.
        fn settle(&mut self) {
            let start = self.now;
            while self.swipe.step(self.now) {
                self.wait(16);
                assert!(self.now - start < Duration::from_secs(3), "never settles");
            }
        }
    }

    #[test]
    fn a_page_let_go_past_half_way_goes_on_to_the_one_beside_it() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-20., 9);
        assert_eq!(fingers.swipe.offset(), -180.);
        assert_eq!(fingers.hold_and_lift(), Packet::Released(Some(Side::Next)));

        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(20., 9);
        assert_eq!(fingers.swipe.offset(), 180.);
        assert_eq!(
            fingers.hold_and_lift(),
            Packet::Released(Some(Side::Previous))
        );
    }

    #[test]
    fn a_page_let_go_short_of_half_way_springs_back() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-20., 6);
        assert_eq!(fingers.hold_and_lift(), Packet::Released(None));
        assert_eq!(fingers.swipe.offset(), -120.);
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), 0.);
    }

    #[test]
    fn a_flick_goes_on_however_short() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-12., 4);
        assert_eq!(fingers.lift(), Packet::Released(Some(Side::Next)));
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), -WIDTH);
    }

    #[test]
    fn a_flick_back_cancels() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-20., 12);
        fingers.slide(12., 4);
        assert!(fingers.swipe.offset() < -WIDTH / 2.);
        assert_eq!(fingers.lift(), Packet::Released(None));
    }

    #[test]
    fn momentum_after_the_fingers_lift_moves_nothing() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-20., 4);
        assert_eq!(fingers.lift(), Packet::Released(Some(Side::Next)));
        let before = fingers.swipe.offset();
        for x in [-40., -30., -20., -8.] {
            fingers.wait(16);
            // Nor does what is under the pointer scroll with it.
            assert_eq!(fingers.send(x, 3., TouchPhase::Moved), Packet::Taken);
        }
        assert_eq!(fingers.swipe.offset(), before);
        // After a pause it is a wheel's, which has no phases either.
        fingers.wait(400);
        assert_eq!(fingers.send(0., -30., TouchPhase::Moved), Packet::Passed);
        assert_eq!(fingers.swipe.offset(), before);
    }

    #[test]
    fn a_gesture_keeps_the_axis_it_starts_along() {
        // Down the list, however far it strays sideways later.
        let mut fingers = Fingers::over(1);
        fingers.touch();
        assert_eq!(fingers.send(1., -6., TouchPhase::Moved), Packet::Passed);
        assert_eq!(fingers.send(-200., 0., TouchPhase::Moved), Packet::Passed);
        assert_eq!(fingers.lift(), Packet::Passed);
        assert_eq!(fingers.send(0., -20., TouchPhase::Moved), Packet::Passed);
        assert_eq!(fingers.swipe.offset(), 0.);

        // Sideways, however far it strays down, and from its first packet,
        // before it has gone far enough to tell.
        fingers.touch();
        assert_eq!(fingers.send(-2., 1., TouchPhase::Moved), Packet::Taken);
        assert_eq!(fingers.swipe.offset(), 0.);
        assert_eq!(fingers.send(-8., 1., TouchPhase::Moved), Packet::Taken);
        assert_eq!(fingers.swipe.offset(), -10.);
        assert_eq!(fingers.send(0., -200., TouchPhase::Moved), Packet::Taken);
        assert_eq!(fingers.swipe.offset(), -10.);
    }

    #[test]
    fn a_page_past_the_last_or_first_stretches_and_springs_back() {
        for (page, x) in [(2, -20.), (0, 20.)] {
            let mut fingers = Fingers::over(page);
            fingers.touch();
            fingers.slide(x, 20);
            let offset = fingers.swipe.offset();
            assert!(offset * x > 0. && offset.abs() < 40., "{offset}");
            // However fast they let go of it.
            assert_eq!(fingers.lift(), Packet::Released(None));
            fingers.settle();
            assert_eq!(fingers.swipe.offset(), 0.);
        }
    }

    #[test]
    fn one_gesture_goes_one_page() {
        let mut fingers = Fingers::over(0);
        fingers.touch();
        fingers.slide(-50., 20);
        let offset = fingers.swipe.offset();
        assert!(offset < -WIDTH && offset > -WIDTH - 40., "{offset}");
        assert_eq!(fingers.lift(), Packet::Released(Some(Side::Next)));
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), -WIDTH);
        // The page it went to shows in its place now.
        fingers.swipe.arrived();
        fingers.shows(1);
        assert_eq!(fingers.swipe.offset(), 0.);
        fingers.slide(-50., 5);
        assert_eq!(fingers.swipe.offset(), 0.);
    }

    #[test]
    fn a_page_caught_as_it_settles_does_not_jump() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-20., 9);
        fingers.hold_and_lift();
        fingers.swipe.arrived();
        fingers.shows(2);
        // The page before it still shows to its left.
        assert_eq!(fingers.swipe.offset(), WIDTH - 180.);
        fingers.wait(48);
        assert!(fingers.swipe.step(fingers.now));
        let before = fingers.swipe.offset();
        assert!(before > 36. && before < WIDTH - 180., "{before}");
        fingers.touch();
        fingers.slide(6., 1);
        assert_eq!(fingers.swipe.offset(), before + 6.);
        assert!(!fingers.swipe.step(fingers.now), "a held page moved");
        // Back the way it came from is where the fingers can take it.
        fingers.slide(20., 8);
        assert_eq!(
            fingers.hold_and_lift(),
            Packet::Released(Some(Side::Previous))
        );
    }

    #[test]
    fn a_page_put_to_rest_leaves_the_fingers() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-20., 9);
        fingers.swipe.rest(fingers.now);
        assert_eq!(fingers.swipe.offset(), 0.);
        fingers.slide(-20., 5);
        assert_eq!(fingers.swipe.offset(), 0.);
    }

    #[test]
    fn a_page_whose_gesture_is_cancelled_springs_back() {
        let far = || {
            let mut fingers = Fingers::over(1);
            fingers.touch();
            fingers.slide(-20., 10);
            fingers
        };
        let mut fingers = far();
        assert_eq!(
            fingers.send(0., 0., TouchPhase::Cancelled),
            Packet::Released(None)
        );
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), 0.);

        // One whose end went missing lets go as the next starts.
        let mut fingers = far();
        fingers.touch();
        assert_eq!(fingers.swipe.offset(), -200.);
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), 0.);

        // One sent back leaves the fingers, which still move.
        let mut fingers = far();
        fingers.swipe.back(fingers.now);
        assert_eq!(fingers.swipe.offset(), -200.);
        fingers.slide(-20., 5);
        assert_eq!(fingers.lift(), Packet::Taken);
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), 0.);
    }

    #[test]
    fn a_gesture_macos_starts_twice_is_one() {
        // The fingers touch, then begin to move.
        let mut fingers = Fingers::over(1);
        assert_eq!(fingers.touch(), Packet::Passed);
        assert_eq!(fingers.send(-2., 0., TouchPhase::Started), Packet::Taken);
        assert_eq!(fingers.swipe.offset(), 0.);
        assert_eq!(fingers.send(-6., 0., TouchPhase::Moved), Packet::Taken);
        assert_eq!(fingers.swipe.offset(), -8.);

        // Fast enough to have an axis as they do.
        let mut fingers = Fingers::over(1);
        assert_eq!(fingers.touch(), Packet::Passed);
        assert_eq!(fingers.send(-10., 0., TouchPhase::Started), Packet::Taken);
        assert_eq!(fingers.swipe.offset(), -10.);
    }

    #[test]
    fn a_cancelled_gesture_lets_go() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-20., 5);
        assert_eq!(
            fingers.send(0., 0., TouchPhase::Moved),
            Packet::Released(None)
        );
        assert!(!fingers.swipe.held());
        assert_eq!(fingers.swipe.offset(), -100.);
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), 0.);
    }

    #[test]
    fn fingers_that_rest_go_on_from_where_the_page_is() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-20., 9);
        fingers.slide(0., 1);
        fingers.wait(300);
        assert!(fingers.swipe.step(fingers.now));
        let before = fingers.swipe.offset();
        assert!(before > -10. && before < 0., "{before}");
        fingers.slide(-160., 1);
        assert_eq!(fingers.swipe.offset(), before - 160.);
        assert_eq!(fingers.hold_and_lift(), Packet::Released(Some(Side::Next)));

        // Before they have gone far enough to tell their axis, too.
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-2., 1);
        fingers.slide(0., 1);
        fingers.slide(-20., 1);
        assert_eq!(fingers.swipe.offset(), -22.);
    }

    #[test]
    fn a_start_left_alone_expires() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        assert_eq!(fingers.send(-2., 0., TouchPhase::Moved), Packet::Taken);
        fingers.now += GESTURE_GAP;
        assert_eq!(fingers.send(-20., 0., TouchPhase::Moved), Packet::Passed);
        assert_eq!(fingers.swipe.offset(), 0.);
    }

    #[test]
    fn a_page_that_may_not_move_stays() {
        let mut fingers = Fingers::over(1);
        fingers.sides = None;
        assert_eq!(fingers.touch(), Packet::Passed);
        assert_eq!(fingers.send(-20., 0., TouchPhase::Moved), Packet::Passed);
        assert_eq!(fingers.swipe.offset(), 0.);

        // One the fingers hold as it no longer may goes back.
        fingers.shows(1);
        fingers.touch();
        fingers.slide(-20., 6);
        fingers.sides = None;
        assert_eq!(
            fingers.send(-20., 0., TouchPhase::Moved),
            Packet::Released(None)
        );
        assert_eq!(fingers.swipe.offset(), -120.);
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), 0.);
    }

    #[test]
    fn a_stretched_page_caught_on_its_way_back_does_not_jump() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-50., 12);
        // Flicked back, but still past the page beside it.
        fingers.slide(12., 2);
        assert_eq!(fingers.lift(), Packet::Released(None));
        fingers.wait(2);
        assert!(fingers.swipe.step(fingers.now));
        let before = fingers.swipe.offset();
        assert!(before < -WIDTH, "{before}");

        fingers.touch();
        assert_eq!(fingers.send(-10., 0., TouchPhase::Moved), Packet::Taken);
        let after = fingers.swipe.offset();
        assert!(after < before && before - after < 5., "{before} {after}");
        assert!(!fingers.swipe.step(fingers.now), "a held page moved");
        assert_eq!(fingers.hold_and_lift(), Packet::Released(Some(Side::Next)));
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), -WIDTH);
    }

    #[test]
    fn a_page_whose_neighbour_goes_springs_back() {
        let mut fingers = Fingers::over(1);
        fingers.touch();
        fingers.slide(-20., 6);
        fingers.shows(2);
        assert_eq!(
            fingers.send(-20., 0., TouchPhase::Moved),
            Packet::Released(None)
        );
        assert_eq!(fingers.swipe.offset(), -120.);
        fingers.settle();
        assert_eq!(fingers.swipe.offset(), 0.);
    }
}
