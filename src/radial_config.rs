use gdk::prelude::*;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const CONFIG_FILE_NAME: &str = "menu-config.json";
const CONFIG_DIR_NAME: &str = "radial-menu";

#[derive(Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub interaction: InteractionConfig,
    pub theme: ThemeConfig,
    pub root: MenuNode,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct InteractionConfig {
    #[serde(default = "default_true")]
    pub enable_marking_mode: bool,
    #[serde(default = "default_true")]
    pub enable_turbo_mode: bool,
    #[serde(default = "default_gesture_min_stroke_length")]
    pub gesture_min_stroke_length: f64,
    #[serde(default = "default_gesture_min_stroke_angle")]
    pub gesture_min_stroke_angle: f64,
    #[serde(default = "default_gesture_jitter_threshold")]
    pub gesture_jitter_threshold: f64,
    #[serde(default = "default_gesture_pause_timeout_ms")]
    pub gesture_pause_timeout_ms: u64,
}

impl Default for InteractionConfig {
    fn default() -> Self {
        Self {
            enable_marking_mode: true,
            enable_turbo_mode: true,
            gesture_min_stroke_length: default_gesture_min_stroke_length(),
            gesture_min_stroke_angle: default_gesture_min_stroke_angle(),
            gesture_jitter_threshold: default_gesture_jitter_threshold(),
            gesture_pause_timeout_ms: default_gesture_pause_timeout_ms(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ThemeConfig {
    pub window_size: i32,
    pub center_radius: f64,
    pub child_radius: f64,
    pub child_distance: f64,
    pub wedge_inner_radius: f64,
    pub wedge_outer_radius: f64,
    pub separator_outer_radius: f64,
    pub icon_size: i32,
    pub center_icon_size: i32,
    pub label_size: f64,
    pub background_color: String,
    pub border_color: String,
    pub text_color: String,
    pub action_color: String,
    pub hover_color: String,
    pub wedge_highlight: String,
    pub shadow_color: String,
}

#[derive(Clone)]
pub struct Theme {
    pub window_size: i32,
    pub center_radius: f64,
    pub child_radius: f64,
    pub child_distance: f64,
    pub wedge_inner_radius: f64,
    pub wedge_outer_radius: f64,
    pub separator_outer_radius: f64,
    pub icon_size: i32,
    pub center_icon_size: i32,
    pub label_size: f64,
    pub background_color: Color,
    pub border_color: Color,
    pub text_color: Color,
    pub action_color: Color,
    pub hover_color: Color,
    pub wedge_highlight: Color,
    pub shadow_color: Color,
}

#[derive(Clone, Copy)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Color {
    pub fn with_alpha(self, alpha: f64) -> Self {
        Self {
            a: self.a * alpha,
            ..self
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MenuNode {
    pub label: String,
    pub icon: String,
    #[serde(default = "default_true")]
    pub show_text_label: bool,
    #[serde(default)]
    pub action: Option<TypedAction>,
    #[serde(default)]
    pub children: Vec<MenuNode>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TypedAction {
    Close,
    Command {
        command: String,
        #[serde(default = "default_true")]
        detached: bool,
        #[serde(default)]
        isolated: bool,
        #[serde(default)]
        delayed: bool,
    },
    Uri {
        uri: String,
        #[serde(default)]
        delayed: bool,
    },
    File {
        path: String,
        #[serde(default)]
        delayed: bool,
    },
    Hotkey {
        hotkey: String,
        #[serde(default = "default_true")]
        delayed: bool,
    },
    Macro {
        events: Vec<MacroStep>,
        #[serde(default = "default_true")]
        delayed: bool,
    },
    Redirect {
        menu: String,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MacroStep {
    pub key: String,
    #[serde(default)]
    pub down: bool,
    #[serde(default)]
    pub delay_ms: u64,
}

#[derive(Clone, Copy)]
pub struct LaunchPosition {
    pub x: i32,
    pub y: i32,
    pub monitor_x: Option<i32>,
    pub monitor_y: Option<i32>,
    pub monitor_rel_x: Option<i32>,
    pub monitor_rel_y: Option<i32>,
    pub monitor_width: Option<i32>,
    pub monitor_height: Option<i32>,
}

#[derive(Clone, Copy)]
pub struct DesktopBounds {
    pub width: i32,
    pub height: i32,
}

pub fn load_or_create_config() -> AppConfig {
    let config_path = resolved_config_path();
    if let Some(config) = read_config_from_path(&config_path) {
        return config;
    }

    let legacy_path = PathBuf::from(CONFIG_FILE_NAME);
    if config_path != legacy_path
        && let Some(config) = read_config_from_path(&legacy_path)
    {
        eprintln!(
            "Usando config legacy en '{}'. Migrando a '{}'.",
            legacy_path.display(),
            config_path.display()
        );
        let _ = write_config_to_path(&config_path, &config);
        return config;
    }

    let config = default_config();
    let _ = write_config_to_path(&config_path, &config);
    config
}

pub fn config_path() -> PathBuf {
    resolved_config_path()
}

pub fn save_config(config: &AppConfig) -> Result<PathBuf, String> {
    let path = resolved_config_path();
    write_config_to_path(&path, config)?;
    Ok(path)
}

fn resolved_config_path() -> PathBuf {
    if let Ok(explicit_path) = env::var("RADIAL_MENU_CONFIG") {
        let path = PathBuf::from(explicit_path);
        if !path.as_os_str().is_empty() {
            return path;
        }
    }

    if let Ok(xdg_config_home) = env::var("XDG_CONFIG_HOME") {
        let mut path = PathBuf::from(xdg_config_home);
        if !path.as_os_str().is_empty() {
            path.push(CONFIG_DIR_NAME);
            path.push(CONFIG_FILE_NAME);
            return path;
        }
    }

    if let Ok(home) = env::var("HOME") {
        let mut path = PathBuf::from(home);
        if !path.as_os_str().is_empty() {
            path.push(".config");
            path.push(CONFIG_DIR_NAME);
            path.push(CONFIG_FILE_NAME);
            return path;
        }
    }

    PathBuf::from(CONFIG_FILE_NAME)
}

fn read_config_from_path(path: &Path) -> Option<AppConfig> {
    if !path.exists() {
        return None;
    }

    match fs::read_to_string(path)
        .ok()
        .and_then(|contents| serde_json::from_str::<AppConfig>(&contents).ok())
    {
        Some(config) => Some(config),
        None => {
            eprintln!(
                "No se pudo leer '{}', usando config por defecto.",
                path.display()
            );
            None
        }
    }
}

fn write_config_to_path(path: &Path, config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("no se pudo crear '{}': {error}", parent.display()))?;
    }

    let json = serde_json::to_string_pretty(config)
        .map_err(|error| format!("no se pudo serializar configuracion: {error}"))?;
    fs::write(path, json)
        .map_err(|error| format!("no se pudo escribir '{}': {error}", path.display()))?;
    Ok(())
}

pub fn is_cosmic_session() -> bool {
    [
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_DESKTOP",
        "DESKTOP_SESSION",
    ]
    .into_iter()
    .filter_map(|key| env::var(key).ok())
    .any(|value| value.to_ascii_uppercase().contains("COSMIC"))
}

pub fn read_launch_position() -> Option<LaunchPosition> {
    let x = env::var("RADIAL_MENU_CURSOR_X").ok()?.parse::<i32>().ok()?;
    let y = env::var("RADIAL_MENU_CURSOR_Y").ok()?.parse::<i32>().ok()?;
    Some(LaunchPosition {
        x,
        y,
        monitor_x: env::var("RADIAL_MENU_MONITOR_X")
            .ok()
            .and_then(|value| value.parse::<i32>().ok()),
        monitor_y: env::var("RADIAL_MENU_MONITOR_Y")
            .ok()
            .and_then(|value| value.parse::<i32>().ok()),
        monitor_rel_x: env::var("RADIAL_MENU_MONITOR_REL_X")
            .ok()
            .and_then(|value| value.parse::<i32>().ok()),
        monitor_rel_y: env::var("RADIAL_MENU_MONITOR_REL_Y")
            .ok()
            .and_then(|value| value.parse::<i32>().ok()),
        monitor_width: env::var("RADIAL_MENU_MONITOR_WIDTH")
            .ok()
            .and_then(|value| value.parse::<i32>().ok()),
        monitor_height: env::var("RADIAL_MENU_MONITOR_HEIGHT")
            .ok()
            .and_then(|value| value.parse::<i32>().ok()),
    })
}

pub fn resolve_theme(theme: &ThemeConfig) -> Theme {
    Theme {
        window_size: theme.window_size,
        center_radius: theme.center_radius,
        child_radius: theme.child_radius,
        child_distance: theme.child_distance,
        wedge_inner_radius: theme.wedge_inner_radius,
        wedge_outer_radius: theme.wedge_outer_radius,
        separator_outer_radius: theme.separator_outer_radius,
        icon_size: theme.icon_size,
        center_icon_size: theme.center_icon_size,
        label_size: theme.label_size,
        background_color: parse_color(&theme.background_color),
        border_color: parse_color(&theme.border_color),
        text_color: parse_color(&theme.text_color),
        action_color: parse_color(&theme.action_color),
        hover_color: parse_color(&theme.hover_color),
        wedge_highlight: parse_color(&theme.wedge_highlight),
        shadow_color: parse_color(&theme.shadow_color),
    }
}

pub fn resolve_overlay_monitor(
    display: &gdk::Display,
    launch_position: Option<LaunchPosition>,
) -> Option<gdk::Monitor> {
    if let Some(position) = launch_position {
        if let Some(monitor) =
            find_monitor_by_origin(display, position.monitor_x, position.monitor_y)
        {
            return Some(monitor);
        }

        if let Some(monitor) = display.monitor_at_point(position.x, position.y) {
            return Some(monitor);
        }
    }

    display.primary_monitor().or_else(|| display.monitor(0))
}

pub fn monitor_bounds(monitor: &gdk::Monitor) -> DesktopBounds {
    let geometry = monitor.geometry();

    DesktopBounds {
        width: geometry.width(),
        height: geometry.height(),
    }
}

pub fn display_bounds(display: &gdk::Display) -> DesktopBounds {
    if display.n_monitors() <= 0 {
        return DesktopBounds {
            width: 1,
            height: 1,
        };
    }

    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for index in 0..display.n_monitors() {
        let Some(monitor) = display.monitor(index) else {
            continue;
        };
        let geometry = monitor.geometry();
        min_x = min_x.min(geometry.x());
        min_y = min_y.min(geometry.y());
        max_x = max_x.max(geometry.x() + geometry.width());
        max_y = max_y.max(geometry.y() + geometry.height());
    }

    if min_x == i32::MAX || min_y == i32::MAX || max_x == i32::MIN || max_y == i32::MIN {
        return DesktopBounds {
            width: 1,
            height: 1,
        };
    }

    DesktopBounds {
        width: (max_x - min_x).max(1),
        height: (max_y - min_y).max(1),
    }
}

pub fn node_at_path<'a>(root: &'a MenuNode, path: &[usize]) -> &'a MenuNode {
    let mut node = root;
    for &idx in path {
        match node.children.get(idx) {
            Some(child) => node = child,
            None => break,
        }
    }
    node
}

pub fn node_at_path_mut<'a>(root: &'a mut MenuNode, path: &[usize]) -> Option<&'a mut MenuNode> {
    let mut node = root;
    for &idx in path {
        node = node.children.get_mut(idx)?;
    }
    Some(node)
}

pub fn scale_axis(value: i32, raw_extent: i32, logical_extent: i32) -> i32 {
    if raw_extent <= 0 || logical_extent <= 0 {
        return 0;
    }

    let scaled = i64::from(value) * i64::from(logical_extent) / i64::from(raw_extent);
    scaled.clamp(0, i64::from(logical_extent.saturating_sub(1))) as i32
}

fn default_config() -> AppConfig {
    AppConfig {
        interaction: InteractionConfig::default(),
        theme: ThemeConfig {
            window_size: 560,
            center_radius: 50.0,
            child_radius: 31.0,
            child_distance: 132.0,
            wedge_inner_radius: 100.0,
            wedge_outer_radius: 214.0,
            separator_outer_radius: 310.0,
            icon_size: 26,
            center_icon_size: 30,
            label_size: 12.0,
            background_color: "#FFFDFC".into(),
            border_color: "#DAD6D2".into(),
            text_color: "#232323".into(),
            action_color: "#FFC8E1".into(),
            hover_color: "#FFE8F1".into(),
            wedge_highlight: "#FFD2E666".into(),
            shadow_color: "#00000040".into(),
        },
        root: MenuNode {
            label: "Launcher".into(),
            icon: "view-grid-symbolic".into(),
            show_text_label: true,
            action: None,
            children: vec![
                MenuNode {
                    label: "Terminal".into(),
                    icon: "utilities-terminal-symbolic".into(),
                    show_text_label: true,
                    action: Some(TypedAction::Command {
                        command: "ptyxis".into(),
                        detached: true,
                        isolated: false,
                        delayed: false,
                    }),
                    children: vec![],
                },
                MenuNode {
                    label: "Files".into(),
                    icon: "system-file-manager-symbolic".into(),
                    show_text_label: true,
                    action: None,
                    children: vec![
                        MenuNode {
                            label: "Home".into(),
                            icon: "user-home-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::File {
                                path: "{{home}}".into(),
                                delayed: false,
                            }),
                            children: vec![],
                        },
                        MenuNode {
                            label: "Downloads".into(),
                            icon: "folder-download-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::File {
                                path: "{{home}}/Downloads".into(),
                                delayed: false,
                            }),
                            children: vec![],
                        },
                        MenuNode {
                            label: "Projects".into(),
                            icon: "folder-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::File {
                                path: "{{home}}/Projects".into(),
                                delayed: false,
                            }),
                            children: vec![],
                        },
                    ],
                },
                MenuNode {
                    label: "Web".into(),
                    icon: "web-browser-symbolic".into(),
                    show_text_label: true,
                    action: None,
                    children: vec![
                        MenuNode {
                            label: "Firefox".into(),
                            icon: "web-browser-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::Command {
                                command: "firefox".into(),
                                detached: true,
                                isolated: false,
                                delayed: false,
                            }),
                            children: vec![],
                        },
                        MenuNode {
                            label: "Mail".into(),
                            icon: "mail-send-receive-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::Command {
                                command: "xdg-email".into(),
                                detached: true,
                                isolated: false,
                                delayed: false,
                            }),
                            children: vec![],
                        },
                        MenuNode {
                            label: "Chat".into(),
                            icon: "chat-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::Uri {
                                uri: "https://chat.openai.com".into(),
                                delayed: false,
                            }),
                            children: vec![],
                        },
                    ],
                },
                MenuNode {
                    label: "Code".into(),
                    icon: "applications-development-symbolic".into(),
                    show_text_label: true,
                    action: None,
                    children: vec![
                        MenuNode {
                            label: "VS Code".into(),
                            icon: "applications-development-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::Command {
                                command: "code {{cwd}}".into(),
                                detached: true,
                                isolated: false,
                                delayed: false,
                            }),
                            children: vec![],
                        },
                        MenuNode {
                            label: "Build".into(),
                            icon: "system-run-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::Command {
                                command: "cargo build".into(),
                                detached: false,
                                isolated: false,
                                delayed: true,
                            }),
                            children: vec![],
                        },
                        MenuNode {
                            label: "Tests".into(),
                            icon: "view-list-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::Command {
                                command: "cargo test".into(),
                                detached: false,
                                isolated: false,
                                delayed: true,
                            }),
                            children: vec![],
                        },
                    ],
                },
                MenuNode {
                    label: "Git".into(),
                    icon: "emblem-synchronizing-symbolic".into(),
                    show_text_label: true,
                    action: None,
                    children: vec![
                        MenuNode {
                            label: "Status".into(),
                            icon: "view-list-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::Command {
                                command: "git status".into(),
                                detached: false,
                                isolated: false,
                                delayed: true,
                            }),
                            children: vec![],
                        },
                        MenuNode {
                            label: "Commit".into(),
                            icon: "document-save-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::Command {
                                command: "git commit".into(),
                                detached: false,
                                isolated: false,
                                delayed: true,
                            }),
                            children: vec![],
                        },
                        MenuNode {
                            label: "Push".into(),
                            icon: "go-up-symbolic".into(),
                            show_text_label: true,
                            action: Some(TypedAction::Command {
                                command: "git push".into(),
                                detached: false,
                                isolated: false,
                                delayed: true,
                            }),
                            children: vec![],
                        },
                    ],
                },
                MenuNode {
                    label: "Go Files".into(),
                    icon: "go-jump-symbolic".into(),
                    show_text_label: true,
                    action: Some(TypedAction::Redirect {
                        menu: "Files".into(),
                    }),
                    children: vec![],
                },
                MenuNode {
                    label: "Exit".into(),
                    icon: "window-close-symbolic".into(),
                    show_text_label: true,
                    action: Some(TypedAction::Close),
                    children: vec![],
                },
            ],
        },
    }
}

fn parse_color(input: &str) -> Color {
    let hex = input.trim().trim_start_matches('#');
    match hex.len() {
        6 => Color {
            r: u8::from_str_radix(&hex[0..2], 16).unwrap_or(0) as f64 / 255.0,
            g: u8::from_str_radix(&hex[2..4], 16).unwrap_or(0) as f64 / 255.0,
            b: u8::from_str_radix(&hex[4..6], 16).unwrap_or(0) as f64 / 255.0,
            a: 1.0,
        },
        8 => Color {
            r: u8::from_str_radix(&hex[0..2], 16).unwrap_or(0) as f64 / 255.0,
            g: u8::from_str_radix(&hex[2..4], 16).unwrap_or(0) as f64 / 255.0,
            b: u8::from_str_radix(&hex[4..6], 16).unwrap_or(0) as f64 / 255.0,
            a: u8::from_str_radix(&hex[6..8], 16).unwrap_or(255) as f64 / 255.0,
        },
        _ => Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        },
    }
}

fn find_monitor_by_origin(
    display: &gdk::Display,
    raw_x: Option<i32>,
    raw_y: Option<i32>,
) -> Option<gdk::Monitor> {
    let raw_x = raw_x?;
    let raw_y = raw_y?;

    let mut best: Option<(gdk::Monitor, i64)> = None;

    for index in 0..display.n_monitors() {
        let Some(monitor) = display.monitor(index) else {
            continue;
        };
        let geometry = monitor.geometry();
        let dx = i64::from((geometry.x() - raw_x).abs());
        let dy = i64::from((geometry.y() - raw_y).abs());
        let dist = dx + dy;

        if geometry.x() == raw_x && geometry.y() == raw_y {
            return Some(monitor);
        }

        match &best {
            Some((_, best_dist)) if *best_dist <= dist => {}
            _ => best = Some((monitor, dist)),
        }
    }

    best.map(|(monitor, _)| monitor)
}

fn default_true() -> bool {
    true
}

fn default_gesture_min_stroke_length() -> f64 {
    200.0
}

fn default_gesture_min_stroke_angle() -> f64 {
    20.0
}

fn default_gesture_jitter_threshold() -> f64 {
    10.0
}

fn default_gesture_pause_timeout_ms() -> u64 {
    100
}
