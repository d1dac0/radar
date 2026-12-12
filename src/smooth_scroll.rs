//! Smooth scrolling. A mouse-wheel notch or a scroll key moves a target, and
//! the view glides there over a short time instead of jumping in one step.
//! A touchpad already sends exact distances and follows the fingers, so it
//! is left as it is.
//!
//! Offsets are gpui's: 0 at the top, more negative further down, and
//! `lowest` (minus the most it can scroll) at the end.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::{Pixels, ScrollHandle, point, px};

/// How long one move takes. A move that starts while another is under way
/// starts again from where the view is, so the motion does not stop.
pub const DURATION: Duration = Duration::from_millis(150);

/// Whether scrolling glides: yes, unless `RADAR_SMOOTH_SCROLL=off`. Read
/// once. Off in tests, which turn it on where they check it, so the others
/// see each scroll land at once.
pub fn enabled() -> bool {
    if cfg!(test) {
        return false;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled_from(std::env::var("RADAR_SMOOTH_SCROLL").ok().as_deref()))
}

fn enabled_from(value: Option<&str>) -> bool {
    !value.is_some_and(|value| {
        matches!(
            value.trim().to_lowercase().as_str(),
            "off" | "0" | "false" | "no"
        )
    })
}

/// Where a move from `from` to `to` stands `elapsed` into it: fast at first,
/// slowing into place (a cubic ease-out). From `DURATION` on it is exactly `to`.
pub fn eased(from: Pixels, to: Pixels, elapsed: Duration) -> Pixels {
    if elapsed >= DURATION {
        return to;
    }
    let t = elapsed.as_secs_f32() / DURATION.as_secs_f32();
    from + (to - from) * (1. - (1. - t).powi(3))
}

/// The offset that brings row `ix` into view, moving as little as it can
/// from `at`: what gpui's `ScrollStrategy::Nearest` does for a uniform list
/// of `count` rows `row` tall in a view `view` tall.
pub fn reveal(at: Pixels, ix: usize, count: usize, row: Pixels, view: Pixels) -> Pixels {
    let top = row * ix as f32;
    let bottom = top + row;
    let scroll_top = -at;
    let new_top = if top < scroll_top {
        top
    } else if bottom > scroll_top + view {
        bottom - view
    } else {
        return at;
    };
    let most = (row * count as f32 - view).max(px(0.));
    -new_top.clamp(px(0.), most)
}

#[derive(Clone, Copy, Debug)]
struct Motion {
    from: Pixels,
    to: Pixels,
    start: Instant,
    /// The offset last put on the view, to tell when something else moved it.
    shown: Pixels,
}

/// One scrolling view's glide, if it is moving.
#[derive(Debug, Default)]
pub struct SmoothScroll {
    motion: Option<Motion>,
}

impl SmoothScroll {
    /// Where the view is headed, while it moves.
    pub fn target(&self) -> Option<Pixels> {
        self.motion.map(|motion| motion.to)
    }

    pub fn is_moving(&self) -> bool {
        self.motion.is_some()
    }

    /// Drops the move under way; the view stays where it is.
    pub fn stop(&mut self) {
        self.motion = None;
    }

    /// Starts a move from `at`, where the view is, to `to`, kept between
    /// `lowest` and the top.
    pub fn glide(&mut self, at: Pixels, to: Pixels, lowest: Pixels, now: Instant) {
        let to = to.clamp(lowest.min(px(0.)), px(0.));
        self.motion = (to != at).then_some(Motion {
            from: at,
            to,
            start: now,
            shown: at,
        });
    }

    /// Moves the end of the move under way, at the same pace: the end of a
    /// long README moves on as it is laid out.
    pub fn retarget(&mut self, to: Pixels) {
        if let Some(motion) = &mut self.motion {
            motion.to = to;
        }
    }

    /// A wheel notch that gpui's own handler has already jumped from
    /// `before` to `jumped`. Moves the target on by as much, so notches in a
    /// row add up, and gives back where the view goes back to for now.
    pub fn wheel(
        &mut self,
        before: Pixels,
        jumped: Pixels,
        lowest: Pixels,
        now: Instant,
    ) -> Pixels {
        let from = self.target().unwrap_or(before);
        self.glide(before, from + (jumped - before), lowest, now);
        before
    }

    /// Where the view should be `now`, given it is at `at`, or `None` when
    /// nothing moves. A view moved some other way since the last step (a
    /// touchpad, a jump to a row) keeps that place, and the move is dropped.
    pub fn step(&mut self, at: Pixels, now: Instant) -> Option<Pixels> {
        let motion = self.motion.as_mut()?;
        if at != motion.shown {
            self.motion = None;
            return None;
        }
        let y = eased(
            motion.from,
            motion.to,
            now.saturating_duration_since(motion.start),
        );
        if y == motion.to {
            self.motion = None;
        } else {
            motion.shown = y;
        }
        Some(y)
    }

    /// Takes back the jump gpui's own handler just made from `before`, and
    /// glides there instead. Anything but a wheel `notch` (a touchpad, or
    /// gliding turned off) keeps the jump and ends the glide. True when a
    /// glide was started.
    pub fn on_wheel(
        &mut self,
        handle: &ScrollHandle,
        before: Pixels,
        notch: bool,
        now: Instant,
    ) -> bool {
        if !notch {
            self.stop();
            return false;
        }
        let jumped = handle.offset();
        if jumped.y == before {
            return false;
        }
        let at = self.wheel(before, jumped.y, -handle.max_offset().y, now);
        handle.set_offset(point(jumped.x, at));
        true
    }

    /// Puts the view where it should be `now`. True while it still moves.
    pub fn step_handle(&mut self, handle: &ScrollHandle, now: Instant) -> bool {
        let offset = handle.offset();
        if let Some(y) = self.step(offset.y, now) {
            handle.set_offset(point(offset.x, y));
        }
        self.is_moving()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// Steps `scroll` every 16 ms from `start` until it stops, starting at
    /// `at`; gives every offset shown.
    fn run(scroll: &mut SmoothScroll, mut at: Pixels, start: Instant) -> Vec<Pixels> {
        let mut shown = Vec::new();
        let mut now = start;
        for _ in 0..100 {
            match scroll.step(at, now) {
                Some(y) => {
                    at = y;
                    shown.push(y);
                }
                None => return shown,
            }
            now += 16 * MS;
        }
        panic!("still moving after 100 frames");
    }

    #[test]
    fn the_curve_starts_at_the_start_and_ends_exactly_at_the_end() {
        let (from, to) = (px(0.), px(-60.));
        assert_eq!(eased(from, to, Duration::ZERO), from);
        assert_eq!(eased(from, to, DURATION), to);
        assert_eq!(eased(from, to, DURATION * 3), to);
        let mut last = from;
        for ms in (0..150).step_by(10) {
            let y = eased(from, to, ms * MS);
            assert!(y <= last && y >= to, "{ms} ms: {y:?}");
            last = y;
        }
        // An ease-out covers most of the way in the first half.
        assert!(eased(from, to, 75 * MS) < px(-45.));
    }

    #[test]
    fn one_notch_ends_where_the_jump_would_have() {
        let now = Instant::now();
        let mut scroll = SmoothScroll::default();
        // gpui jumped from -100 to -160; the view goes back to -100 for now.
        let at = scroll.wheel(px(-100.), px(-160.), px(-1000.), now);
        assert_eq!(at, px(-100.));
        let shown = run(&mut scroll, at, now);
        assert_eq!(shown.first(), Some(&px(-100.)));
        assert_eq!(shown.last(), Some(&px(-160.)));
        assert!(shown.len() >= 8, "{} frames", shown.len());
        assert!(!scroll.is_moving());
        // At rest nothing is left to do.
        assert_eq!(scroll.step(px(-160.), now + DURATION * 2), None);
    }

    #[test]
    fn notches_in_a_row_add_up_and_keep_moving() {
        let now = Instant::now();
        let mut scroll = SmoothScroll::default();
        let mut at = scroll.wheel(px(0.), px(-60.), px(-1000.), now);
        at = scroll.step(at, now + 40 * MS).unwrap();
        let before = at;
        // A second notch before the first ends: on from the first's target.
        at = scroll.wheel(at, at - px(60.), px(-1000.), now + 40 * MS);
        assert_eq!(at, before, "the view does not jump");
        assert_eq!(scroll.target(), Some(px(-120.)));
        at = scroll.wheel(at, at - px(60.), px(-1000.), now + 40 * MS);
        assert_eq!(scroll.target(), Some(px(-180.)));
        let shown = run(&mut scroll, at, now + 40 * MS);
        assert_eq!(shown.last(), Some(&px(-180.)));
        // Always on the way down, never back.
        assert!(shown.windows(2).all(|pair| pair[1] <= pair[0]));
    }

    #[test]
    fn the_target_stops_at_either_end() {
        let now = Instant::now();
        let mut scroll = SmoothScroll::default();
        // At the top, a notch up goes nowhere and nothing moves.
        let at = scroll.wheel(px(0.), px(60.), px(-1000.), now);
        assert_eq!(at, px(0.));
        assert!(!scroll.is_moving());
        // Near the end, the notch stops at the end.
        let at = scroll.wheel(px(-970.), px(-1030.), px(-1000.), now);
        assert_eq!(scroll.target(), Some(px(-1000.)));
        assert_eq!(run(&mut scroll, at, now).last(), Some(&px(-1000.)));
        // A page past either end stops there too.
        scroll.glide(px(-500.), px(400.), px(-1000.), now);
        assert_eq!(scroll.target(), Some(px(0.)));
        scroll.glide(px(-500.), px(-4000.), px(-1000.), now);
        assert_eq!(scroll.target(), Some(px(-1000.)));
        // A view that does not scroll does not move.
        scroll.glide(px(0.), px(-60.), px(0.), now);
        assert!(!scroll.is_moving());
    }

    #[test]
    fn a_view_moved_another_way_keeps_its_place() {
        let now = Instant::now();
        let mut scroll = SmoothScroll::default();
        scroll.glide(px(0.), px(-300.), px(-1000.), now);
        let at = scroll.step(px(0.), now + 16 * MS).unwrap();
        assert_eq!(scroll.step(at - px(25.), now + 32 * MS), None);
        assert!(!scroll.is_moving());
    }

    #[test]
    fn a_touchpad_or_the_switch_off_keeps_the_jump() {
        let handle = ScrollHandle::new();
        handle.set_offset(point(px(0.), px(-37.)));
        let mut scroll = SmoothScroll::default();
        scroll.glide(px(0.), px(-300.), px(-1000.), Instant::now());
        assert!(!scroll.on_wheel(&handle, px(0.), false, Instant::now()));
        assert_eq!(handle.offset().y, px(-37.));
        assert!(!scroll.is_moving());
    }

    #[test]
    fn the_switch_reads_off_and_its_spellings() {
        assert!(enabled_from(None));
        assert!(enabled_from(Some("on")));
        assert!(enabled_from(Some("")));
        for off in ["off", "OFF", " off ", "0", "false", "no"] {
            assert!(!enabled_from(Some(off)), "{off}");
        }
    }

    #[test]
    fn reveal_moves_as_little_as_gpui_does() {
        let (row, view, count) = (px(40.), px(200.), 100);
        // Already in view: no move.
        assert_eq!(reveal(px(0.), 2, count, row, view), px(0.));
        // Below the view: its bottom at the view's bottom.
        assert_eq!(reveal(px(0.), 5, count, row, view), px(-40.));
        // Above the view: its top at the view's top.
        assert_eq!(reveal(px(-400.), 3, count, row, view), px(-120.));
        // The last row stops at the end of the list.
        assert_eq!(reveal(px(0.), 99, count, row, view), px(-3800.));
        // A list shorter than the view never scrolls.
        assert_eq!(reveal(px(0.), 3, 4, row, view), px(0.));
    }
}
