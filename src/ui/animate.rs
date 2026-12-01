//! Animation helpers on [`Ui`], keyed by widget ids and driven by the context's [`Animator`].

use std::hash::Hash;

use super::{Id, Ui};
use crate::anim::{Animatable, Animator, Keyframes, Motion, Pace, Repeat};

impl<'a> Ui<'a> {
    // --- Animation --------------------------------------------------------

    /// The context's [`Animator`], for direct use with raw `u64` keys (e.g. [`Id::value`]).
    /// Note that [`Style::pace`](super::Style::pace) only affects the `Ui::animate*` helpers
    /// (pass motions through [`Ui::motion`] to follow it).
    pub fn anim(&mut self) -> &mut Animator {
        &mut self.ctx.anim
    }

    /// `motion` at the style's [`Pace`]: stretched when calm, instant when fast.
    pub fn motion(&self, motion: Motion) -> Motion {
        motion.scaled(self.ctx.style.pace.time_scale())
    }

    /// Moves a value toward `target` with `motion`; returns this frame's value. The first
    /// call for an id returns `target` (no animation). Retargeting mid-flight is smooth
    /// (springs keep their velocity). Works for f32, Vec2, Color, Rect, Corners, Transform.
    pub fn animate<T: Animatable>(&mut self, id_source: impl Hash, target: T, motion: Motion) -> T {
        let id = self.make_id(id_source);
        self.animate_id(id, target, motion)
    }

    /// Like [`Ui::animate`] but the first call starts at `initial` (enter animations).
    pub fn animate_from<T: Animatable>(&mut self, id_source: impl Hash, initial: T, target: T, motion: Motion) -> T {
        let id = self.make_id(id_source);
        let motion = self.motion(motion);
        self.ctx.anim.animate_from(id.0, initial, target, motion)
    }

    /// 0..=1 toward `on` with the style's fast motion (hover/press feedback).
    pub fn animate_bool(&mut self, id_source: impl Hash, on: bool) -> f32 {
        let id = self.make_id(id_source);
        self.anim_bool(id, on)
    }

    /// Mount/unmount helper: `Some(progress 0..=1)` while `visible` or still animating
    /// out, `None` once fully hidden (stop painting). Starts at 0 when first shown.
    pub fn presence(&mut self, id_source: impl Hash, visible: bool, motion: Motion) -> Option<f32> {
        let id = self.make_id(id_source);
        self.presence_id(id, visible, motion)
    }

    /// Plays `frames` from the first frame this id is seen (see [`Animator::keyframes`]).
    /// Keyframes keep their tempo at any pace (loops like spinners are not transitions);
    /// at [`Pace::Fast`] they rest instead (first frame for loops, last otherwise).
    pub fn keyframes<T: Animatable>(&mut self, id_source: impl Hash, frames: &Keyframes<T>) -> T {
        if self.ctx.style.pace == Pace::Fast {
            let t = if frames.repeat == Repeat::Once { frames.duration() } else { 0.0 };
            return frames.sample(t);
        }
        let id = self.make_id(id_source);
        self.ctx.anim.keyframes(id.0, frames)
    }

    /// [`Ui::animate`] keyed by an id as is (no scoping).
    pub(crate) fn animate_id<T: Animatable>(&mut self, id: Id, target: T, motion: Motion) -> T {
        let motion = self.motion(motion);
        self.ctx.anim.animate(id.0, target, motion)
    }

    /// [`Ui::animate_bool`] keyed by an id as is.
    pub(crate) fn anim_bool(&mut self, id: Id, on: bool) -> f32 {
        let motion = self.ctx.style.motion_fast;
        self.animate_id(id, if on { 1.0 } else { 0.0 }, motion)
    }

    /// [`Ui::presence`] keyed by an id as is.
    pub(crate) fn presence_id(&mut self, id: Id, visible: bool, motion: Motion) -> Option<f32> {
        let motion = self.motion(motion);
        self.ctx.anim.presence(id.0, visible, motion)
    }
}
