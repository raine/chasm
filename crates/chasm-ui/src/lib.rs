//! GPUI building blocks: the design tokens, the theme and the system
//! settings it follows, icons, menus, and text that can be selected across
//! paragraphs.
//!
//! Hosts serve [`assets::Assets`] from their application, call
//! [`theme::init`] before opening windows, and [`menu::init`] and
//! [`selectable::init`] to bind their keys.

pub mod assets;
pub mod beside;
pub mod bounce;
pub mod emoji;
pub mod fade;
pub mod find_bar;
pub mod float;
pub mod in_view;
pub mod inline_text;
pub mod kept;
pub mod menu;
pub mod notify;
pub mod reveal;
pub mod scheme;
pub mod scroll_edges;
pub mod selectable;
pub mod sound;
pub mod spin;
pub mod swipe;
#[cfg_attr(not(target_os = "macos"), path = "system_other.rs")]
pub mod system;
pub mod theme;
pub mod tip;
pub mod tokens;

use gpui::{BoxShadow, Div, Hsla, Pixels, div, point, prelude::*, px};

/// A box shadow of `color` moved down by `y`. A zero blur with a spread draws
/// a hairline ring.
pub fn shadow(color: Hsla, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// Large elevation drop shadows matching GPUI's `shadow_lg` geometry while
/// following the active colour scheme.
pub fn shadow_lg() -> Vec<BoxShadow> {
    let base = tokens::color::shadows::float_shadow();
    let tint: Hsla = tokens::color::alpha(base, base.a * 0.2).into();
    vec![shadow(tint, 10., 15., -3.), shadow(tint, 4., 6., -4.)]
}

/// A focus ring `width` wide in `color` around a `.relative()` element
/// whose corners have `radius` and whose border is `border` wide, as its
/// child. Its outer corners round by `radius + width`, as CSS rounds a
/// spread shadow's; GPUI's spread shadows keep `radius`, which thickens
/// the ring at the corners. An absolute child is placed from inside its
/// parent's border, so the ring reaches out past it.
pub fn focus_ring(radius: Pixels, border: Pixels, width: Pixels, color: Hsla) -> Div {
    let out = -(width + border);
    div()
        .absolute()
        .top(out)
        .bottom(out)
        .left(out)
        .right(out)
        .border(width)
        .border_color(color)
        .rounded(radius + width)
}
