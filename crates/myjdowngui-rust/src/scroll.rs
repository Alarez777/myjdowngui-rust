//! App-side scroll acceleration for egui on Linux.
//!
//! Wayland compositors already apply libinput acceleration to touchpads and
//! deliver smooth pixel deltas, but winit reports them as `Point` events with
//! no source/phase information and egui only applies its base speed to `Line`
//! deltas. Mouse wheels arrive as `Line` deltas and have no acceleration at all.
//!
//! This module keeps egui's smoothing and adds:
//! - a base gain for trackpad `Point` deltas, which winit under-scales;
//! - velocity-based acceleration for both trackpads (`Point`) and wheels
//!   (`Line`/`Page`) when events keep arriving rapidly;
//! - a short hold so the smoothing tail of a gesture keeps the same gain.
//!
//! It never touches Ctrl/Cmd+wheel zoom events.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use eframe::egui::{Event, MouseWheelUnit};

/// Base scroll speed for one wheel line, shared with egui's `InputOptions`.
pub(crate) const LINE_SCROLL_SPEED: f32 = 56.0;

/// Trackpad point deltas need a boost on Linux/Wayland; winit delivers them
/// without the scaling GTK applies and egui has no base gain for `Point`.
const POINT_BASE_GAIN: f32 = 1.6;
const POINT_MIN_SPEED: f32 = 350.0; // points per second
const POINT_MAX_SPEED: f32 = 2200.0;
const POINT_MAX_EXTRA: f32 = 2.4; // total up to 4.0x

/// Mouse wheels already use `LINE_SCROLL_SPEED`; only rapid sequences gain.
const LINE_MIN_RATE: f32 = 2.5; // notches per second
const LINE_MAX_RATE: f32 = 10.0;
const LINE_MAX_EXTRA: f32 = 2.2; // total up to 3.2x

const RAPID_GAP: Duration = Duration::from_millis(180);
const HOLD_GAIN: Duration = Duration::from_millis(200);
const PAGE_POINTS: f32 = 400.0;

#[derive(Debug, Default)]
pub(crate) struct ScrollAccel {
    last_event: Option<Instant>,
    ema_point_speed: f32,
    ema_line_rate: f32,
    gain: f32,
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn trace_enabled() -> bool {
    static TRACE: OnceLock<bool> = OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("MYJD_SCROLL_TRACE").is_some())
}

impl ScrollAccel {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Inspect this frame's events and return the multiplier to apply to
    /// egui's `smooth_scroll_delta`, or `None` when nothing should be scaled.
    pub(crate) fn observe(&mut self, events: &[Event], now: Instant) -> Option<f32> {
        let mut point_pts = 0.0_f32;
        let mut line_pts = 0.0_f32;
        let mut is_zoom = false;

        for event in events {
            if let Event::MouseWheel { unit, delta, modifiers, .. } = event {
                if modifiers.command || modifiers.ctrl {
                    is_zoom = true;
                    continue;
                }
                let magnitude = delta.x.abs() + delta.y.abs();
                match unit {
                    MouseWheelUnit::Point => point_pts += magnitude,
                    MouseWheelUnit::Line => line_pts += magnitude * LINE_SCROLL_SPEED,
                    MouseWheelUnit::Page => line_pts += magnitude * PAGE_POINTS,
                }
            }
        }

        if is_zoom {
            self.reset();
            return None;
        }

        if point_pts <= 0.0 && line_pts <= 0.0 {
            if self.last_event.is_some_and(|last| now.saturating_duration_since(last) <= HOLD_GAIN) {
                return Some(self.gain);
            }
            self.reset();
            return None;
        }

        let previous = self.last_event;
        let gap = previous.map(|last| now.saturating_duration_since(last));
        let rapid = gap.is_some_and(|gap| gap <= RAPID_GAP);
        let gap_secs = gap.map_or(0.2, |gap| gap.as_secs_f32().clamp(0.008, 0.2));

        if point_pts > 0.0 {
            let speed = point_pts / gap_secs;
            self.ema_point_speed =
                if rapid && self.ema_point_speed > 0.0 { self.ema_point_speed * 0.5 + speed * 0.5 } else { speed };
        }
        if line_pts > 0.0 {
            let rate = (line_pts / LINE_SCROLL_SPEED) / gap_secs;
            self.ema_line_rate =
                if rapid && self.ema_line_rate > 0.0 { self.ema_line_rate * 0.5 + rate * 0.5 } else { rate };
        }

        let total = point_pts + line_pts;
        let base = (point_pts * POINT_BASE_GAIN + line_pts) / total;
        let extra = if rapid {
            let t_point = smoothstep((self.ema_point_speed - POINT_MIN_SPEED) / (POINT_MAX_SPEED - POINT_MIN_SPEED));
            let t_line = smoothstep((self.ema_line_rate - LINE_MIN_RATE) / (LINE_MAX_RATE - LINE_MIN_RATE));
            (point_pts * t_point * POINT_MAX_EXTRA + line_pts * t_line * LINE_MAX_EXTRA) / total
        } else {
            0.0
        };

        self.gain = base + extra;
        self.last_event = Some(now);

        if trace_enabled() {
            eprintln!(
                "scroll: point={point_pts:.1}pt line={line_pts:.1}pt gap={:.1}ms ema_point={:.0}pt/s ema_line={:.1}/s gain={:.2}",
                gap.map_or(f32::INFINITY, |gap| gap.as_secs_f32() * 1000.0),
                self.ema_point_speed,
                self.ema_line_rate,
                self.gain
            );
        }

        Some(self.gain)
    }
}

/// Apply the computed gain to egui's smoothed delta before widgets run.
pub(crate) fn apply(ctx: &eframe::egui::Context, accel: &mut ScrollAccel) {
    let gain = ctx.input(|input| accel.observe(&input.events, Instant::now()));
    if let Some(gain) = gain
        && (gain - 1.0).abs() > f32::EPSILON
    {
        ctx.input_mut(|input| {
            input.smooth_scroll_delta *= gain;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Modifiers, MouseWheelSource, TouchPhase, Vec2, vec2};

    fn wheel(unit: MouseWheelUnit, delta: Vec2, modifiers: Modifiers) -> Event {
        Event::MouseWheel { unit, delta, phase: TouchPhase::Move, source: MouseWheelSource::Unknown, modifiers }
    }

    fn point(dy: f32) -> Event {
        wheel(MouseWheelUnit::Point, vec2(0.0, -dy), Modifiers::NONE)
    }

    fn line(dy: f32) -> Event {
        wheel(MouseWheelUnit::Line, vec2(0.0, -dy), Modifiers::NONE)
    }

    #[test]
    fn isolated_point_gets_base_gain_only() {
        let mut accel = ScrollAccel::default();
        let t0 = Instant::now();
        let g = accel.observe(&[point(10.0)], t0).unwrap();
        assert!((g - POINT_BASE_GAIN).abs() < 1e-4, "gain {g}");
        // Still inside the smoothing tail hold window.
        let t1 = t0 + Duration::from_millis(100);
        assert!(accel.observe(&[], t1).is_some());
        // After the hold the tail is back to unscaled.
        let t2 = t0 + Duration::from_millis(250);
        assert!(accel.observe(&[], t2).is_none());
    }

    #[test]
    fn rapid_trackpad_scroll_accelerates_above_base() {
        let mut accel = ScrollAccel::default();
        let t0 = Instant::now();
        let mut gain = 0.0;
        for i in 0..8 {
            let t = t0 + Duration::from_millis(16 * i);
            gain = accel.observe(&[point(40.0)], t).unwrap();
        }
        assert!(gain > 3.5, "fast trackpad gain should be high, got {gain}");
        assert!(gain <= POINT_BASE_GAIN + POINT_MAX_EXTRA + 1e-4, "gain {gain}");
    }

    #[test]
    fn slow_trackpad_scroll_stays_at_base() {
        let mut accel = ScrollAccel::default();
        let t0 = Instant::now();
        for i in 0..5 {
            let t = t0 + Duration::from_millis(200 * i);
            let gain = accel.observe(&[point(3.0)], t).unwrap();
            assert!((gain - POINT_BASE_GAIN).abs() < 1e-4, "slow gain {gain} at {i}");
        }
    }

    #[test]
    fn rapid_wheel_notches_accelerate_but_normal_notches_do_not() {
        let mut rapid = ScrollAccel::default();
        let t0 = Instant::now();
        let mut gain_rapid = 0.0;
        for i in 0..6 {
            let t = t0 + Duration::from_millis(60 * i);
            gain_rapid = rapid.observe(&[line(1.0)], t).unwrap();
        }
        assert!(gain_rapid > 2.6, "rapid wheel gain {gain_rapid}");
        assert!(gain_rapid <= 1.0 + LINE_MAX_EXTRA + 1e-4, "gain {gain_rapid}");

        let mut slow = ScrollAccel::default();
        for i in 0..4 {
            let t = t0 + Duration::from_millis(300 * i);
            let gain = slow.observe(&[line(1.0)], t).unwrap();
            assert!((gain - 1.0).abs() < 1e-4, "single slow notch gain {gain}");
        }
    }

    #[test]
    fn ctrl_wheel_zoom_is_left_alone_and_resets_state() {
        let mut accel = ScrollAccel::default();
        let t0 = Instant::now();
        accel.observe(&[point(20.0)], t0);
        let zoom = wheel(MouseWheelUnit::Line, vec2(0.0, 1.0), Modifiers::CTRL);
        assert!(accel.observe(&[zoom], t0 + Duration::from_millis(16)).is_none());
        assert!(accel.last_event.is_none());
        // An isolated scroll after zooming starts a fresh, unaccelerated gesture.
        let g = accel.observe(&[point(10.0)], t0 + Duration::from_millis(100)).unwrap();
        assert!((g - POINT_BASE_GAIN).abs() < 1e-4, "gain {g}");
    }

    #[test]
    fn horizontal_scroll_uses_the_same_gain() {
        let mut accel = ScrollAccel::default();
        let ev = wheel(MouseWheelUnit::Point, vec2(-25.0, 0.0), Modifiers::NONE);
        let g = accel.observe(&[ev], Instant::now()).unwrap();
        assert!((g - POINT_BASE_GAIN).abs() < 1e-4);
    }
}
