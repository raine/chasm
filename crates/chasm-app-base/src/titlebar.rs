//! The empty space of the top rows moves and zooms the window. Linux asks
//! to draw the window's own frame unless the user chose the desktop's
//! (`linux::window_decorations`); the compositor decides, and where it
//! leaves the frame to the window, the window draws its buttons, border,
//! shadow and resize edges. Windows hides its title bar unless the user
//! chose it, keeps the rest of its frame, and draws the caption buttons
//! in the top row, where the system still moves, snaps and zooms the
//! window and offers its menu and snap layouts.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    ClickEvent, Div, ElementId, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Stateful,
    Window, WindowButton, WindowButtonLayout, div, prelude::*, px,
};

/// The sidebar's top row, which holds any in-window controls.
pub const ROW_HEIGHT: f32 = 44.;
const BUTTON: Pixels = px(26.);

/// Where the native close button's frame goes, from the window's top left:
/// AppKit's 14pt frames, centred in the top row, with the close circle at
/// the prototype's 13pt from the left edge.
#[cfg(target_os = "macos")]
pub fn traffic_light_position() -> gpui::Point<Pixels> {
    gpui::point(px(13.), px((ROW_HEIGHT - 14.) / 2.))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Controls {
    #[default]
    None,
    TrafficLights,
    /// Windows' caption buttons at the right end of the top row, which
    /// the system presses for the window.
    Caption {
        maximized: bool,
        active: bool,
    },
    /// Buttons the window draws itself, on the sides the desktop's
    /// button layout puts them.
    Client {
        buttons: gpui::WindowControls,
        maximized: bool,
        layout: WindowButtonLayout,
        /// Whether the window is the active one; an inactive window's
        /// buttons are dimmed, as the desktop's title bars are.
        active: bool,
    },
}

/// Which end of the window's top row a group of buttons sits at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

impl Controls {
    pub fn for_window(window: &Window, cx: &gpui::App) -> Self {
        if window.is_fullscreen() {
            return Self::None;
        }
        #[cfg(target_os = "macos")]
        if window.is_simple_fullscreen() {
            return Self::None;
        }
        if cfg!(target_os = "macos") {
            return Self::TrafficLights;
        }
        if cfg!(target_os = "windows") {
            return if hides_native_title_bar() {
                Self::Caption {
                    maximized: window.is_maximized(),
                    active: window.is_window_active(),
                }
            } else {
                Self::None
            };
        }
        if let Some(layout) = demo_layout() {
            return Self::Client {
                buttons: gpui::WindowControls::default(),
                maximized: window.is_maximized(),
                layout,
                active: window.is_window_active(),
            };
        }
        if client_tiling(window).is_some() {
            return Self::Client {
                buttons: window.window_controls(),
                maximized: window.is_maximized(),
                layout: cx.button_layout().unwrap_or_else(default_layout),
                active: window.is_window_active(),
            };
        }
        Self::None
    }

    /// The buttons at one end of the top row, in the layout's order, that
    /// the compositor lets the window offer.
    fn side(self, side: Side) -> Vec<WindowButton> {
        let Self::Client {
            buttons, layout, ..
        } = self
        else {
            return Vec::new();
        };
        let slots = match side {
            Side::Left => layout.left,
            Side::Right => layout.right,
        };
        slots
            .into_iter()
            .flatten()
            .filter(|b| match b {
                WindowButton::Minimize => buttons.minimize,
                WindowButton::Maximize => buttons.maximize,
                WindowButton::Close => true,
            })
            .collect()
    }

    /// Whether the window draws its own buttons.
    pub fn is_client(self) -> bool {
        matches!(self, Self::Client { .. } | Self::Caption { .. })
    }

    /// Room the top row leaves at its left end for the buttons there.
    pub fn inset(self) -> Pixels {
        match self {
            Self::None | Self::Caption { .. } => px(13.),
            // AppKit's three buttons end at 73pt, then 16pt to the sidebar button.
            Self::TrafficLights => px(89.),
            Self::Client { .. } => match self.side(Side::Left).len() {
                0 => px(13.),
                n => px(16.) + BUTTON * n as f32,
            },
        }
    }

    /// The buttons at the left end of the top row, laid over its inset.
    pub fn render(self, close: fn(&mut Window, &mut gpui::App)) -> Option<Div> {
        self.group(Side::Left, close)
            .map(|row| row.absolute().occlude().left(px(8.)))
    }

    /// The buttons at the right end of the top row, to follow what the
    /// row holds.
    pub fn render_trailing(self, close: fn(&mut Window, &mut gpui::App)) -> Option<Div> {
        if let Self::Caption { maximized, active } = self {
            return Some(caption_buttons(maximized, active));
        }
        self.group(Side::Right, close)
            .map(|row| row.flex_none().pr(px(8.)))
    }

    fn group(self, side: Side, close: fn(&mut Window, &mut gpui::App)) -> Option<Div> {
        use crate::{
            icons::{Icon, icon},
            style, tooltip,
        };
        let Self::Client {
            maximized, active, ..
        } = self
        else {
            return None;
        };
        let ink = if active {
            style::text()
        } else {
            style::faint()
        };
        let buttons = self.side(side);
        if buttons.is_empty() {
            return None;
        }
        let button = |label: &'static str, glyph| {
            div()
                .id(label)
                .debug_selector(move || label.to_owned())
                .size(BUTTON)
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .rounded(style::radius::R6)
                .hover(|s| s.bg(style::hover()))
                .active(|s| s.bg(style::press()))
                .tooltip(move |_, cx| tooltip::text(label, cx))
                .child(icon(glyph, style::icon::I14).text_color(ink))
        };
        Some(
            div()
                .h_full()
                .flex()
                .items_center()
                .children(buttons.into_iter().map(|b| {
                    match b {
                        WindowButton::Close => button("Close", Icon::X)
                            .on_click(move |_, window, cx| close(window, cx)),
                        WindowButton::Minimize => button("Minimize", Icon::Minus)
                            .on_click(|_, window, _| window.minimize_window()),
                        WindowButton::Maximize => if maximized {
                            button("Restore", Icon::Restore)
                        } else {
                            button("Maximize", Icon::Maximise)
                        }
                        .on_click(|_, window, _| window.zoom_window()),
                    }
                })),
        )
    }
}

/// Windows' caption buttons: minimize, maximize or restore, and close, in
/// the system's icon font, as wide as the system's and as tall as the row.
/// They name their parts of the window for the system's hit test, so the
/// system presses them, closes through the window's usual close, and shows
/// snap layouts over maximize; they hold no click handlers of their own.
fn caption_buttons(maximized: bool, active: bool) -> Div {
    use crate::style;
    use gpui::WindowControlArea;
    // The system's close red, and its white glyph.
    let red: gpui::Hsla = gpui::rgb(0xe81123).into();
    let ink = if active {
        style::text()
    } else {
        style::faint()
    };
    let button = |label: &'static str, glyph: &'static str, area| {
        let close = area == WindowControlArea::Close;
        div()
            .id(label)
            .debug_selector(move || label.to_owned())
            .w(CAPTION_WIDTH)
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            // Over a drag area: the system hit-tests the topmost part.
            .occlude()
            .window_control_area(area)
            .text_color(ink)
            .map(|d| {
                if close {
                    d.hover(move |s| s.bg(red).text_color(gpui::white()))
                        .active(move |s| {
                            s.bg(red.opacity(0.8))
                                .text_color(gpui::white().opacity(0.8))
                        })
                } else {
                    d.hover(|s| s.bg(style::hover()).text_color(style::text()))
                        .active(|s| s.bg(style::press()).text_color(style::text()))
                }
            })
            .child(glyph)
    };
    let (max_label, max_glyph) = if maximized {
        ("Restore", "\u{e923}")
    } else {
        ("Maximize", "\u{e922}")
    };
    div()
        .flex_none()
        .h_full()
        .flex()
        // Glyphs of Windows' icon font, at the system's caption size.
        .font_family(caption_font()) // text-role: ok
        .text_size(px(10.)) // text-role: ok
        .child(button("Minimize", "\u{e921}", WindowControlArea::Min))
        .child(button(max_label, max_glyph, WindowControlArea::Max))
        .child(button("Close", "\u{e8bb}", WindowControlArea::Close))
}

/// The width of each of Windows' caption buttons.
const CAPTION_WIDTH: Pixels = px(46.);

/// The icon font Windows draws its own caption buttons with: Segoe Fluent
/// Icons on Windows 11, Segoe MDL2 Assets, with the same glyphs, before it.
fn caption_font() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        static FONT: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
        *FONT.get_or_init(|| {
            let fluent = std::path::Path::new(&std::env::var_os("WINDIR").unwrap_or_default())
                .join("Fonts")
                .join("SegoeIcons.ttf");
            if fluent.exists() {
                "Segoe Fluent Icons"
            } else {
                "Segoe MDL2 Assets"
            }
        })
    }
    #[cfg(not(target_os = "windows"))]
    "Segoe Fluent Icons"
}

/// Names who draws the window's frame, `client` or `server`, over
/// `ui.window_decorations`.
#[cfg(not(target_os = "macos"))]
pub const DECORATIONS_ENV: &str = "CHASM_WINDOW_DECORATIONS";

/// Who the user wants to draw the window's title bar and frame:
/// [`DECORATIONS_ENV`] when it names one, else `channel`'s
/// `ui.window_decorations` in the config file as it is now.
#[cfg(not(target_os = "macos"))]
pub fn decorations_setting(channel: &str) -> chasm_config::WindowDecorations {
    let env = std::env::var(DECORATIONS_ENV)
        .ok()
        .filter(|v| !v.is_empty());
    env.as_deref()
        .and_then(|value| {
            let parsed = chasm_config::WindowDecorations::parse(value);
            if parsed.is_none() {
                eprintln!("chasm-app: {DECORATIONS_ENV}={value:?} is not client or server");
            }
            parsed
        })
        .or_else(|| Some(crate::window::configured(channel)?.ui.window_decorations))
        .unwrap_or_default()
}

#[cfg(target_os = "windows")]
static HIDES_TITLE_BAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the app's windows hide Windows' title bar and draw their own
/// caption buttons: unless the user chose the system's title bar for
/// `channel`. Decided as the first window opens, for the app's life.
#[cfg(target_os = "windows")]
pub fn hide_native_title_bar(channel: &str) -> bool {
    use std::sync::atomic::Ordering;
    static DECIDED: std::sync::Once = std::sync::Once::new();
    DECIDED.call_once(|| {
        let hide = decorations_setting(channel) == chasm_config::WindowDecorations::Client;
        HIDES_TITLE_BAR.store(hide, Ordering::Relaxed);
    });
    HIDES_TITLE_BAR.load(Ordering::Relaxed)
}

fn hides_native_title_bar() -> bool {
    #[cfg(target_os = "windows")]
    return HIDES_TITLE_BAR.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(target_os = "windows"))]
    false
}

/// GNOME's layout, for a desktop that doesn't say: minimize, maximize
/// and close at the right.
fn default_layout() -> WindowButtonLayout {
    WindowButtonLayout {
        left: [None; 3],
        right: [
            Some(WindowButton::Minimize),
            Some(WindowButton::Maximize),
            Some(WindowButton::Close),
        ],
    }
}

/// A controlled demo draws the window's own buttons in the layout
/// `CHASM_DEMO_DECORATIONS` gives, in GNOME's `button-layout` form, as a
/// Wayland compositor without server decorations would have it draw them.
fn demo_layout() -> Option<WindowButtonLayout> {
    #[cfg(target_os = "linux")]
    {
        static LAYOUT: std::sync::OnceLock<Option<WindowButtonLayout>> = std::sync::OnceLock::new();
        *LAYOUT.get_or_init(|| {
            let value = std::env::var("CHASM_DEMO_DECORATIONS").ok()?;
            (crate::control::enabled())
                .then(|| WindowButtonLayout::parse(&value).ok())
                .flatten()
        })
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// `button`, which sits in a drag area ([`Drag::area`]), hides the area
/// under it from Windows' hit test, so the system takes it for the window's
/// content rather than its title bar: no move, window menu or zoom on it.
pub fn in_drag_area<E: InteractiveElement>(button: E) -> E {
    if hides_native_title_bar() {
        button.occlude()
    } else {
        button
    }
}

/// The button that hides the sidebar, or shows it again: the first thing
/// after the window's controls, at the same place whether the sidebar
/// shows or not.
pub fn sidebar_button(
    hidden: bool,
    on_click: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    use crate::{
        icons::{Icon, icon},
        prefix::Cmd,
        style,
    };
    use chasm_ui::tip::Beside as _;
    let tip = if hidden {
        "Show sidebar"
    } else {
        "Hide sidebar"
    };
    div()
        .id("sidebar-toggle")
        .debug_selector(|| "sidebar-toggle".to_owned())
        .group("sidebar-toggle")
        .relative()
        .flex_none()
        .size(style::r(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(style::radius::R6)
        .cursor_pointer()
        .hover(|s| s.bg(style::hover()))
        .active(|s| s.bg(style::press()))
        .tooltip_beside(move |_, cx| crate::tooltip::command(tip, Cmd::ToggleSidebar, cx))
        .map(in_drag_area)
        // A press here isn't the start of a move of the window.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_click(move |_: &ClickEvent, window, cx| on_click(window, cx))
        .children(crate::control::maybe_target(|| "sidebar-toggle"))
        .child(
            icon(Icon::Sidebar, style::icon::I14)
                .text_color(style::faint())
                .group_hover("sidebar-toggle", |s| s.text_color(style::text())),
        )
}

/// How far the window's surface reaches past its border on each free
/// edge while it draws its own frame: room for the shadow, and the band
/// that resizes the window.
const SHADOW: Pixels = px(10.);
const BORDER: Pixels = px(1.);
const RADIUS: Pixels = px(10.);

/// The edges of a window drawing its own frame that lie against the
/// screen or another window, or `None` while the desktop draws the
/// frame. GPUI counts every edge of a maximized or full-screen window.
fn client_tiling(window: &Window) -> Option<gpui::Tiling> {
    match window.window_decorations() {
        gpui::Decorations::Client { tiling } => Some(tiling),
        gpui::Decorations::Server => None,
    }
}

/// The rounding of the window's corners at its free edges: `radius` where
/// neither edge meeting there is tiled.
fn free_corners(tiling: gpui::Tiling, radius: Pixels) -> gpui::Corners<Pixels> {
    let round = |free: bool| if free { radius } else { px(0.) };
    gpui::Corners {
        top_left: round(!tiling.top && !tiling.left),
        top_right: round(!tiling.top && !tiling.right),
        bottom_left: round(!tiling.bottom && !tiling.left),
        bottom_right: round(!tiling.bottom && !tiling.right),
    }
}

/// `el` with its corners rounded by `corners`.
pub fn rounded<E: Styled>(el: E, corners: gpui::Corners<Pixels>) -> E {
    el.rounded_tl(corners.top_left)
        .rounded_tr(corners.top_right)
        .rounded_bl(corners.bottom_left)
        .rounded_br(corners.bottom_right)
}

/// The rounding of the window's content inside its border, for what
/// paints a background into a corner of the window. Square while the
/// desktop draws the frame.
pub fn content_corners(window: &Window) -> gpui::Corners<Pixels> {
    client_tiling(window).map_or_else(Default::default, |t| free_corners(t, RADIUS - BORDER))
}

/// The rounding of whichever of `bounds`' corners lies on one of the
/// content's, `content`, rounded by `radii`; none at the others.
fn corners_at(
    bounds: gpui::Bounds<Pixels>,
    content: gpui::Bounds<Pixels>,
    radii: gpui::Corners<Pixels>,
) -> gpui::Corners<Pixels> {
    let on = |a: Pixels, b: Pixels| (a - b).abs() < px(0.5);
    let top = on(bounds.top(), content.top());
    let bottom = on(bounds.bottom(), content.bottom());
    let left = on(bounds.left(), content.left());
    let right = on(bounds.right(), content.right());
    let at = |here: bool, radius: Pixels| if here { radius } else { px(0.) };
    gpui::Corners {
        top_left: at(top && left, radii.top_left),
        top_right: at(top && right, radii.top_right),
        bottom_left: at(bottom && left, radii.bottom_left),
        bottom_right: at(bottom && right, radii.bottom_right),
    }
}

/// `el`, rounded like the window's content at whichever of its corners
/// lies on a rounded corner of the content, as laid out in this frame.
/// GPUI clips only to rectangles, so what paints a background where it
/// may reach a corner of the window wears this, and needn't know the
/// layout that puts it there.
pub fn fit_corners<E: Element + Styled>(el: E) -> FitCorners<E> {
    FitCorners(el)
}

/// See [`fit_corners`].
pub struct FitCorners<E>(E);

impl<E: Element + Styled> Element for FitCorners<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.0.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.0.source_location()
    }

    fn a11y_role(&self) -> Option<gpui::accesskit::Role> {
        self.0.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        self.0.write_a11y_info(node)
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        self.0.a11y_synthetic_children(prepaint, builder)
    }

    fn request_layout(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        self.0.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        // A div reads its style again as it prepaints and paints, and its
        // rounding doesn't change its layout.
        let corners = corners_at(bounds, content_bounds(window), content_corners(window));
        let radii = &mut self.0.style().corner_radii;
        for (radius, set) in [
            (corners.top_left, &mut radii.top_left),
            (corners.top_right, &mut radii.top_right),
            (corners.bottom_left, &mut radii.bottom_left),
            (corners.bottom_right, &mut radii.bottom_right),
        ] {
            if radius > px(0.) {
                *set = Some(radius.into());
            }
        }
        self.0
            .prepaint(id, inspector_id, bounds, request_layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        self.0.paint(
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        )
    }
}

/// Where the window's content is, in window coordinates: inside the
/// margin and border of the frame the window draws, or all of it while
/// the desktop draws the frame. For what places itself by the window
/// rather than by its parent.
pub fn content_bounds(window: &Window) -> gpui::Bounds<Pixels> {
    let mut bounds = gpui::Bounds::new(gpui::Point::default(), window.viewport_size());
    let Some(tiling) = client_tiling(window) else {
        return bounds;
    };
    let edge = SHADOW + BORDER;
    if !tiling.top {
        bounds.origin.y += edge;
        bounds.size.height -= edge;
    }
    if !tiling.bottom {
        bounds.size.height -= edge;
    }
    if !tiling.left {
        bounds.origin.x += edge;
        bounds.size.width -= edge;
    }
    if !tiling.right {
        bounds.size.width -= edge;
    }
    bounds
}

/// The window's content in the frame it draws itself, where the
/// compositor leaves that to it: a 1px border with rounded corners and a
/// shadow, in a transparent margin whose band resizes the window. Edges
/// against the screen or another window get none of these, and a window
/// the desktop frames gets the content alone. Read every frame, as the
/// compositor can change either at any time.
pub fn frame(content: gpui::AnyElement, window: &mut Window) -> gpui::AnyElement {
    let Some(tiling) = client_tiling(window) else {
        #[cfg(target_os = "linux")]
        {
            window.set_client_inset(px(0.));
            window.set_client_corner_radii(gpui::Corners::default());
        }
        return content;
    };
    let corners = free_corners(tiling, RADIUS);
    window.set_client_inset(SHADOW);
    #[cfg(target_os = "linux")]
    window.set_client_corner_radii(corners);
    let resizable = window.is_resizable();
    let inner = rounded(div(), corners)
        .size_full()
        .cursor(gpui::CursorStyle::Arrow)
        .border_color(crate::style::border())
        .when(!tiling.top, |d| d.border_t(BORDER))
        .when(!tiling.bottom, |d| d.border_b(BORDER))
        .when(!tiling.left, |d| d.border_l(BORDER))
        .when(!tiling.right, |d| d.border_r(BORDER))
        // Off the surface past tiled edges.
        .when(
            !(tiling.top && tiling.bottom && tiling.left && tiling.right),
            |d| {
                d.shadow(vec![
                    gpui::BoxShadow::new(px(0.), px(0.), gpui::black().opacity(0.4))
                        .blur_radius(SHADOW / 2.),
                ])
            },
        )
        .child(content);
    div()
        .id("window-frame")
        .size_full()
        .when(!tiling.top, |d| d.pt(SHADOW))
        .when(!tiling.bottom, |d| d.pb(SHADOW))
        .when(!tiling.left, |d| d.pl(SHADOW))
        .when(!tiling.right, |d| d.pr(SHADOW))
        .when(resizable, |d| {
            d.child(
                gpui::canvas(
                    move |_, window, _| {
                        resize_regions(window.viewport_size(), tiling)
                            .into_iter()
                            .map(|(bounds, edge)| {
                                let hitbox =
                                    window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal);
                                (hitbox, edge)
                            })
                            .collect::<Vec<_>>()
                    },
                    move |_, regions, window, _| {
                        use gpui::{CursorStyle::*, ResizeEdge::*};
                        for (hitbox, edge) in &regions {
                            let cursor = match edge {
                                Top | Bottom => ResizeUpDown,
                                Left | Right => ResizeLeftRight,
                                TopLeft | BottomRight => ResizeUpLeftDownRight,
                                TopRight | BottomLeft => ResizeUpRightDownLeft,
                            };
                            window.set_cursor_style(cursor, hitbox);
                        }
                        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                            if phase.bubble()
                                && event.button == MouseButton::Left
                                && let Some((_, edge)) =
                                    regions.iter().find(|(hitbox, _)| hitbox.is_hovered(window))
                            {
                                window.start_window_resize(*edge);
                                cx.stop_propagation();
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
        })
        .child(inner)
        .into_any_element()
}

/// The stretches of the margin of a window of `size` that resize it, each
/// with the edge it resizes from: the margin of each free edge, and its
/// first one and a half margins at a corner where both edges are free.
fn resize_regions(
    size: gpui::Size<Pixels>,
    tiling: gpui::Tiling,
) -> Vec<(gpui::Bounds<Pixels>, gpui::ResizeEdge)> {
    use gpui::ResizeEdge::*;
    let rect = |x, y, w, h| gpui::Bounds::new(gpui::point(x, y), gpui::size(w, h));
    let (w, h, s, c) = (size.width, size.height, SHADOW, SHADOW * 1.5);
    let (top, bottom, left, right) = (!tiling.top, !tiling.bottom, !tiling.left, !tiling.right);
    let reach = |a: bool, b: bool| if a && b { c } else { px(0.) };
    let mut regions = Vec::new();
    let mut add = |free: bool, bounds, edge| {
        if free {
            regions.push((bounds, edge));
        }
    };
    let (tl, tr, bl, br) = (
        reach(top, left),
        reach(top, right),
        reach(bottom, left),
        reach(bottom, right),
    );
    add(top, rect(tl, px(0.), w - tl - tr, s), Top);
    add(bottom, rect(bl, h - s, w - bl - br, s), Bottom);
    add(left, rect(px(0.), tl, s, h - tl - bl), Left);
    add(right, rect(w - s, tr, s, h - tr - br), Right);
    for (free, x, y, dx, dy, edge) in [
        (top && left, px(0.), px(0.), px(0.), px(0.), TopLeft),
        (top && right, w - c, px(0.), c - s, px(0.), TopRight),
        (bottom && left, px(0.), h - c, px(0.), c - s, BottomLeft),
        (bottom && right, w - c, h - c, c - s, c - s, BottomRight),
    ] {
        // Along each of the corner's two edges.
        add(free, rect(x, y + dy, c, s), edge);
        add(free, rect(x + dx, y, s, c), edge);
    }
    regions
}

/// A press on a drag area that hasn't moved yet. It lives with the window
/// rather than an element, so a frame drawn between the press and the
/// first move doesn't forget it.
#[derive(Clone, Default)]
pub struct Drag(Rc<Cell<bool>>);

impl Drag {
    /// An empty stretch of a top row: dragging it moves the window, and a
    /// double click does what the user's setting for a title bar says
    /// (zoom, by default). A right click opens the desktop's window menu
    /// where the window draws its own buttons. Its children get the
    /// gestures too, so it should hold only text, not buttons.
    pub fn area(&self, id: impl Into<ElementId>) -> Stateful<Div> {
        // Windows' hit test makes it the title bar it hides, which the
        // system moves, snaps, zooms and opens its menu over.
        if hides_native_title_bar() {
            return div()
                .id(id)
                .window_control_area(gpui::WindowControlArea::Drag);
        }
        let armed = self.0.clone();
        div()
            .id(id)
            // The second press of a double click doesn't move the window,
            // however the pointer jitters before its release.
            .on_mouse_down(MouseButton::Left, move |event, _, _| {
                armed.set(event.click_count == 1)
            })
            .on_mouse_down(MouseButton::Right, |event: &MouseDownEvent, window, cx| {
                if client_tiling(window).is_some() && window.window_controls().window_menu {
                    window.show_window_menu(event.position);
                    cx.stop_propagation();
                }
            })
            .on_click(|event: &ClickEvent, window, _| {
                if event.click_count() == 2 {
                    #[cfg(not(target_os = "macos"))]
                    if window.window_controls().maximize && !window.is_fullscreen() {
                        window.zoom_window();
                    }
                    #[cfg(target_os = "macos")]
                    window.titlebar_double_click();
                }
            })
    }

    /// Starts the move on the first move after the press, and forgets the
    /// press on any release, wherever in the window either lands: the
    /// margin of a frame the window draws itself is outside `root`.
    pub fn follow(&self, root: Div) -> Div {
        let armed = self.0.clone();
        root.child(
            gpui::canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let (moved, released) = (armed.clone(), armed.clone());
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                        if phase.bubble()
                            && moved.replace(false)
                            && event.pressed_button == Some(MouseButton::Left)
                        {
                            window.start_window_move();
                        }
                    });
                    window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, _| {
                        if phase.capture() {
                            released.set(false);
                        }
                    });
                },
            )
            .absolute()
            .size_0(),
        )
    }
}
