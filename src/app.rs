//! The resident process: a hidden message-only window that owns the global
//! hotkeys, and the message loop that turns keypresses into actions.

use std::time::Instant;

use anyhow::{Result, bail};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW, GetMessageW,
    HWND_MESSAGE, MSG, PostMessageW, RegisterClassW, TranslateMessage, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_HOTKEY, WNDCLASSW,
};
use windows::core::{PCWSTR, w};

use crate::config::{Action, Config};
use crate::output::{Shot, Worker};
use crate::state::Corners;
use crate::win::capture;

const WINDOW_CLASS: PCWSTR = w!("Screench.MessageWindow");
/// Posted by `screench.exe --quit` to the running instance.
const WM_APP_QUIT: u32 = WM_APP + 1;

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create_message_window() -> Result<HWND> {
    unsafe {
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
            WINDOW_EX_STYLE(0),
            WINDOW_CLASS,
            w!("Screench"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )?)
    }
}

/// Ask a running instance to exit. Returns false if none is running.
pub fn post_quit_to_running() -> Result<bool> {
    unsafe {
        let Ok(hwnd) = FindWindowExW(Some(HWND_MESSAGE), None, WINDOW_CLASS, None) else {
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

/// Register what we can; a binding taken by another app is logged, not fatal.
fn register_hotkeys(hwnd: HWND, config: &Config) -> Vec<i32> {
    let bindings = match config.hotkeys.parse() {
        Ok(b) => b,
        Err(e) => {
            tracing::error!("hotkeys not registered: {e:#}");
            return Vec::new();
        }
    };
    let mut ids = Vec::new();
    for (action, hk) in bindings {
        let id = hotkey_id(action);
        let mods = HOT_KEY_MODIFIERS(hk.mods) | MOD_NOREPEAT;
        match unsafe { RegisterHotKey(Some(hwnd), id, mods, hk.vk) } {
            Ok(()) => {
                tracing::info!("hotkey {} = {hk}", action.name());
                ids.push(id);
            }
            Err(e) => tracing::error!(
                "hotkey {} = {hk} could not be registered (taken by another app or Windows?): {e}",
                action.name()
            ),
        }
    }
    ids
}

struct App {
    config: Config,
    corners: Corners,
    worker: Worker,
}

impl App {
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

pub fn run(config: Config) -> Result<()> {
    let hwnd = create_message_window()?;
    let registered = register_hotkeys(hwnd, &config);
    let mut app = App {
        config,
        corners: Corners::default(),
        worker: Worker::spawn(),
    };
    tracing::info!("running");

    let mut msg = MSG::default();
    loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        match r.0 {
            0 => break,
            -1 => bail!("GetMessage failed: {}", windows::core::Error::from_thread()),
            _ => {}
        }
        match msg.message {
            WM_HOTKEY => {
                if let Some(action) = action_for_id(msg.wParam.0) {
                    app.on_hotkey(action);
                }
            }
            WM_APP_QUIT => {
                tracing::info!("quit requested");
                break;
            }
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    }

    unsafe {
        for id in registered {
            let _ = UnregisterHotKey(Some(hwnd), id);
        }
        let _ = DestroyWindow(hwnd);
    }
    drop(app); // waits for pending saves
    tracing::info!("exited");
    Ok(())
}
