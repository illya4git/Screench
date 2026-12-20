//! The Telegram section of the settings window: token check, connecting a
//! private chat, and a test message. Network calls run on threads; results
//! come back through channels and trigger a repaint.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText, Ui};

use crate::config::Telegram;
use crate::telegram::{Bot, Chat, User, find_private_start};

/// Check the token once typing has paused this long.
const TOKEN_CHECK_DELAY: Duration = Duration::from_millis(700);
/// Long-poll window while waiting for /start; also bounds how long a
/// cancelled wait lingers in the background.
const CONNECT_POLL_SECS: u32 = 10;

/// A result being computed on another thread.
struct Task<T>(Receiver<T>);

impl<T: Send + 'static> Task<T> {
    fn spawn(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Task<T> {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
        Task(rx)
    }

    /// `Some` once finished (or if the thread died, as an error by the caller).
    fn poll(&self) -> Option<Result<T, ()>> {
        match self.0.try_recv() {
            Ok(v) => Some(Ok(v)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(())),
        }
    }
}

enum BotState {
    NoToken,
    Pending { since: Instant },
    Checking(Task<Result<User, String>>),
    Valid(User),
    Invalid(String),
}

enum Connect {
    Idle,
    Waiting {
        task: Task<Result<Chat, String>>,
        cancel: Arc<AtomicBool>,
    },
}

#[derive(Default)]
enum TestState {
    #[default]
    Idle,
    Sending(Task<Result<(), String>>),
    Done(Result<(), String>),
}

pub struct TelegramSection {
    bot: BotState,
    /// Token the bot state belongs to.
    checked_token: String,
    connect: Connect,
    /// Chat connected in this session, for a friendlier label.
    chat_name: Option<String>,
    connect_error: Option<String>,
    test: TestState,
}

/// Wait for a `/start` in a private chat with the bot, ignoring anything
/// sent before Connect was pressed; then acknowledge it there.
fn wait_for_start(bot: &Bot, cancel: &AtomicBool) -> Result<Chat, String> {
    let stale = bot.get_updates(0, 0).map_err(|e| e.to_string())?;
    let mut offset = stale.iter().map(|u| u.update_id + 1).max().unwrap_or(0);
    while !cancel.load(Ordering::Relaxed) {
        let updates = match bot.get_updates(offset, CONNECT_POLL_SECS) {
            Ok(u) => u,
            Err(e) if e.is_retryable() => {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        if let Some(max) = updates.iter().map(|u| u.update_id).max() {
            offset = max + 1;
        }
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Some(chat) = find_private_start(&updates) {
            // Mark the updates as handled so they don't linger on Telegram.
            let _ = bot.get_updates(offset, 0);
            let _ = bot.send_message(
                chat.id,
                "Connected. Screenshots from Screench will arrive here.",
            );
            return Ok(chat);
        }
    }
    Err("cancelled".into())
}

impl TelegramSection {
    pub fn new(config: &Telegram) -> TelegramSection {
        let token = config.token.trim().to_string();
        TelegramSection {
            bot: if token.is_empty() {
                BotState::NoToken
            } else {
                // Check the saved token right away.
                BotState::Pending {
                    since: Instant::now() - TOKEN_CHECK_DELAY,
                }
            },
            checked_token: token,
            connect: Connect::Idle,
            chat_name: None,
            connect_error: None,
            test: TestState::Idle,
        }
    }

    fn bot_handle(&self) -> Option<String> {
        match &self.bot {
            BotState::Valid(user) => Some(user.handle()),
            _ => None,
        }
    }

    fn cancel_connect(&mut self) {
        if let Connect::Waiting { cancel, .. } = &self.connect {
            cancel.store(true, Ordering::Relaxed);
        }
        self.connect = Connect::Idle;
    }

    /// Advance background work; called every frame.
    fn poll(&mut self, ctx: &egui::Context, config: &mut Telegram) {
        let token = config.token.trim().to_string();
        if token != self.checked_token {
            // A different bot: its chat (if any) must be connected again.
            self.checked_token = token.clone();
            self.cancel_connect();
            self.chat_name = None;
            self.test = TestState::Idle;
            config.chat_id = 0;
            self.bot = if token.is_empty() {
                BotState::NoToken
            } else {
                BotState::Pending {
                    since: Instant::now(),
                }
            };
        }

        match &self.bot {
            BotState::Pending { since } => {
                let left = TOKEN_CHECK_DELAY.saturating_sub(since.elapsed());
                if left.is_zero() {
                    let t = token.clone();
                    self.bot = BotState::Checking(Task::spawn(ctx, move || {
                        Bot::new(&t).get_me().map_err(|e| e.to_string())
                    }));
                } else {
                    ctx.request_repaint_after(left);
                }
            }
            BotState::Checking(task) => match task.poll() {
                Some(Ok(Ok(user))) => self.bot = BotState::Valid(user),
                Some(Ok(Err(e))) => {
                    tracing::info!("telegram token check failed: {e}");
                    self.bot = BotState::Invalid(e);
                }
                Some(Err(())) => self.bot = BotState::Invalid("check failed".into()),
                None => {}
            },
            _ => {}
        }

        if let Connect::Waiting { task, .. } = &self.connect
            && let Some(result) = task.poll()
        {
            match result {
                Ok(Ok(chat)) => {
                    tracing::info!("telegram chat connected");
                    config.chat_id = chat.id;
                    config.enabled = true;
                    self.chat_name = Some(chat.display_name());
                    self.connect_error = None;
                }
                Ok(Err(e)) if e == "cancelled" => {}
                Ok(Err(e)) => {
                    tracing::error!("connecting telegram chat failed: {e}");
                    self.connect_error = Some(e);
                }
                Err(()) => self.connect_error = Some("connecting failed".into()),
            }
            self.connect = Connect::Idle;
        }

        if let TestState::Sending(task) = &self.test
            && let Some(result) = task.poll()
        {
            let result = result.unwrap_or_else(|()| Err("sending failed".into()));
            if let Err(e) = &result {
                tracing::error!("telegram test message failed: {e}");
            }
            self.test = TestState::Done(result);
        }
    }

    /// The "Send to Telegram" option and, under it, its setup; laid out
    /// like "Save to file" in the Output section.
    pub fn ui(&mut self, ui: &mut Ui, config: &mut Telegram) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx, config);
        ui.checkbox(&mut config.enabled, "Send to Telegram");
        ui.add_enabled_ui(config.enabled, |ui| self.setup_ui(ui, config, &ctx));
    }

    fn setup_ui(&mut self, ui: &mut Ui, config: &mut Telegram, ctx: &egui::Context) {
        let error_color = ui.visuals().error_fg_color;
        ui.horizontal(|ui| {
            super::ui::field_label(ui, "Bot token");
            ui.add(
                egui::TextEdit::singleline(&mut config.token)
                    .password(true)
                    .hint_text("from @BotFather")
                    .desired_width(super::ui::FIELD_WIDTH),
            );
        });
        super::ui::indented(ui, |ui| match &self.bot {
            BotState::NoToken => {
                ui.weak("Create a bot with @BotFather and paste its token.");
            }
            BotState::Pending { .. } | BotState::Checking(_) => {
                ui.weak("Checking…");
            }
            BotState::Valid(user) => {
                ui.label(format!("✔ Bot {}", user.handle()));
            }
            BotState::Invalid(e) => {
                ui.colored_label(error_color, e);
            }
        });

        ui.horizontal(|ui| {
            super::ui::field_label(ui, "Chat");
            let bot_ok = matches!(self.bot, BotState::Valid(_));
            match &self.connect {
                Connect::Waiting { .. } => {
                    let handle = self.bot_handle().unwrap_or_else(|| "the bot".into());
                    ui.label(
                        RichText::new(format!("Send /start to {handle} in Telegram…")).italics(),
                    );
                    if ui.button("Cancel").clicked() {
                        self.cancel_connect();
                    }
                }
                Connect::Idle => {
                    let status = match (&self.chat_name, config.chat_id) {
                        (_, 0) => "Not connected".to_string(),
                        (Some(name), _) => format!("Connected to {name}"),
                        (None, id) => format!("Connected (chat {id})"),
                    };
                    ui.label(status);
                    let label = if config.chat_id == 0 {
                        "Connect"
                    } else {
                        "Reconnect"
                    };
                    if ui.add_enabled(bot_ok, egui::Button::new(label)).clicked() {
                        let cancel = Arc::new(AtomicBool::new(false));
                        let (token, flag) = (config.token.clone(), Arc::clone(&cancel));
                        self.connect_error = None;
                        self.connect = Connect::Waiting {
                            task: Task::spawn(ctx, move || {
                                wait_for_start(&Bot::new(&token), &flag)
                            }),
                            cancel,
                        };
                    }
                }
            }
        });
        if let Some(e) = &self.connect_error {
            super::ui::indented(ui, |ui| {
                ui.colored_label(error_color, e);
            });
        }

        if config.is_set_up() && matches!(self.connect, Connect::Idle) {
            super::ui::indented(ui, |ui| {
                let sending = matches!(self.test, TestState::Sending(_));
                if ui
                    .add_enabled(!sending, egui::Button::new("Send test message"))
                    .clicked()
                {
                    let (token, chat) = (config.token.clone(), config.chat_id);
                    self.test = TestState::Sending(Task::spawn(ctx, move || {
                        Bot::new(&token)
                            .send_message(chat, "Test message from Screench.")
                            .map_err(|e| e.to_string())
                    }));
                }
                match &self.test {
                    TestState::Sending(_) => {
                        ui.weak("Sending…");
                    }
                    TestState::Done(Ok(())) => {
                        ui.weak("Sent. Check Telegram.");
                    }
                    TestState::Done(Err(e)) => {
                        ui.colored_label(error_color, e);
                    }
                    TestState::Idle => {}
                }
            });
            super::ui::indented(ui, |ui| {
                ui.weak("Tip: mute this chat in Telegram to avoid a popup per shot.");
            });
        }
    }
}

impl Drop for TelegramSection {
    fn drop(&mut self) {
        self.cancel_connect();
    }
}
