//! Animation: easing curves, tweens, springs, keyframes, and a keyed [`Animator`] that any
//! widget, window or custom element can use with one call per frame.
//!
//! ```ignore
//! // Inside a widget: hover fade, retargets smoothly mid-flight.
//! let t = animator.animate(id, if hovered { 1.0 } else { 0.0 }, Motion::FAST);
//! // Window pop-in: starts at 0.92 on first sight, springs to 1.0.
//! let s = animator.animate_from(id, 0.92, 1.0, Motion::BOUNCY);
//! // Keep painting a closing window while it fades out.
//! if let Some(v) = animator.presence(id, open, Motion::NORMAL) { /* paint with opacity v */ }
//! ```
//!
//! All state is plain `[f32; 4]` arrays, so [`Anim`] is `Copy` and the [`Animator`] keeps
//! one inline entry per id in a hash map: no boxing, and no allocations once warmed up.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::geom::{Color, Rect, Vec2};
use crate::paint::{Corners, Transform};

/// A value that can be animated: packed into up to 4 floats, interpolated per component.
pub trait Animatable: Copy {
    /// Packs the value (unused components 0).
    fn to_array(self) -> [f32; 4];
    /// Unpacks what [`to_array`](Self::to_array) packed.
    fn from_array(a: [f32; 4]) -> Self;
    /// `a` at `t` = 0, `b` at `t` = 1.
    fn lerp(a: Self, b: Self, t: f32) -> Self {
        let (a, b) = (a.to_array(), b.to_array());
        Self::from_array(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t))
    }
}

/// Implemented for f32, Vec2, Color, Rect, Corners, Transform (and [f32; 2..=4]).
impl Animatable for f32 {
    fn to_array(self) -> [f32; 4] {
        [self, 0.0, 0.0, 0.0]
    }
    fn from_array(a: [f32; 4]) -> f32 {
        a[0]
    }
}

impl Animatable for Vec2 {
    fn to_array(self) -> [f32; 4] {
        [self.x, self.y, 0.0, 0.0]
    }
    fn from_array(a: [f32; 4]) -> Vec2 {
        Vec2 { x: a[0], y: a[1] }
    }
}

/// Interpolated per channel in the color's own (sRGB, straight alpha) space.
impl Animatable for Color {
    fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
    fn from_array(a: [f32; 4]) -> Color {
        Color { r: a[0], g: a[1], b: a[2], a: a[3] }
    }
}

impl Animatable for Rect {
    fn to_array(self) -> [f32; 4] {
        [self.min.x, self.min.y, self.max.x, self.max.y]
    }
    fn from_array(a: [f32; 4]) -> Rect {
        Rect { min: Vec2 { x: a[0], y: a[1] }, max: Vec2 { x: a[2], y: a[3] } }
    }
}

impl Animatable for Corners {
    fn to_array(self) -> [f32; 4] {
        self.0
    }
    fn from_array(a: [f32; 4]) -> Corners {
        Corners(a)
    }
}

impl Animatable for Transform {
    fn to_array(self) -> [f32; 4] {
        [self.translate.x, self.translate.y, self.scale, 0.0]
    }
    fn from_array(a: [f32; 4]) -> Transform {
        Transform { translate: Vec2 { x: a[0], y: a[1] }, scale: a[2] }
    }
}

impl Animatable for [f32; 2] {
    fn to_array(self) -> [f32; 4] {
        [self[0], self[1], 0.0, 0.0]
    }
    fn from_array(a: [f32; 4]) -> [f32; 2] {
        [a[0], a[1]]
    }
}

impl Animatable for [f32; 3] {
    fn to_array(self) -> [f32; 4] {
        [self[0], self[1], self[2], 0.0]
    }
    fn from_array(a: [f32; 4]) -> [f32; 3] {
        [a[0], a[1], a[2]]
    }
}

impl Animatable for [f32; 4] {
    fn to_array(self) -> [f32; 4] {
        self
    }
    fn from_array(a: [f32; 4]) -> [f32; 4] {
        a
    }
}

/// How a tween's progress maps to its value's progress (the standard easing curves).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    /// Constant speed.
    Linear,
    /// Quadratic: starts slow.
    InQuad,
    /// Quadratic: ends slow.
    OutQuad,
    /// Quadratic: starts and ends slow.
    InOutQuad,
    /// Cubic: starts slow.
    InCubic,
    /// Cubic: ends slow.
    OutCubic,
    /// Cubic: starts and ends slow.
    InOutCubic,
    /// Exponential: starts very slow.
    InExpo,
    /// Exponential: ends very slow.
    OutExpo,
    /// Exponential: starts and ends very slow.
    InOutExpo,
    /// Overshoots slightly then settles.
    OutBack,
    /// Overshoots and wobbles before settling.
    OutElastic,
    /// Bounces at the end like a dropped ball.
    OutBounce,
    /// CSS `cubic-bezier(x1, y1, x2, y2)`.
    CubicBezier(f32, f32, f32, f32),
    /// CSS `steps(n)`.
    Steps(u32),
}

impl Easing {
    /// CSS `ease`.
    pub const EASE: Easing = Easing::CubicBezier(0.25, 0.1, 0.25, 1.0);
    /// CSS `ease-in`.
    pub const EASE_IN: Easing = Easing::CubicBezier(0.42, 0.0, 1.0, 1.0);
    /// CSS `ease-out`.
    pub const EASE_OUT: Easing = Easing::CubicBezier(0.0, 0.0, 0.58, 1.0);
    /// CSS `ease-in-out`.
    pub const EASE_IN_OUT: Easing = Easing::CubicBezier(0.42, 0.0, 0.58, 1.0);

    /// Maps progress 0..=1 to eased progress (may overshoot for Back/Elastic).
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::InQuad => t * t,
            Easing::OutQuad => 1.0 - (1.0 - t) * (1.0 - t),
            Easing::InOutQuad => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    let u = -2.0 * t + 2.0;
                    1.0 - u * u / 2.0
                }
            }
            Easing::InCubic => t * t * t,
            Easing::OutCubic => {
                let u = 1.0 - t;
                1.0 - u * u * u
            }
            Easing::InOutCubic => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let u = -2.0 * t + 2.0;
                    1.0 - u * u * u / 2.0
                }
            }
            Easing::InExpo => {
                if t <= 0.0 {
                    0.0
                } else {
                    (10.0 * t - 10.0).exp2()
                }
            }
            Easing::OutExpo => {
                if t >= 1.0 {
                    1.0
                } else {
                    1.0 - (-10.0 * t).exp2()
                }
            }
            Easing::InOutExpo => {
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else if t < 0.5 {
                    (20.0 * t - 10.0).exp2() / 2.0
                } else {
                    (2.0 - (-20.0 * t + 10.0).exp2()) / 2.0
                }
            }
            Easing::OutBack => {
                const C1: f32 = 1.70158;
                const C3: f32 = C1 + 1.0;
                let u = t - 1.0;
                1.0 + C3 * u * u * u + C1 * u * u
            }
            Easing::OutElastic => {
                const C4: f32 = 2.0 * std::f32::consts::PI / 3.0;
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else {
                    (-10.0 * t).exp2() * ((10.0 * t - 0.75) * C4).sin() + 1.0
                }
            }
            Easing::OutBounce => out_bounce(t),
            Easing::CubicBezier(x1, y1, x2, y2) => cubic_bezier(x1, y1, x2, y2, t),
            Easing::Steps(n) => {
                // CSS `steps(n)` = `steps(n, jump-end)`: jumps at the end of each interval.
                let n = n.max(1) as f32;
                if t >= 1.0 {
                    1.0
                } else {
                    (t * n).floor() / n
                }
            }
        }
    }
}

fn out_bounce(t: f32) -> f32 {
    const N1: f32 = 7.5625;
    const D1: f32 = 2.75;
    if t < 1.0 / D1 {
        N1 * t * t
    } else if t < 2.0 / D1 {
        let t = t - 1.5 / D1;
        N1 * t * t + 0.75
    } else if t < 2.5 / D1 {
        let t = t - 2.25 / D1;
        N1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / D1;
        N1 * t * t + 0.984375
    }
}

/// CSS cubic-bezier timing: the curve runs from (0,0) to (1,1) with control points
/// (x1,y1), (x2,y2). Given progress `x`, find the curve parameter `s` with X(s) = x
/// (Newton's method, bisection if Newton stalls), then return Y(s).
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    // CSS requires x control points in [0, 1], which makes X(s) monotonic.
    let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
    // Bernstein form expanded to a s^3 + b s^2 + c s (P0 = 0, P3 = 1).
    let cx = 3.0 * x1;
    let bx = 3.0 * (x2 - x1) - cx;
    let ax = 1.0 - cx - bx;
    let cy = 3.0 * y1;
    let by = 3.0 * (y2 - y1) - cy;
    let ay = 1.0 - cy - by;
    let sample_x = |s: f32| ((ax * s + bx) * s + cx) * s;
    let slope_x = |s: f32| (3.0 * ax * s + 2.0 * bx) * s + cx;
    let sample_y = |s: f32| ((ay * s + by) * s + cy) * s;

    const EPS: f32 = 1e-6;
    let mut s = x;
    for _ in 0..8 {
        let err = sample_x(s) - x;
        if err.abs() < EPS {
            return sample_y(s);
        }
        let d = slope_x(s);
        if d.abs() < 1e-6 {
            break;
        }
        s -= err / d;
    }
    // Bisection fallback: X is monotonic on [0, 1].
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    s = x;
    for _ in 0..40 {
        let v = sample_x(s);
        if (v - x).abs() < EPS {
            break;
        }
        if v < x {
            lo = s;
        } else {
            hi = s;
        }
        s = 0.5 * (lo + hi);
    }
    sample_y(s)
}

/// How a value moves toward its target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// Fixed-duration tween (seconds), after `delay` seconds.
    Tween {
        /// Seconds from start to target.
        duration: f32,
        /// Progress curve.
        easing: Easing,
        /// Seconds before it starts moving.
        delay: f32,
    },
    /// Physical spring; keeps velocity when retargeted mid-flight.
    Spring {
        /// Pull toward the target.
        stiffness: f32,
        /// Friction: higher settles with less overshoot.
        damping: f32,
        /// Inertia of the value.
        mass: f32,
    },
    /// Jump straight to the target.
    Instant,
}

impl Motion {
    /// No animation.
    pub const INSTANT: Motion = Motion::Instant;
    /// Hover/press feedback.
    pub const FAST: Motion = Motion::Tween { duration: 0.12, easing: Easing::OutCubic, delay: 0.0 };
    /// Panels, popups, tabs.
    pub const NORMAL: Motion = Motion::Tween { duration: 0.2, easing: Easing::OutCubic, delay: 0.0 };
    /// Larger moves: 0.35 s ease-in-out.
    pub const SLOW: Motion = Motion::Tween { duration: 0.35, easing: Easing::InOutCubic, delay: 0.0 };
    /// Critically damped-ish spring, no visible overshoot.
    pub const SMOOTH: Motion = Motion::Spring { stiffness: 300.0, damping: 34.0, mass: 1.0 };
    /// Springy with a little overshoot (window pop-in, drop previews).
    pub const BOUNCY: Motion = Motion::Spring { stiffness: 420.0, damping: 22.0, mass: 1.0 };

    /// A tween of `duration` seconds with no delay.
    pub const fn tween(duration: f32, easing: Easing) -> Motion {
        Motion::Tween { duration, easing, delay: 0.0 }
    }
    /// A spring of unit mass.
    pub const fn spring(stiffness: f32, damping: f32) -> Motion {
        Motion::Spring { stiffness, damping, mass: 1.0 }
    }
    /// The same tween starting `delay` seconds later (springs and `Instant` unchanged).
    pub const fn delay(self, delay: f32) -> Motion {
        match self {
            Motion::Tween { duration, easing, .. } => Motion::Tween { duration, easing, delay },
            m => m,
        }
    }

    /// The same motion taking `scale` times as long; 0 (or less) makes it instant. Springs
    /// keep their shape (overshoot, settling) stretched in time: stiffness / scale²,
    /// damping / scale.
    pub fn scaled(self, scale: f32) -> Motion {
        if scale <= 0.0 {
            return Motion::Instant;
        }
        match self {
            Motion::Tween { duration, easing, delay } => Motion::Tween { duration: duration * scale, easing, delay: delay * scale },
            Motion::Spring { stiffness, damping, mass } => {
                Motion::Spring { stiffness: stiffness / (scale * scale), damping: damping / scale, mass }
            }
            Motion::Instant => Motion::Instant,
        }
    }
}

/// How fast the whole UI moves: one user preference applied to every transition (see
/// `Style::pace`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Pace {
    /// Transitions take 40% longer.
    Calm,
    /// The timings as designed.
    #[default]
    Balanced,
    /// No animation: every transition jumps straight to its end.
    Fast,
}

impl Pace {
    /// Every pace, slowest first (for a settings picker).
    pub const ALL: [Pace; 3] = [Pace::Calm, Pace::Balanced, Pace::Fast];

    /// How long transitions take relative to their design (0 = no animation).
    pub fn time_scale(self) -> f32 {
        match self {
            Pace::Calm => 1.4,
            Pace::Balanced => 1.0,
            Pace::Fast => 0.0,
        }
    }
}

/// Spring integration step upper bound (seconds).
const SPRING_STEP: f32 = 1.0 / 240.0;
/// Longest gap integrated in one update; bounds the work after a stall (the spring lags
/// instead of burning hundreds of substeps).
const SPRING_MAX_DT: f32 = 0.25;
/// A spring is settled once every component is this close to its target...
const SETTLE_POS: f32 = 1e-3;
/// ...and moving slower than this (units per second).
const SETTLE_VEL: f32 = 1e-2;

/// Type-erased animation state shared by [`Anim`] and [`Animator`] entries.
#[derive(Clone, Copy, Debug)]
struct State {
    cur: [f32; 4],
    /// Tween start value (also the value `restart` returns to).
    from: [f32; 4],
    target: [f32; 4],
    /// Spring velocity, per component.
    vel: [f32; 4],
    /// When the current tween / keyframe timeline started.
    start: f64,
    /// Last time the spring was integrated to.
    last: f64,
    motion: Motion,
    active: bool,
}

impl State {
    fn settled(v: [f32; 4]) -> State {
        State {
            cur: v,
            from: v,
            target: v,
            vel: [0.0; 4],
            start: 0.0,
            last: 0.0,
            motion: Motion::Instant,
            active: false,
        }
    }

    fn set(&mut self, target: [f32; 4], motion: Motion, now: f64) {
        if target == self.target {
            return;
        }
        // Bring `cur` up to date so the new motion starts exactly where the value is.
        self.update(now);
        self.from = self.cur;
        self.target = target;
        self.start = now;
        self.last = now;
        self.motion = motion;
        match motion {
            Motion::Instant => self.finish(),
            // Springs keep `vel`; tweens don't use it.
            Motion::Spring { .. } => self.active = true,
            Motion::Tween { .. } => {
                self.vel = [0.0; 4];
                self.active = true;
            }
        }
    }

    fn finish(&mut self) {
        self.cur = self.target;
        self.vel = [0.0; 4];
        self.active = false;
    }

    fn restart(&mut self, now: f64) {
        self.cur = self.from;
        self.vel = [0.0; 4];
        self.start = now;
        self.last = now;
        self.active = true;
    }

    fn update(&mut self, now: f64) -> [f32; 4] {
        if !self.active {
            return self.cur;
        }
        match self.motion {
            Motion::Instant => self.finish(),
            Motion::Tween { duration, easing, delay } => {
                let elapsed = (now - self.start) as f32 - delay;
                if elapsed <= 0.0 {
                    self.cur = self.from;
                } else if elapsed >= duration {
                    self.finish();
                } else {
                    let e = easing.apply(elapsed / duration);
                    let (a, b) = (self.from, self.target);
                    self.cur = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * e);
                }
            }
            Motion::Spring { stiffness, damping, mass } => {
                let dt = ((now - self.last) as f32).clamp(0.0, SPRING_MAX_DT);
                self.last = now;
                if dt > 0.0 {
                    self.integrate(dt, stiffness, damping, mass.max(1e-4));
                }
            }
        }
        self.cur
    }

    /// Semi-implicit (symplectic) Euler in substeps of at most `SPRING_STEP`:
    /// v += a·h, then x += v·h with the new v. Stable for stiff UI springs at this step.
    fn integrate(&mut self, dt: f32, k: f32, c: f32, m: f32) {
        let n = (dt / SPRING_STEP).ceil().max(1.0);
        let h = dt / n;
        for _ in 0..n as u32 {
            for i in 0..4 {
                let accel = (-k * (self.cur[i] - self.target[i]) - c * self.vel[i]) / m;
                self.vel[i] += accel * h;
                self.cur[i] += self.vel[i] * h;
            }
        }
        let settled = (0..4).all(|i| {
            // Far from zero an f32 can't get within SETTLE_POS (a scroll offset of 10^6 px moves
            // in 1/16 px steps): a few steps away is as close as it gets there.
            let slack = self.target[i].abs() * 8.0 * f32::EPSILON;
            (self.cur[i] - self.target[i]).abs() < SETTLE_POS.max(slack) && self.vel[i].abs() < SETTLE_VEL.max(60.0 * slack)
        });
        if settled {
            self.finish();
        }
    }
}

/// A single animated value you own (in a struct field). Driven by absolute time.
#[derive(Clone, Copy, Debug)]
pub struct Anim<T: Animatable> {
    value: T,
    state: State,
}

impl<T: Animatable> Anim<T> {
    /// Resting at `value`.
    pub fn new(value: T) -> Anim<T> {
        Anim { value, state: State::settled(value.to_array()) }
    }
    /// Starts moving toward `target` from the current value (no-op if already targeting it).
    pub fn set(&mut self, target: T, motion: Motion, now: f64) {
        self.state.set(target.to_array(), motion, now);
        self.value = T::from_array(self.state.cur);
    }
    /// Jumps to `value` and stops.
    pub fn snap(&mut self, value: T) {
        *self = Anim::new(value);
    }
    /// Advances to time `now` and returns the current value.
    pub fn update(&mut self, now: f64) -> T {
        self.value = T::from_array(self.state.update(now));
        self.value
    }
    /// The value as of the last [`set`](Self::set) or [`update`](Self::update).
    pub fn value(&self) -> T {
        self.value
    }
    /// Where it's heading.
    pub fn target(&self) -> T {
        T::from_array(self.state.target)
    }
    /// Still moving toward its target.
    pub fn is_animating(&self) -> bool {
        self.state.active
    }
}

/// What a [`Keyframes`] timeline does after its last frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    /// Holds the last value.
    Once,
    /// Starts over from the beginning.
    Loop,
    /// Plays backward, then forward again, and so on.
    PingPong,
}

/// A timeline of `(time_seconds, value, easing_into_this_frame)`, times ascending.
#[derive(Clone, Debug)]
pub struct Keyframes<T: Animatable> {
    /// `(time, value, easing into it)`, times ascending.
    pub frames: Vec<(f32, T, Easing)>,
    /// What happens after the last frame.
    pub repeat: Repeat,
}

impl<T: Animatable> Keyframes<T> {
    /// Value at `t` seconds since the timeline started. Before the first frame's time the
    /// first value holds; an empty timeline yields the all-zero value.
    pub fn sample(&self, t: f32) -> T {
        let Some(first) = self.frames.first() else {
            return T::from_array([0.0; 4]);
        };
        let d = self.duration();
        let t = if d <= 0.0 {
            0.0
        } else {
            match self.repeat {
                Repeat::Once => t.clamp(0.0, d),
                Repeat::Loop => t.rem_euclid(d),
                Repeat::PingPong => {
                    let m = t.rem_euclid(2.0 * d);
                    if m > d {
                        2.0 * d - m
                    } else {
                        m
                    }
                }
            }
        };
        let last = self.frames[self.frames.len() - 1];
        if t <= first.0 {
            return first.1;
        }
        if t >= last.0 {
            return last.1;
        }
        // First frame strictly after t; 1 <= i < len thanks to the checks above.
        let i = self.frames.partition_point(|f| f.0 <= t);
        let (t0, a, _) = self.frames[i - 1];
        let (t1, b, easing) = self.frames[i];
        let local = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
        T::lerp(a, b, easing.apply(local))
    }
    /// Time of the last frame.
    pub fn duration(&self) -> f32 {
        self.frames.last().map_or(0.0, |f| f.0)
    }
}

/// Hasher for ids that are already well-mixed `u64`s: one multiply + fold instead of SipHash.
#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(self.0 ^ b as u64);
        }
    }
    fn write_u64(&mut self, x: u64) {
        let h = (self.0 ^ x).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 32);
    }
}

struct Entry {
    state: State,
    /// Frame / time this entry was last used (for garbage collection).
    frame: u64,
    time: f64,
}

/// Entries untouched for longer than this (and for more than one frame) are dropped.
const GC_AGE: f64 = 1.0;
/// How often the GC sweep runs (seconds), so its O(n) pass isn't paid every frame.
const GC_INTERVAL: f64 = 0.5;

/// Keyed store of animations for immediate-mode code: call `animate*` every frame with a
/// stable id; entries not touched for a while are dropped. `is_animating()` tells the
/// app shell whether another frame is needed (otherwise it idles).
pub struct Animator {
    entries: HashMap<u64, Entry, BuildHasherDefault<IdHasher>>,
    now: f64,
    frame: u64,
    last_gc: f64,
    /// Set when any entry used this frame is still moving.
    moving: bool,
}

impl Default for Animator {
    fn default() -> Animator {
        Animator::new()
    }
}

impl Animator {
    /// No animations, clock at 0.
    pub fn new() -> Animator {
        Animator {
            entries: HashMap::default(),
            now: 0.0,
            frame: 0,
            last_gc: 0.0,
            moving: false,
        }
    }
    /// Sets the clock for this frame and garbage-collects stale entries.
    ///
    /// An entry is dropped only if it missed at least one whole frame *and* is older than
    /// ~1 s, so a long idle gap between two frames doesn't reset live animations.
    pub fn begin_frame(&mut self, now: f64) {
        self.now = now;
        self.frame += 1;
        self.moving = false;
        if now - self.last_gc >= GC_INTERVAL {
            self.last_gc = now;
            let frame = self.frame;
            self.entries.retain(|_, e| e.frame + 1 >= frame || now - e.time <= GC_AGE);
        }
    }
    /// The clock [`begin_frame`](Self::begin_frame) set (seconds).
    pub fn now(&self) -> f64 {
        self.now
    }
    /// Number of live entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    /// No live entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Looks up (or creates with `init`) the entry for `id` and marks it used this frame.
    fn entry(&mut self, id: u64, init: impl FnOnce() -> State) -> &mut State {
        let (frame, time) = (self.frame, self.now);
        let e = self.entries.entry(id).or_insert_with(|| Entry { state: init(), frame, time });
        e.frame = frame;
        e.time = time;
        &mut e.state
    }

    fn drive(&mut self, id: u64, initial: [f32; 4], target: [f32; 4], motion: Motion) -> [f32; 4] {
        let now = self.now;
        let s = self.entry(id, || State::settled(initial));
        s.set(target, motion, now);
        let v = s.update(now);
        let active = s.active;
        self.moving |= active;
        v
    }

    /// Animates toward `target`; the first call for `id` starts at `target` (no animation).
    pub fn animate<T: Animatable>(&mut self, id: u64, target: T, motion: Motion) -> T {
        let t = target.to_array();
        T::from_array(self.drive(id, t, t, motion))
    }
    /// Like `animate`, but the first call for `id` starts at `initial` (enter animations).
    pub fn animate_from<T: Animatable>(&mut self, id: u64, initial: T, target: T, motion: Motion) -> T {
        T::from_array(self.drive(id, initial.to_array(), target.to_array(), motion))
    }
    /// 0..=1 toward `on`.
    pub fn animate_bool(&mut self, id: u64, on: bool, motion: Motion) -> f32 {
        self.animate(id, if on { 1.0 } else { 0.0 }, motion)
    }
    /// Mount/unmount helper: `Some(progress 0..=1)` while visible or still animating out,
    /// `None` once fully hidden (stop painting). Starts at 0 when first shown.
    /// Progress is clamped to 0..=1 (spring overshoot is cut off).
    pub fn presence(&mut self, id: u64, visible: bool, motion: Motion) -> Option<f32> {
        if !visible && !self.entries.contains_key(&id) {
            return None;
        }
        let target = if visible { 1.0f32 } else { 0.0 };
        let v = self.drive(id, [0.0; 4], target.to_array(), motion)[0];
        let settled = !self.entries[&id].state.active;
        if !visible && settled {
            None
        } else {
            Some(v.clamp(0.0, 1.0))
        }
    }
    /// Plays `frames` from the first time this id is seen (or since `restart`).
    pub fn keyframes<T: Animatable>(&mut self, id: u64, frames: &Keyframes<T>) -> T {
        let now = self.now;
        let s = self.entry(id, || {
            let mut s = State::settled([0.0; 4]);
            s.start = now;
            s
        });
        let t = (now - s.start) as f32;
        s.active = frames.repeat != Repeat::Once || t < frames.duration();
        let active = s.active;
        self.moving |= active;
        frames.sample(t)
    }
    /// Restarts the keyframe/tween clock of `id`: tweens and springs replay from their
    /// start value, keyframes from time 0.
    pub fn restart(&mut self, id: u64) {
        if let Some(e) = self.entries.get_mut(&id) {
            e.state.restart(self.now);
            self.moving = true;
        }
    }
    /// Drops `id`'s animation; its next use starts fresh.
    pub fn remove(&mut self, id: u64) {
        self.entries.remove(&id);
    }
    /// True while any animation touched this frame is still moving (incl. looping keyframes).
    pub fn is_animating(&self) -> bool {
        self.moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Easing; 15] = [
        Easing::Linear,
        Easing::InQuad,
        Easing::OutQuad,
        Easing::InOutQuad,
        Easing::InCubic,
        Easing::OutCubic,
        Easing::InOutCubic,
        Easing::InExpo,
        Easing::OutExpo,
        Easing::InOutExpo,
        Easing::OutBack,
        Easing::OutElastic,
        Easing::OutBounce,
        Easing::EASE,
        Easing::Steps(4),
    ];

    #[test]
    fn easing_endpoints() {
        for e in ALL {
            assert!(e.apply(0.0).abs() < 1e-3, "{e:?} at 0 = {}", e.apply(0.0));
            assert!((e.apply(1.0) - 1.0).abs() < 1e-3, "{e:?} at 1 = {}", e.apply(1.0));
            // Out-of-range input is clamped.
            assert_eq!(e.apply(-1.0), e.apply(0.0));
            assert_eq!(e.apply(2.0), e.apply(1.0));
        }
    }

    #[test]
    fn easing_monotonic() {
        let monotonic = [
            Easing::Linear,
            Easing::InQuad,
            Easing::OutQuad,
            Easing::InOutQuad,
            Easing::InCubic,
            Easing::OutCubic,
            Easing::InOutCubic,
            Easing::InExpo,
            Easing::OutExpo,
            Easing::InOutExpo,
            Easing::EASE,
            Easing::EASE_IN,
            Easing::EASE_OUT,
            Easing::EASE_IN_OUT,
            Easing::Steps(3),
        ];
        for e in monotonic {
            let mut prev = e.apply(0.0);
            for i in 1..=200 {
                let v = e.apply(i as f32 / 200.0);
                assert!(v >= prev - 1e-6, "{e:?} not monotonic at {i}");
                prev = v;
            }
        }
        // OutBack overshoots past 1.
        assert!((0..100).any(|i| Easing::OutBack.apply(i as f32 / 100.0) > 1.0));
    }

    #[test]
    fn css_bezier_samples() {
        // CSS `ease` at 0.5 is 0.8024 (reference value from browsers / bezier-easing).
        assert!((Easing::EASE.apply(0.5) - 0.8024).abs() < 1e-3, "{}", Easing::EASE.apply(0.5));
        // ease-in-out is point-symmetric around (0.5, 0.5).
        assert!((Easing::EASE_IN_OUT.apply(0.5) - 0.5).abs() < 1e-4);
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            let s = Easing::EASE_IN_OUT.apply(t) + Easing::EASE_IN_OUT.apply(1.0 - t);
            assert!((s - 1.0).abs() < 1e-4);
            // cubic-bezier(0,0,1,1) is linear; (1/3,1/3,2/3,2/3) is exactly linear too.
            assert!((Easing::CubicBezier(1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0).apply(t) - t).abs() < 1e-4);
        }
        // Steep curve that stresses Newton (flat X slope at the ends).
        let e = Easing::CubicBezier(1.0, 0.0, 0.0, 1.0);
        assert!((e.apply(0.5) - 0.5).abs() < 1e-3);
        assert!(e.apply(0.1) < e.apply(0.2));
    }

    #[test]
    fn steps() {
        let e = Easing::Steps(4);
        assert_eq!(e.apply(0.1), 0.0);
        assert_eq!(e.apply(0.3), 0.25);
        assert_eq!(e.apply(0.99), 0.75);
        assert_eq!(e.apply(1.0), 1.0);
    }

    #[test]
    fn animatable_roundtrip() {
        let r = Rect { min: Vec2 { x: 1.0, y: 2.0 }, max: Vec2 { x: 3.0, y: 4.0 } };
        assert_eq!(Rect::from_array(r.to_array()), r);
        let c = Color::rgba(0.1, 0.2, 0.3, 0.4);
        assert_eq!(Color::from_array(c.to_array()), c);
        let t = Transform { translate: Vec2 { x: 5.0, y: 6.0 }, scale: 2.0 };
        assert_eq!(Transform::from_array(t.to_array()), t);
        let m = Vec2::lerp(Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 10.0, y: -10.0 }, 0.5);
        assert_eq!(m, Vec2 { x: 5.0, y: -5.0 });
        assert_eq!(<[f32; 3]>::lerp([0.0; 3], [2.0, 4.0, 6.0], 0.5), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn tween_retarget_is_continuous() {
        let mut a = Anim::new(0.0f32);
        a.set(1.0, Motion::NORMAL, 0.0);
        assert!(a.is_animating());
        assert_eq!(a.update(0.0), 0.0);
        let mid = a.update(0.1);
        assert!(mid > 0.0 && mid < 1.0);
        a.set(0.0, Motion::NORMAL, 0.1);
        assert_eq!(a.update(0.1), mid, "retarget must not jump");
        assert!(a.update(0.15) < mid);
        assert_eq!(a.update(0.31), 0.0);
        assert!(!a.is_animating());
        // Setting the same target again is a no-op.
        a.set(0.0, Motion::NORMAL, 1.0);
        assert!(!a.is_animating());
    }

    #[test]
    fn tween_delay_and_instant() {
        let mut a = Anim::new(0.0f32);
        a.set(1.0, Motion::FAST.delay(0.5), 0.0);
        assert_eq!(a.update(0.4), 0.0);
        assert!(a.is_animating());
        assert_eq!(a.update(0.7), 1.0);
        a.set(5.0, Motion::Instant, 1.0);
        assert_eq!(a.value(), 5.0);
        assert!(!a.is_animating());
        a.snap(2.0);
        assert_eq!((a.value(), a.target()), (2.0, 2.0));
    }

    #[test]
    fn spring_settles_exactly() {
        for motion in [Motion::SMOOTH, Motion::BOUNCY] {
            let mut a = Anim::new(Vec2 { x: 0.0, y: 0.0 });
            a.set(Vec2 { x: 100.0, y: -50.0 }, motion, 0.0);
            let mut t = 0.0;
            while a.is_animating() && t < 5.0 {
                t += 1.0 / 60.0;
                a.update(t);
            }
            assert!(!a.is_animating(), "{motion:?} did not settle");
            assert!(t < 3.0, "{motion:?} took {t}s");
            assert_eq!(a.value(), Vec2 { x: 100.0, y: -50.0 });
        }
    }

    #[test]
    fn springs_far_from_zero_settle_too() {
        // A long list scrolled a million px: f32 steps there are 1/16 px, so the spring can't
        // get within SETTLE_POS; it must still come to rest (or the app never idles).
        for motion in [Motion::SMOOTH, Motion::BOUNCY] {
            let mut a = Anim::new(0.0f32);
            a.set(1_000_000.0, motion, 0.0);
            let mut t = 0.0;
            while a.is_animating() && t < 10.0 {
                t += 1.0 / 60.0;
                a.update(t);
            }
            assert!(!a.is_animating(), "{motion:?} still moving after {t}s at {}", a.value());
            assert_eq!(a.value(), 1_000_000.0);
        }
    }

    #[test]
    fn bouncy_overshoots_smooth_does_not() {
        let peak = |motion| {
            let mut a = Anim::new(0.0f32);
            a.set(1.0, motion, 0.0);
            let mut max = 0.0f32;
            for i in 1..=180 {
                max = max.max(a.update(i as f64 / 60.0));
            }
            max
        };
        assert!(peak(Motion::BOUNCY) > 1.01);
        assert!(peak(Motion::SMOOTH) <= 1.0 + 1e-3);
    }

    #[test]
    fn spring_keeps_velocity_on_retarget() {
        let mut a = Anim::new(0.0f32);
        a.set(1.0, Motion::SMOOTH, 0.0);
        let v = a.update(0.05);
        assert!(v > 0.0);
        a.set(0.0, Motion::SMOOTH, 0.05);
        assert_eq!(a.value(), v, "retarget must not jump");
        // Still moving up for a moment: momentum carried over.
        assert!(a.update(0.05 + 1.0 / 240.0) > v);
    }

    #[test]
    fn spring_large_dt_is_stable() {
        let mut a = Anim::new(0.0f32);
        a.set(1.0, Motion::BOUNCY, 0.0);
        let v = a.update(10.0); // one huge step: clamped and substepped, no blow-up
        assert!(v.is_finite() && v.abs() < 2.0);
    }

    #[test]
    fn animate_first_sight_and_settle() {
        let mut an = Animator::new();
        an.begin_frame(0.0);
        assert_eq!(an.animate(1, 5.0f32, Motion::FAST), 5.0);
        assert!(!an.is_animating());
        an.begin_frame(0.016);
        let v = an.animate(1, 10.0f32, Motion::FAST);
        assert_eq!(v, 5.0);
        assert!(an.is_animating());
        let mut t = 0.016;
        while an.is_animating() {
            t += 0.016;
            an.begin_frame(t);
            an.animate(1, 10.0f32, Motion::FAST);
            assert!(t < 1.0);
        }
        an.begin_frame(t + 0.016);
        assert_eq!(an.animate(1, 10.0f32, Motion::FAST), 10.0);
        assert!(!an.is_animating());
    }

    #[test]
    fn animate_from_and_restart() {
        let mut an = Animator::new();
        an.begin_frame(0.0);
        assert_eq!(an.animate_from(7, 0.5f32, 1.0, Motion::NORMAL), 0.5);
        an.begin_frame(1.0);
        assert_eq!(an.animate_from(7, 0.5f32, 1.0, Motion::NORMAL), 1.0);
        an.restart(7);
        assert!(an.is_animating());
        an.begin_frame(1.0);
        assert_eq!(an.animate_from(7, 0.5f32, 1.0, Motion::NORMAL), 0.5);
        assert_eq!(an.animate_bool(8, true, Motion::FAST), 1.0);
        an.remove(8);
        assert_eq!(an.animate_bool(8, false, Motion::FAST), 0.0);
    }

    #[test]
    fn presence_lifecycle() {
        let mut an = Animator::new();
        let m = Motion::NORMAL;
        an.begin_frame(0.0);
        assert_eq!(an.presence(1, false, m), None);
        assert!(an.is_empty(), "hidden presence must not allocate an entry");
        an.begin_frame(0.1);
        assert_eq!(an.presence(1, true, m), Some(0.0));
        assert!(an.is_animating());
        an.begin_frame(0.2);
        let p = an.presence(1, true, m).unwrap();
        assert!(p > 0.0 && p < 1.0);
        an.begin_frame(0.5);
        assert_eq!(an.presence(1, true, m), Some(1.0));
        assert!(!an.is_animating());
        // Hide: keeps returning Some while fading out.
        an.begin_frame(0.6);
        assert_eq!(an.presence(1, false, m), Some(1.0));
        an.begin_frame(0.7);
        let p = an.presence(1, false, m).unwrap();
        assert!(p > 0.0 && p < 1.0);
        assert!(an.is_animating());
        an.begin_frame(1.0);
        assert_eq!(an.presence(1, false, m), None);
        assert!(!an.is_animating());
        // Shown again: starts from 0.
        an.begin_frame(1.1);
        assert_eq!(an.presence(1, true, m), Some(0.0));
    }

    fn ramp(repeat: Repeat) -> Keyframes<f32> {
        Keyframes { frames: vec![(0.0, 0.0, Easing::Linear), (1.0, 10.0, Easing::Linear)], repeat }
    }

    #[test]
    fn keyframes_sample_repeat_modes() {
        let once = ramp(Repeat::Once);
        assert_eq!(once.duration(), 1.0);
        assert_eq!(once.sample(0.5), 5.0);
        assert_eq!(once.sample(2.0), 10.0);
        assert_eq!(once.sample(-1.0), 0.0);
        let looped = ramp(Repeat::Loop);
        assert_eq!(looped.sample(1.25), 2.5);
        assert_eq!(looped.sample(3.5), 5.0);
        let pp = ramp(Repeat::PingPong);
        assert_eq!(pp.sample(0.25), 2.5);
        assert_eq!(pp.sample(1.25), 7.5);
        assert_eq!(pp.sample(2.25), 2.5);

        // Per-segment easing applies to the segment it leads into.
        let k = Keyframes {
            frames: vec![
                (0.0, 0.0f32, Easing::Linear),
                (1.0, 1.0, Easing::Linear),
                (2.0, 2.0, Easing::Steps(2)),
            ],
            repeat: Repeat::Once,
        };
        assert_eq!(k.sample(0.5), 0.5);
        assert_eq!(k.sample(1.25), 1.0);
        assert_eq!(k.sample(1.75), 1.5);
        let empty: Keyframes<f32> = Keyframes { frames: Vec::new(), repeat: Repeat::Loop };
        assert_eq!(empty.sample(1.0), 0.0);
    }

    #[test]
    fn animator_keyframes() {
        let mut an = Animator::new();
        let (once, looped) = (ramp(Repeat::Once), ramp(Repeat::Loop));
        an.begin_frame(10.0);
        assert_eq!(an.keyframes(1, &once), 0.0);
        assert_eq!(an.keyframes(2, &looped), 0.0);
        assert!(an.is_animating());
        an.begin_frame(10.5);
        assert_eq!(an.keyframes(1, &once), 5.0);
        assert_eq!(an.keyframes(2, &looped), 5.0);
        an.begin_frame(11.5);
        assert_eq!(an.keyframes(1, &once), 10.0);
        assert!(!an.is_animating());
        assert_eq!(an.keyframes(2, &looped), 5.0);
        assert!(an.is_animating(), "looping keyframes keep animating");
        an.restart(1);
        an.begin_frame(11.75);
        assert_eq!(an.keyframes(1, &once), 2.5);
        assert!(an.is_animating());
    }

    #[test]
    fn gc_drops_stale_entries_but_survives_idle() {
        let mut an = Animator::new();
        an.begin_frame(0.0);
        an.animate(1, 1.0f32, Motion::FAST);
        an.animate(2, 1.0f32, Motion::FAST);
        // Long idle gap, then the next frame: both were used in the previous frame, kept.
        an.begin_frame(10.0);
        assert_eq!(an.len(), 2);
        an.animate(1, 1.0f32, Motion::FAST);
        // Keep touching only id 1 for > 1 s.
        let mut t = 10.0;
        for _ in 0..100 {
            t += 0.016;
            an.begin_frame(t);
            an.animate(1, 1.0f32, Motion::FAST);
        }
        assert_eq!(an.len(), 1);
        assert!(an.entries.contains_key(&1));
    }

    #[test]
    fn no_growth_in_steady_state() {
        let mut an = Animator::new();
        let mut t = 0.0;
        for f in 0..10 {
            t += 0.016;
            an.begin_frame(t);
            for id in 0..64u64 {
                an.animate_bool(id, (f + id) % 2 == 0, Motion::SMOOTH);
            }
        }
        let cap = an.entries.capacity();
        for f in 0..300 {
            t += 0.016;
            an.begin_frame(t);
            for id in 0..64u64 {
                an.animate_bool(id, (f / 20 + id) % 2 == 0, Motion::SMOOTH);
            }
        }
        assert_eq!(an.entries.capacity(), cap);
    }

    #[test]
    fn scaled_motion_is_the_same_curve_stretched() {
        for motion in [Motion::BOUNCY, Motion::NORMAL] {
            let (mut a, mut b) = (Anim::new(0.0f32), Anim::new(0.0f32));
            a.set(1.0, motion, 0.0);
            b.set(1.0, motion.scaled(1.4), 0.0);
            for i in 1..=40 {
                let t = i as f64 / 60.0;
                let (va, vb) = (a.update(t), b.update(1.4 * t));
                // Springs integrate in fixed substeps, which land differently in stretched time.
                assert!((va - vb).abs() < 0.02, "{motion:?} at {t}: {va} vs {vb}");
            }
        }
        assert_eq!(Motion::BOUNCY.scaled(0.0), Motion::Instant);
        assert_eq!(Motion::NORMAL.scaled(Pace::Fast.time_scale()), Motion::Instant);
    }
}
