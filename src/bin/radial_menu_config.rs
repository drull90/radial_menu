use gdk::prelude::*;
use gtk::cairo::{Context, Operator};
use gtk::glib::ControlFlow;
use gtk::prelude::*;
use gtk::{
    Application, ApplicationWindow, Box as GtkBox, Button, CellRendererText, CheckButton,
    ColorButton, ComboBoxText, Dialog, DrawingArea, Entry, Grid, IconTheme, Image, Label, ListBox,
    ListBoxRow, Orientation, Paned, ResponseType, ScrolledWindow, SelectionMode, SpinButton,
    TreePath, TreeStore, TreeView, TreeViewColumn,
};
use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;
use std::time::Duration;

use radial_menu::radial_config::{
    AppConfig, InteractionConfig, MacroStep, MenuNode, Theme, ThemeConfig, TypedAction,
    config_path, load_or_create_config, node_at_path, node_at_path_mut, resolve_theme, save_config,
};
use radial_menu::radial_visuals::{
    VisualState, clear_hover as visuals_clear_hover, draw_menu as visuals_draw_menu,
    option_hit_test as visuals_option_hit_test, point_in_center as visuals_point_in_center,
    reset_open_animation as visuals_reset_open_animation, set_color,
    sync_animation_state as visuals_sync_animation_state,
    tick_animations as visuals_tick_animations, update_pointer as visuals_update_pointer,
};

const TREE_COL_LABEL: i32 = 0;
const PREVIEW_MIN_CANVAS_SIZE: i32 = 360;
const PREVIEW_MAX_CANVAS_SIZE: i32 = 900;
const PREVIEW_WINDOW_SCALE: f64 = 0.62;

struct EditorState {
    config: AppConfig,
    selected_path: Vec<usize>,
}

#[derive(Default)]
struct PreviewAnimState {
    visuals: VisualState,
    last_path: Vec<usize>,
}

struct NodeEditorWidgets {
    label: Entry,
    icon: Entry,
    icon_preview: Image,
    show_text_label: CheckButton,
    action_type: ComboBoxText,
    action_value: Entry,
    detached: CheckButton,
    isolated: CheckButton,
    delayed: CheckButton,
}

fn main() {
    let app = Application::builder()
        .application_id("com.drull90.RadialMenuConfig")
        .build();

    app.connect_activate(build_ui);
    app.run();
}

fn build_ui(app: &Application) {
    let state = Rc::new(RefCell::new(EditorState {
        config: load_or_create_config(),
        selected_path: Vec::new(),
    }));
    let syncing_ui = Rc::new(Cell::new(false));
    let preview_anim = Rc::new(RefCell::new(PreviewAnimState::default()));

    let window = ApplicationWindow::builder()
        .application(app)
        .title("radial-menu-config")
        .default_width(1400)
        .default_height(900)
        .build();

    let root = Paned::new(Orientation::Horizontal);

    let preview_box = GtkBox::new(Orientation::Vertical, 8);
    let preview_title = Label::new(Some("Previsualizacion"));
    preview_title.set_xalign(0.0);
    preview_box.pack_start(&preview_title, false, false, 0);

    let preview = DrawingArea::new();
    preview.add_events(
        gdk::EventMask::POINTER_MOTION_MASK
            | gdk::EventMask::ENTER_NOTIFY_MASK
            | gdk::EventMask::LEAVE_NOTIFY_MASK
            | gdk::EventMask::BUTTON_PRESS_MASK,
    );
    let initial_preview_size =
        preview_canvas_size_from_window(state.borrow().config.theme.window_size);
    preview.set_size_request(initial_preview_size, initial_preview_size);
    preview.set_hexpand(false);
    preview.set_vexpand(false);
    preview.connect_draw({
        let state = Rc::clone(&state);
        let preview_anim = Rc::clone(&preview_anim);
        move |widget, cr| {
            let width = widget.allocated_width().max(1) as f64;
            let height = widget.allocated_height().max(1) as f64;
            let state = state.borrow();
            let mut preview_anim = preview_anim.borrow_mut();
            draw_preview(
                cr,
                &state.config,
                &state.selected_path,
                &mut preview_anim,
                width,
                height,
            );
            gtk::glib::Propagation::Proceed
        }
    });

    preview.connect_motion_notify_event({
        let state = Rc::clone(&state);
        let preview_anim = Rc::clone(&preview_anim);
        let preview = preview.clone();
        move |widget, event| {
            let (x, y) = event.position();
            let width = widget.allocated_width().max(1) as f64;
            let height = widget.allocated_height().max(1) as f64;
            let cx = width / 2.0;
            let cy = height / 2.0;

            let state_ref = state.borrow();
            let theme = resolve_theme(&state_ref.config.theme);
            let preview_node =
                node_at_path(&state_ref.config.root, &state_ref.selected_path);
            let child_count = preview_node.children.len();

            let mut anim = preview_anim.borrow_mut();
            preview_sync_animation_state(&mut anim, child_count);
            visuals_update_pointer(&mut anim.visuals, &theme, child_count, cx, cy, x, y);
            preview.queue_draw();
            gtk::glib::Propagation::Proceed
        }
    });

    preview.connect_enter_notify_event({
        let preview = preview.clone();
        move |_, _| {
            preview.queue_draw();
            gtk::glib::Propagation::Proceed
        }
    });

    preview.connect_leave_notify_event({
        let preview_anim = Rc::clone(&preview_anim);
        let preview = preview.clone();
        move |_, _| {
            visuals_clear_hover(&mut preview_anim.borrow_mut().visuals);
            preview.queue_draw();
            gtk::glib::Propagation::Proceed
        }
    });
    preview_box.pack_start(&preview, false, false, 0);

    let preview_help = Label::new(Some(
        "Tip: click en un nodo para navegar, click centro para volver.",
    ));
    preview_help.set_xalign(0.0);
    preview_box.pack_start(&preview_help, false, false, 0);

    let preview_nav = GtkBox::new(Orientation::Horizontal, 6);
    let preview_back_btn = Button::with_label("Subir nivel");
    let preview_root_btn = Button::with_label("Ir a raiz");
    preview_nav.pack_start(&preview_back_btn, false, false, 0);
    preview_nav.pack_start(&preview_root_btn, false, false, 0);
    preview_box.pack_start(&preview_nav, false, false, 0);

    let right_scroll = ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    right_scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
    let controls = GtkBox::new(Orientation::Vertical, 10);
    controls.set_margin_top(10);
    controls.set_margin_bottom(10);
    controls.set_margin_start(10);
    controls.set_margin_end(10);

    let header = GtkBox::new(Orientation::Vertical, 4);
    let title = Label::new(Some("Editor de configuracion"));
    title.set_xalign(0.0);
    let config_path_label = Label::new(Some(&format!("Archivo: {}", config_path().display())));
    config_path_label.set_xalign(0.0);
    let status_label = Label::new(Some("Listo"));
    status_label.set_xalign(0.0);
    header.pack_start(&title, false, false, 0);
    header.pack_start(&config_path_label, false, false, 0);
    header.pack_start(&status_label, false, false, 0);

    let save_button = Button::with_label("Guardar JSON");
    save_button.connect_clicked({
        let state = Rc::clone(&state);
        let status_label = status_label.clone();
        move |_| {
            let config = state.borrow().config.clone();
            match save_config(&config) {
                Ok(path) => status_label.set_text(&format!("Guardado en {}", path.display())),
                Err(error) => status_label.set_text(&format!("Error al guardar: {}", error)),
            }
        }
    });
    header.pack_start(&save_button, false, false, 0);
    controls.pack_start(&header, false, false, 0);

    let tree_title = Label::new(Some("Estructura del menu"));
    tree_title.set_xalign(0.0);
    controls.pack_start(&tree_title, false, false, 0);

    let tree_store = TreeStore::new(&[String::static_type()]);
    let tree = TreeView::with_model(&tree_store);
    tree.set_headers_visible(false);
    tree.selection().set_mode(SelectionMode::Single);
    let col = TreeViewColumn::new();
    let cell = CellRendererText::new();
    gtk::prelude::TreeViewColumnExt::pack_start(&col, &cell, true);
    gtk::prelude::TreeViewColumnExt::add_attribute(&col, &cell, "text", TREE_COL_LABEL);
    tree.append_column(&col);

    rebuild_tree_store(&tree_store, &state.borrow().config);
    select_menu_path_in_tree(&tree, &[]);

    let tree_scroll = ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    tree_scroll.set_min_content_height(220);
    tree_scroll.add(&tree);
    controls.pack_start(&tree_scroll, false, false, 0);

    let tree_buttons = GtkBox::new(Orientation::Horizontal, 6);
    let add_child_btn = Button::with_label("Anadir hijo");
    let add_sibling_btn = Button::with_label("Anadir hermano");
    let remove_btn = Button::with_label("Eliminar nodo");
    tree_buttons.pack_start(&add_child_btn, false, false, 0);
    tree_buttons.pack_start(&add_sibling_btn, false, false, 0);
    tree_buttons.pack_start(&remove_btn, false, false, 0);
    controls.pack_start(&tree_buttons, false, false, 0);

    let node_title = Label::new(Some("Nodo seleccionado"));
    node_title.set_xalign(0.0);
    controls.pack_start(&node_title, false, false, 0);

    let node_grid = Grid::new();
    node_grid.set_row_spacing(6);
    node_grid.set_column_spacing(6);

    let node_label_entry = Entry::new();
    let node_icon_entry = Entry::new();
    let pick_icon_button = Button::with_label("Buscar icono");
    let icon_row = GtkBox::new(Orientation::Horizontal, 6);
    icon_row.pack_start(&node_icon_entry, true, true, 0);
    icon_row.pack_start(&pick_icon_button, false, false, 0);

    let icon_preview = Image::new();
    icon_preview.set_pixel_size(48);
    let show_text_label = CheckButton::with_label("show_text_label");

    let action_type = ComboBoxText::new();
    for kind in [
        "none", "close", "command", "uri", "file", "hotkey", "redirect", "macro",
    ] {
        action_type.append(Some(kind), kind);
    }
    action_type.set_active_id(Some("none"));

    let action_value = Entry::new();
    action_value.set_placeholder_text(Some("valor de accion"));

    let detached = CheckButton::with_label("detached");
    let isolated = CheckButton::with_label("isolated");
    let delayed = CheckButton::with_label("delayed");

    attach_labeled(&node_grid, 0, "Label", &node_label_entry);
    attach_labeled(&node_grid, 1, "Icon", &icon_row);
    attach_labeled(&node_grid, 2, "Tipo accion", &action_type);
    attach_labeled(&node_grid, 3, "Valor accion", &action_value);
    attach_labeled(&node_grid, 4, "Icono preview", &icon_preview);
    node_grid.attach(&show_text_label, 1, 5, 1, 1);
    node_grid.attach(&detached, 1, 6, 1, 1);
    node_grid.attach(&isolated, 1, 7, 1, 1);
    node_grid.attach(&delayed, 1, 8, 1, 1);

    let macro_hint = Label::new(Some(
        "Macro: valor accion en JSON, ej: [{\"key\":\"ctrl\",\"down\":true,\"delay_ms\":10}]",
    ));
    macro_hint.set_xalign(0.0);

    controls.pack_start(&node_grid, false, false, 0);
    controls.pack_start(&macro_hint, false, false, 0);

    let interaction_title = Label::new(Some("Interaccion"));
    interaction_title.set_xalign(0.0);
    controls.pack_start(&interaction_title, false, false, 0);

    let interaction_grid = Grid::new();
    interaction_grid.set_row_spacing(6);
    interaction_grid.set_column_spacing(6);

    let marking_mode = CheckButton::with_label("enable_marking_mode");
    let turbo_mode = CheckButton::with_label("enable_turbo_mode");
    let stroke_length = SpinButton::with_range(0.0, 4000.0, 1.0);
    let stroke_angle = SpinButton::with_range(0.0, 360.0, 1.0);
    let jitter = SpinButton::with_range(0.0, 200.0, 1.0);
    let pause_ms = SpinButton::with_range(0.0, 5000.0, 10.0);

    interaction_grid.attach(&marking_mode, 0, 0, 2, 1);
    interaction_grid.attach(&turbo_mode, 0, 1, 2, 1);
    attach_labeled(
        &interaction_grid,
        2,
        "gesture_min_stroke_length",
        &stroke_length,
    );
    attach_labeled(
        &interaction_grid,
        3,
        "gesture_min_stroke_angle",
        &stroke_angle,
    );
    attach_labeled(&interaction_grid, 4, "gesture_jitter_threshold", &jitter);
    attach_labeled(&interaction_grid, 5, "gesture_pause_timeout_ms", &pause_ms);
    controls.pack_start(&interaction_grid, false, false, 0);

    let theme_title = Label::new(Some("Tema"));
    theme_title.set_xalign(0.0);
    controls.pack_start(&theme_title, false, false, 0);

    let theme_grid = Grid::new();
    theme_grid.set_row_spacing(6);
    theme_grid.set_column_spacing(6);

    let window_size = SpinButton::with_range(200.0, 2000.0, 1.0);
    let center_radius = SpinButton::with_range(0.0, 600.0, 1.0);
    let child_radius = SpinButton::with_range(0.0, 600.0, 1.0);
    let child_distance = SpinButton::with_range(0.0, 1000.0, 1.0);
    let wedge_inner = SpinButton::with_range(0.0, 1200.0, 1.0);
    let wedge_outer = SpinButton::with_range(0.0, 1400.0, 1.0);
    let separator_outer = SpinButton::with_range(0.0, 1600.0, 1.0);
    let icon_size = SpinButton::with_range(8.0, 200.0, 1.0);
    let center_icon_size = SpinButton::with_range(8.0, 200.0, 1.0);
    let label_size = SpinButton::with_range(6.0, 72.0, 0.5);

    let background_color = Entry::new();
    background_color.set_placeholder_text(Some("#RRGGBB o #RRGGBBAA"));
    let background_picker = ColorButton::new();
    background_picker.set_use_alpha(true);

    let border_color = Entry::new();
    border_color.set_placeholder_text(Some("#RRGGBB o #RRGGBBAA"));
    let border_picker = ColorButton::new();
    border_picker.set_use_alpha(true);

    let text_color = Entry::new();
    text_color.set_placeholder_text(Some("#RRGGBB o #RRGGBBAA"));
    let text_picker = ColorButton::new();
    text_picker.set_use_alpha(true);

    let action_color = Entry::new();
    action_color.set_placeholder_text(Some("#RRGGBB o #RRGGBBAA"));
    let action_picker = ColorButton::new();
    action_picker.set_use_alpha(true);

    let hover_color = Entry::new();
    hover_color.set_placeholder_text(Some("#RRGGBB o #RRGGBBAA"));
    let hover_picker = ColorButton::new();
    hover_picker.set_use_alpha(true);

    let wedge_highlight = Entry::new();
    wedge_highlight.set_placeholder_text(Some("#RRGGBB o #RRGGBBAA"));
    let wedge_highlight_picker = ColorButton::new();
    wedge_highlight_picker.set_use_alpha(true);

    let shadow_color = Entry::new();
    shadow_color.set_placeholder_text(Some("#RRGGBB o #RRGGBBAA"));
    let shadow_picker = ColorButton::new();
    shadow_picker.set_use_alpha(true);

    let background_color_row = color_field_widget(&background_color, &background_picker);
    let border_color_row = color_field_widget(&border_color, &border_picker);
    let text_color_row = color_field_widget(&text_color, &text_picker);
    let action_color_row = color_field_widget(&action_color, &action_picker);
    let hover_color_row = color_field_widget(&hover_color, &hover_picker);
    let wedge_highlight_row = color_field_widget(&wedge_highlight, &wedge_highlight_picker);
    let shadow_color_row = color_field_widget(&shadow_color, &shadow_picker);

    for (row, (name, widget)) in [
        ("window_size", window_size.upcast_ref::<gtk::Widget>()),
        ("center_radius", center_radius.upcast_ref::<gtk::Widget>()),
        ("child_radius", child_radius.upcast_ref::<gtk::Widget>()),
        ("child_distance", child_distance.upcast_ref::<gtk::Widget>()),
        (
            "wedge_inner_radius",
            wedge_inner.upcast_ref::<gtk::Widget>(),
        ),
        (
            "wedge_outer_radius",
            wedge_outer.upcast_ref::<gtk::Widget>(),
        ),
        (
            "separator_outer_radius",
            separator_outer.upcast_ref::<gtk::Widget>(),
        ),
        ("icon_size", icon_size.upcast_ref::<gtk::Widget>()),
        (
            "center_icon_size",
            center_icon_size.upcast_ref::<gtk::Widget>(),
        ),
        ("label_size", label_size.upcast_ref::<gtk::Widget>()),
        (
            "background_color",
            background_color_row.upcast_ref::<gtk::Widget>(),
        ),
        ("border_color", border_color_row.upcast_ref::<gtk::Widget>()),
        ("text_color", text_color_row.upcast_ref::<gtk::Widget>()),
        ("action_color", action_color_row.upcast_ref::<gtk::Widget>()),
        ("hover_color", hover_color_row.upcast_ref::<gtk::Widget>()),
        (
            "wedge_highlight",
            wedge_highlight_row.upcast_ref::<gtk::Widget>(),
        ),
        ("shadow_color", shadow_color_row.upcast_ref::<gtk::Widget>()),
    ]
    .into_iter()
    .enumerate()
    {
        let row = row as i32;
        let label = Label::new(Some(name));
        label.set_xalign(0.0);
        theme_grid.attach(&label, 0, row, 1, 1);
        theme_grid.attach(widget, 1, row, 1, 1);
    }

    controls.pack_start(&theme_grid, false, false, 0);

    right_scroll.add(&controls);

    root.pack1(&preview_box, false, false);
    root.pack2(&right_scroll, true, false);
    root.set_position(initial_preview_size + 48);
    window.add(&root);

    let widgets = Rc::new(NodeEditorWidgets {
        label: node_label_entry,
        icon: node_icon_entry,
        icon_preview,
        show_text_label,
        action_type,
        action_value,
        detached,
        isolated,
        delayed,
    });

    tree.selection().connect_changed({
        let state = Rc::clone(&state);
        let widgets = Rc::clone(&widgets);
        let syncing_ui = Rc::clone(&syncing_ui);
        let preview_anim = Rc::clone(&preview_anim);
        let preview = preview.clone();
        move |selection| {
            if let Some((model, iter)) = selection.selected()
                && let Some(tree_path) = model.path(&iter)
            {
                let indexes = tree_path.indices();
                if indexes.first() == Some(&0) {
                    let selected: Vec<usize> = indexes
                        .iter()
                        .skip(1)
                        .filter_map(|v| usize::try_from(*v).ok())
                        .collect();
                    state.borrow_mut().selected_path = selected;
                    visuals_clear_hover(&mut preview_anim.borrow_mut().visuals);
                    sync_node_editor_from_state(&state, &widgets, &syncing_ui);
                    preview.queue_draw();
                }
            }
        }
    });

    preview.connect_button_press_event({
        let state = Rc::clone(&state);
        let tree_store = tree_store.clone();
        let tree = tree.clone();
        let widgets = Rc::clone(&widgets);
        let syncing_ui = Rc::clone(&syncing_ui);
        let preview_anim = Rc::clone(&preview_anim);
        let preview = preview.clone();
        move |widget, event| {
            if event.button() != 1 {
                return gtk::glib::Propagation::Proceed;
            }

            let (x, y) = event.position();
            let width = widget.allocated_width().max(1) as f64;
            let height = widget.allocated_height().max(1) as f64;
            let cx = width / 2.0;
            let cy = height / 2.0;

            let mut changed = false;
            {
                let mut state = state.borrow_mut();
                let theme = resolve_theme(&state.config.theme);
                let preview_node = node_at_path(&state.config.root, &state.selected_path);
                let child_count = preview_node.children.len();

                if visuals_point_in_center(&theme, cx, cy, x, y) {
                    if !state.selected_path.is_empty() {
                        state.selected_path.pop();
                        changed = true;
                    }
                } else if let Some(idx) = visuals_option_hit_test(&theme, child_count, cx, cy, x, y)
                {
                    let mut next_path = state.selected_path.clone();
                    next_path.push(idx);
                    if idx < child_count {
                        state.selected_path = next_path;
                        changed = true;
                    }
                }
            }

            if changed {
                let (config_snapshot, selected_snapshot) = state_tree_snapshot(&state);
                refresh_menu_tree(&tree_store, &tree, &config_snapshot, &selected_snapshot);
                sync_node_editor_from_state(&state, &widgets, &syncing_ui);
                {
                    let mut anim = preview_anim.borrow_mut();
                    preview_restart(&mut anim);
                }
                preview.queue_draw();
                return gtk::glib::Propagation::Stop;
            }

            gtk::glib::Propagation::Proceed
        }
    });

    pick_icon_button.connect_clicked({
        let window = window.clone();
        let icon_entry = widgets.icon.clone();
        move |_| {
            let current = icon_entry.text().to_string();
            if let Some(chosen) = pick_icon_name_dialog(&window, &current) {
                icon_entry.set_text(&chosen);
            }
        }
    });

    preview_back_btn.connect_clicked({
        let state = Rc::clone(&state);
        let tree_store = tree_store.clone();
        let tree = tree.clone();
        let widgets = Rc::clone(&widgets);
        let syncing_ui = Rc::clone(&syncing_ui);
        let preview_anim = Rc::clone(&preview_anim);
        let preview = preview.clone();
        move |_| {
            let changed = {
                let mut state = state.borrow_mut();
                if state.selected_path.is_empty() {
                    false
                } else {
                    state.selected_path.pop();
                    true
                }
            };
            if changed {
                let (config_snapshot, selected_snapshot) = state_tree_snapshot(&state);
                refresh_menu_tree(&tree_store, &tree, &config_snapshot, &selected_snapshot);
                sync_node_editor_from_state(&state, &widgets, &syncing_ui);
                {
                    let mut anim = preview_anim.borrow_mut();
                    preview_restart(&mut anim);
                }
                preview.queue_draw();
            }
        }
    });

    preview_root_btn.connect_clicked({
        let state = Rc::clone(&state);
        let tree_store = tree_store.clone();
        let tree = tree.clone();
        let widgets = Rc::clone(&widgets);
        let syncing_ui = Rc::clone(&syncing_ui);
        let preview_anim = Rc::clone(&preview_anim);
        let preview = preview.clone();
        move |_| {
            let changed = {
                let mut state = state.borrow_mut();
                if state.selected_path.is_empty() {
                    false
                } else {
                    state.selected_path.clear();
                    true
                }
            };
            if changed {
                let (config_snapshot, selected_snapshot) = state_tree_snapshot(&state);
                refresh_menu_tree(&tree_store, &tree, &config_snapshot, &selected_snapshot);
                sync_node_editor_from_state(&state, &widgets, &syncing_ui);
                {
                    let mut anim = preview_anim.borrow_mut();
                    preview_restart(&mut anim);
                }
                preview.queue_draw();
            }
        }
    });

    add_child_btn.connect_clicked({
        let state = Rc::clone(&state);
        let tree_store = tree_store.clone();
        let tree = tree.clone();
        let preview = preview.clone();
        let widgets = Rc::clone(&widgets);
        let syncing_ui = Rc::clone(&syncing_ui);
        move |_| {
            {
                let mut state = state.borrow_mut();
                let selected = state.selected_path.clone();
                if let Some(node) = node_at_path_mut(&mut state.config.root, &selected) {
                    node.children.push(default_new_node());
                    let new_index = node.children.len().saturating_sub(1);
                    state.selected_path.push(new_index);
                }
            }
            let (config_snapshot, selected_snapshot) = state_tree_snapshot(&state);
            refresh_menu_tree(&tree_store, &tree, &config_snapshot, &selected_snapshot);
            sync_node_editor_from_state(&state, &widgets, &syncing_ui);
            preview.queue_draw();
        }
    });

    add_sibling_btn.connect_clicked({
        let state = Rc::clone(&state);
        let tree_store = tree_store.clone();
        let tree = tree.clone();
        let preview = preview.clone();
        let widgets = Rc::clone(&widgets);
        let syncing_ui = Rc::clone(&syncing_ui);
        move |_| {
            {
                let mut state = state.borrow_mut();
                if state.selected_path.is_empty() {
                    if let Some(root) = node_at_path_mut(&mut state.config.root, &[]) {
                        root.children.push(default_new_node());
                        state.selected_path = vec![root.children.len().saturating_sub(1)];
                    }
                } else {
                    let mut parent_path = state.selected_path.clone();
                    let sibling_index = parent_path.pop().unwrap_or(0);
                    if let Some(parent) = node_at_path_mut(&mut state.config.root, &parent_path) {
                        let insert_at = sibling_index.saturating_add(1).min(parent.children.len());
                        parent.children.insert(insert_at, default_new_node());
                        state.selected_path = parent_path;
                        state.selected_path.push(insert_at);
                    }
                }
            }
            let (config_snapshot, selected_snapshot) = state_tree_snapshot(&state);
            refresh_menu_tree(&tree_store, &tree, &config_snapshot, &selected_snapshot);
            sync_node_editor_from_state(&state, &widgets, &syncing_ui);
            preview.queue_draw();
        }
    });

    remove_btn.connect_clicked({
        let state = Rc::clone(&state);
        let tree_store = tree_store.clone();
        let tree = tree.clone();
        let preview = preview.clone();
        let widgets = Rc::clone(&widgets);
        let syncing_ui = Rc::clone(&syncing_ui);
        move |_| {
            {
                let mut state = state.borrow_mut();
                if !state.selected_path.is_empty() {
                    let mut parent_path = state.selected_path.clone();
                    let idx = parent_path.pop().unwrap_or(0);
                    if let Some(parent) = node_at_path_mut(&mut state.config.root, &parent_path)
                        && idx < parent.children.len()
                    {
                        parent.children.remove(idx);
                        state.selected_path = parent_path;
                    }
                }
            }
            let (config_snapshot, selected_snapshot) = state_tree_snapshot(&state);
            refresh_menu_tree(&tree_store, &tree, &config_snapshot, &selected_snapshot);
            sync_node_editor_from_state(&state, &widgets, &syncing_ui);
            preview.queue_draw();
        }
    });

    connect_node_editor_handlers(
        &state,
        &widgets,
        &syncing_ui,
        &tree_store,
        &tree,
        &preview,
        &status_label,
    );

    connect_interaction_handlers(
        &state,
        &syncing_ui,
        InteractionWidgets {
            marking_mode: &marking_mode,
            turbo_mode: &turbo_mode,
            stroke_length: &stroke_length,
            stroke_angle: &stroke_angle,
            jitter: &jitter,
            pause_ms: &pause_ms,
        },
        &preview,
    );

    connect_theme_handlers(
        &state,
        &syncing_ui,
        ThemeWidgets {
            window_size: &window_size,
            center_radius: &center_radius,
            child_radius: &child_radius,
            child_distance: &child_distance,
            wedge_inner: &wedge_inner,
            wedge_outer: &wedge_outer,
            separator_outer: &separator_outer,
            icon_size: &icon_size,
            center_icon_size: &center_icon_size,
            label_size: &label_size,
            background_color: &background_color,
            background_picker: &background_picker,
            border_color: &border_color,
            border_picker: &border_picker,
            text_color: &text_color,
            text_picker: &text_picker,
            action_color: &action_color,
            action_picker: &action_picker,
            hover_color: &hover_color,
            hover_picker: &hover_picker,
            wedge_highlight: &wedge_highlight,
            wedge_highlight_picker: &wedge_highlight_picker,
            shadow_color: &shadow_color,
            shadow_picker: &shadow_picker,
        },
        &preview,
        &root,
    );

    apply_preview_canvas_size(&preview, state.borrow().config.theme.window_size);

    sync_node_editor_from_state(&state, &widgets, &syncing_ui);
    sync_interaction_from_state(
        &state,
        &syncing_ui,
        InteractionWidgets {
            marking_mode: &marking_mode,
            turbo_mode: &turbo_mode,
            stroke_length: &stroke_length,
            stroke_angle: &stroke_angle,
            jitter: &jitter,
            pause_ms: &pause_ms,
        },
    );
    sync_theme_from_state(
        &state,
        &syncing_ui,
        ThemeWidgets {
            window_size: &window_size,
            center_radius: &center_radius,
            child_radius: &child_radius,
            child_distance: &child_distance,
            wedge_inner: &wedge_inner,
            wedge_outer: &wedge_outer,
            separator_outer: &separator_outer,
            icon_size: &icon_size,
            center_icon_size: &center_icon_size,
            label_size: &label_size,
            background_color: &background_color,
            background_picker: &background_picker,
            border_color: &border_color,
            border_picker: &border_picker,
            text_color: &text_color,
            text_picker: &text_picker,
            action_color: &action_color,
            action_picker: &action_picker,
            hover_color: &hover_color,
            hover_picker: &hover_picker,
            wedge_highlight: &wedge_highlight,
            wedge_highlight_picker: &wedge_highlight_picker,
            shadow_color: &shadow_color,
            shadow_picker: &shadow_picker,
        },
    );

    {
        let state = Rc::clone(&state);
        let preview_anim = Rc::clone(&preview_anim);
        let preview = preview.clone();
        gtk::glib::timeout_add_local(Duration::from_millis(16), move || {
            let child_count = {
                let state = state.borrow();
                let node = node_at_path(&state.config.root, &state.selected_path);
                node.children.len()
            };

            let changed = {
                let mut anim = preview_anim.borrow_mut();
                preview_sync_animation_state(&mut anim, child_count);
                preview_tick_animations(&mut anim)
            };

            if changed {
                preview.queue_draw();
            }

            ControlFlow::Continue
        });
    }

    window.show_all();
}

fn attach_labeled<W: IsA<gtk::Widget>>(grid: &Grid, row: i32, label: &str, widget: &W) {
    let l = Label::new(Some(label));
    l.set_xalign(0.0);
    grid.attach(&l, 0, row, 1, 1);
    grid.attach(widget, 1, row, 1, 1);
}

fn rebuild_tree_store(store: &TreeStore, config: &AppConfig) {
    store.clear();
    let root_iter = store.append(None);
    store.set(&root_iter, &[(TREE_COL_LABEL as u32, &config.root.label)]);
    append_children(store, Some(&root_iter), &config.root);
}

fn append_children(store: &TreeStore, parent: Option<&gtk::TreeIter>, node: &MenuNode) {
    for child in &node.children {
        let iter = store.append(parent);
        store.set(&iter, &[(TREE_COL_LABEL as u32, &child.label)]);
        append_children(store, Some(&iter), child);
    }
}

fn refresh_menu_tree(store: &TreeStore, tree: &TreeView, config: &AppConfig, selected: &[usize]) {
    rebuild_tree_store(store, config);
    select_menu_path_in_tree(tree, selected);
}

fn select_menu_path_in_tree(tree: &TreeView, selected: &[usize]) {
    let mut idx: Vec<i32> = vec![0];
    idx.extend(selected.iter().filter_map(|v| i32::try_from(*v).ok()));
    let path = TreePath::from_indicesv(&idx);
    tree.expand_all();
    tree.selection().select_path(&path);
    tree.scroll_to_cell(Some(&path), None::<&TreeViewColumn>, false, 0.0, 0.0);
}

fn default_new_node() -> MenuNode {
    MenuNode {
        label: "Nuevo".to_string(),
        icon: "applications-system-symbolic".to_string(),
        show_text_label: true,
        action: None,
        children: Vec::new(),
    }
}

fn state_tree_snapshot(state: &Rc<RefCell<EditorState>>) -> (AppConfig, Vec<usize>) {
    let state = state.borrow();
    (state.config.clone(), state.selected_path.clone())
}

fn sync_node_editor_from_state(
    state: &Rc<RefCell<EditorState>>,
    widgets: &Rc<NodeEditorWidgets>,
    syncing_ui: &Rc<Cell<bool>>,
) {
    syncing_ui.set(true);
    let state_ref = state.borrow();
    let node = node_at_path(&state_ref.config.root, &state_ref.selected_path);
    {
        widgets.label.set_text(&node.label);
        widgets.icon.set_text(&node.icon);
        widgets
            .icon_preview
            .set_from_icon_name(Some(&node.icon), gtk::IconSize::Dialog);
        widgets.show_text_label.set_active(node.show_text_label);
        let (kind, value, detached, isolated, delayed) =
            action_to_editor_values(node.action.clone());
        widgets.action_type.set_active_id(Some(kind));
        widgets.action_value.set_text(&value);
        widgets.detached.set_active(detached);
        widgets.isolated.set_active(isolated);
        widgets.delayed.set_active(delayed);
    }
    syncing_ui.set(false);
}

fn action_to_editor_values(
    action: Option<TypedAction>,
) -> (&'static str, String, bool, bool, bool) {
    match action {
        None => ("none", String::new(), true, false, false),
        Some(TypedAction::Close) => ("close", String::new(), true, false, false),
        Some(TypedAction::Command {
            command,
            detached,
            isolated,
            delayed,
        }) => ("command", command, detached, isolated, delayed),
        Some(TypedAction::Uri { uri, delayed }) => ("uri", uri, true, false, delayed),
        Some(TypedAction::File { path, delayed }) => ("file", path, true, false, delayed),
        Some(TypedAction::Hotkey { hotkey, delayed }) => ("hotkey", hotkey, true, false, delayed),
        Some(TypedAction::Redirect { menu }) => ("redirect", menu, true, false, false),
        Some(TypedAction::Macro { events, delayed }) => (
            "macro",
            serde_json::to_string(&events).unwrap_or_else(|_| "[]".to_string()),
            true,
            false,
            delayed,
        ),
    }
}

fn editor_values_to_action(
    kind: &str,
    value: &str,
    detached: bool,
    isolated: bool,
    delayed: bool,
) -> Result<Option<TypedAction>, String> {
    Ok(match kind {
        "none" => None,
        "close" => Some(TypedAction::Close),
        "command" => Some(TypedAction::Command {
            command: value.to_string(),
            detached,
            isolated,
            delayed,
        }),
        "uri" => Some(TypedAction::Uri {
            uri: value.to_string(),
            delayed,
        }),
        "file" => Some(TypedAction::File {
            path: value.to_string(),
            delayed,
        }),
        "hotkey" => Some(TypedAction::Hotkey {
            hotkey: value.to_string(),
            delayed,
        }),
        "redirect" => Some(TypedAction::Redirect {
            menu: value.to_string(),
        }),
        "macro" => {
            let events: Vec<MacroStep> = serde_json::from_str(value)
                .map_err(|error| format!("JSON macro invalido: {error}"))?;
            Some(TypedAction::Macro { events, delayed })
        }
        _ => None,
    })
}

fn connect_node_editor_handlers(
    state: &Rc<RefCell<EditorState>>,
    widgets: &Rc<NodeEditorWidgets>,
    syncing_ui: &Rc<Cell<bool>>,
    tree_store: &TreeStore,
    tree: &TreeView,
    preview: &DrawingArea,
    status_label: &Label,
) {
    widgets.label.connect_changed({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let tree_store = tree_store.clone();
        let tree = tree.clone();
        let preview = preview.clone();
        move |entry| {
            if syncing_ui.get() {
                return;
            }
            {
                let mut state = state.borrow_mut();
                let selected = state.selected_path.clone();
                if let Some(node) = node_at_path_mut(&mut state.config.root, &selected) {
                    node.label = entry.text().to_string();
                }
            }
            let (config_snapshot, selected_snapshot) = state_tree_snapshot(&state);
            refresh_menu_tree(&tree_store, &tree, &config_snapshot, &selected_snapshot);
            preview.queue_draw();
        }
    });

    widgets.icon.connect_changed({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        let icon_preview = widgets.icon_preview.clone();
        move |entry| {
            if syncing_ui.get() {
                return;
            }
            let icon = entry.text().to_string();
            icon_preview.set_from_icon_name(Some(&icon), gtk::IconSize::Dialog);
            {
                let mut state = state.borrow_mut();
                let selected = state.selected_path.clone();
                if let Some(node) = node_at_path_mut(&mut state.config.root, &selected) {
                    node.icon = icon;
                }
            }
            preview.queue_draw();
        }
    });

    widgets.show_text_label.connect_toggled({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        move |btn| {
            if syncing_ui.get() {
                return;
            }
            {
                let mut state = state.borrow_mut();
                let selected = state.selected_path.clone();
                if let Some(node) = node_at_path_mut(&mut state.config.root, &selected) {
                    node.show_text_label = btn.is_active();
                }
            }
            preview.queue_draw();
        }
    });

    let apply_action = {
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        let status_label = status_label.clone();
        let action_type = widgets.action_type.clone();
        let action_value = widgets.action_value.clone();
        let detached = widgets.detached.clone();
        let isolated = widgets.isolated.clone();
        let delayed = widgets.delayed.clone();

        move || {
            if syncing_ui.get() {
                return;
            }
            let kind = action_type
                .active_id()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "none".to_string());
            let value = action_value.text().to_string();
            let parsed = editor_values_to_action(
                &kind,
                &value,
                detached.is_active(),
                isolated.is_active(),
                delayed.is_active(),
            );
            match parsed {
                Ok(action) => {
                    let mut state = state.borrow_mut();
                    let selected = state.selected_path.clone();
                    if let Some(node) = node_at_path_mut(&mut state.config.root, &selected) {
                        node.action = action;
                        status_label.set_text("Accion actualizada");
                    }
                    preview.queue_draw();
                }
                Err(error) => {
                    status_label.set_text(&error);
                }
            }
        }
    };

    widgets.action_type.connect_changed({
        let apply_action = apply_action.clone();
        move |_| apply_action()
    });
    widgets.action_value.connect_changed({
        let apply_action = apply_action.clone();
        move |_| apply_action()
    });
    widgets.detached.connect_toggled({
        let apply_action = apply_action.clone();
        move |_| apply_action()
    });
    widgets.isolated.connect_toggled({
        let apply_action = apply_action.clone();
        move |_| apply_action()
    });
    widgets.delayed.connect_toggled(move |_| apply_action());
}

struct InteractionWidgets<'a> {
    marking_mode: &'a CheckButton,
    turbo_mode: &'a CheckButton,
    stroke_length: &'a SpinButton,
    stroke_angle: &'a SpinButton,
    jitter: &'a SpinButton,
    pause_ms: &'a SpinButton,
}

fn connect_interaction_handlers(
    state: &Rc<RefCell<EditorState>>,
    syncing_ui: &Rc<Cell<bool>>,
    widgets: InteractionWidgets<'_>,
    preview: &DrawingArea,
) {
    widgets.marking_mode.connect_toggled({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        move |btn| {
            if syncing_ui.get() {
                return;
            }
            state.borrow_mut().config.interaction.enable_marking_mode = btn.is_active();
            preview.queue_draw();
        }
    });

    widgets.turbo_mode.connect_toggled({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        move |btn| {
            if syncing_ui.get() {
                return;
            }
            state.borrow_mut().config.interaction.enable_turbo_mode = btn.is_active();
            preview.queue_draw();
        }
    });

    widgets.stroke_length.connect_value_changed({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        move |spin| {
            if syncing_ui.get() {
                return;
            }
            state
                .borrow_mut()
                .config
                .interaction
                .gesture_min_stroke_length = spin.value();
            preview.queue_draw();
        }
    });

    widgets.stroke_angle.connect_value_changed({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        move |spin| {
            if syncing_ui.get() {
                return;
            }
            state
                .borrow_mut()
                .config
                .interaction
                .gesture_min_stroke_angle = spin.value();
            preview.queue_draw();
        }
    });

    widgets.jitter.connect_value_changed({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        move |spin| {
            if syncing_ui.get() {
                return;
            }
            state
                .borrow_mut()
                .config
                .interaction
                .gesture_jitter_threshold = spin.value();
            preview.queue_draw();
        }
    });

    widgets.pause_ms.connect_value_changed({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        move |spin| {
            if syncing_ui.get() {
                return;
            }
            state
                .borrow_mut()
                .config
                .interaction
                .gesture_pause_timeout_ms = spin.value() as u64;
            preview.queue_draw();
        }
    });
}

struct ThemeWidgets<'a> {
    window_size: &'a SpinButton,
    center_radius: &'a SpinButton,
    child_radius: &'a SpinButton,
    child_distance: &'a SpinButton,
    wedge_inner: &'a SpinButton,
    wedge_outer: &'a SpinButton,
    separator_outer: &'a SpinButton,
    icon_size: &'a SpinButton,
    center_icon_size: &'a SpinButton,
    label_size: &'a SpinButton,
    background_color: &'a Entry,
    background_picker: &'a ColorButton,
    border_color: &'a Entry,
    border_picker: &'a ColorButton,
    text_color: &'a Entry,
    text_picker: &'a ColorButton,
    action_color: &'a Entry,
    action_picker: &'a ColorButton,
    hover_color: &'a Entry,
    hover_picker: &'a ColorButton,
    wedge_highlight: &'a Entry,
    wedge_highlight_picker: &'a ColorButton,
    shadow_color: &'a Entry,
    shadow_picker: &'a ColorButton,
}

fn connect_theme_handlers(
    state: &Rc<RefCell<EditorState>>,
    syncing_ui: &Rc<Cell<bool>>,
    widgets: ThemeWidgets<'_>,
    preview: &DrawingArea,
    preview_split: &Paned,
) {
    connect_window_size_theme(
        state,
        syncing_ui,
        widgets.window_size,
        preview,
        preview_split,
    );
    connect_spin_theme(
        state,
        syncing_ui,
        widgets.center_radius,
        preview,
        |theme, v| theme.center_radius = v,
    );
    connect_spin_theme(
        state,
        syncing_ui,
        widgets.child_radius,
        preview,
        |theme, v| theme.child_radius = v,
    );
    connect_spin_theme(
        state,
        syncing_ui,
        widgets.child_distance,
        preview,
        |theme, v| theme.child_distance = v,
    );
    connect_spin_theme(
        state,
        syncing_ui,
        widgets.wedge_inner,
        preview,
        |theme, v| theme.wedge_inner_radius = v,
    );
    connect_spin_theme(
        state,
        syncing_ui,
        widgets.wedge_outer,
        preview,
        |theme, v| theme.wedge_outer_radius = v,
    );
    connect_spin_theme(
        state,
        syncing_ui,
        widgets.separator_outer,
        preview,
        |theme, v| theme.separator_outer_radius = v,
    );
    connect_spin_theme(state, syncing_ui, widgets.icon_size, preview, |theme, v| {
        theme.icon_size = v as i32
    });
    connect_spin_theme(
        state,
        syncing_ui,
        widgets.center_icon_size,
        preview,
        |theme, v| theme.center_icon_size = v as i32,
    );
    connect_spin_theme(
        state,
        syncing_ui,
        widgets.label_size,
        preview,
        |theme, v| theme.label_size = v,
    );

    connect_color_theme(
        state,
        syncing_ui,
        widgets.background_color,
        widgets.background_picker,
        preview,
        |theme, v| theme.background_color = v,
    );
    connect_color_theme(
        state,
        syncing_ui,
        widgets.border_color,
        widgets.border_picker,
        preview,
        |theme, v| theme.border_color = v,
    );
    connect_color_theme(
        state,
        syncing_ui,
        widgets.text_color,
        widgets.text_picker,
        preview,
        |theme, v| theme.text_color = v,
    );
    connect_color_theme(
        state,
        syncing_ui,
        widgets.action_color,
        widgets.action_picker,
        preview,
        |theme, v| theme.action_color = v,
    );
    connect_color_theme(
        state,
        syncing_ui,
        widgets.hover_color,
        widgets.hover_picker,
        preview,
        |theme, v| theme.hover_color = v,
    );
    connect_color_theme(
        state,
        syncing_ui,
        widgets.wedge_highlight,
        widgets.wedge_highlight_picker,
        preview,
        |theme, v| theme.wedge_highlight = v,
    );
    connect_color_theme(
        state,
        syncing_ui,
        widgets.shadow_color,
        widgets.shadow_picker,
        preview,
        |theme, v| theme.shadow_color = v,
    );
}

fn connect_window_size_theme(
    state: &Rc<RefCell<EditorState>>,
    syncing_ui: &Rc<Cell<bool>>,
    widget: &SpinButton,
    preview: &DrawingArea,
    preview_split: &Paned,
) {
    widget.connect_value_changed({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        let preview_split = preview_split.clone();
        move |spin| {
            if syncing_ui.get() {
                return;
            }
            let value = spin.value() as i32;
            state.borrow_mut().config.theme.window_size = value;
            apply_preview_canvas_size(&preview, value);
            preview_split.set_position(preview_canvas_size_from_window(value) + 48);
            preview.queue_draw();
        }
    });
}

fn connect_spin_theme<F>(
    state: &Rc<RefCell<EditorState>>,
    syncing_ui: &Rc<Cell<bool>>,
    widget: &SpinButton,
    preview: &DrawingArea,
    update: F,
) where
    F: Fn(&mut ThemeConfig, f64) + 'static,
{
    widget.connect_value_changed({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let preview = preview.clone();
        move |spin| {
            if syncing_ui.get() {
                return;
            }
            update(&mut state.borrow_mut().config.theme, spin.value());
            preview.queue_draw();
        }
    });
}

fn connect_color_theme<F>(
    state: &Rc<RefCell<EditorState>>,
    syncing_ui: &Rc<Cell<bool>>,
    entry: &Entry,
    picker: &ColorButton,
    preview: &DrawingArea,
    update: F,
) where
    F: Fn(&mut ThemeConfig, String) + Clone + 'static,
{
    let update_for_entry = update.clone();
    entry.connect_changed({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let picker = picker.clone();
        let preview = preview.clone();
        move |entry| {
            if syncing_ui.get() {
                return;
            }
            let raw = entry.text().to_string();
            update_for_entry(&mut state.borrow_mut().config.theme, raw.clone());
            if let Some(rgba) = parse_color_text_to_rgba(&raw) {
                picker.set_rgba(&rgba);
            }
            preview.queue_draw();
        }
    });

    picker.connect_color_set({
        let state = Rc::clone(state);
        let syncing_ui = Rc::clone(syncing_ui);
        let entry = entry.clone();
        let preview = preview.clone();
        move |picker| {
            if syncing_ui.get() {
                return;
            }
            let color_text = rgba_to_hex_rgba(&picker.rgba());
            entry.set_text(&color_text);
            update(&mut state.borrow_mut().config.theme, color_text);
            preview.queue_draw();
        }
    });
}

fn sync_interaction_from_state(
    state: &Rc<RefCell<EditorState>>,
    syncing_ui: &Rc<Cell<bool>>,
    widgets: InteractionWidgets<'_>,
) {
    syncing_ui.set(true);
    let interaction = &state.borrow().config.interaction;
    widgets
        .marking_mode
        .set_active(interaction.enable_marking_mode);
    widgets.turbo_mode.set_active(interaction.enable_turbo_mode);
    widgets
        .stroke_length
        .set_value(interaction.gesture_min_stroke_length);
    widgets
        .stroke_angle
        .set_value(interaction.gesture_min_stroke_angle);
    widgets
        .jitter
        .set_value(interaction.gesture_jitter_threshold);
    widgets
        .pause_ms
        .set_value(interaction.gesture_pause_timeout_ms as f64);
    syncing_ui.set(false);
}

fn sync_theme_from_state(
    state: &Rc<RefCell<EditorState>>,
    syncing_ui: &Rc<Cell<bool>>,
    widgets: ThemeWidgets<'_>,
) {
    syncing_ui.set(true);
    let theme = &state.borrow().config.theme;
    widgets.window_size.set_value(theme.window_size as f64);
    widgets.center_radius.set_value(theme.center_radius);
    widgets.child_radius.set_value(theme.child_radius);
    widgets.child_distance.set_value(theme.child_distance);
    widgets.wedge_inner.set_value(theme.wedge_inner_radius);
    widgets.wedge_outer.set_value(theme.wedge_outer_radius);
    widgets
        .separator_outer
        .set_value(theme.separator_outer_radius);
    widgets.icon_size.set_value(theme.icon_size as f64);
    widgets
        .center_icon_size
        .set_value(theme.center_icon_size as f64);
    widgets.label_size.set_value(theme.label_size);
    sync_color_field(
        widgets.background_color,
        widgets.background_picker,
        &theme.background_color,
    );
    sync_color_field(
        widgets.border_color,
        widgets.border_picker,
        &theme.border_color,
    );
    sync_color_field(widgets.text_color, widgets.text_picker, &theme.text_color);
    sync_color_field(
        widgets.action_color,
        widgets.action_picker,
        &theme.action_color,
    );
    sync_color_field(
        widgets.hover_color,
        widgets.hover_picker,
        &theme.hover_color,
    );
    sync_color_field(
        widgets.wedge_highlight,
        widgets.wedge_highlight_picker,
        &theme.wedge_highlight,
    );
    sync_color_field(
        widgets.shadow_color,
        widgets.shadow_picker,
        &theme.shadow_color,
    );
    syncing_ui.set(false);
}

fn sync_color_field(entry: &Entry, picker: &ColorButton, text: &str) {
    entry.set_text(text);
    if let Some(rgba) = parse_color_text_to_rgba(text) {
        picker.set_rgba(&rgba);
    }
}

fn color_field_widget(entry: &Entry, picker: &ColorButton) -> GtkBox {
    entry.set_hexpand(true);
    let row = GtkBox::new(Orientation::Horizontal, 6);
    row.pack_start(entry, true, true, 0);
    row.pack_start(picker, false, false, 0);
    row
}

fn parse_color_text_to_rgba(input: &str) -> Option<gdk::RGBA> {
    gdk::RGBA::parse(input.trim()).ok()
}

fn rgba_to_hex_rgba(rgba: &gdk::RGBA) -> String {
    let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        to_u8(rgba.red()),
        to_u8(rgba.green()),
        to_u8(rgba.blue()),
        to_u8(rgba.alpha())
    )
}

fn draw_preview(
    cr: &Context,
    config: &AppConfig,
    selected_path: &[usize],
    anim: &mut PreviewAnimState,
    width: f64,
    height: f64,
) {
    if anim.last_path != selected_path {
        anim.last_path = selected_path.to_vec();
        preview_restart(anim);
    }

    let theme = resolve_theme(&config.theme);
    let cx = width / 2.0;
    let cy = height / 2.0;
    let preview_node = node_at_path(&config.root, selected_path);
    let child_count = preview_node.children.len();
    preview_sync_animation_state(anim, child_count);

    cr.set_operator(Operator::Source);
    set_color(cr, theme.background_color);
    let _ = cr.paint();
    cr.set_operator(Operator::Over);

    visuals_draw_menu(
        cr,
        &theme,
        preview_node,
        &preview_node.children,
        &anim.visuals,
        cx,
        cy,
    );

    draw_interaction_guides(
        cr,
        &theme,
        &config.interaction,
        cx,
        cy,
        preview_node.children.len(),
        anim.visuals.pointer.hovered,
    );
}

fn draw_interaction_guides(
    cr: &Context,
    theme: &Theme,
    interaction: &InteractionConfig,
    cx: f64,
    cy: f64,
    child_count: usize,
    hovered: Option<usize>,
) {
    let stroke_len = interaction.gesture_min_stroke_length.max(0.0);
    let stroke_angle_deg = interaction.gesture_min_stroke_angle.max(0.0);
    let jitter = interaction.gesture_jitter_threshold.max(0.0);

    // Stroke distance ring.
    if stroke_len > 0.0 {
        cr.new_sub_path();
        cr.arc(cx, cy, stroke_len, 0.0, TAU);
        cr.set_dash(&[6.0, 6.0], 0.0);
        cr.set_line_width(1.2);
        set_color(cr, theme.action_color.with_alpha(0.55));
        let _ = cr.stroke();
        cr.set_dash(&[], 0.0);
    }

    // Angle tolerance cone around the active/first slice.
    if stroke_angle_deg > 0.0 && child_count > 0 {
        let base_idx = hovered.unwrap_or(0).min(child_count.saturating_sub(1));
        let base_angle = (base_idx as f64 * TAU / child_count as f64) - FRAC_PI_2;
        let delta = stroke_angle_deg.to_radians();
        let ray_len = if stroke_len > 1.0 {
            stroke_len
        } else {
            theme.child_distance * 0.75
        };

        for side in [-1.0_f64, 1.0_f64] {
            let angle = base_angle + (delta * side);
            cr.new_path();
            cr.move_to(cx, cy);
            cr.line_to(cx + ray_len * angle.cos(), cy + ray_len * angle.sin());
            cr.set_line_width(1.1);
            set_color(cr, theme.hover_color.with_alpha(0.45));
            let _ = cr.stroke();
        }
    }

    // Jitter helper radius as a small sample circle near the center.
    if jitter > 0.0 {
        let sample_x = cx + 42.0;
        let sample_y = cy + 42.0;
        cr.new_sub_path();
        cr.arc(sample_x, sample_y, jitter.min(64.0), 0.0, TAU);
        cr.set_dash(&[3.0, 5.0], 0.0);
        cr.set_line_width(1.0);
        set_color(cr, theme.text_color.with_alpha(0.35));
        let _ = cr.stroke();
        cr.set_dash(&[], 0.0);
    }

    // Readable HUD for all gesture settings.
    let hud = format!(
        "Stroke {:.0}px | Angle ±{:.0}deg | Jitter {:.0}px | Pause {}ms",
        stroke_len, stroke_angle_deg, jitter, interaction.gesture_pause_timeout_ms
    );
    cr.set_font_size(11.0);
    set_color(cr, theme.text_color.with_alpha(0.62));
    cr.move_to(14.0, 22.0);
    let _ = cr.show_text(&hud);
}

fn preview_canvas_size_from_window(window_size: i32) -> i32 {
    let scaled = (window_size as f64 * PREVIEW_WINDOW_SCALE).round() as i32;
    scaled.clamp(PREVIEW_MIN_CANVAS_SIZE, PREVIEW_MAX_CANVAS_SIZE)
}

fn apply_preview_canvas_size(preview: &DrawingArea, window_size: i32) {
    let size = preview_canvas_size_from_window(window_size);
    preview.set_size_request(size, size);
}

fn preview_sync_animation_state(anim: &mut PreviewAnimState, child_count: usize) {
    visuals_sync_animation_state(&mut anim.visuals, child_count);
}

fn preview_restart(anim: &mut PreviewAnimState) {
    visuals_reset_open_animation(&mut anim.visuals);
}

fn preview_tick_animations(anim: &mut PreviewAnimState) -> bool {
    let child_count = anim.visuals.hover_progress.len();
    visuals_tick_animations(&mut anim.visuals, child_count)
}

fn pick_icon_name_dialog(parent: &ApplicationWindow, current_icon: &str) -> Option<String> {
    let dialog = Dialog::with_buttons(
        Some("Seleccionar icono"),
        Some(parent),
        gtk::DialogFlags::MODAL,
        &[
            ("Cancelar", ResponseType::Cancel),
            ("Usar", ResponseType::Ok),
        ],
    );
    dialog.set_default_size(640, 520);

    let content = dialog.content_area();
    let layout = GtkBox::new(Orientation::Vertical, 8);
    layout.set_margin_top(8);
    layout.set_margin_bottom(8);
    layout.set_margin_start(8);
    layout.set_margin_end(8);

    let search = Entry::new();
    search.set_placeholder_text(Some("buscar icono..."));
    if !current_icon.is_empty() {
        search.set_text(current_icon);
    }
    layout.pack_start(&search, false, false, 0);

    let list_scroll = ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    list_scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
    list_scroll.set_min_content_height(420);
    let list = ListBox::new();
    list_scroll.add(&list);
    layout.pack_start(&list_scroll, true, true, 0);
    content.pack_start(&layout, true, true, 0);

    let all_icons = IconTheme::default()
        .map(|theme| theme.list_icons(None))
        .unwrap_or_default();
    let selected = Rc::new(RefCell::new(if current_icon.is_empty() {
        None
    } else {
        Some(current_icon.to_string())
    }));

    rebuild_icon_list(&list, &all_icons, current_icon, &selected, &dialog);
    list.connect_row_selected({
        let selected = Rc::clone(&selected);
        move |_, row| {
            if let Some(row) = row {
                let name = row.widget_name().to_string();
                if !name.is_empty() {
                    *selected.borrow_mut() = Some(name);
                }
            }
        }
    });
    search.connect_changed({
        let list = list.clone();
        let all_icons = all_icons.clone();
        let selected = Rc::clone(&selected);
        let dialog = dialog.clone();
        move |entry| {
            rebuild_icon_list(&list, &all_icons, &entry.text(), &selected, &dialog);
        }
    });

    dialog.show_all();
    let response = dialog.run();
    if response == ResponseType::Ok
        && selected.borrow().is_none()
        && let Some(row) = list.selected_row()
    {
        let name = row.widget_name().to_string();
        if !name.is_empty() {
            *selected.borrow_mut() = Some(name);
        }
    }
    dialog.close();

    if response == ResponseType::Ok {
        selected.borrow().clone()
    } else {
        None
    }
}

fn rebuild_icon_list(
    list: &ListBox,
    all_icons: &[gtk::glib::GString],
    query: &str,
    selected: &Rc<RefCell<Option<String>>>,
    dialog: &Dialog,
) {
    for child in list.children() {
        list.remove(&child);
    }

    let query = query.trim().to_lowercase();
    let mut added = 0usize;
    for name in all_icons {
        if added >= 400 {
            break;
        }
        if !query.is_empty() && !name.to_lowercase().contains(&query) {
            continue;
        }

        let row = ListBoxRow::new();
        row.set_widget_name(name.as_str());
        let line = GtkBox::new(Orientation::Horizontal, 8);
        let image = Image::from_icon_name(Some(name.as_str()), gtk::IconSize::Dialog);
        image.set_pixel_size(24);
        let label = Label::new(Some(name.as_str()));
        label.set_xalign(0.0);
        line.pack_start(&image, false, false, 0);
        line.pack_start(&label, true, true, 0);
        row.add(&line);

        // Single click selects; double click selects and confirms.
        row.connect_button_press_event({
            let icon_name = name.to_string();
            let selected = Rc::clone(selected);
            let dialog = dialog.clone();
            move |_, event| {
                *selected.borrow_mut() = Some(icon_name.clone());
                if event.event_type() == gdk::EventType::DoubleButtonPress {
                    dialog.response(ResponseType::Ok);
                }
                gtk::glib::Propagation::Proceed
            }
        });

        list.add(&row);
        if selected.borrow().as_deref() == Some(name.as_str()) {
            list.select_row(Some(&row));
        }
        added += 1;
    }
    list.show_all();
}
