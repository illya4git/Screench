//! The resident process: a hidden window that owns the global hotkeys and
//! the tray icon, and the loop that turns their messages into actions.
//!
//! The window procedure only translates messages into `Event`s on a queue;
//! the main loop handles them. Modal loops (an open tray menu) dispatch
//! straight to the window procedure, so this keeps all real work in one
//! place and free of re-entrancy.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use anyhow::{Result, bail};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::INFINITE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, EndMenu, FindWindowW, KillTimer, MSG, MsgWaitForMultipleObjects, PM_REMOVE,
    PeekMessageW, PostMessageW, QS_ALLINPUT, RegisterClassW, RegisterWindowMessageW, SetTimer,
    TranslateMessage, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DISPLAYCHANGE, WM_HOTKEY, WM_QUIT,
    WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::config::{self, Action, Config};
use crate::errors;
use crate::output::{Shot, Worker};
use crate::state::Corners;
use crate::win::menu::{self, Item};
use crate::win::tray::{Tray, WM_APP_TRAY};
use crate::win::{capture, shell};

const WINDOW_CLASS: PCWSTR = w!("Screench.HiddenWindow");
/// Posted by `screench.exe --quit` to the running instance.
const WM_APP_QUIT: u32 = WM_APP + 1;
const RELOAD_TIMER: usize = 1;
/// Editors often write a file in several steps; wait for them to finish.
const RELOAD_DEBOUNCE_MS: u32 = 300;

const CMD_SETTINGS: u32 = 1;
const CMD_OPEN_LOG: u32 = 2;
const CMD_CLEAR_ERRORS: u32 = 3;
const CMD_QUIT: u32 = 4;

const MENU_MESSAGE_CHARS: usize = 80;

/// `NIN_SELECT | NINF_KEY`: icon activated with the keyboard (macro in the SDK).
const NIN_KEYSELECT: u32 = NIN_SELECT | 0x1;

#[derive(Debug)]
enum Event {
    Hotkey(Action),
    TrayMenu { x: i32, y: i32 },
    TrayRefresh,
    TrayRecreate,
    ReloadConfig,
    Quit,
}

thread_local! {
    static EVENTS: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
}

/// Broadcast by Explorer when the taskbar is (re)created; icons must be re-added.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

fn push(event: Event) {
    EVENTS.with(|q| q.borrow_mut().push_back(event));
}

fn pop() -> Option<Event> {
    EVENTS.with(|q| q.borrow_mut().pop_front())
}

fn loword(v: usize) -> u32 {
    (v & 0xFFFF) as u32
}

fn signed_words(v: usize) -> (i32, i32) {
    (
        (v & 0xFFFF) as u16 as i16 as i32,
        ((v >> 16) & 0xFFFF) as u16 as i16 as i32,
    )
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
    match msg {
        WM_HOTKEY => {
            if let Some(action) = action_for_id(wparam.0) {
                push(Event::Hotkey(action));
            }
        }
        WM_APP_TRAY => {
            // NOTIFYICON_VERSION_4: event in LOWORD(lParam), anchor point in wParam.
            match loword(lparam.0 as usize) {
                // Any click, or keyboard activation, opens the menu.
                NIN_SELECT | NIN_KEYSELECT | WM_CONTEXTMENU => {
                    let (x, y) = signed_words(wparam.0);
                    push(Event::TrayMenu { x, y });
                }
                _ => {}
            }
        }
        WM_TIMER if wparam.0 == RELOAD_TIMER => push(Event::ReloadConfig),
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
            push(Event::TrayRefresh);
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        // Sent by `taskkill` without /F and at sign-out: exit cleanly.
        WM_APP_QUIT | WM_CLOSE => {
            push(Event::Quit);
            // An open tray menu runs its own loop; end it so we quit now.
            unsafe {
                let _ = EndMenu();
            }
        }
        m if m != 0 && m == taskbar_created => push(Event::TrayRecreate),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

/// A never-shown top-level window. Not message-only: those miss the
/// broadcasts (theme change, taskbar re-creation) the tray depends on.
fn create_hidden_window() -> Result<HWND> {
    unsafe {
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            bail!(
                "RegisterClass failed: {}",
                windows::core::Error::from_thread()
            );
        }
        Ok(CreateWindowExW(
            WS_EX_TOOLWINDOW,
            WINDOW_CLASS,
            w!("Screench"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?)
    }
}

/// Ask a running instance to exit. Returns false if none is running.
pub fn post_quit_to_running() -> Result<bool> {
    unsafe {
        let Ok(hwnd) = FindWindowW(WINDOW_CLASS, None) else {
            return Ok(false);
        };
        PostMessageW(Some(hwnd), WM_APP_QUIT, WPARAM(0), LPARAM(0))?;
        Ok(true)
    }
}

fn hotkey_id(action: Action) -> i32 {
    Action::ALL.iter().position(|a| *a == action).unwrap() as i32 + 1
}

fn action_for_id(id: usize) -> Option<Action> {
    id.checked_sub(1).and_then(|i| Action::ALL.get(i)).copied()
}

/// Watches the config folder; each change re-arms a debounce timer.
struct ConfigWatch(HANDLE);

impl ConfigWatch {
    fn new(dir: &Path) -> Result<ConfigWatch> {
        let h = unsafe {
            FindFirstChangeNotificationW(
                &HSTRING::from(dir.as_os_str()),
                false,
                FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME,
            )?
        };
        Ok(ConfigWatch(h))
    }

    fn rearm(&self) {
        unsafe {
            let _ = FindNextChangeNotification(self.0);
        }
    }
}

impl Drop for ConfigWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = FindCloseChangeNotification(self.0);
        }
    }
}

struct App {
    hwnd: HWND,
    config_path: PathBuf,
    log_path: PathBuf,
    /// Text of the config last read, applied or not; reload only on change.
    config_text: Option<String>,
    config: Config,
    registered: Vec<i32>,
    corners: Corners,
    worker: Worker,
    tray: Option<Tray>,
}

impl App {
    fn register_hotkeys(&mut self) {
        let bindings = match self.config.hotkeys.parse() {
            Ok(b) => b,
            Err(e) => {
                tracing::error!("hotkeys not registered: {e:#}");
                return;
            }
        };
        for (action, hk) in bindings {
            let id = hotkey_id(action);
            let mods = HOT_KEY_MODIFIERS(hk.mods) | MOD_NOREPEAT;
            match unsafe { RegisterHotKey(Some(self.hwnd), id, mods, hk.vk) } {
                Ok(()) => {
                    tracing::info!("hotkey {} = {hk}", action.name());
                    self.registered.push(id);
                }
                Err(e) => tracing::error!(
                    "hotkey {} = {hk} is taken by another app or Windows: {}",
                    action.name(),
                    e.message()
                ),
            }
        }
    }

    fn unregister_hotkeys(&mut self) {
        for id in self.registered.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), id);
            }
        }
    }

    /// Apply the config file if its text changed since the last read.
    fn reload_config(&mut self, startup: bool) {
        let text = match config::read(&self.config_path) {
            Ok(t) => t,
            Err(e) => {
                tracing::error!("config not loaded: {e:#}");
                return;
            }
        };
        if self.config_text.as_deref() == Some(text.as_str()) {
            return;
        }
        self.config_text = Some(text);
        let parsed = config::parse(self.config_text.as_deref().unwrap());
        match parsed {
            Ok(new) => {
                let hotkeys_changed = new.hotkeys != self.config.hotkeys;
                self.config = new;
                if hotkeys_changed || startup {
                    self.unregister_hotkeys();
                    self.register_hotkeys();
                }
                if !startup {
                    tracing::info!("config reloaded");
                }
            }
            Err(e) if startup => {
                tracing::error!("config error, using defaults: {e:#}");
                self.register_hotkeys();
            }
            Err(e) => tracing::error!("config change not applied: {e:#}"),
        }
    }

    fn handle(&mut self, event: Event) -> bool {
        match event {
            Event::Hotkey(action) => self.on_hotkey(action),
            Event::TrayMenu { x, y } => return self.show_menu(x, y),
            Event::TrayRefresh => {
                if let Some(tray) = &mut self.tray
                    && let Err(e) = tray.refresh()
                {
                    tracing::error!("updating tray icon failed: {e:#}");
                }
            }
            Event::TrayRecreate => self.ensure_tray(true),
            Event::ReloadConfig => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), RELOAD_TIMER);
                }
                self.reload_config(false);
            }
            Event::Quit => {
                tracing::info!("quit requested");
                return false;
            }
        }
        true
    }

    fn ensure_tray(&mut self, taskbar_recreated: bool) {
        let result = match &mut self.tray {
            Some(tray) if taskbar_recreated => tray.add(),
            Some(_) => Ok(()),
            None => Tray::new(self.hwnd).map(|t| self.tray = Some(t)),
        };
        if let Err(e) = result {
            // Explorer may not be up yet; TaskbarCreated will bring us back.
            tracing::warn!("tray icon not shown: {e:#}");
        }
    }

    /// Launch the settings window as its own process (it focuses an
    /// already-open one itself).
    fn open_settings(&mut self) {
        let result = std::env::current_exe().and_then(|exe| {
            // We were just clicked, so we may hand foreground rights on.
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            std::process::Command::new(exe).arg("--settings").spawn()
        });
        if let Err(e) = result {
            tracing::error!("opening settings failed: {e}");
        }
    }

    fn menu_items(&self) -> Vec<Item> {
        let recent = errors::recent();
        let mut error_items: Vec<Item> = if recent.is_empty() {
            vec![Item::Disabled("No recent errors".into())]
        } else {
            recent
                .iter()
                .map(|e| {
                    Item::Info(format!(
                        "{}\t{}",
                        menu_text(&e.message),
                        e.time.format("%H:%M")
                    ))
                })
                .collect()
        };
        error_items.push(Item::Separator);
        error_items.push(Item::Command {
            id: CMD_OPEN_LOG,
            text: "Open log file".into(),
        });
        if !recent.is_empty() {
            error_items.push(Item::Command {
                id: CMD_CLEAR_ERRORS,
                text: "Clear".into(),
            });
        }
        let errors_label = if recent.is_empty() {
            "Recent errors".to_string()
        } else {
            format!("Recent errors ({})", recent.len())
        };
        vec![
            Item::Command {
                id: CMD_SETTINGS,
                text: "Settings…".into(),
            },
            Item::Submenu(errors_label, error_items),
            Item::Separator,
            Item::Command {
                id: CMD_QUIT,
                text: "Quit".into(),
            },
        ]
    }

    fn show_menu(&mut self, x: i32, y: i32) -> bool {
        let chosen = match menu::track(self.hwnd, &self.menu_items(), x, y) {
            Ok(c) => c,
            Err(e) => {
                tracing::error!("showing tray menu failed: {e:#}");
                return true;
            }
        };
        match chosen {
            Some(CMD_SETTINGS) => self.open_settings(),
            Some(CMD_OPEN_LOG) => {
                if let Err(e) = shell::open(&self.log_path) {
                    tracing::error!("opening log failed: {e:#}");
                }
            }
            Some(CMD_CLEAR_ERRORS) => errors::clear(),
            Some(CMD_QUIT) => {
                tracing::info!("quit from tray");
                return false;
            }
            _ => {}
        }
        true
    }

    fn on_hotkey(&mut self, action: Action) {
        match action {
            Action::CornerA | Action::CornerB => match capture::cursor_pos() {
                Ok(p) => {
                    if action == Action::CornerA {
                        self.corners.set_a(p);
                    } else {
                        self.corners.set_b(p);
                    }
                    tracing::info!("{} at ({}, {})", action.name(), p.x, p.y);
                }
                Err(e) => tracing::error!("reading cursor position failed: {e}"),
            },
            Action::Capture => {
                if let Err(e) = self.capture() {
                    tracing::error!("capture skipped: {e:#}");
                }
            }
        }
    }

    fn capture(&mut self) -> Result<()> {
        let requested = self.corners.region()?;
        let screen = capture::virtual_screen();
        let Some(region) = requested.intersect(&screen) else {
            bail!("region {requested:?} is outside the screen {screen:?}");
        };
        let taken = chrono::Local::now();
        let started = Instant::now();
        let image = capture::capture(region)?;
        tracing::info!(
            "captured {}x{} at ({}, {}) in {} ms",
            region.width,
            region.height,
            region.left,
            region.top,
            started.elapsed().as_millis()
        );
        self.worker.submit(Shot {
            image,
            taken,
            output: self.config.output.clone(),
        });
        Ok(())
    }
}

/// One line, bounded length: menus don't wrap.
fn menu_text(message: &str) -> String {
    let flat: String = message.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MENU_MESSAGE_CHARS {
        flat
    } else {
        let mut cut: String = flat.chars().take(MENU_MESSAGE_CHARS - 1).collect();
        cut.push('…');
        cut
    }
}

pub fn run(dir: &Path, log_path: PathBuf) -> Result<()> {
    let hwnd = create_hidden_window()?;
    let config_path = dir.join("config.toml");
    if let Err(e) = config::ensure_exists(&config_path) {
        tracing::error!("{e:#}");
    }
    let mut app = App {
        hwnd,
        config_path,
        log_path,
        config_text: None,
        config: Config::default(),
        registered: Vec::new(),
        corners: Corners::default(),
        worker: Worker::spawn(),
        tray: None,
    };
    app.reload_config(true);
    if app.config_text.is_none() {
        app.register_hotkeys(); // config unreadable: run on defaults
    }
    app.ensure_tray(false);

    let watch = ConfigWatch::new(dir)
        .inspect_err(|e| tracing::error!("config changes won't be picked up until restart: {e:#}"))
        .ok();
    let handles: Vec<HANDLE> = watch.iter().map(|w| w.0).collect();
    tracing::info!("running");

    let mut msg = MSG::default();
    'running: loop {
        let woke =
            unsafe { MsgWaitForMultipleObjects(Some(&handles), false, INFINITE, QS_ALLINPUT) };
        if let Some(w) = &watch
            && woke == WAIT_OBJECT_0
        {
            w.rearm();
            unsafe { SetTimer(Some(hwnd), RELOAD_TIMER, RELOAD_DEBOUNCE_MS, None) };
        }
        // Sent messages (tray clicks, broadcasts) reach the window procedure
        // inside PeekMessage without being returned, so always drain the
        // event queue afterwards, not only after a dispatched message.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                break 'running;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Some(event) = pop() {
            if !app.handle(event) {
                break 'running;
            }
        }
    }

    app.unregister_hotkeys();
    drop(app.tray.take());
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    drop(app); // waits for pending saves
    tracing::info!("exited");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_text_flattens_and_truncates() {
        assert_eq!(menu_text("a\n  b\tc"), "a b c");
        let long = "x".repeat(200);
        let t = menu_text(&long);
        assert_eq!(t.chars().count(), MENU_MESSAGE_CHARS);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn signed_words_handles_negative_coordinates() {
        let packed = ((-200i32 as u16 as usize) << 16) | (-1920i32 as u16 as usize);
        assert_eq!(signed_words(packed), (-1920, -200));
    }
}
