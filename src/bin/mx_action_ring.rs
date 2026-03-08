use evdev::{
    AttributeSet, Device, EventSummary, EventType, KeyCode, RelativeAxisCode, SynchronizationCode,
    uinput::VirtualDevice,
};
use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use x11_dl::xlib;
use zbus::{fdo, interface};

use radial_menu::radial_config::is_cosmic_session;

const LOGITECH_VENDOR_ID: u16 = 0x046D;
const MX_MASTER_4_PRODUCT_IDS: &[u16] = &[0xB034, 0xB035, 0x4082, 0xC548];
const GESTURE_BUTTON_CODE: u16 = 0x116;
const WORKSPACES_BUTTON_CODE: u16 = 0x115;
const INPUT_DIR: &str = "/dev/input";
const RETRY_DELAY: Duration = Duration::from_secs(2);
const HIDPP_SHORT_REPORT: u8 = 0x10;
const HIDPP_LONG_REPORT: u8 = 0x11;
const HIDPP_HAPTIC_FEATURE_INDEX: u8 = 0x0B;
const HIDPP_HAPTIC_FUNCTION: u8 = 0x04;
const HIDPP_HAPTIC_SW_ID: u8 = 0x0E;
const HIDPP_ROOT_FEATURE_INDEX: u8 = 0x00;
const HIDPP_PING_FUNCTION: u8 = 0x01;
const HIDPP_SOFTWARE_ID: u8 = 0x01;
const HAPTIC_RECONNECT_COOLDOWN: Duration = Duration::from_millis(1200);
const HAPTIC_DIRECT_FALLBACK_COOLDOWN: Duration = Duration::from_millis(45);
const HIDPP_POLL_ATTEMPTS: u32 = 10;
const HIDPP_POLL_SLEEP_MS: u64 = 2;

const FEATURE_I_FEATURE_SET: u16 = 0x0001;
const FEATURE_MX4_HAPTIC: u16 = 0x19B0;
const FEATURE_MX4_HAPTIC_ALT: u16 = 0x0B4E;

#[derive(Debug, Clone)]
struct DeviceInfo {
    path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CursorPosition {
    x: i32,
    y: i32,
}

#[derive(Clone, Copy, Debug)]
struct X11MonitorInfo {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[derive(Clone, Copy)]
enum HapticEvent {
    MenuAppear,
    SliceChange,
    Confirm,
    Invalid,
}

impl HapticEvent {
    fn from_str(value: &str) -> Option<Self> {
        match value {
            "menu_appear" => Some(Self::MenuAppear),
            "slice_change" => Some(Self::SliceChange),
            "confirm" => Some(Self::Confirm),
            "invalid" => Some(Self::Invalid),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum HapticPattern {
    DampStateChange,
    SubtleCollision,
    SharpStateChange,
    AngryAlert,
}

#[derive(Clone, Copy, Debug)]
enum ConnectionType {
    Usb,
    Bolt,
    Unifying,
    Bluetooth,
}

impl HapticPattern {
    fn to_id(self) -> u8 {
        match self {
            Self::SharpStateChange => 0x00,
            Self::DampStateChange => 0x01,
            Self::SubtleCollision => 0x04,
            Self::AngryAlert => 0x06,
        }
    }
}

struct HidppDevice {
    device: File,
    device_index: u8,
    feature_table: HashMap<u16, u8>,
    mx4_haptic_supported: bool,
}

struct HapticBackend {
    device: Option<HidppDevice>,
    last_emit: Option<Instant>,
    last_connect_attempt: Option<Instant>,
    last_direct_fallback_attempt: Option<Instant>,
}

impl HapticBackend {
    fn new() -> Self {
        Self {
            device: None,
            last_emit: None,
            last_connect_attempt: None,
            last_direct_fallback_attempt: None,
        }
    }

    fn ensure_connected(&mut self) {
        if self.device.is_some() {
            return;
        }

        if let Some(last_attempt) = self.last_connect_attempt
            && last_attempt.elapsed() < HAPTIC_RECONNECT_COOLDOWN
        {
            return;
        }

        self.last_connect_attempt = Some(Instant::now());
        self.device = HidppDevice::open();
    }

    fn trigger(&mut self, event: HapticEvent) {
        // Small debounce to avoid flooding on quick hover updates.
        if let Some(last) = self.last_emit
            && last.elapsed() < Duration::from_millis(16)
        {
            return;
        }

        let pattern = match event {
            HapticEvent::MenuAppear => HapticPattern::DampStateChange,
            HapticEvent::SliceChange => HapticPattern::SubtleCollision,
            HapticEvent::Confirm => HapticPattern::SharpStateChange,
            HapticEvent::Invalid => HapticPattern::AngryAlert,
        };

        // Prioritize immediate feedback path first.
        let fallback_allowed = self
            .last_direct_fallback_attempt
            .map(|ts| ts.elapsed() >= HAPTIC_DIRECT_FALLBACK_COOLDOWN)
            .unwrap_or(true);
        if fallback_allowed {
            self.last_direct_fallback_attempt = Some(Instant::now());
            if try_direct_hidraw_haptic(pattern) {
                self.last_emit = Some(Instant::now());
                return;
            }
        }

        self.ensure_connected();
        let failed = if let Some(device) = &mut self.device {
            device.send_haptic_pattern(pattern).is_err()
        } else {
            true
        };

        if failed {
            // Drop stale handle and reconnect lazily on next request.
            self.device = None;
            self.last_connect_attempt = Instant::now().checked_sub(HAPTIC_RECONNECT_COOLDOWN);
        } else {
            self.last_emit = Some(Instant::now());
        }
    }
}

fn try_direct_hidraw_haptic(pattern: HapticPattern) -> bool {
    let candidates = find_all_hidpp_candidates();
    for (dev_path, conn_type) in candidates {
        let index_candidates: &[u8] = match conn_type {
            ConnectionType::Bolt => &[0x02, 0x01, 0x03, 0x04, 0x05, 0x06, 0xFF],
            ConnectionType::Unifying => &[0x01, 0x02, 0x03, 0x04, 0xFF],
            ConnectionType::Usb | ConnectionType::Bluetooth => &[0xFF],
        };

        for &device_index in index_candidates {
            let Ok(mut file) = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&dev_path)
            else {
                continue;
            };

            let mut request = [0u8; 7];
            request[0] = HIDPP_SHORT_REPORT;
            request[1] = device_index;
            request[2] = HIDPP_HAPTIC_FEATURE_INDEX;
            request[3] = (HIDPP_HAPTIC_FUNCTION << 4) | HIDPP_HAPTIC_SW_ID;
            request[4] = pattern.to_id();

            if file.write_all(&request).is_ok() {
                return true;
            }
        }
    }

    false
}

impl HidppDevice {
    fn open() -> Option<Self> {
        let candidates = find_all_hidpp_candidates();

        for (dev_path, conn_type) in candidates {
            let index_candidates: &[u8] = match conn_type {
                // Slot 0x02 is common, but receivers may assign other slots.
                ConnectionType::Bolt => &[0x02, 0x01, 0x03, 0x04, 0x05, 0x06, 0xFF],
                ConnectionType::Unifying => &[0x01, 0x02, 0x03, 0x04, 0xFF],
                ConnectionType::Usb | ConnectionType::Bluetooth => &[0xFF],
            };

            for &device_index in index_candidates {
                let file = match std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&dev_path)
                {
                    Ok(file) => file,
                    Err(_error) => {
                        break;
                    }
                };

                let mut hidpp = Self {
                    device: file,
                    device_index,
                    feature_table: HashMap::new(),
                    mx4_haptic_supported: false,
                };

                if !hidpp.validate_hidpp20() {
                    continue;
                }

                hidpp.enumerate_features();
                if !hidpp.mx4_haptic_supported {
                    continue;
                }
                return Some(hidpp);
            }
        }

        None
    }

    fn drain_buffer(&mut self) {
        let mut drain_buf = [0u8; 64];
        loop {
            match self.device.read(&mut drain_buf) {
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    fn hidpp_request(&mut self, feature_index: u8, function: u8, params: &[u8]) -> Option<Vec<u8>> {
        self.drain_buffer();

        let mut request = [0u8; 7];
        request[0] = HIDPP_SHORT_REPORT;
        request[1] = self.device_index;
        request[2] = feature_index;
        request[3] = (function << 4) | HIDPP_SOFTWARE_ID;

        let param_len = params.len().min(3);
        request[4..4 + param_len].copy_from_slice(&params[..param_len]);

        if self.device.write_all(&request).is_err() {
            return None;
        }

        let mut response = [0u8; 20];
        let mut attempts = 0;

        while attempts < HIDPP_POLL_ATTEMPTS {
            match self.device.read(&mut response) {
                Ok(len) if len >= 7 => {
                    let resp_function = (response[3] >> 4) & 0x0F;
                    let resp_sw_id = response[3] & 0x0F;

                    if response[0] == HIDPP_SHORT_REPORT || response[0] == HIDPP_LONG_REPORT {
                        // Match the exact request tuple, as done in juhradial.
                        if response[1] == self.device_index
                            && response[2] == feature_index
                            && resp_function == function
                            && resp_sw_id == HIDPP_SOFTWARE_ID
                        {
                            return Some(response[..len].to_vec());
                        }

                        // HID++ 2.0 error response format.
                        if response[2] == 0xFF {
                            return None;
                        }

                        // Legacy HID++ error response.
                        if response[2] == 0x8F {
                            return None;
                        }
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => return None,
            }
            attempts += 1;
            thread::sleep(Duration::from_millis(HIDPP_POLL_SLEEP_MS));
        }
        None
    }

    fn validate_hidpp20(&mut self) -> bool {
        let params = [0x00, 0x00, 0xAA];
        if let Some(response) =
            self.hidpp_request(HIDPP_ROOT_FEATURE_INDEX, HIDPP_PING_FUNCTION, &params)
        {
            // juhradial expects echoed ping byte in param3.
            return response.len() >= 7 && response[6] == 0xAA;
        }
        false
    }

    fn get_feature_index(&mut self, feature_id: u16) -> Option<u8> {
        let params = [(feature_id >> 8) as u8, (feature_id & 0xFF) as u8, 0];
        self.hidpp_request(HIDPP_ROOT_FEATURE_INDEX, 0x00, &params)
            .and_then(|resp| {
                if resp.len() >= 5 {
                    let index = resp[4];
                    if index == 0 { None } else { Some(index) }
                } else {
                    None
                }
            })
    }

    fn enumerate_features(&mut self) {
        let Some(feature_set_index) = self.get_feature_index(FEATURE_I_FEATURE_SET) else {
            return;
        };

        let feature_count = match self.hidpp_request(feature_set_index, 0x00, &[]) {
            Some(resp) if resp.len() >= 5 => resp[4],
            _ => return,
        };

        for i in 0..feature_count {
            let Some(resp) = self.hidpp_request(feature_set_index, 0x01, &[i, 0, 0]) else {
                continue;
            };
            if resp.len() < 6 {
                continue;
            }
            let feature_id = (u16::from(resp[4]) << 8) | u16::from(resp[5]);
            self.feature_table.insert(feature_id, i);

            if feature_id == FEATURE_MX4_HAPTIC || feature_id == FEATURE_MX4_HAPTIC_ALT {
                self.mx4_haptic_supported = true;
            }
        }
    }

    fn send_haptic_pattern(&mut self, pattern: HapticPattern) -> Result<(), io::Error> {
        // This is the exact packet format used by juhradial/mx4notifications.
        self.drain_buffer();
        let mut request = [0u8; 7];
        request[0] = HIDPP_SHORT_REPORT;
        request[1] = self.device_index;
        request[2] = HIDPP_HAPTIC_FEATURE_INDEX;
        request[3] = (HIDPP_HAPTIC_FUNCTION << 4) | HIDPP_HAPTIC_SW_ID;
        request[4] = pattern.to_id();
        self.device.write_all(&request)
    }
}

fn find_all_hidpp_candidates() -> Vec<(PathBuf, ConnectionType)> {
    let hidraw_dir = PathBuf::from("/sys/class/hidraw");
    if !hidraw_dir.exists() {
        return Vec::new();
    }

    let mut candidates: Vec<(PathBuf, String, ConnectionType)> = Vec::new();
    let Ok(entries) = fs::read_dir(&hidraw_dir) else {
        return Vec::new();
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let uevent_path = path.join("device/uevent");
        let Ok(uevent) = fs::read_to_string(&uevent_path) else {
            continue;
        };

        if !uevent.contains("046D") && !uevent.contains("046d") {
            continue;
        }

        let conn_type = if uevent.contains("C548") || uevent.contains("c548") {
            ConnectionType::Bolt
        } else if uevent.contains("C52B") || uevent.contains("c52b") {
            ConnectionType::Unifying
        } else if uevent.contains("B034") || uevent.contains("b034") {
            ConnectionType::Usb
        } else if uevent.contains("input2") {
            ConnectionType::Bluetooth
        } else {
            continue;
        };

        let Some(name) = path.file_name() else {
            continue;
        };
        let dev_path = PathBuf::from("/dev").join(name);
        candidates.push((dev_path, uevent, conn_type));
    }

    candidates.sort_by(|a, b| {
        let a_input2 = a.1.contains("input2");
        let b_input2 = b.1.contains("input2");
        b_input2.cmp(&a_input2)
    });

    candidates
        .into_iter()
        .map(|(path, _, conn_type)| (path, conn_type))
        .collect()
}

struct HapticsDbusService {
    backend: Arc<Mutex<HapticBackend>>,
}

#[interface(name = "org.kde.juhradialmx.Daemon")]
impl HapticsDbusService {
    async fn trigger_haptic(&self, event: &str) -> fdo::Result<()> {
        let Some(parsed) = HapticEvent::from_str(event) else {
            return Ok(());
        };

        if let Ok(mut backend) = self.backend.lock() {
            backend.trigger(parsed);
        }

        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    start_embedded_haptics_backend();

    let mut child: Option<Child> = None;

    loop {
        let device_info = match find_mx_master_device() {
            Ok(info) => info,
            Err(_error) => {
                thread::sleep(RETRY_DELAY);
                continue;
            }
        };

        match listen_for_gesture_button(&device_info.path, &mut child) {
            Ok(()) => {
                thread::sleep(RETRY_DELAY);
            }
            Err(_error) => {
                thread::sleep(RETRY_DELAY);
            }
        }
    }
}

fn start_embedded_haptics_backend() {
    thread::spawn(|| {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(_error) => {
                return;
            }
        };

        runtime.block_on(async {
            let backend = Arc::new(Mutex::new(HapticBackend::new()));
            if let Ok(mut backend) = backend.lock() {
                backend.ensure_connected();
            }

            let service = HapticsDbusService { backend };
            let builder = match zbus::connection::Builder::session() {
                Ok(builder) => builder,
                Err(_error) => {
                    return;
                }
            };
            let builder = match builder.name("org.kde.juhradialmx") {
                Ok(builder) => builder,
                Err(_error) => {
                    return;
                }
            };
            let builder = match builder.serve_at("/org/kde/juhradialmx/Daemon", service) {
                Ok(builder) => builder,
                Err(_error) => {
                    return;
                }
            };
            let connection = match builder.build().await {
                Ok(connection) => connection,
                Err(_error) => {
                    return;
                }
            };

            let _ = connection.unique_name();
            std::future::pending::<()>().await;
        });
    });
}

fn find_mx_master_device() -> Result<DeviceInfo, String> {
    let entries =
        fs::read_dir(INPUT_DIR).map_err(|error| format!("no se pudo leer {INPUT_DIR}: {error}"))?;

    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !file_name.starts_with("event") {
            continue;
        }

        let Ok(device) = Device::open(&path) else {
            continue;
        };

        let input_id = device.input_id();
        let vendor_id = input_id.vendor();
        let product_id = input_id.product();
        if vendor_id != LOGITECH_VENDOR_ID || !MX_MASTER_4_PRODUCT_IDS.contains(&product_id) {
            continue;
        }

        let has_gesture_button = device
            .supported_keys()
            .is_some_and(|keys| keys.iter().any(|key| key.code() == GESTURE_BUTTON_CODE));
        if !has_gesture_button {
            continue;
        }

        return Ok(DeviceInfo { path });
    }

    Err("no se encontro un MX Master compatible con boton gesture/action ring".into())
}

fn listen_for_gesture_button(path: &Path, child: &mut Option<Child>) -> io::Result<()> {
    let mut device = Device::open(path)?;
    let mut virtual_device = create_passthrough_device(&device)?;
    device.grab()?;

    let mut gesture_pressed = false;
    let mut workspaces_pressed = false;
    let mut pending_events = Vec::new();

    loop {
        for event in device.fetch_events()? {
            match event.destructure() {
                EventSummary::Key(_, key_code, value) => {
                    let code = key_code.code();

                    if code == GESTURE_BUTTON_CODE {
                        match value {
                            1 => {
                                if !gesture_pressed {
                                    gesture_pressed = true;
                                }
                            }
                            0 => {
                                if gesture_pressed {
                                    launch_radial(child)?;
                                }
                                gesture_pressed = false;
                            }
                            _ => {}
                        }

                        continue;
                    }

                    if code == WORKSPACES_BUTTON_CODE {
                        match value {
                            1 => {
                                if !workspaces_pressed {
                                    workspaces_pressed = true;
                                    launch_workspaces()?;
                                }
                            }
                            0 => {
                                workspaces_pressed = false;
                            }
                            _ => {}
                        }

                        continue;
                    }
                }
                EventSummary::Synchronization(_, SynchronizationCode::SYN_REPORT, _) => {
                    if !pending_events.is_empty() {
                        virtual_device.emit(&pending_events)?;
                        pending_events.clear();
                    }
                    continue;
                }
                EventSummary::Synchronization(_, SynchronizationCode::SYN_DROPPED, _) => {
                    pending_events.clear();
                    continue;
                }
                _ => {}
            }

            if event.event_type() == EventType::SYNCHRONIZATION {
                continue;
            }

            pending_events.push(event);
        }
    }
}

fn create_passthrough_device(device: &Device) -> io::Result<VirtualDevice> {
    let name = format!(
        "{} passthrough",
        device.name().unwrap_or("Logitech MX Master")
    );

    let mut builder = VirtualDevice::builder()?
        .name(&name)
        .input_id(device.input_id());

    builder = builder.with_properties(device.properties())?;

    if let Some(keys) = device.supported_keys() {
        let filtered_keys: AttributeSet<KeyCode> = keys
            .iter()
            .filter(|key| key.code() != GESTURE_BUTTON_CODE && key.code() != WORKSPACES_BUTTON_CODE)
            .collect();
        builder = builder.with_keys(&filtered_keys)?;
    }

    if let Some(relative_axes) = device.supported_relative_axes() {
        let relative_axes: AttributeSet<RelativeAxisCode> = relative_axes.iter().collect();
        builder = builder.with_relative_axes(&relative_axes)?;
    }

    if let Some(misc) = device.misc_properties() {
        builder = builder.with_msc(misc)?;
    }

    builder.build()
}

fn launch_radial(child: &mut Option<Child>) -> io::Result<()> {
    if let Some(existing) = child.as_mut() {
        match existing.try_wait()? {
            None => {
                return Ok(());
            }
            Some(_) => {
                *child = None;
            }
        }
    }

    let command = resolve_radial_command();

    let mut process = Command::new(&command[0]);
    if command.len() > 1 {
        process.args(&command[1..]);
    }

    if is_cosmic_session() {
        // COSMIC may not provide a reliable global cursor position, but passing monitor
        // context still helps the overlay spawn on the expected output.
        if let Some(cursor_position) = get_cursor_position()
            && let Some(monitor) = get_x11_monitor_for_cursor(cursor_position)
        {
            let rel_x = (cursor_position.x - monitor.x).clamp(0, monitor.width.saturating_sub(1));
            let rel_y = (cursor_position.y - monitor.y).clamp(0, monitor.height.saturating_sub(1));

            process.env("RADIAL_MENU_CURSOR_X", cursor_position.x.to_string());
            process.env("RADIAL_MENU_CURSOR_Y", cursor_position.y.to_string());
            process.env("RADIAL_MENU_MONITOR_X", monitor.x.to_string());
            process.env("RADIAL_MENU_MONITOR_Y", monitor.y.to_string());
            process.env("RADIAL_MENU_MONITOR_REL_X", rel_x.to_string());
            process.env("RADIAL_MENU_MONITOR_REL_Y", rel_y.to_string());
            process.env("RADIAL_MENU_MONITOR_WIDTH", monitor.width.to_string());
            process.env("RADIAL_MENU_MONITOR_HEIGHT", monitor.height.to_string());
        }
    } else if let Some(cursor_position) = get_cursor_position() {
        process.env("RADIAL_MENU_CURSOR_X", cursor_position.x.to_string());
        process.env("RADIAL_MENU_CURSOR_Y", cursor_position.y.to_string());
        if let Some(monitor) = get_x11_monitor_for_cursor(cursor_position) {
            process.env("RADIAL_MENU_MONITOR_X", monitor.x.to_string());
            process.env("RADIAL_MENU_MONITOR_Y", monitor.y.to_string());
            process.env(
                "RADIAL_MENU_MONITOR_REL_X",
                (cursor_position.x - monitor.x).to_string(),
            );
            process.env(
                "RADIAL_MENU_MONITOR_REL_Y",
                (cursor_position.y - monitor.y).to_string(),
            );
            process.env("RADIAL_MENU_MONITOR_WIDTH", monitor.width.to_string());
            process.env("RADIAL_MENU_MONITOR_HEIGHT", monitor.height.to_string());
        }
    }

    let spawned = process.spawn()?;
    *child = Some(spawned);
    Ok(())
}

fn get_cursor_position() -> Option<CursorPosition> {
    if is_cosmic_session() {
        return get_cursor_position_xwayland_synced().or_else(get_cursor_position_xwayland);
    }

    get_cursor_position_xwayland()
}

fn get_cursor_position_xwayland() -> Option<CursorPosition> {
    let xlib = xlib::Xlib::open().ok()?;
    unsafe {
        let display = (xlib.XOpenDisplay)(ptr::null());
        if display.is_null() {
            return None;
        }

        let root = (xlib.XDefaultRootWindow)(display);
        let result = query_pointer(&xlib, display, root);
        (xlib.XCloseDisplay)(display);
        result
    }
}

fn get_cursor_position_xwayland_synced() -> Option<CursorPosition> {
    env::var("DISPLAY").ok()?;

    let xlib = xlib::Xlib::open().ok()?;
    unsafe {
        let display = (xlib.XOpenDisplay)(ptr::null());
        if display.is_null() {
            return None;
        }

        let screen = (xlib.XDefaultScreen)(display);
        let root = (xlib.XDefaultRootWindow)(display);
        let width = (xlib.XDisplayWidth)(display, screen) as u32;
        let height = (xlib.XDisplayHeight)(display, screen) as u32;

        let sync_window = create_sync_window(&xlib, display, root, screen, width, height);
        let stale = query_pointer(&xlib, display, root);

        (xlib.XMapWindow)(display, sync_window);
        (xlib.XSync)(display, 0);

        let deadline = Instant::now() + Duration::from_millis(350);
        let change_deadline = Instant::now() + Duration::from_millis(120);
        let mut fresh = stale;

        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(4));
            let current = query_pointer(&xlib, display, root);
            if current.is_none() {
                continue;
            }

            fresh = current;
            if stale.is_some() && current != stale {
                break;
            }
            if Instant::now() >= change_deadline {
                break;
            }
        }

        (xlib.XUnmapWindow)(display, sync_window);
        (xlib.XSync)(display, 0);
        (xlib.XDestroyWindow)(display, sync_window);
        (xlib.XCloseDisplay)(display);

        fresh
    }
}

unsafe fn create_sync_window(
    xlib: &xlib::Xlib,
    display: *mut xlib::Display,
    root: xlib::Window,
    screen: i32,
    width: u32,
    height: u32,
) -> xlib::Window {
    let mut visual_info: xlib::XVisualInfo = unsafe { std::mem::zeroed() };
    if unsafe { (xlib.XMatchVisualInfo)(display, screen, 32, xlib::TrueColor, &mut visual_info) }
        != 0
    {
        let colormap =
            unsafe { (xlib.XCreateColormap)(display, root, visual_info.visual, xlib::AllocNone) };
        let mut attrs: xlib::XSetWindowAttributes = unsafe { std::mem::zeroed() };
        attrs.background_pixel = 0;
        attrs.border_pixel = 0;
        attrs.override_redirect = 1;
        attrs.colormap = colormap;

        return unsafe {
            (xlib.XCreateWindow)(
                display,
                root,
                0,
                0,
                width,
                height,
                0,
                32,
                xlib::InputOutput as u32,
                visual_info.visual,
                xlib::CWBackPixel
                    | xlib::CWBorderPixel
                    | xlib::CWOverrideRedirect
                    | xlib::CWColormap,
                &mut attrs,
            )
        };
    }

    let window = unsafe { (xlib.XCreateSimpleWindow)(display, root, 0, 0, width, height, 0, 0, 0) };
    let mut attrs: xlib::XSetWindowAttributes = unsafe { std::mem::zeroed() };
    attrs.override_redirect = 1;
    unsafe {
        (xlib.XChangeWindowAttributes)(display, window, xlib::CWOverrideRedirect, &mut attrs)
    };
    window
}

unsafe fn query_pointer(
    xlib: &xlib::Xlib,
    display: *mut xlib::Display,
    root: xlib::Window,
) -> Option<CursorPosition> {
    let mut root_return: xlib::Window = 0;
    let mut child_return: xlib::Window = 0;
    let mut root_x = 0;
    let mut root_y = 0;
    let mut win_x = 0;
    let mut win_y = 0;
    let mut mask = 0;

    let result = unsafe {
        (xlib.XQueryPointer)(
            display,
            root,
            &mut root_return,
            &mut child_return,
            &mut root_x,
            &mut root_y,
            &mut win_x,
            &mut win_y,
            &mut mask,
        )
    };

    if result == 0 {
        return None;
    }

    Some(CursorPosition {
        x: root_x,
        y: root_y,
    })
}

fn resolve_radial_command() -> Vec<OsString> {
    if let Ok(command) = env::var("RADIAL_MENU_COMMAND") {
        let parts: Vec<OsString> = command.split_whitespace().map(OsString::from).collect();
        if !parts.is_empty() {
            return parts;
        }
    }

    if let Ok(current_exe) = env::current_exe() {
        let sibling = current_exe.with_file_name("radial-menu");
        if sibling.exists() {
            return vec![sibling.into_os_string()];
        }
    }

    vec![OsString::from("radial-menu")]
}

fn launch_workspaces() -> io::Result<()> {
    if !is_cosmic_session() {
        return Ok(());
    }

    let command = resolve_workspaces_command();

    let mut process = Command::new(&command[0]);
    if command.len() > 1 {
        process.args(&command[1..]);
    }

    let _ = process.spawn()?;
    Ok(())
}

fn resolve_workspaces_command() -> Vec<OsString> {
    if let Ok(command) = env::var("COSMIC_WORKSPACES_COMMAND") {
        let parts: Vec<OsString> = command.split_whitespace().map(OsString::from).collect();
        if !parts.is_empty() {
            return parts;
        }
    }

    vec![OsString::from("cosmic-workspaces")]
}

fn get_x11_monitor_for_cursor(cursor_position: CursorPosition) -> Option<X11MonitorInfo> {
    let monitors = get_x11_monitors()?;

    monitors
        .into_iter()
        .find(|monitor| {
            cursor_position.x >= monitor.x
                && cursor_position.x < monitor.x + monitor.width
                && cursor_position.y >= monitor.y
                && cursor_position.y < monitor.y + monitor.height
        })
        .or_else(|| {
            get_x11_monitors()?.into_iter().min_by_key(|monitor| {
                let dx = axis_distance(cursor_position.x, monitor.x, monitor.x + monitor.width);
                let dy = axis_distance(cursor_position.y, monitor.y, monitor.y + monitor.height);
                let dx = i64::from(dx);
                let dy = i64::from(dy);
                dx * dx + dy * dy
            })
        })
}

fn get_x11_monitors() -> Option<Vec<X11MonitorInfo>> {
    env::var("DISPLAY").ok()?;

    let output = Command::new("xrandr")
        .arg("--listactivemonitors")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8(output.stdout).ok()?;
    let mut monitors = Vec::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Monitors:") {
            continue;
        }

        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }

        let geometry = parts[2];
        let (width, height, x, y) = parse_xrandr_geometry(geometry)?;

        monitors.push(X11MonitorInfo {
            x,
            y,
            width,
            height,
        });
    }

    if monitors.is_empty() {
        None
    } else {
        Some(monitors)
    }
}

fn parse_xrandr_geometry(geometry: &str) -> Option<(i32, i32, i32, i32)> {
    let mut parts = geometry.split('+');
    let size_part = parts.next()?;
    let x = parts.next()?.parse::<i32>().ok()?;
    let y = parts.next()?.parse::<i32>().ok()?;

    let mut size_parts = size_part.split('x');
    let width = size_parts.next()?.split('/').next()?.parse::<i32>().ok()?;
    let height = size_parts.next()?.split('/').next()?.parse::<i32>().ok()?;

    Some((width, height, x, y))
}

fn axis_distance(value: i32, start: i32, end: i32) -> i32 {
    if value < start {
        start - value
    } else if value >= end {
        value - end + 1
    } else {
        0
    }
}
