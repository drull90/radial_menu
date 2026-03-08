use gtk::cairo::{Context, FontSlant};
use gtk::prelude::*;
use gtk::{IconLookupFlags, IconTheme};
use std::f64::consts::{FRAC_PI_2, TAU};

use crate::geometry::{
    angle_diff, angle_is_in_wedge, approach, approach_angle, ease_out_back, ease_out_cubic,
    item_angle, lerp, point_angle, polar_point, wedge_end_angle, wedge_start_angle,
};
use crate::radial_config::{Color, MenuNode, Theme};

#[derive(Clone, Copy, Default)]
pub struct PointerState {
    pub hovered: Option<usize>,
    pub pointer_angle: f64,
}

pub struct VisualState {
    pub pointer: PointerState,
    pub hover_progress: Vec<f64>,
    pub open_progress: f64,
    pub nav_progress: f64,
    pub nav_angle: f64,
    pub arrow_angle: f64,
    pub submenu_progress: f64,
    pub flash_progress: f64,
    pub flash_index: Option<usize>,
    pub bloom_progress: f64,
    pub center_pulse: f64,
}

impl Default for VisualState {
    fn default() -> Self {
        Self {
            pointer: PointerState {
                hovered: None,
                pointer_angle: -FRAC_PI_2,
            },
            hover_progress: Vec::new(),
            open_progress: 0.0,
            nav_progress: 0.0,
            nav_angle: -FRAC_PI_2,
            arrow_angle: -FRAC_PI_2,
            submenu_progress: 1.0,
            flash_progress: 0.0,
            flash_index: None,
            bloom_progress: 0.0,
            center_pulse: 0.0,
        }
    }
}

pub fn sync_animation_state(state: &mut VisualState, count: usize) {
    if state.hover_progress.len() != count {
        state.hover_progress.resize(count, 0.0);
    }
}

pub fn reset_open_animation(state: &mut VisualState) {
    state.open_progress = 0.0;
    state.bloom_progress = 0.0;
    state.center_pulse = 0.0;
    state.submenu_progress = 0.0;
    state.nav_progress = 1.0;
    state.pointer.hovered = None;
    state.flash_progress = 0.0;
    state.flash_index = None;
    state.hover_progress.fill(0.0);
}

pub fn tick_animations(state: &mut VisualState, child_count: usize) -> bool {
    sync_animation_state(state, child_count);

    let mut changed = false;
    let next_open = approach(state.open_progress, 1.0, 0.09);
    if (next_open - state.open_progress).abs() > 0.0005 {
        state.open_progress = next_open;
        changed = true;
    }

    let next_bloom = approach(state.bloom_progress, 1.0, 0.12);
    if (next_bloom - state.bloom_progress).abs() > 0.0005 {
        state.bloom_progress = next_bloom;
        changed = true;
    }

    let next_center_pulse = approach(state.center_pulse, 1.0, 0.15);
    if (next_center_pulse - state.center_pulse).abs() > 0.0005 {
        state.center_pulse = next_center_pulse;
        changed = true;
    }

    let next_submenu = approach(state.submenu_progress, 1.0, 0.14);
    if (next_submenu - state.submenu_progress).abs() > 0.0005 {
        state.submenu_progress = next_submenu;
        changed = true;
    }

    let next_nav = approach(state.nav_progress, 1.0, 0.10);
    if (next_nav - state.nav_progress).abs() > 0.0005 {
        state.nav_progress = next_nav;
        changed = true;
    }

    let target_arrow = state
        .pointer
        .hovered
        .map(|idx| item_angle(idx, child_count.max(1)))
        .unwrap_or(state.pointer.pointer_angle);
    let next_arrow = approach_angle(state.arrow_angle, target_arrow, 0.16);
    if angle_diff(next_arrow, state.arrow_angle) > 0.01 {
        state.arrow_angle = next_arrow;
        changed = true;
    }

    for idx in 0..state.hover_progress.len() {
        let target = if state.pointer.hovered == Some(idx) {
            1.0
        } else {
            0.0
        };
        let next = approach(state.hover_progress[idx], target, 0.16);
        if (next - state.hover_progress[idx]).abs() > 0.0005 {
            state.hover_progress[idx] = next;
            changed = true;
        }
    }

    let next_flash = approach(state.flash_progress, 0.0, 0.24);
    if (next_flash - state.flash_progress).abs() > 0.0005 {
        state.flash_progress = next_flash;
        changed = true;
    }
    if state.flash_progress < 0.01 {
        state.flash_index = None;
    }

    changed
}

pub fn update_pointer(
    state: &mut VisualState,
    theme: &Theme,
    count: usize,
    cx: f64,
    cy: f64,
    x: f64,
    y: f64,
) {
    state.pointer.pointer_angle = point_angle(cx, cy, x, y);
    state.pointer.hovered = option_hit_test(theme, count, cx, cy, x, y);
}

pub fn clear_hover(state: &mut VisualState) {
    state.pointer.hovered = None;
}

pub fn option_hit_test(
    theme: &Theme,
    count: usize,
    cx: f64,
    cy: f64,
    x: f64,
    y: f64,
) -> Option<usize> {
    if count == 0 {
        return None;
    }

    let dx = x - cx;
    let dy = y - cy;
    let distance = (dx * dx + dy * dy).sqrt();
    let inner_bound = (theme.wedge_inner_radius - 28.0).max(theme.center_radius + 4.0);
    let outer_bound = theme.separator_outer_radius + 14.0;
    if distance < inner_bound || distance > outer_bound {
        return None;
    }

    let angle = dy.atan2(dx);
    (0..count).find(|&idx| {
        angle_is_in_wedge(
            angle,
            wedge_start_angle(idx, count),
            wedge_end_angle(idx, count),
        )
    })
}

pub fn point_in_center(theme: &Theme, cx: f64, cy: f64, x: f64, y: f64) -> bool {
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy <= theme.center_radius.powi(2)
}

pub fn draw_menu(
    cr: &Context,
    theme: &Theme,
    center_node: &MenuNode,
    children: &[MenuNode],
    state: &VisualState,
    cx: f64,
    cy: f64,
) {
    let bloom = lerp(0.92, 1.0, ease_out_cubic(state.bloom_progress));
    let _ = cr.save();
    cr.translate(cx, cy);
    cr.scale(bloom, bloom);
    cr.translate(-cx, -cy);

    let (menu_x, menu_y) = menu_origin(state, cx, cy);
    draw_selection_wedges(cr, theme, state, children.len(), menu_x, menu_y);
    draw_center_node(cr, theme, center_node, state, children, menu_x, menu_y);

    for idx in 0..children.len() {
        draw_child_node(cr, theme, children, state, menu_x, menu_y, idx);
    }

    draw_selection_flash(cr, theme, state, children.len(), menu_x, menu_y);
    let _ = cr.restore();
}

fn draw_selection_flash(
    cr: &Context,
    theme: &Theme,
    state: &VisualState,
    count: usize,
    cx: f64,
    cy: f64,
) {
    let Some(idx) = state.flash_index else {
        return;
    };
    if state.flash_progress <= 0.001 || idx >= count || count == 0 {
        return;
    }

    let start = wedge_start_angle(idx, count);
    let end = wedge_end_angle(idx, count);
    cr.new_path();
    cr.arc(cx, cy, theme.wedge_outer_radius, start, end);
    cr.line_to(cx, cy);
    cr.close_path();
    set_color(
        cr,
        theme
            .text_color
            .with_alpha(0.22 * state.flash_progress * menu_alpha(state)),
    );
    let _ = cr.fill();
}

fn draw_selection_wedges(
    cr: &Context,
    theme: &Theme,
    state: &VisualState,
    count: usize,
    cx: f64,
    cy: f64,
) {
    if count == 0 {
        return;
    }

    let menu_alpha = menu_alpha(state);
    for idx in 0..count {
        let hover = hover_amount(state, idx);
        if hover <= 0.001 {
            continue;
        }

        let start = wedge_start_angle(idx, count);
        let end = wedge_end_angle(idx, count);

        cr.new_path();
        cr.arc(cx, cy, theme.wedge_outer_radius, start, end);
        cr.line_to(cx, cy);
        cr.close_path();
        set_color(cr, theme.wedge_highlight.with_alpha(hover * menu_alpha));
        let _ = cr.fill();
    }
}

fn draw_center_node(
    cr: &Context,
    theme: &Theme,
    center_node: &MenuNode,
    state: &VisualState,
    children: &[MenuNode],
    cx: f64,
    cy: f64,
) {
    let open = ease_out_back(state.open_progress);
    let menu_alpha = menu_alpha(state);
    let pulse = ease_out_back(state.center_pulse).clamp(0.0, 1.15);
    let launcher_scale = 0.74;
    let center_radius = lerp(
        theme.center_radius * 0.58,
        theme.center_radius * launcher_scale * (1.0 + 0.05 * pulse),
        open,
    );
    let center_hover = active_hover_amount(state);

    draw_center_shape(
        cr,
        theme,
        state,
        children,
        cx,
        cy,
        center_radius,
        center_hover,
        3.0,
    );
    set_color(
        cr,
        theme
            .shadow_color
            .with_alpha(lerp(0.10, 0.20, open) * menu_alpha),
    );
    let _ = cr.fill();

    draw_center_shape(
        cr,
        theme,
        state,
        children,
        cx,
        cy,
        center_radius,
        center_hover,
        0.0,
    );
    let fill = if center_hover > 0.001 {
        theme.hover_color
    } else {
        theme.background_color
    };
    set_color(cr, fill.with_alpha(lerp(0.78, 1.0, open) * menu_alpha));
    let _ = cr.fill_preserve();
    cr.set_line_width(1.0);
    set_color(cr, theme.border_color.with_alpha(open * menu_alpha));
    let _ = cr.stroke();

    cr.arc(cx, cy, center_radius - 6.0, 0.0, TAU);
    set_color(
        cr,
        theme.background_color.with_alpha(0.32 * open * menu_alpha),
    );
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    draw_icon(
        cr,
        &center_node.icon,
        cx,
        cy,
        scale_icon_size(
            theme.center_icon_size,
            lerp(0.76, 0.92, open + center_hover * 0.05),
        ),
        theme.text_color.with_alpha(open * menu_alpha),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_center_shape(
    cr: &Context,
    _theme: &Theme,
    state: &VisualState,
    children: &[MenuNode],
    cx: f64,
    cy: f64,
    center_radius: f64,
    arrow_visibility: f64,
    y_offset: f64,
) {
    if arrow_visibility <= 0.001 || children.is_empty() || state.pointer.hovered.is_none() {
        cr.new_path();
        cr.arc(cx, cy + y_offset, center_radius, 0.0, TAU);
        return;
    }

    let _ = cr.save();
    cr.translate(cx, cy + y_offset);
    cr.rotate(state.arrow_angle + FRAC_PI_2);

    let join_angle = lerp(1.14, 0.90, arrow_visibility);
    let tip_distance = lerp(center_radius + 12.0, center_radius + 26.0, arrow_visibility);
    let start_angle = -FRAC_PI_2 - join_angle;
    let end_angle = -FRAC_PI_2 + join_angle;

    let left_join = polar_point(0.0, 0.0, center_radius, start_angle);
    let right_join = polar_point(0.0, 0.0, center_radius, end_angle);

    let right_tangent_x = end_angle.sin();
    let right_tangent_y = -end_angle.cos();
    let left_tangent_x = -start_angle.sin();
    let left_tangent_y = start_angle.cos();
    let k = center_radius * 0.55;

    let right_ctrl_1 = (
        right_join.0 + k * right_tangent_x,
        right_join.1 + k * right_tangent_y,
    );
    let left_ctrl_1 = (
        left_join.0 + k * left_tangent_x,
        left_join.1 + k * left_tangent_y,
    );

    let right_ctrl_2 = (center_radius * 0.12, -tip_distance * 0.85);
    let left_ctrl_2 = (-center_radius * 0.12, -tip_distance * 0.85);

    cr.new_path();
    cr.move_to(left_join.0, left_join.1);
    cr.arc_negative(0.0, 0.0, center_radius, start_angle, end_angle);
    cr.curve_to(
        right_ctrl_1.0,
        right_ctrl_1.1,
        right_ctrl_2.0,
        right_ctrl_2.1,
        0.0,
        -tip_distance,
    );
    cr.curve_to(
        left_ctrl_2.0,
        left_ctrl_2.1,
        left_ctrl_1.0,
        left_ctrl_1.1,
        left_join.0,
        left_join.1,
    );

    cr.close_path();
    let _ = cr.restore();
}

fn draw_child_node(
    cr: &Context,
    theme: &Theme,
    children: &[MenuNode],
    state: &VisualState,
    cx: f64,
    cy: f64,
    idx: usize,
) {
    let count = children.len();
    let angle = item_angle(idx, count.max(1));
    let diff = angle_diff(state.pointer.pointer_angle, angle);
    let hovered = state.pointer.hovered == Some(idx);
    let hover = hover_amount(state, idx);
    let open = ease_out_back(state.open_progress);
    let menu_alpha = menu_alpha(state);

    let scale = if hovered {
        1.20
    } else if state.pointer.hovered.is_some() {
        1.10 - (diff / 180.0).powf(0.20) * 0.10
    } else {
        1.0
    };

    let submenu_pop = ease_out_back(state.submenu_progress).clamp(0.0, 1.12);
    let item_distance = lerp(
        theme.center_radius + 24.0,
        theme.child_distance * (0.92 + 0.08 * submenu_pop),
        open,
    );
    let (ox, oy) = polar_point(cx, cy, item_distance, angle);
    let radius = theme.child_radius * 1.24 * lerp(0.88, scale, open);
    let item = &children[idx];
    let badge_radius = radius * lerp(0.82, if hovered { 1.02 } else { 0.94 }, open + hover * 0.05);

    draw_shadow_circle(
        cr,
        theme,
        ox,
        oy,
        badge_radius + 2.0,
        lerp(0.10, 0.22, open),
    );
    cr.new_sub_path();
    cr.arc(ox, oy, badge_radius, 0.0, TAU);
    set_color(
        cr,
        if hovered {
            theme
                .hover_color
                .with_alpha(lerp(0.80, 0.98, open) * menu_alpha)
        } else {
            theme
                .background_color
                .with_alpha(lerp(0.75, 0.98, open) * menu_alpha)
        },
    );
    let _ = cr.fill_preserve();
    cr.set_line_width(1.0);
    set_color(cr, theme.border_color.with_alpha(open * menu_alpha));
    let _ = cr.stroke();

    if hover > 0.001 {
        cr.new_sub_path();
        cr.arc(ox, oy, badge_radius + lerp(2.0, 6.0, hover), 0.0, TAU);
        set_color(cr, theme.action_color.with_alpha(0.14 * hover * menu_alpha));
        let _ = cr.fill();
    }

    draw_icon(
        cr,
        &item.icon,
        ox,
        oy,
        scale_icon_size(theme.icon_size, lerp(0.70, 0.92 + hover * 0.06, open)),
        if hovered {
            theme.action_color.with_alpha(open * menu_alpha)
        } else {
            theme.text_color.with_alpha(open * menu_alpha)
        },
    );

    if item.show_text_label {
        let label_color = if hovered {
            theme.action_color.with_alpha(open * menu_alpha)
        } else {
            theme
                .text_color
                .with_alpha((0.75 + hover * 0.25) * open * menu_alpha)
        };
        draw_text(
            cr,
            &truncate_label(&item.label, 11),
            ox,
            oy + badge_radius + theme.label_size * 0.80,
            theme.label_size * 0.92,
            label_color,
            hovered,
        );
    }
}

fn draw_text(cr: &Context, text: &str, x: f64, y: f64, size: f64, color: Color, bold: bool) {
    cr.select_font_face(
        "Sans",
        FontSlant::Normal,
        if bold {
            gtk::cairo::FontWeight::Bold
        } else {
            gtk::cairo::FontWeight::Normal
        },
    );
    cr.set_font_size(size);
    set_color(cr, color);

    if let Ok(extents) = cr.text_extents(text) {
        cr.move_to(
            x - extents.width() / 2.0 - extents.x_bearing(),
            y - extents.height() / 2.0 - extents.y_bearing(),
        );
    } else {
        cr.move_to(x, y);
    }

    let _ = cr.show_text(text);
}

fn draw_icon(cr: &Context, icon_name: &str, x: f64, y: f64, size: i32, fallback_color: Color) {
    if let Some(icon_theme) = IconTheme::default()
        && let Ok(Some(pixbuf)) = icon_theme.load_icon(icon_name, size, IconLookupFlags::empty())
    {
        let w = pixbuf.width() as f64;
        let h = pixbuf.height() as f64;
        cr.set_source_pixbuf(&pixbuf, x - w / 2.0, y - h / 2.0);
        let _ = cr.paint();
        return;
    }

    let fallback = icon_name.chars().next().unwrap_or('?').to_string();
    draw_text(cr, &fallback, x, y, size as f64 * 0.8, fallback_color, true);
}

fn draw_shadow_circle(cr: &Context, theme: &Theme, x: f64, y: f64, radius: f64, alpha_scale: f64) {
    cr.new_sub_path();
    cr.arc(x, y + 3.0, radius, 0.0, TAU);
    set_color(cr, theme.shadow_color.with_alpha(alpha_scale));
    let _ = cr.fill();
}

pub fn set_color(cr: &Context, color: Color) {
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
}

fn hover_amount(state: &VisualState, idx: usize) -> f64 {
    state.hover_progress.get(idx).copied().unwrap_or(0.0)
}

fn active_hover_amount(state: &VisualState) -> f64 {
    state
        .pointer
        .hovered
        .and_then(|idx| state.hover_progress.get(idx).copied())
        .unwrap_or(0.0)
}

fn menu_origin(state: &VisualState, cx: f64, cy: f64) -> (f64, f64) {
    let progress = ease_out_cubic(state.nav_progress);
    let distance = lerp(36.0, 0.0, progress);
    let (offset_x, offset_y) = polar_point(0.0, 0.0, distance, state.nav_angle);
    (cx + offset_x, cy + offset_y)
}

fn menu_alpha(state: &VisualState) -> f64 {
    ease_out_cubic(state.nav_progress)
}

fn scale_icon_size(base: i32, scale: f64) -> i32 {
    ((base as f64) * scale).round().max(1.0) as i32
}

fn truncate_label(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", truncated)
    } else {
        truncated
    }
}
