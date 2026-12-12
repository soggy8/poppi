//! The result list's height as the number of results changes: it grows at
//! once and shrinks only once fewer results have stayed for a moment (fast
//! typing makes the count flicker), and both changes ease rather than snap.
//! Times are frame-clock microseconds.

/// How long a change of height takes.
pub const DURATION_US: i64 = 150_000;
/// How long a lower height must hold before the list shrinks to it.
pub const SHRINK_DELAY_US: i64 = 140_000;

#[derive(Debug, Default)]
pub struct ListHeight {
    /// Height being shown.
    shown: f64,
    /// The current change: from, to, started at.
    from: f64,
    to: f64,
    start: i64,
    /// A lower height waiting to be shrunk to, and since when.
    shrink: Option<(f64, i64)>,
    /// The next target is taken as it is (just opened, or out of a
    /// conversation).
    jump: bool,
}

impl ListHeight {
    pub fn new() -> Self {
        Self {
            jump: true,
            ..Self::default()
        }
    }

    /// Show the next target without easing.
    pub fn reset(&mut self) {
        self.jump = true;
        self.shrink = None;
    }

    /// The list now needs `target` pixels.
    pub fn set_target(&mut self, target: i32, now: i64) {
        let target = f64::from(target.max(0));
        if self.jump {
            self.jump = false;
            self.shown = target;
            self.from = target;
            self.to = target;
            self.shrink = None;
            return;
        }
        self.advance(now);
        if target > self.shown || (target > self.to && target <= self.shown) {
            // Grow now, from wherever it is.
            self.shrink = None;
            self.begin(target, now);
        } else if target < self.shown {
            // Shrink later, if it stays lower; a new lower height doesn't
            // restart the wait.
            let since = self.shrink.map_or(now, |(_, since)| since);
            self.shrink = Some((target, since));
            // Stop easing towards a height it no longer needs.
            if self.to > self.shown {
                self.begin(self.shown, now);
            }
        } else {
            self.shrink = None;
            if self.to != target {
                self.begin(target, now);
            }
        }
    }

    /// Advance to `now`; the height to show and whether more frames are
    /// needed.
    pub fn tick(&mut self, now: i64) -> (i32, bool) {
        self.advance(now);
        if let Some((target, since)) = self.shrink {
            if now - since >= SHRINK_DELAY_US {
                self.shrink = None;
                // From when the wait ended, not from this frame.
                self.begin(target, since + SHRINK_DELAY_US);
                self.advance(now);
            }
        }
        let moving = self.shown != self.to;
        (self.shown.round() as i32, moving || self.shrink.is_some())
    }

    /// Settled: nothing moving or waiting.
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.shown == self.to && self.shrink.is_none()
    }

    fn begin(&mut self, to: f64, now: i64) {
        self.from = self.shown;
        self.to = to;
        self.start = now;
    }

    fn advance(&mut self, now: i64) {
        let t = ((now - self.start) as f64 / DURATION_US as f64).clamp(0.0, 1.0);
        self.shown = if t >= 1.0 {
            self.to
        } else {
            self.from + (self.to - self.from) * ease_out(t)
        };
    }
}

/// Fast start, gentle end.
fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1000;

    fn opened_at(height: i32) -> ListHeight {
        let mut h = ListHeight::new();
        h.set_target(height, 0);
        h
    }

    #[test]
    fn opening_shows_the_height_at_once() {
        let mut h = opened_at(290);
        assert_eq!(h.tick(0), (290, false));
        assert!(h.idle());
    }

    #[test]
    fn growing_starts_now_and_eases_in() {
        let mut h = opened_at(174);
        h.set_target(290, 1000 * MS);
        let (start, moving) = h.tick(1000 * MS);
        assert_eq!((start, moving), (174, true));
        let (mid, _) = h.tick(1075 * MS);
        // Ease out: past halfway at half the time.
        assert!(mid > 232 && mid < 290, "{mid}");
        assert_eq!(h.tick(1000 * MS + DURATION_US), (290, false));
    }

    #[test]
    fn shrinking_waits_then_eases() {
        let mut h = opened_at(290);
        h.set_target(174, 1000 * MS);
        assert_eq!(h.tick(1000 * MS + SHRINK_DELAY_US - 1), (290, true));
        let (h0, moving) = h.tick(1000 * MS + SHRINK_DELAY_US);
        assert_eq!((h0, moving), (290, true));
        let end = 1000 * MS + SHRINK_DELAY_US + DURATION_US;
        let (mid, _) = h.tick(end - DURATION_US / 2);
        assert!(mid > 174 && mid < 290, "{mid}");
        assert_eq!(h.tick(end), (174, false));
    }

    #[test]
    fn a_count_that_flickers_down_and_back_does_not_move() {
        // 5 results, then 3 for one keystroke, then 5 again.
        let mut h = opened_at(290);
        h.set_target(174, 1000 * MS);
        h.tick(1016 * MS);
        h.set_target(290, 1080 * MS);
        for t in (1080..1500).step_by(16) {
            assert_eq!(h.tick(t * MS).0, 290);
        }
        assert!(h.idle());
    }

    #[test]
    fn a_flicker_to_an_in_between_count_grows_only_to_it_later() {
        // 5 → 3 → 4: it waits at 5's height, then settles on 4's.
        let mut h = opened_at(290);
        h.set_target(174, 1000 * MS);
        h.set_target(232, 1060 * MS);
        assert_eq!(h.tick(1100 * MS).0, 290);
        // The wait counts from the first lower count.
        let settle = 1000 * MS + SHRINK_DELAY_US + DURATION_US;
        assert_eq!(h.tick(settle), (232, false));
    }

    #[test]
    fn growing_while_shrinking_turns_around_smoothly() {
        let mut h = opened_at(290);
        h.set_target(58, 0);
        let mid = SHRINK_DELAY_US + DURATION_US / 3;
        let (at, _) = h.tick(mid);
        assert!(at < 290 && at > 58);
        h.set_target(290, mid);
        // No jump: it starts from where it was.
        assert_eq!(h.tick(mid).0, at);
        assert_eq!(h.tick(mid + DURATION_US), (290, false));
    }

    #[test]
    fn reset_jumps_to_the_next_height() {
        let mut h = opened_at(290);
        h.set_target(58, 0);
        h.reset();
        h.set_target(116, 10 * MS);
        assert_eq!(h.tick(10 * MS), (116, false));
    }
}
