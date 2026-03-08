use gdk::prelude::*;
use gdk::{
    EventButton, EventCrossing, EventFocus, EventKey, EventMask, EventMotion, EventType,
    WindowTypeHint,
};
use gtk::cairo::{Context, Operator};
use gtk::glib::{ControlFlow, Propagation};
use gtk::prelude::*;
use gtk::{Application, ApplicationWindow, DrawingArea};
use gtk_layer_shell::{self as layer_shell, LayerShell};
use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

use radial_menu::geometry::{
    angle_diff, angle_is_in_wedge, item_angle, point_angle, wedge_end_angle, wedge_start_angle,
};
use radial_menu::radial_actions::{
    ActionContext, ResolvedAction, find_menu_path_by_label, is_delayed_action,
    resolve_typed_action, run_action,
};
use radial_menu::radial_config::{
    AppConfig, DesktopBounds, MenuNode, Theme, display_bounds, is_cosmic_session,
    load_or_create_config, monitor_bounds, node_at_path, read_launch_position,
    resolve_overlay_monitor, resolve_theme, scale_axis,
};
use radial_menu::radial_visuals::{
    VisualState, draw_menu as visuals_draw_menu, option_hit_test as visuals_option_hit_test,
    point_in_center as visuals_point_in_center,
    sync_animation_state as visuals_sync_animation_state,
    tick_animations as visuals_tick_animations, update_pointer as visuals_update_pointer,
};

struct AppState {
    config: AppConfig,
    theme: Theme,
    overlay_width: i32,
    overlay_height: i32,
    menu_center_x: f64,
    menu_center_y: f64,
    center_needs_sync: bool,
    path: Vec<usize>,
    visuals: VisualState,
    last_hovered: Option<usize>,
    hover_since: Option<Instant>,
    last_pointer_sample: Option<(f64, f64, Instant)>,
}

fn main() {
    let app = Application::builder()
        .application_id("com.drull90.RadialMenu")
        .build();

    app.connect_activate(build_ui);
    app.run();
}

fn build_ui(app: &Application) {
    let config = load_or_create_config();
    let theme = resolve_theme(&config.theme);
    let window_size = theme.window_size;
    let launch_position = read_launch_position();
    let display = gdk::Display::default();
    let cosmic_without_launch_position = is_cosmic_session() && launch_position.is_none();
    let overlay_monitor = if cosmic_without_launch_position {
        None
    } else {
        display
            .as_ref()
            .and_then(|display| resolve_overlay_monitor(display, launch_position))
    };
    let overlay_bounds = overlay_monitor
        .as_ref()
        .map(monitor_bounds)
        .or_else(|| display.as_ref().map(display_bounds))
        .unwrap_or(DesktopBounds {
            width: window_size,
            height: window_size,
        });
    let initial_center = match launch_position {
        Some(pos) if pos.monitor_rel_x.is_some() && pos.monitor_rel_y.is_some() => {
            let rel_x = pos.monitor_rel_x.unwrap();
            let rel_y = pos.monitor_rel_y.unwrap();
            let raw_w = pos.monitor_width.unwrap_or(overlay_bounds.width).max(1);
            let raw_h = pos.monitor_height.unwrap_or(overlay_bounds.height).max(1);
            (
                f64::from(scale_axis(rel_x, raw_w, overlay_bounds.width)),
                f64::from(scale_axis(rel_y, raw_h, overlay_bounds.height)),
            )
        }
        _ => (
            f64::from(overlay_bounds.width / 2),
            f64::from(overlay_bounds.height / 2),
        ),
    };

    let app_state = Rc::new(RefCell::new(AppState {
        config,
        theme,
        overlay_width: overlay_bounds.width,
        overlay_height: overlay_bounds.height,
        menu_center_x: initial_center.0,
        menu_center_y: initial_center.1,
        // Always resolve against the real pointer position in the focused overlay window.
        // The launch env coordinates are only used as a first-frame fallback.
        center_needs_sync: true,
        path: Vec::new(),
        visuals: VisualState::default(),
        last_hovered: None,
        hover_since: None,
        last_pointer_sample: None,
    }));
    sync_animation_state(&mut app_state.borrow_mut());

    let window = ApplicationWindow::builder()
        .application(app)
        .title("Radial Menu")
        .default_width(overlay_bounds.width)
        .default_height(overlay_bounds.height)
        .decorated(false)
        .resizable(false)
        .accept_focus(true)
        .deletable(true)
        .build();

    window.set_app_paintable(true);
    window.set_keep_above(true);
    window.set_skip_taskbar_hint(true);
    window.set_skip_pager_hint(true);
    window.stick();
    window.set_type_hint(WindowTypeHint::PopupMenu);
    window.add_events(
        EventMask::POINTER_MOTION_MASK
            | EventMask::ENTER_NOTIFY_MASK
            | EventMask::LEAVE_NOTIFY_MASK
            | EventMask::BUTTON_PRESS_MASK,
    );

    if let Some(screen) = gtk::prelude::GtkWindowExt::screen(&window)
        && let Some(visual) = screen.rgba_visual()
    {
        window.set_visual(Some(&visual));
    }

    window.init_layer_shell();
    window.set_layer(layer_shell::Layer::Overlay);
    window.set_keyboard_interactivity(true);
    if let Some(monitor) = overlay_monitor.as_ref() {
        window.set_monitor(monitor);
    }
    window.set_anchor(layer_shell::Edge::Left, true);
    window.set_anchor(layer_shell::Edge::Top, true);
    window.set_anchor(layer_shell::Edge::Right, true);
    window.set_anchor(layer_shell::Edge::Bottom, true);
    window.set_layer_shell_margin(layer_shell::Edge::Left, 0);
    window.set_layer_shell_margin(layer_shell::Edge::Top, 0);
    window.set_layer_shell_margin(layer_shell::Edge::Right, 0);
    window.set_layer_shell_margin(layer_shell::Edge::Bottom, 0);

    let drawing_area = DrawingArea::new();
    drawing_area.set_size_request(overlay_bounds.width, overlay_bounds.height);
    drawing_area.set_can_focus(true);
    drawing_area.add_events(
        EventMask::POINTER_MOTION_MASK
            | EventMask::ENTER_NOTIFY_MASK
            | EventMask::LEAVE_NOTIFY_MASK
            | EventMask::BUTTON_PRESS_MASK
            | EventMask::KEY_PRESS_MASK,
    );

    {
        let app_state = Rc::clone(&app_state);
        drawing_area.connect_draw(move |_, cr| {
            draw_menu(cr, &app_state.borrow());
            Propagation::Proceed
        });
    }

    {
        let app_state = Rc::clone(&app_state);
        let redraw = drawing_area.clone();
        window.connect_motion_notify_event(move |_, event: &EventMotion| {
            let (x, y) = event.position();
            handle_pointer_move(&mut app_state.borrow_mut(), x, y);
            redraw.queue_draw();
            Propagation::Proceed
        });
    }

    {
        let app_state = Rc::clone(&app_state);
        let redraw = drawing_area.clone();
        window.connect_enter_notify_event(move |_, event: &EventCrossing| {
            let (x, y) = event.position();
            handle_pointer_move(&mut app_state.borrow_mut(), x, y);
            redraw.queue_draw();
            Propagation::Proceed
        });
    }

    {
        let app_state = Rc::clone(&app_state);
        let widget = drawing_area.clone();
        let redraw = drawing_area.clone();
        let close_window = window.clone();
        widget.connect_motion_notify_event(move |_, event: &EventMotion| {
            let (x, y) = event.position();
            let mut state = app_state.borrow_mut();
            handle_pointer_move(&mut state, x, y);

            if let Some(idx) = maybe_marking_selection(&mut state, x, y)
                && let Some(item) = current_children(&state).get(idx).cloned()
            {
                if !item.children.is_empty() {
                    trigger_haptic_event("confirm");
                    enter_child_menu(&mut state, idx, x, y);
                } else {
                    handle_leaf_selection(&close_window, &mut state, &item, Some(idx));
                }
            }

            redraw.queue_draw();
            Propagation::Proceed
        });
    }

    {
        let app_state = Rc::clone(&app_state);
        let widget = drawing_area.clone();
        let redraw = drawing_area.clone();
        widget.connect_enter_notify_event(move |_, event: &EventCrossing| {
            let (x, y) = event.position();
            let mut state = app_state.borrow_mut();
            if state.center_needs_sync {
                sync_menu_center(&mut state, x, y);
                redraw.queue_draw();
            }
            Propagation::Proceed
        });
    }

    {
        let app_state = Rc::clone(&app_state);
        let widget = drawing_area.clone();
        let redraw = drawing_area.clone();
        widget.connect_leave_notify_event(move |_, _| {
            let mut state = app_state.borrow_mut();
            state.visuals.pointer.hovered = None;
            state.hover_since = None;
            redraw.queue_draw();
            Propagation::Proceed
        });
    }

    {
        let app_state = Rc::clone(&app_state);
        let close_window = window.clone();
        let widget = drawing_area.clone();
        let redraw = drawing_area.clone();
        widget.connect_button_press_event(move |_, event: &EventButton| {
            if event.event_type() != EventType::ButtonPress || event.button() != 1 {
                return Propagation::Proceed;
            }

            let (x, y) = event.position();
            let mut state = app_state.borrow_mut();
            if state.center_needs_sync {
                // First real click position is trusted over startup sampling.
                sync_menu_center(&mut state, x, y);
            }

            if point_in_center(&state, x, y) {
                if let Some(popped_idx) = state.path.pop() {
                    let parent_count = current_children(&state).len().max(1);
                    start_menu_transition(&mut state, item_angle(popped_idx, parent_count) + PI);
                } else {
                    close_window.close();
                }
                state.visuals.pointer.hovered = None;
                redraw.queue_draw();
                return Propagation::Stop;
            }

            if let Some(idx) = option_hit_test(&state, x, y) {
                state.visuals.pointer.hovered = Some(idx);

                let item = current_children(&state).get(idx).cloned();
                if let Some(item) = item {
                    if !item.children.is_empty() {
                        enter_child_menu(&mut state, idx, x, y);
                    } else {
                        handle_leaf_selection(&close_window, &mut state, &item, Some(idx));
                    }
                }

                redraw.queue_draw();
                return Propagation::Stop;
            }

            if !point_in_menu(&state, x, y) {
                close_window.close();
                return Propagation::Stop;
            }

            Propagation::Proceed
        });
    }

    {
        let close_window = window.clone();
        window.connect_focus_out_event(move |_, _: &EventFocus| {
            close_window.close();
            Propagation::Proceed
        });
    }

    {
        let close_window = window.clone();
        drawing_area.connect_key_press_event(move |_, event: &EventKey| {
            if event.keyval() == gdk::keys::constants::Escape {
                close_window.close();
                return Propagation::Stop;
            }
            Propagation::Proceed
        });
    }

    window.add(&drawing_area);
    window.show_all();
    window.present();
    window.grab_focus();
    drawing_area.grab_focus();
    trigger_haptic_event("menu_appear");

    if app_state.borrow().center_needs_sync {
        let app_state = Rc::clone(&app_state);
        let redraw = drawing_area.clone();
        let toplevel = window.clone();
        let attempts = Rc::new(RefCell::new(0_u8));
        let successful_syncs = Rc::new(RefCell::new(0_u8));
        let sync_attempts = Rc::clone(&attempts);
        let sync_samples = Rc::clone(&successful_syncs);
        gtk::glib::timeout_add_local(Duration::from_millis(12), move || {
            let sampled = {
                let mut state = app_state.borrow_mut();
                sync_menu_center_from_window(&mut state, &toplevel)
            };

            if sampled {
                redraw.queue_draw();
                let mut samples = sync_samples.borrow_mut();
                *samples = samples.saturating_add(1);
                if *samples >= 4 {
                    return ControlFlow::Break;
                }
            }

            let mut attempts = sync_attempts.borrow_mut();
            *attempts = attempts.saturating_add(1);
            if *attempts >= 24 {
                ControlFlow::Break
            } else {
                ControlFlow::Continue
            }
        });
    }

    {
        let app_state = Rc::clone(&app_state);
        let redraw = drawing_area.clone();
        gtk::glib::timeout_add_local(Duration::from_millis(16), move || {
            let changed = {
                let mut state = app_state.borrow_mut();
                tick_animations(&mut state)
            };

            if changed {
                redraw.queue_draw();
            }

            ControlFlow::Continue
        });
    }
}

fn draw_menu(cr: &Context, state: &AppState) {
    cr.set_operator(Operator::Source);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
    let _ = cr.paint();

    if state.center_needs_sync {
        return;
    }

    cr.set_operator(Operator::Over);
    let (cx, cy) = menu_center(state);
    visuals_draw_menu(
        cr,
        &state.theme,
        current_menu(state),
        current_children(state),
        &state.visuals,
        cx,
        cy,
    );
}

fn menu_center(state: &AppState) -> (f64, f64) {
    (state.menu_center_x, state.menu_center_y)
}

fn sync_menu_center(state: &mut AppState, x: f64, y: f64) {
    sample_menu_center(state, x, y);
    state.center_needs_sync = false;
    state.visuals.pointer.hovered = None;
}

fn sample_menu_center(state: &mut AppState, x: f64, y: f64) {
    state.menu_center_x = x.clamp(0.0, f64::from(state.overlay_width.saturating_sub(1)));
    state.menu_center_y = y.clamp(0.0, f64::from(state.overlay_height.saturating_sub(1)));
    state.visuals.pointer.pointer_angle =
        point_angle(state.menu_center_x, state.menu_center_y, x, y);
}

fn sync_menu_center_from_window(state: &mut AppState, window: &ApplicationWindow) -> bool {
    let Some(gdk_window) = window.window() else {
        return false;
    };
    let Some(display) = gdk::Display::default() else {
        return false;
    };
    let Some(seat) = display.default_seat() else {
        return false;
    };
    let Some(pointer) = seat.pointer() else {
        return false;
    };

    let (_, x, y, _) = gdk_window.device_position_double(&pointer);
    sample_menu_center(state, x, y);
    if state.center_needs_sync {
        state.center_needs_sync = false;
    }
    true
}

fn handle_pointer_move(state: &mut AppState, x: f64, y: f64) {
    if state.center_needs_sync {
        sync_menu_center(state, x, y);
    }
    let previous_hover = state.visuals.pointer.hovered;
    let cx = state.menu_center_x;
    let cy = state.menu_center_y;
    let child_count = node_at_path(&state.config.root, &state.path).children.len();
    visuals_update_pointer(&mut state.visuals, &state.theme, child_count, cx, cy, x, y);
    if state.visuals.pointer.hovered != previous_hover {
        state.hover_since = state.visuals.pointer.hovered.map(|_| Instant::now());
    }
}

fn current_menu(state: &AppState) -> &MenuNode {
    node_at_path(&state.config.root, &state.path)
}

fn current_children(state: &AppState) -> &[MenuNode] {
    &current_menu(state).children
}

fn sync_animation_state(state: &mut AppState) {
    let count = current_children(state).len();
    visuals_sync_animation_state(&mut state.visuals, count);
}

fn start_menu_transition(state: &mut AppState, angle: f64) {
    state.visuals.open_progress = 0.0;
    state.visuals.nav_progress = 0.0;
    state.visuals.nav_angle = angle;
    state.visuals.hover_progress.clear();
    state.visuals.submenu_progress = 0.0;
    state.visuals.flash_progress = 0.0;
    state.visuals.flash_index = None;
    state.hover_since = None;
    sync_animation_state(state);
}

fn enter_child_menu(state: &mut AppState, idx: usize, x: f64, y: f64) {
    let child_angle = item_angle(idx, current_children(state).len().max(1));
    state.path.push(idx);
    sync_menu_center(state, x, y);
    start_menu_transition(state, child_angle);
    state.visuals.pointer.hovered = None;
    state.hover_since = None;
}

fn tick_animations(state: &mut AppState) -> bool {
    let child_count = current_children(state).len();
    let changed = visuals_tick_animations(&mut state.visuals, child_count);

    if state.last_hovered != state.visuals.pointer.hovered {
        if state.visuals.pointer.hovered.is_some() {
            trigger_haptic_event("slice_change");
        }
        state.last_hovered = state.visuals.pointer.hovered;
    }

    changed
}

fn option_hit_test(state: &AppState, x: f64, y: f64) -> Option<usize> {
    let (cx, cy) = menu_center(state);
    let count = current_children(state).len();
    visuals_option_hit_test(&state.theme, count, cx, cy, x, y)
}

fn gesture_target_index(state: &AppState, x: f64, y: f64) -> Option<usize> {
    let count = current_children(state).len();
    if count == 0 {
        return None;
    }

    let (cx, cy) = menu_center(state);
    let angle = point_angle(cx, cy, x, y);
    (0..count).find(|&idx| {
        angle_is_in_wedge(
            angle,
            wedge_start_angle(idx, count),
            wedge_end_angle(idx, count),
        )
    })
}

fn point_in_center(state: &AppState, x: f64, y: f64) -> bool {
    let (cx, cy) = menu_center(state);
    visuals_point_in_center(&state.theme, cx, cy, x, y)
}

fn point_in_menu(state: &AppState, x: f64, y: f64) -> bool {
    point_in_center(state, x, y) || option_hit_test(state, x, y).is_some()
}

fn maybe_marking_selection(state: &mut AppState, x: f64, y: f64) -> Option<usize> {
    if !state.config.interaction.enable_marking_mode {
        return None;
    }

    let idx = gesture_target_index(state, x, y)?;
    let now = Instant::now();
    let (cx, cy) = menu_center(state);
    let dx = x - cx;
    let dy = y - cy;
    let distance = (dx * dx + dy * dy).sqrt();

    if distance < state.config.interaction.gesture_min_stroke_length {
        state.last_pointer_sample = Some((x, y, now));
        return None;
    }

    let count = current_children(state).len();
    if count == 0 {
        return None;
    }

    let target_angle = item_angle(idx, count);
    let pointer_angle = point_angle(cx, cy, x, y);
    let angular_error = angle_diff(pointer_angle, target_angle);
    if angular_error > state.config.interaction.gesture_min_stroke_angle {
        state.last_pointer_sample = Some((x, y, now));
        return None;
    }

    let mut stationary_for_timeout = false;
    if let Some((last_x, last_y, _)) = state.last_pointer_sample {
        let move_dx = x - last_x;
        let move_dy = y - last_y;
        let move_distance = (move_dx * move_dx + move_dy * move_dy).sqrt();
        if move_distance <= state.config.interaction.gesture_jitter_threshold {
            if let Some(hover_since) = state.hover_since {
                stationary_for_timeout = hover_since.elapsed()
                    >= Duration::from_millis(state.config.interaction.gesture_pause_timeout_ms);
            }
        } else {
            state.hover_since = Some(now);
        }
    }
    state.last_pointer_sample = Some((x, y, now));

    let turbo_distance = state.config.interaction.gesture_min_stroke_length * 1.35;
    if state.config.interaction.enable_turbo_mode && distance >= turbo_distance {
        return Some(idx);
    }

    if stationary_for_timeout {
        return Some(idx);
    }

    None
}

fn handle_leaf_selection(
    window: &ApplicationWindow,
    state: &mut AppState,
    item: &MenuNode,
    selected_idx: Option<usize>,
) {
    let Some(action) = item.action.as_ref() else {
        trigger_haptic_event("invalid");
        return;
    };

    let resolved = resolve_typed_action(action);
    if matches!(resolved, ResolvedAction::Close) {
        trigger_haptic_event("confirm");
        window.close();
        return;
    }

    if let ResolvedAction::Redirect { menu } = &resolved {
        if let Some(path) = find_menu_path_by_label(&state.config.root, menu) {
            let count = current_children(state).len().max(1);
            let transition_angle = selected_idx
                .filter(|&idx| idx < count)
                .map(|idx| item_angle(idx, count))
                .or_else(|| {
                    state
                        .visuals
                        .pointer
                        .hovered
                        .filter(|&idx| idx < count)
                        .map(|idx| item_angle(idx, count))
                })
                .unwrap_or(state.visuals.pointer.pointer_angle);
            state.path = path;
            start_menu_transition(state, transition_angle);
            trigger_haptic_event("confirm");
            return;
        }
        trigger_haptic_event("invalid");
        return;
    }

    let context = ActionContext {
        label: item.label.clone(),
        pointer_x: state.menu_center_x.round() as i32,
        pointer_y: state.menu_center_y.round() as i32,
    };

    if let Some(idx) = state.visuals.pointer.hovered {
        state.visuals.flash_index = Some(idx);
        state.visuals.flash_progress = 1.0;
    }
    trigger_haptic_event("confirm");
    execute_action(window, resolved, context);
}

fn execute_action(window: &ApplicationWindow, action: ResolvedAction, context: ActionContext) {
    let delayed = is_delayed_action(&action);
    window.close();

    if delayed {
        gtk::glib::timeout_add_local(Duration::from_millis(120), move || {
            run_action(action.clone(), context.clone());
            ControlFlow::Break
        });
        return;
    }

    run_action(action, context);
}

fn trigger_haptic_event(event: &str) {
    // Send haptic events exclusively to the local mx_action_ring D-Bus backend.
    let event = event.to_string();
    std::thread::spawn(move || {
        let _ = trigger_haptic_via_dbus_client(&event);
    });
}

fn trigger_haptic_via_dbus_client(event: &str) -> bool {
    let connection = match zbus::blocking::Connection::session() {
        Ok(connection) => connection,
        Err(_) => return false,
    };

    connection
        .call_method(
            Some("org.kde.juhradialmx"),
            "/org/kde/juhradialmx/Daemon",
            Some("org.kde.juhradialmx.Daemon"),
            "TriggerHaptic",
            &(event),
        )
        .is_ok()
}
