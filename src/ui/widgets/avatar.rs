//! Avatars: round photos, logos, icons or initials; agent avatars with a status dot; and
//! [`AvatarStack`], a row of agents with a "+N" overflow chip (the dock's agent activity).

use std::io::Write;
use std::sync::LazyLock;

use crate::anim::{Easing, Keyframes, Pace, Repeat};
use crate::assets::{IconId, ImageId};
use crate::geom::{vec2, Color, Rect};
use crate::input::CursorIcon;
use crate::paint::{ColorAdjust, Effect};
use crate::text::FontId;
use crate::ui::{Align, Id, Response, Sense, Style, Ui};

/// What an avatar shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AvatarContent<'a> {
    /// A photo filling the circle.
    Image(ImageId),
    /// A logo or mark inset on a neutral disc (agents, providers).
    Logo(ImageId),
    /// An icon inset on a neutral disc.
    Icon(IconId),
    /// One or two letters on a neutral disc.
    Initials(&'a str),
}

/// What an agent is doing, shown as a small dot at the bottom right of its avatar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentStatus {
    /// Nothing running: greyscale at 45% opacity, no dot.
    #[default]
    Idle,
    /// A silver dot that breathes.
    Working,
    /// Running a tool: the dot pops with a soft glow when this status starts and on every
    /// [`Ui::pulse_agent`], then settles.
    ToolCall,
    /// Waiting on the user: a steady amber dot.
    NeedsYou,
    /// Finished: a green dot.
    Done,
    /// Failed: a red dot.
    Failed,
}

/// One agent in an [`AvatarStack`] (or a standalone [`Ui::agent_avatar`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgentAvatar<'a> {
    /// Stable identity of the agent: keeps its animations when the order changes, and
    /// addresses it in [`Ui::pulse_agent`].
    pub key: u64,
    /// What the avatar shows.
    pub content: AvatarContent<'a>,
    /// Status dot; [`AgentStatus::Idle`] also fades the avatar to greyscale.
    pub status: AgentStatus,
}

/// A row of agent avatars, 4px apart (no overlap), on a soft pill, with a "+N" chip for
/// the agents beyond [`AvatarStack::max`]. Avatars slide when the order changes.
#[derive(Clone, Copy, Debug)]
pub struct AvatarStack<'a> {
    items: &'a [AgentAvatar<'a>],
    max: usize,
    size: f32,
}

/// What happened in an [`AvatarStack`] this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct AvatarStackResponse {
    /// The whole stack (hover, rect).
    pub response: Response,
    /// Index into the items of the avatar clicked this frame.
    pub clicked: Option<usize>,
    /// Index of the hovered avatar (e.g. for a tooltip with its name).
    pub hovered: Option<usize>,
    /// How many agents are hidden behind the "+N" chip.
    pub overflow: usize,
    /// Whether the "+N" chip was clicked this frame.
    pub overflow_clicked: bool,
}

/// Padding around the avatars and the gap between them.
const STACK_GAP: f32 = 4.0;

/// Working: the dot's opacity breathes 100% → 40% → 100% over 1.6s.
static BREATHE: LazyLock<Keyframes<f32>> = LazyLock::new(|| Keyframes {
    frames: vec![(0.0, 1.0, Easing::Linear), (0.8, 0.4, Easing::InOutCubic), (1.6, 1.0, Easing::InOutCubic)],
    repeat: Repeat::Loop,
});
/// Tool call: the dot pops (0 → 1) in 200ms, then settles back.
static POP: LazyLock<Keyframes<f32>> = LazyLock::new(|| Keyframes {
    frames: vec![(0.0, 0.0, Easing::Linear), (0.2, 1.0, Easing::OutCubic), (0.5, 0.0, Easing::InOutCubic)],
    repeat: Repeat::Once,
});

/// Animator key of an agent's tool-call pop. Not scoped to a ui, so [`Ui::pulse_agent`]
/// can fire it from anywhere.
fn pop_key(key: u64) -> u64 {
    Id::new(("plume.agent_pop", key)).value()
}

impl<'a> AvatarStack<'a> {
    /// A stack of `items`, in order: at most 3 shown, 24px avatars.
    pub fn new(items: &'a [AgentAvatar<'a>]) -> AvatarStack<'a> {
        AvatarStack { items, max: 3, size: 24.0 }
    }
    /// Most avatars shown; the rest collapse into a "+N" chip. Default 3.
    pub fn max(mut self, max: usize) -> Self {
        self.max = max;
        self
    }
    /// Avatar diameter. Default 24.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
    /// Lays out and paints the stack.
    pub fn show(self, ui: &mut Ui) -> AvatarStackResponse {
        let st = ui.style().clone();
        let shown = self.items.len().min(self.max);
        let overflow = self.items.len() - shown;
        let slots = shown + usize::from(overflow > 0);
        let s = self.size;
        let w = STACK_GAP + slots as f32 * (s + STACK_GAP);
        let rect = ui.allocate(vec2(w.max(s + 2.0 * STACK_GAP), s + 2.0 * STACK_GAP));
        let id = ui.next_auto_id();
        let response = ui.interact(rect, id, Sense::HOVER);
        // Opaque blend of a faint white wash over the panel; the status dots are ringed with it.
        let fill = st.raised.lerp(st.raised_hover, 0.5);
        ui.painter().rect(rect, rect.height() * 0.5, fill);

        let mut out = AvatarStackResponse { response, overflow, ..AvatarStackResponse::default() };
        for (i, agent) in self.items[..shown].iter().enumerate() {
            let item_id = id.with(agent.key);
            let target = rect.min.x + STACK_GAP + i as f32 * (s + STACK_GAP);
            let x = ui.animate_id(item_id.with("x"), target, st.motion_spring);
            let r = Rect::from_min_size(vec2(x, rect.min.y + STACK_GAP), vec2(s, s));
            let resp = ui.interact(r, item_id, Sense::CLICK);
            if resp.hovered {
                out.hovered = Some(i);
                ui.set_cursor(CursorIcon::Pointer);
            }
            if resp.clicked {
                out.clicked = Some(i);
            }
            ui.paint_agent(r, item_id, agent, fill);
        }
        if overflow > 0 {
            let r = Rect::from_min_size(vec2(rect.min.x + STACK_GAP + shown as f32 * (s + STACK_GAP), rect.min.y + STACK_GAP), vec2(s, s));
            let resp = ui.interact(r, id.with("overflow"), Sense::CLICK);
            if resp.hovered {
                ui.set_cursor(CursorIcon::Pointer);
            }
            out.overflow_clicked = resp.clicked;
            let hover = ui.anim_bool(id.with("overflow_hover"), resp.hovered);
            ui.painter().rect(r, s * 0.5, disc_color(&st).lerp(st.border_strong, hover * 0.5));
            // "+N" formatted on the stack: no per-frame allocation.
            let mut buf = [0u8; 24];
            let len = {
                let mut w: &mut [u8] = &mut buf;
                let _ = write!(w, "+{overflow}");
                24 - w.len()
            };
            let text = std::str::from_utf8(&buf[..len]).unwrap_or("+");
            let size = (s * 10.0 / 24.0).round();
            ui.paint_text(r, Align::Center, text, FontId::MONO, size, st.text_secondary);
        }
        out
    }
}

/// Neutral backdrop disc of logo, icon and initials avatars.
fn disc_color(st: &Style) -> Color {
    st.raised_hover.lerp(st.border_strong, 0.5)
}

impl<'a> Ui<'a> {
    /// A round avatar `size` px across (photo, logo, icon or initials).
    pub fn avatar(&mut self, content: AvatarContent, size: f32) -> Response {
        let rect = self.allocate(vec2(size, size));
        let id = self.next_auto_id();
        let resp = self.interact(rect, id, Sense::CLICK);
        self.paint_avatar_content(rect, content);
        resp
    }

    /// An agent's avatar with its status dot (idle agents fade to greyscale). The dot is
    /// ringed with the panel color to cut it out of the avatar.
    pub fn agent_avatar(&mut self, agent: &AgentAvatar, size: f32) -> Response {
        let rect = self.allocate(vec2(size, size));
        let id = self.make_id(("agent_avatar", agent.key));
        let resp = self.interact(rect, id, Sense::CLICK);
        let ring = self.style().panel;
        self.paint_agent(rect, id, agent, ring);
        resp
    }

    /// Fires an agent's tool-call pop (call once per tool call). Shown while the agent's
    /// status is [`AgentStatus::ToolCall`]; other statuses ignore it.
    pub fn pulse_agent(&mut self, key: u64) {
        self.anim().restart(pop_key(key));
    }

    fn paint_avatar_content(&mut self, rect: Rect, content: AvatarContent) {
        let st = self.style().clone();
        let s = rect.width();
        let disc = disc_color(&st);
        let secondary = st.text_secondary;
        match content {
            AvatarContent::Image(image) => self.painter().image(rect, image, s * 0.5, Color::WHITE),
            AvatarContent::Logo(image) => {
                self.painter().rect(rect, s * 0.5, disc);
                let inner = self.icon_rect(rect.center(), (s * 17.0 / 24.0).round());
                self.painter().image(inner, image, 0.0, Color::WHITE);
            }
            AvatarContent::Icon(icon) => {
                self.painter().rect(rect, s * 0.5, disc);
                self.paint_icon(rect.center(), (s * 0.6).round(), icon, secondary);
            }
            AvatarContent::Initials(text) => {
                self.painter().rect(rect, s * 0.5, disc);
                self.paint_text(rect, Align::Center, text, FontId::UI_SEMIBOLD, (s * 0.42).round(), secondary);
            }
        }
    }

    /// Avatar plus status dot, idle fade and tool-call pop. `ring` is the color behind it.
    fn paint_agent(&mut self, rect: Rect, id: Id, agent: &AgentAvatar, ring: Color) {
        let st = self.style().clone();
        let s = rect.width();
        let idle = self.animate_id(id.with("idle"), if agent.status == AgentStatus::Idle { 1.0 } else { 0.0 }, st.motion);
        let bounds = rect.expand(3.0);
        if idle > 0.0 {
            let effect = Effect {
                opacity: 1.0 - 0.55 * idle,
                color: ColorAdjust { saturation: 1.0 - idle, ..ColorAdjust::default() },
                ..Effect::new(bounds)
            };
            self.painter().push_effect(effect);
        }
        self.paint_avatar_content(rect, agent.content);

        let pop_id = pop_key(agent.key);
        let pop = if agent.status == AgentStatus::ToolCall {
            if st.pace == Pace::Fast {
                0.0
            } else {
                self.anim().keyframes(pop_id, &*POP)
            }
        } else {
            // Dropped so the pop replays when the agent next starts a tool call.
            self.anim().remove(pop_id);
            0.0
        };
        let (target, breathe) = match agent.status {
            AgentStatus::Idle => (st.text_faint, false),
            AgentStatus::Working => (st.accent, true),
            AgentStatus::ToolCall => (st.accent, false),
            AgentStatus::NeedsYou => (st.warning, false),
            AgentStatus::Done => (st.green, false),
            AgentStatus::Failed => (st.danger, false),
        };
        let color = self.animate_id(id.with("dot_color"), target, st.motion);
        let alpha = if breathe { self.keyframes(id.with("breathe"), &*BREATHE) } else { 1.0 };
        if let Some(shown) = self.presence_id(id.with("dot"), agent.status != AgentStatus::Idle, st.motion) {
            let d = s * 7.0 / 24.0 * (1.0 + 2.0 / 7.0 * pop);
            let center = rect.max - vec2(s * 3.5 / 24.0, s * 3.5 / 24.0);
            let dot = Rect::from_center_size(center, vec2(d, d));
            let ring_rect = dot.expand(1.5);
            let p = self.painter();
            p.push_opacity(shown);
            p.rect(ring_rect, ring_rect.width() * 0.5, ring);
            if pop > 0.0 {
                p.glow(dot, d * 0.5, color.with_alpha(0.7 * pop), 8.0 * pop);
            }
            p.rect(dot, d * 0.5, color.with_alpha(color.a * alpha));
            p.pop_opacity();
        }
        if idle > 0.0 {
            self.painter().pop_effect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{mv, press, release, text_runs, Harness};

    fn agents() -> Vec<AgentAvatar<'static>> {
        let statuses = [AgentStatus::Working, AgentStatus::ToolCall, AgentStatus::Idle, AgentStatus::Done, AgentStatus::Failed];
        statuses
            .iter()
            .enumerate()
            .map(|(i, &status)| AgentAvatar { key: i as u64, content: AvatarContent::Initials("A"), status })
            .collect()
    }

    #[test]
    fn overflow_collapses_into_plus_n() {
        let mut h = Harness::new();
        let items = agents();
        let mut overflow = 0;
        let out = h.frame(vec![], |ui| overflow = AvatarStack::new(&items).max(3).show(ui).overflow);
        assert_eq!(overflow, 2);
        assert!(text_runs(&out).iter().any(|(t, _)| t == "+2"), "{:?}", text_runs(&out));

        // Everything fits: no chip.
        let out = h.frame(vec![], |ui| overflow = AvatarStack::new(&items).max(8).show(ui).overflow);
        assert_eq!(overflow, 0);
        assert!(!text_runs(&out).iter().any(|(t, _)| t.starts_with('+')));
    }

    #[test]
    fn clicking_an_avatar_reports_its_index() {
        let mut h = Harness::new();
        let items = agents();
        let mut clicked = None;
        let mut overflow_clicked = false;
        // Avatars at x 4..28, 32..56, 60..84; the chip at 88..112; y 4..28.
        let mut build = |ui: &mut Ui| {
            let r = AvatarStack::new(&items).show(ui);
            if r.clicked.is_some() {
                clicked = r.clicked;
            }
            overflow_clicked |= r.overflow_clicked;
        };
        h.frame(vec![], |ui| build(ui));
        for ev in [mv(44.0, 16.0), press(44.0, 16.0), release(44.0, 16.0)] {
            h.frame(vec![ev], |ui| build(ui));
        }
        for ev in [mv(100.0, 16.0), press(100.0, 16.0), release(100.0, 16.0)] {
            h.frame(vec![ev], |ui| build(ui));
        }
        drop(build);
        assert_eq!(clicked, Some(1));
        assert!(overflow_clicked);
    }
}
