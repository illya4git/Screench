<img src="assets/screench-256.png" width="96" align="right" alt="">

# Screench

A screenshot tool for Windows that stays out of the way. Point at two
corners, press a key, and the region is saved and copied: no overlay, no
dialog, no sound, no notification.

## Using it

Run `screench.exe`. It lives in the notification area and listens for three
global hotkeys:

| Action | Default | |
|---|---|---|
| Set corner A | `Ctrl+Alt+[` | Remembers the pixel under the mouse pointer |
| Set corner B | `Ctrl+Alt+]` | Same, for the opposite corner |
| Capture | `Ctrl+Alt+Enter` | Shoots the rectangle between the corners |

- Corners can be set in any order, on any monitor; both corner pixels are included.
- Corners persist after a capture, so pressing Capture again re-shoots the same region.
- A shot goes to the clipboard (PNG and bitmap), to
  `Pictures\Screench\2026-12-20_14-02-37.png` (existing files are never
  overwritten) and/or to a Telegram chat; each output can be switched off.

Clicking the tray icon opens a menu with **Settings…**, **Recent errors**
(with a link to the log) and **Quit**. Nothing else ever appears on screen:
failures go to the log and the recent-errors list.

`screench.exe --quit` stops the running instance; so does `taskkill` without `/F`.

### Settings

The settings window edits the hotkeys and output options. Click a hotkey and
press the new combination (Esc cancels). Any key works, including
PrintScreen, F13–F24 and Win combinations. Combinations used by another
action or taken by another app are rejected on the spot. Changes are saved
and applied immediately.

Under **Appearance**, the tray icon can be a built-in preset (which follows
the taskbar's light or dark theme) or your own `.ico` file, shown as is.
Settings copies the chosen file into the app folder, so moving the original
doesn't break the tray; a file that fails to load falls back to the default.

### Telegram

Screench can send every shot, as a lossless PNG file, to your private chat
with a Telegram bot:

1. Create a bot with [@BotFather](https://t.me/BotFather) and paste its
   token into Settings → Telegram.
2. Click **Connect** and send `/start` to the bot. Screench picks up the
   chat by itself and confirms in Telegram.
3. **Send test message** checks the setup. Mute the chat in Telegram if you
   don't want a notification popup per shot (messages are already silent).

Uploads run in the background and never delay saving or the clipboard. A
dropped connection is retried for about two minutes; anything that still
fails shows up under Recent errors. The token is stored in `config.toml` in
plain text (meant for a bot used only by Screench) and is kept out of the log.

### Files

Everything lives in `%APPDATA%\Screench\`:

- `config.toml`: settings. It can also be edited by hand; the running app
  picks up changes within a moment and reports invalid ones in the tray.
- `screench.log`: the log, rotated to `screench.old.log` past 1 MB. Lines from
  the settings window and its key-recorder helper are tagged `[settings]` and
  `[recorder]`.

To bind PrintScreen, first turn off *Settings → Accessibility → Keyboard →
Use the Print screen key to open screen capture*; otherwise Windows keeps the key.

## Building

Screench is Rust, built for `x86_64-pc-windows-msvc`. Development happens in
WSL, cross-compiling with [cargo-xwin](https://github.com/rust-cross/cargo-xwin);
the resulting `.exe` runs straight from the WSL shell.

Requirements: Rust (rustup), `cargo install cargo-xwin`, and LLVM's
`clang-cl`, `lld-link` and `llvm-rc` on `PATH` (Debian: the `clang`, `lld`
and `llvm` packages; on Debian 13 also link `clang-cl-19` to `clang-cl`).
The first build downloads the Microsoft CRT and Windows SDK, which means
accepting Microsoft's license for them.

```bash
cargo xwin build --release           # target/x86_64-pc-windows-msvc/release/screench.exe
./scripts/test.sh                    # unit tests, run natively on Windows via WSL
./scripts/test.sh -- --ignored       # also tests that talk to the real Telegram API
cargo xwin clippy
```

Debug builds keep a console window with the log; release builds have none.

The C runtime is linked statically (see `.cargo/config.toml`), so the
release exe runs on any Windows 10 (1703+) or 11 machine as is: copy
`screench.exe` and run it, no Visual C++ Redistributable needed. Share the
exe only, never your `config.toml`, which holds your Telegram bot token.

## How it's put together

One executable, three roles chosen by the first argument:

| Mode | Process |
|---|---|
| *(none)* | **Resident**: hotkeys, tray icon, capture. Single instance. |
| `--settings` | **Settings window** (egui). Writes `config.toml`; the resident process notices and reloads it. The two never talk directly. |
| `--record-hotkey` | **Recorder helper** for the settings window: a windowless process that captures one key combination with a low-level keyboard hook and prints it. |

```
src/
  main.rs             mode dispatch
  app/                resident process
    mod.rs            App: events → actions, config reload, main loop
    window.rs         hidden window, window procedure, event queue
    hotkeys.rs        RegisterHotKey bookkeeping
    tray_menu.rs      tray menu items and commands
    watch.rs          folder change notifications (config hot-reload)
  settings/           settings window: ui.rs, telegram.rs (bot setup),
                      store.rs (comment-preserving config writes),
                      record.rs (talks to the recorder helper)
  win/                Win32 wrappers: capture, clipboard, tray, menu,
                      keyhook, shell, hotkeys
  config.rs           config format, defaults, validation, the Action list
  hotkey.rs           hotkey spec parsing ("Ctrl+Alt+[") ↔ virtual-key codes
  output.rs           worker thread: PNG encoding, saving, clipboard
  upload.rs           Telegram upload thread with retries
  telegram.rs         minimal Bot API client
  geom.rs, state.rs   rectangle math, corner state
  errors.rs           recent-errors list fed by the log
  paths.rs, logging.rs, resources.rs
assets/               app icon and tray icon presets, embedded by build.rs
```

### Design notes

- **Capture** uses GDI `BitBlt` from the desktop DC: silent, borderless, and
  one call even across monitors. The process is per-monitor-v2 DPI aware, so
  all coordinates are physical pixels.
- **Never block the hotkey thread.** Pixels are copied on the hotkey; PNG
  encoding, saving and the clipboard happen on a worker thread.
- **The window procedure only queues events**; the main loop handles them
  after every wake-up. Tray clicks and broadcasts arrive as *sent* messages
  that `PeekMessage` processes without returning, and an open tray menu runs
  its own modal loop, so doing work inside the window procedure would be
  both easy to miss and re-entrant.
- **The hidden window is top-level, not message-only**, because message-only
  windows don't receive `TaskbarCreated` or theme-change broadcasts.
- **Hotkey recording runs in a separate process**: Windows doesn't call a
  process's low-level keyboard hook for keys aimed at that process's own
  focused window.
- **Config writes are in place** (`toml_edit`), keeping the user's comments;
  values are merged generically, so new settings need no extra code there.

### Adding a hotkey action

Add a variant to `config::Action` and fill in the places its doc comment
lists (`name`, `label`, a `Hotkeys` field with its default and a line in
`DEFAULT_CONFIG`, `spec`/`spec_mut`), then handle it in `App::on_hotkey`.
The settings window, registration and validation pick it up from `Action::ALL`.

### Adding a tray icon preset

Put two `.ico` files in `assets/tray/` (a white glyph for dark taskbars and a
dark one for light taskbars, ideally with 16, 20, 24, 28, 32, 40, 48 and 64 px
images) and add a line to `TRAY_PRESETS` in `src/resources.rs` with a name,
a label and two unused resource ids. The build embeds them and the settings
window lists them.

### Testing on Windows from WSL

- While a `screench.exe` started from a WSL path is running, Windows may keep
  launching the old image of that path. To try a fresh build, quit it first
  or copy the exe to a new name.
- Only one resident instance runs at a time; a second one exits silently.
