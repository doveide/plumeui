//! plume: a small GPU UI graphics library.
//!
//! Layers, bottom to top:
//! - [`geom`], [`paint`]: geometry, colors and the [`paint::DrawList`] contract.
//! - [`text`]: font loading, measuring and the glyph atlas.
//! - [`assets`]: SVG icons (e.g. Lucide) and images, plus the [`assets::Assets`] bundle.
//! - [`anim`]: easing, tweens, springs, keyframes and the keyed [`anim::Animator`].
//! - [`render`]: wgpu renderer for draw lists (SDF shapes, shadows, blur-based glow and
//!   effect layers, backdrop blur, strokes, text, icons, images).
//! - [`ui`]: immediate-mode widgets, draggable windows and docking.
//! - [`app`]: winit shell that wires input, UI and renderer together, redrawing only when needed.
//! - [`headless`]: renders an [`app::App`] without a window, to pixels or a PNG.
//! - [`design`]: designs exported from FigCraft (`figgen`), laid out and drawn as designed.

pub mod anim;
pub mod app;
pub mod assets;
pub mod design;
mod glyph;
pub mod headless;
pub mod geom;
pub mod input;
pub mod paint;
pub mod render;
pub mod text;
pub mod ui;

pub use anim::{Animator, Easing, Motion};
pub use assets::{Assets, IconId, ImageId};
pub use geom::{vec2, Color, Rect, Vec2};
pub use paint::{Corners, DrawList, Fill, StrokeStyle, Transform};

/// Test-only allocation counter shared by every unit test (a crate can have only one
/// global allocator). Counts are per thread, so parallel tests don't disturb each other.
#[cfg(test)]
pub(crate) mod test_alloc {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    struct Counting;

    thread_local! {
        static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    }

    fn count() {
        let _ = ALLOCATIONS.try_with(|c| c.set(c.get() + 1));
    }

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count();
            unsafe { System.alloc(layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            count();
            unsafe { System.alloc_zeroed(layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            count();
            unsafe { System.realloc(ptr, layout, new_size) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static GLOBAL: Counting = Counting;

    /// Heap allocations (incl. reallocations) made by the current thread so far.
    pub(crate) fn allocations() -> u64 {
        ALLOCATIONS.with(Cell::get)
    }
}
