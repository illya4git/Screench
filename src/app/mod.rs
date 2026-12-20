//! The resident process: global hotkeys, the tray icon, config hot-reload,
//! and the loop that drives them.

mod hotkeys;
mod tray_menu;
mod watch;
mod window;

use std::time::Instant;

use anyhow::{Result, bail};
use windows::Win32::Foundation::{HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::System::Threading::INFINITE;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, DestroyWindow, DispatchMessageW, KillTimer, MSG,
    MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, SetTimer, TranslateMessage,
    WM_QUIT,
};

use crate::config::{self, Action, Config, TrayIcon};
use crate::errors;
use crate::output::{Shot, Worker};
use crate::paths::Paths;
use crate::state::Corners;
use crate::win::tray::Tray;
use crate::win::{capture, shell};
use hotkeys::Registrations;
use tray_menu::MenuCommand;
use watch::FolderWatch;
use window::{Event, RELOAD_TIMER};

pub use window::post_quit_to_running;

/// Editors often write a file in several steps; wait for them to finish.
const RELOAD_DEBOUNCE_MS: u32 = 300;

/// What the loop should do after handling an event.
#[derive(PartialEq, Eq)]
enum Flow {
    Continue,
    Exit,
}

struct App {
    hwnd: HWND,
    paths: Paths,
    /// Text of the config last read, applied or not; reload only on change.
    config_text: Option<String>,
    config: Config,
    hotkeys: Registrations,
    corners: Corners,
    worker: Worker,
    tray: Option<Tray>,
}

impl App {
    /// Apply the config file if its text changed since the last read.
    fn reload_config(&mut self, startup: bool) {
        let text = match config::read(&self.paths.config) {
            Ok(t) => t,
            Err(e) => {
                tracing::error!("config not loaded: {e:#}");
                if startup {
                    self.hotkeys.replace(&self.config.hotkeys); // run on defaults
                }
                return;
            }
        };
        if self.config_text.as_deref() == Some(text.as_str()) {
            return;
        }
        let parsed = config::parse(&text);
        self.config_text = Some(text);
        match parsed {
            Ok(new) => {
                let hotkeys_changed = new.hotkeys != self.config.hotkeys;
                let icon_changed = new.tray.icon != self.config.tray.icon
                    || new.tray.custom_icon != self.config.tray.custom_icon;
                self.config = new;
                if hotkeys_changed || startup {
                    self.hotkeys.replace(&self.config.hotkeys);
                }
                let icon = self.tray_icon();
                if let Some(tray) = &mut self.tray {
                    if icon_changed && let Err(e) = tray.set_icon(icon) {
                        tracing::error!("changing the tray icon failed: {e:#}");
                    }
                    if let Err(e) = tray.set_tooltip(&self.config.tray.tooltip) {
                        tracing::error!("{e:#}");
                    }
                }
                if !startup {
                    tracing::info!("config reloaded");
                }
            }
            Err(e) if startup => {
                tracing::error!("config error, using defaults: {e:#}");
                self.hotkeys.replace(&self.config.hotkeys);
            }
            Err(e) => tracing::error!("config change not applied: {e:#}"),
        }
    }

    fn handle(&mut self, event: Event) -> Flow {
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
                return Flow::Exit;
            }
        }
        Flow::Continue
    }

    /// The configured tray icon (the config was validated, so it resolves).
    fn tray_icon(&self) -> TrayIcon {
        self.config
            .tray
            .resolve(&self.paths.dir)
            .unwrap_or(TrayIcon::Preset(&crate::resources::TRAY_PRESETS[0]))
    }

    fn ensure_tray(&mut self, taskbar_recreated: bool) {
        let result = match &mut self.tray {
            Some(tray) if taskbar_recreated => tray.add(),
            Some(_) => Ok(()),
            None => Tray::new(self.hwnd, self.tray_icon(), &self.config.tray.tooltip)
                .map(|t| self.tray = Some(t)),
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

    fn show_menu(&mut self, x: i32, y: i32) -> Flow {
        let chosen = match tray_menu::show(self.hwnd, x, y) {
            Ok(c) => c,
            Err(e) => {
                tracing::error!("showing tray menu failed: {e:#}");
                return Flow::Continue;
            }
        };
        match chosen {
            Some(MenuCommand::Settings) => self.open_settings(),
            Some(MenuCommand::OpenLog) => {
                if let Err(e) = shell::open(&self.paths.log) {
                    tracing::error!("opening log failed: {e:#}");
                }
            }
            Some(MenuCommand::ClearErrors) => errors::clear(),
            Some(MenuCommand::Quit) => {
                tracing::info!("quit from tray");
                return Flow::Exit;
            }
            None => {}
        }
        Flow::Continue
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
        if self.config.telegram.enabled && !self.config.telegram.is_set_up() {
            tracing::error!("Telegram is on but not set up; connect a chat in Settings");
        }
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
            telegram: self.config.telegram.target(),
        });
        Ok(())
    }
}

pub fn run(paths: Paths) -> Result<()> {
    let hwnd = window::create_hidden_window()?;
    if let Err(e) = config::ensure_exists(&paths.config) {
        tracing::error!("{e:#}");
    }
    let watch = FolderWatch::new(&paths.dir)
        .inspect_err(|e| tracing::error!("config changes won't be picked up until restart: {e:#}"))
        .ok();
    let mut app = App {
        hwnd,
        paths,
        config_text: None,
        config: Config::default(),
        hotkeys: Registrations::new(hwnd),
        corners: Corners::default(),
        worker: Worker::spawn(),
        tray: None,
    };
    app.reload_config(true);
    app.ensure_tray(false);
    tracing::info!("running");

    let handles: Vec<HANDLE> = watch.iter().map(FolderWatch::handle).collect();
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
        while let Some(event) = window::pop() {
            if app.handle(event) == Flow::Exit {
                break 'running;
            }
        }
    }

    // Hotkeys and tray icon go before the window they belong to.
    drop(app.tray.take());
    app.hotkeys = Registrations::new(hwnd);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    drop(app); // waits for pending saves
    tracing::info!("exited");
    Ok(())
}
