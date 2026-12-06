/// Scrolling for the horizontal lists. Mouse wheel notches step the list by
/// a fixed amount with a short eased animation; trackpad swipes move it
/// directly and stop at the ends; only a fast flick keeps going for a moment
/// after release. Every animated move rides a critically damped spring,
/// which never overshoots, and a list never settles against the direction
/// it was last moved.
#[derive(Clone, Copy, Debug)]
pub struct Glide {
    pub pos: f32,
    velocity: f32,
    target: Option<f32>,
    /// Rest positions are whole multiples of this (carousel cards).
    snap: Option<f32>,
    /// Distance below which the list counts as settled.
    epsilon: f32,
    /// Release speed, in units per second, that counts as a flick.
    fling: f32,
    /// Time since the last trackpad input.
    idle: f32,
    direction: f32,
    /// Where the current swipe started, to undo accidental nudges.
    gesture_origin: Option<f32>,
}

/// Coasting speed falls by e every 1/FRICTION seconds.
const FRICTION: f32 = 6.0;
/// Spring stiffness (rad/s); settles in roughly 4/SPRING seconds.
const SPRING: f32 = 18.0;
/// Trackpads deliver events slower than the screen refreshes; wait this
/// long without input before treating the swipe as finished.
const RELEASE_SECONDS: f32 = 0.04;
/// A carousel swipe shorter than this (in cards) goes back to where it began.
const NUDGE: f32 = 0.15;

impl Default for Glide {
    fn default() -> Self {
        Self::pixels()
    }
}

impl Glide {
    pub fn pixels() -> Self {
        Self {
            pos: 0.0,
            velocity: 0.0,
            target: None,
            snap: None,
            epsilon: 0.3,
            fling: 1400.0,
            idle: 1.0,
            direction: 0.0,
            gesture_origin: None,
        }
    }

    /// Position measured in cards, coming to rest on whole cards.
    pub fn items() -> Self {
        Self {
            snap: Some(1.0),
            epsilon: 0.002,
            fling: 4.5,
            ..Self::pixels()
        }
    }

    /// Where the list will come to rest if nothing else happens.
    pub fn goal(&self) -> f32 {
        if let Some(target) = self.target {
            return target;
        }
        let coast = if self.velocity.abs() >= self.fling {
            self.velocity / FRICTION
        } else {
            0.0
        };
        let rest = self.pos + coast;
        match self.snap {
            Some(step) => self.settle_point(rest, step),
            None => rest,
        }
    }

    /// The card or position the list is heading to right now, without
    /// guessing how a swipe in progress will end.
    pub fn current(&self) -> f32 {
        self.target.unwrap_or(self.pos)
    }

    pub fn glide_to(&mut self, target: f32) {
        self.target = Some(target);
        self.gesture_origin = None;
    }

    /// One mouse wheel movement: step from wherever the list is heading,
    /// so quick notches add up instead of restarting from the current spot.
    pub fn nudge(&mut self, amount: f32) {
        if amount == 0.0 {
            return;
        }
        let base = self.target.unwrap_or(self.pos);
        let mut target = base + amount;
        if let Some(step) = self.snap {
            target = (target / step).round() * step;
            if target == base {
                target = base + step * amount.signum();
            }
        }
        self.direction = amount.signum();
        self.gesture_origin = None;
        self.idle = RELEASE_SECONDS;
        self.target = Some(target);
    }

    pub fn jump(&mut self, pos: f32) {
        self.pos = pos;
        self.velocity = 0.0;
        self.target = None;
        self.gesture_origin = None;
    }

    /// The card to settle on after a swipe: back where it started for an
    /// accidental nudge, otherwise the next card in the direction of travel,
    /// so it never pulls against the swipe.
    fn settle_point(&self, rest: f32, step: f32) -> f32 {
        if let Some(origin) = self.gesture_origin
            && (rest - origin).abs() < NUDGE * step
        {
            return (origin / step).round() * step;
        }
        let units = rest / step;
        let edge = 0.02;
        if self.direction > 0.0 {
            (units - edge).ceil() * step
        } else if self.direction < 0.0 {
            (units + edge).floor() * step
        } else {
            units.round() * step
        }
    }

    /// Advance one frame. `input` is this frame's trackpad distance in the
    /// glide's units, positive toward the end of the list.
    pub fn update(&mut self, dt: f32, input: f32, max: f32) {
        let max = max.max(0.0);
        let dt = dt.clamp(0.0, 0.05);
        if dt <= 0.0 {
            return;
        }
        if input != 0.0 {
            if self.gesture_origin.is_none() {
                self.gesture_origin = Some(self.current());
            }
            self.target = None;
            self.idle = 0.0;
            self.direction = input.signum();
            let moved = (self.pos + input).clamp(0.0, max);
            let instant = (moved - self.pos) / dt;
            self.pos = moved;
            self.velocity = if instant == 0.0 || instant.signum() != self.velocity.signum() {
                instant
            } else {
                self.velocity * 0.5 + instant * 0.5
            };
            return;
        }
        self.idle += dt;

        if self.target.is_none() {
            if let Some(step) = self.snap {
                if self.idle >= RELEASE_SECONDS && self.gesture_origin.is_some() {
                    let rest = self.goal().clamp(0.0, max);
                    self.gesture_origin = None;
                    if (rest - self.pos).abs() > self.epsilon {
                        self.target = Some(rest);
                    } else {
                        self.jump(rest);
                    }
                } else if self.idle >= RELEASE_SECONDS {
                    // Left between cards some other way (the scrollbar).
                    let nearest = ((self.pos / step).round() * step).clamp(0.0, max);
                    if (nearest - self.pos).abs() > self.epsilon {
                        self.target = Some(nearest);
                    }
                }
            } else if self.velocity.abs() >= self.fling || self.idle < RELEASE_SECONDS {
                // Between trackpad events, and after a flick, keep moving.
                self.pos = (self.pos + self.velocity * dt).clamp(0.0, max);
                if self.idle >= RELEASE_SECONDS {
                    self.velocity *= (-FRICTION * dt).exp();
                }
                if self.pos <= 0.0 || self.pos >= max {
                    self.velocity = 0.0;
                }
            } else {
                self.velocity = 0.0;
                self.gesture_origin = None;
            }
        }

        if let Some(target) = self.target {
            let target = target.clamp(0.0, max);
            self.target = Some(target);
            // Small fixed substeps keep the spring stable at low frame rates.
            let steps = (dt / (1.0 / 240.0)).ceil().max(1.0) as usize;
            let h = dt / steps as f32;
            for _ in 0..steps {
                let accel = SPRING * SPRING * (target - self.pos) - 2.0 * SPRING * self.velocity;
                self.velocity += accel * h;
                self.pos += self.velocity * h;
            }
            if (target - self.pos).abs() < self.epsilon && self.velocity.abs() < self.epsilon * 20.0
            {
                self.jump(target);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(glide: &mut Glide, frames: usize, max: f32) -> Vec<f32> {
        (0..frames)
            .map(|_| {
                glide.update(1.0 / 60.0, 0.0, max);
                glide.pos
            })
            .collect()
    }

    fn never_backwards(positions: &[f32], forward: bool) {
        for pair in positions.windows(2) {
            let moved = pair[1] - pair[0];
            assert!(
                if forward {
                    moved >= -1.0e-4
                } else {
                    moved <= 1.0e-4
                },
                "moved against the scroll: {pair:?}"
            );
        }
    }

    #[test]
    fn slow_swipe_stops_where_it_was_left() {
        let mut glide = Glide::pixels();
        for _ in 0..5 {
            glide.update(1.0 / 60.0, 8.0, 5000.0);
        }
        let released = glide.pos;
        run(&mut glide, 120, 5000.0);
        assert!((glide.pos - released).abs() < 20.0);
        assert_eq!(glide.goal(), glide.pos);
    }

    #[test]
    fn a_flick_coasts_then_stops() {
        let mut glide = Glide::pixels();
        for _ in 0..5 {
            glide.update(1.0 / 60.0, 60.0, 5000.0);
        }
        let released = glide.pos;
        let path = run(&mut glide, 240, 5000.0);
        never_backwards(&path, true);
        assert!(
            glide.pos > released + 100.0,
            "coasted {}",
            glide.pos - released
        );
        assert_eq!(glide.goal(), glide.pos, "came to rest");
    }

    #[test]
    fn never_moves_past_either_end() {
        let mut glide = Glide::pixels();
        for _ in 0..5 {
            glide.update(1.0 / 60.0, -30.0, 1000.0);
        }
        assert_eq!(glide.pos, 0.0);
        glide.jump(990.0);
        for _ in 0..5 {
            glide.update(1.0 / 60.0, 60.0, 1000.0);
        }
        assert_eq!(glide.pos, 1000.0);
        run(&mut glide, 60, 1000.0);
        assert_eq!(glide.pos, 1000.0);
    }

    #[test]
    fn wheel_notches_add_up_and_ease_forward() {
        let mut glide = Glide::pixels();
        glide.nudge(180.0);
        glide.update(1.0 / 60.0, 0.0, 5000.0);
        glide.nudge(180.0);
        let path = run(&mut glide, 120, 5000.0);
        never_backwards(&path, true);
        assert_eq!(glide.pos, 360.0);
    }

    #[test]
    fn eases_to_target_without_overshoot() {
        let mut glide = Glide::pixels();
        glide.glide_to(600.0);
        let path = run(&mut glide, 120, 1000.0);
        never_backwards(&path, true);
        assert!(path.iter().all(|pos| *pos <= 600.0));
        assert_eq!(glide.pos, 600.0);
    }

    #[test]
    fn carousel_wheel_steps_one_card_per_notch() {
        let mut glide = Glide::items();
        for _ in 0..3 {
            glide.nudge(1.0);
        }
        let path = run(&mut glide, 120, 20.0);
        never_backwards(&path, true);
        assert_eq!(glide.pos, 3.0);
    }

    #[test]
    fn carousel_swipe_past_a_card_settles_forward() {
        let mut glide = Glide::items();
        // Swipe from card 0 to just past card 1, as in a real trace.
        for _ in 0..43 {
            glide.update(1.0 / 60.0, 0.025, 20.0);
        }
        assert!(glide.pos > 1.0 && glide.pos < 1.1);
        let path = run(&mut glide, 240, 20.0);
        never_backwards(&path, true);
        assert_eq!(glide.pos, 2.0);
    }

    #[test]
    fn carousel_accidental_nudge_returns_to_its_card() {
        let mut glide = Glide::items();
        glide.jump(3.0);
        glide.update(1.0 / 60.0, 0.05, 20.0);
        run(&mut glide, 240, 20.0);
        assert_eq!(glide.pos, 3.0);
    }

    #[test]
    fn swipe_gaps_do_not_settle_mid_swipe() {
        let mut glide = Glide::items();
        for frame in 0..60 {
            // A trackpad event every other frame.
            let input = if frame % 2 == 0 { 0.03 } else { 0.0 };
            let before = glide.pos;
            glide.update(1.0 / 120.0, input, 20.0);
            assert!(glide.pos >= before - 1.0e-4, "pulled back mid-swipe");
        }
    }
}
