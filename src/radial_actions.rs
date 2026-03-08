use crate::radial_config::{MacroStep, MenuNode, TypedAction};
use std::env;
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Clone)]
pub struct ActionContext {
    pub label: String,
    pub pointer_x: i32,
    pub pointer_y: i32,
}

#[derive(Clone)]
pub enum ResolvedAction {
    Close,
    Command {
        command: String,
        detached: bool,
        isolated: bool,
        delayed: bool,
    },
    Uri {
        uri: String,
        delayed: bool,
    },
    File {
        path: String,
        delayed: bool,
    },
    Hotkey {
        hotkey: String,
        delayed: bool,
    },
    Macro {
        events: Vec<MacroStep>,
        delayed: bool,
    },
    Redirect {
        menu: String,
    },
}

pub fn is_delayed_action(action: &ResolvedAction) -> bool {
    match action {
        ResolvedAction::Close => false,
        ResolvedAction::Redirect { .. } => false,
        ResolvedAction::Command { delayed, .. }
        | ResolvedAction::Uri { delayed, .. }
        | ResolvedAction::File { delayed, .. }
        | ResolvedAction::Hotkey { delayed, .. }
        | ResolvedAction::Macro { delayed, .. } => *delayed,
    }
}

pub fn run_action(action: ResolvedAction, context: ActionContext) {
    match action {
        ResolvedAction::Close | ResolvedAction::Redirect { .. } => {}
        ResolvedAction::Command {
            command,
            detached,
            isolated,
            ..
        } => {
            let command = apply_placeholders(&command, &context);
            spawn_shell_command(&command, detached, isolated);
        }
        ResolvedAction::Uri { uri, .. } => {
            let uri = apply_placeholders(&uri, &context);
            spawn_shell_command(&format!("xdg-open '{}'", shell_escape(&uri)), true, false);
        }
        ResolvedAction::File { path, .. } => {
            let path = apply_placeholders(&path, &context);
            spawn_shell_command(&format!("xdg-open '{}'", shell_escape(&path)), true, false);
        }
        ResolvedAction::Hotkey { hotkey, .. } => {
            spawn_shell_command(
                &format!("xdotool key --clearmodifiers {}", shell_escape(&hotkey)),
                false,
                false,
            );
        }
        ResolvedAction::Macro { events, .. } => {
            std::thread::spawn(move || {
                for step in events {
                    let mode = if step.down { "keydown" } else { "keyup" };
                    spawn_shell_command(
                        &format!("xdotool {} {}", mode, shell_escape(&step.key)),
                        false,
                        false,
                    );
                    if step.delay_ms > 0 {
                        std::thread::sleep(Duration::from_millis(step.delay_ms));
                    }
                }
            });
        }
    }
}

pub fn resolve_typed_action(action: &TypedAction) -> ResolvedAction {
    match action {
        TypedAction::Close => ResolvedAction::Close,
        TypedAction::Command {
            command,
            detached,
            isolated,
            delayed,
        } => ResolvedAction::Command {
            command: command.clone(),
            detached: *detached,
            isolated: *isolated,
            delayed: *delayed,
        },
        TypedAction::Uri { uri, delayed } => ResolvedAction::Uri {
            uri: uri.clone(),
            delayed: *delayed,
        },
        TypedAction::File { path, delayed } => ResolvedAction::File {
            path: path.clone(),
            delayed: *delayed,
        },
        TypedAction::Hotkey {
            hotkey, delayed, ..
        } => ResolvedAction::Hotkey {
            hotkey: hotkey.clone(),
            delayed: *delayed,
        },
        TypedAction::Macro {
            events, delayed, ..
        } => ResolvedAction::Macro {
            events: events.clone(),
            delayed: *delayed,
        },
        TypedAction::Redirect { menu } => ResolvedAction::Redirect { menu: menu.clone() },
    }
}

pub fn find_menu_path_by_label(root: &MenuNode, label: &str) -> Option<Vec<usize>> {
    if root.label == label {
        return Some(Vec::new());
    }

    for (idx, child) in root.children.iter().enumerate() {
        if child.label == label {
            return Some(vec![idx]);
        }
        if let Some(mut path) = find_menu_path_by_label(child, label) {
            let mut prefixed = Vec::with_capacity(path.len() + 1);
            prefixed.push(idx);
            prefixed.append(&mut path);
            return Some(prefixed);
        }
    }
    None
}

fn spawn_shell_command(command: &str, detached: bool, isolated: bool) {
    let mut process = Command::new("sh");
    process.arg("-lc").arg(command);

    if isolated {
        process.env_clear();
        process.env(
            "PATH",
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        );
        if let Ok(home) = env::var("HOME") {
            process.env("HOME", home);
        }
        if let Ok(display) = env::var("DISPLAY") {
            process.env("DISPLAY", display);
        }
        if let Ok(wayland_display) = env::var("WAYLAND_DISPLAY") {
            process.env("WAYLAND_DISPLAY", wayland_display);
        }
        if let Ok(xdg_runtime_dir) = env::var("XDG_RUNTIME_DIR") {
            process.env("XDG_RUNTIME_DIR", xdg_runtime_dir);
        }
    }

    if detached {
        process
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Err(error) = process.spawn() {
            eprintln!("No se pudo ejecutar '{}': {}", command, error);
        }
        return;
    }

    match process.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                if let Err(error) = child.wait() {
                    eprintln!("Error esperando comando: {}", error);
                }
            });
        }
        Err(error) => eprintln!("No se pudo ejecutar '{}': {}", command, error),
    }
}

fn apply_placeholders(input: &str, context: &ActionContext) -> String {
    let mut output = input.to_string();
    let cwd = env::current_dir()
        .ok()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| String::from("."));
    let home = env::var("HOME").unwrap_or_default();
    let app_name = env::var("RADIAL_MENU_APP_NAME").unwrap_or_default();
    let window_name = env::var("RADIAL_MENU_WINDOW_NAME").unwrap_or_default();

    output = output.replace("{{label}}", &context.label);
    output = output.replace("{{pointer_x}}", &context.pointer_x.to_string());
    output = output.replace("{{pointer_y}}", &context.pointer_y.to_string());
    output = output.replace("{{cwd}}", &cwd);
    output = output.replace("{{home}}", &home);
    output = output.replace("{{app_name}}", &app_name);
    output = output.replace("{{window_name}}", &window_name);
    output
}

fn shell_escape(input: &str) -> String {
    input.replace('\'', "'\\''")
}
