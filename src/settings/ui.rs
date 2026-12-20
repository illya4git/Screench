//! The settings window. Every valid change is written to config.toml at
//! once; invalid input is flagged next to the field and not written.

use eframe::egui::{self, Color32, RichText, Ui};

use super::record::{Recorded, Recorder};
use super::store;
use super::telegram::TelegramSection;
use super::tray_icon;
use crate::config::CUSTOM_ICON;
use crate::config::{Action, Config};
use crate::hotkey::Hotkey;
use crate::paths::Paths;
use crate::resources::TRAY_PRESETS;
use crate::win::{hotkeys, keyboard, shell};

const LABEL_WIDTH: f32 = 110.0;
pub(super) const FIELD_WIDTH: f32 = 220.0;
/// Keyboard layout switches send no window event egui sees; recheck this often.
const LAYOUT_POLL: std::time::Duration = std::time::Duration::from_secs(1);

/// A hotkey as the user's current keyboard layout names its keys.
fn shown(hk: Hotkey) -> String {
    let layout = keyboard::current_layout();
    hk.display_with(|vk| keyboard::key_label(vk, layout))
}

pub struct SettingsApp {
    paths: Paths,
    config: Config,
    /// What config.toml holds (as far as we know); used to detect edits.
    saved: Config,
    load_warning: Option<String>,
    recording: Option<(Action, Recorder)>,
    hotkey_error: Option<(Action, String)>,
    save_error: Option<String>,
    telegram: TelegramSection,
}

impl SettingsApp {
    pub fn new(_cc: &eframe::CreationContext<'_>, paths: Paths) -> Self {
        let (config, load_warning) = store::load(&paths.config);
        if let Some(w) = &load_warning {
            tracing::warn!("{w}");
        }
        let telegram = TelegramSection::new(&config.telegram);
        SettingsApp {
            paths,
            saved: config.clone(),
            config,
            load_warning,
            recording: None,
            hotkey_error: None,
            save_error: None,
            telegram,
        }
    }

    fn start_recording(&mut self, ctx: &egui::Context, action: Action) {
        self.recording = None; // stop any other recording first
        self.hotkey_error = None;
        let ctx = ctx.clone();
        match Recorder::start(move || ctx.request_repaint()) {
            Ok(r) => self.recording = Some((action, r)),
            Err(e) => {
                tracing::error!("recording a hotkey for {} failed: {e:#}", action.name());
                self.hotkey_error = Some((action, format!("{e:#}")));
            }
        }
    }

    fn poll_recording(&mut self, ctx: &egui::Context) {
        let Some((action, recorder)) = &self.recording else {
            return;
        };
        let action = *action;
        // Clicking into another window cancels: the hook would otherwise
        // grab the next key typed there.
        if !ctx.input(|i| i.focused) {
            self.recording = None;
            return;
        }
        let Some(result) = recorder.try_result() else {
            return;
        };
        self.recording = None;
        if let Recorded::Key(hk) = result {
            match self.check_binding(action, hk) {
                Ok(()) => *self.config.hotkeys.spec_mut(action) = hk.to_string(),
                Err(msg) => {
                    tracing::info!("hotkey for {} rejected: {msg}", action.name());
                    self.hotkey_error = Some((action, msg));
                }
            }
        }
    }

    fn check_binding(&self, action: Action, hk: Hotkey) -> Result<(), String> {
        let current = |a: Action| self.config.hotkeys.spec(a).parse::<Hotkey>().ok();
        for other in Action::ALL.into_iter().filter(|&a| a != action) {
            if current(other) == Some(hk) {
                return Err(format!(
                    "{} is already used for \"{}\"",
                    shown(hk),
                    other.label()
                ));
            }
        }
        // Our own running instance holds the current bindings; only probe new ones.
        let held_by_us = Action::ALL.into_iter().any(|a| current(a) == Some(hk));
        if !held_by_us && !hotkeys::is_free(hk) {
            return Err(format!(
                "{} is taken by another app or by Windows",
                shown(hk)
            ));
        }
        Ok(())
    }

    /// Show an error under the form and log it. Saving is retried every
    /// frame, so an error that repeats is logged only once.
    fn set_error(&mut self, msg: String) {
        if self.save_error.as_deref() != Some(msg.as_str()) {
            tracing::error!("{msg}");
            self.save_error = Some(msg);
        }
    }

    /// Write the config if it changed and is valid.
    fn autosave(&mut self) {
        if self.config == self.saved || self.config.validate().is_err() {
            return;
        }
        match store::save(&self.paths.config, &self.config) {
            Ok(()) => {
                self.saved = self.config.clone();
                self.save_error = None;
                self.load_warning = None;
            }
            Err(e) => self.set_error(format!("Couldn't save: {e:#}")),
        }
    }

    fn hotkeys_section(&mut self, ui: &mut Ui) {
        ui.heading("Hotkeys");
        ui.add_space(4.0);
        for action in Action::ALL {
            ui.horizontal(|ui| {
                field_label(ui, action.label());
                let recording = matches!(&self.recording, Some((a, _)) if *a == action);
                let spec = self.config.hotkeys.spec(action);
                // Layout names on the button; the stored, layout-independent
                // spec on hover when they differ.
                let display = spec.parse().map(shown).unwrap_or_else(|_| spec.to_string());
                let text = if recording {
                    RichText::new("Press keys…").italics()
                } else {
                    RichText::new(&display).monospace()
                };
                let button = egui::Button::new(text).selected(recording);
                let mut response = ui.add_sized([FIELD_WIDTH, 24.0], button);
                if display != spec && !recording {
                    response = response.on_hover_text(format!("Saved as {spec}"));
                }
                if response.clicked() {
                    if recording {
                        self.recording = None;
                    } else {
                        self.start_recording(ui.ctx(), action);
                    }
                }
            });
            if let Some((a, msg)) = &self.hotkey_error
                && *a == action
            {
                indented(ui, |ui| {
                    ui.colored_label(ui.visuals().error_fg_color, msg);
                });
            } else if let Err(e) = self.config.hotkeys.spec(action).parse::<Hotkey>() {
                indented(ui, |ui| {
                    ui.colored_label(ui.visuals().error_fg_color, e.to_string());
                });
            }
        }
        let hint = if self.recording.is_some() {
            "Press the new combination. Esc cancels."
        } else {
            "Click a hotkey to change it."
        };
        indented(ui, |ui| {
            ui.weak(hint);
        });
    }

    fn output_section(&mut self, ui: &mut Ui) {
        ui.heading("Output");
        ui.add_space(4.0);
        ui.checkbox(&mut self.config.output.clipboard, "Copy to clipboard");
        ui.checkbox(&mut self.config.output.file, "Save to file");
        ui.add_enabled_ui(self.config.output.file, |ui| {
            ui.horizontal(|ui| {
                field_label(ui, "Folder");
                let default_dir = crate::config::Output::default()
                    .directory()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                ui.add(
                    egui::TextEdit::singleline(&mut self.config.output.directory)
                        .hint_text(default_dir)
                        .desired_width(FIELD_WIDTH - 70.0),
                );
                if ui.button("Browse…").clicked() {
                    let start = self.config.output.directory().ok();
                    let mut dialog = rfd::FileDialog::new().set_title("Folder for screenshots");
                    if let Some(dir) = start.filter(|d| d.is_dir()) {
                        dialog = dialog.set_directory(dir);
                    }
                    if let Some(dir) = dialog.pick_folder() {
                        self.config.output.directory = dir.display().to_string();
                    }
                }
            });
            ui.horizontal(|ui| {
                field_label(ui, "File name");
                ui.add(
                    egui::TextEdit::singleline(&mut self.config.output.filename)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(FIELD_WIDTH - 40.0),
                );
                ui.label(".png");
            });
            indented(ui, |ui| {
                match self.config.output.file_stem(&chrono::Local::now()) {
                    Ok(stem) => {
                        ui.weak(format!("e.g. {stem}.png"));
                    }
                    Err(e) => {
                        ui.colored_label(ui.visuals().error_fg_color, format!("{e:#}"));
                    }
                }
            });
        });
        self.telegram.ui(ui, &mut self.config.telegram);
    }

    /// Pick a custom tray icon file, copy it in and switch to it.
    fn choose_custom_icon(&mut self) {
        let Some(source) = rfd::FileDialog::new()
            .set_title("Tray icon")
            .add_filter("Icon", &["ico"])
            .pick_file()
        else {
            return;
        };
        match tray_icon::import(&self.paths.dir, &source) {
            Ok(name) => {
                // Keep the file the running app still shows until it reloads.
                tray_icon::remove_unused(&self.paths.dir, &[&name, &self.saved.tray.custom_icon]);
                self.config.tray.icon = CUSTOM_ICON.into();
                self.config.tray.custom_icon = name;
            }
            Err(e) => self.set_error(format!("Couldn't use that icon: {e:#}")),
        }
    }

    fn appearance_section(&mut self, ui: &mut Ui) {
        ui.heading("Appearance");
        ui.add_space(4.0);
        let custom = self.config.tray.icon == CUSTOM_ICON;
        let selected = if custom {
            "Custom file"
        } else {
            TRAY_PRESETS
                .iter()
                .find(|p| p.name == self.config.tray.icon)
                .map_or("Unknown", |p| p.label)
        };
        let mut pick_file = false;
        ui.horizontal(|ui| {
            field_label(ui, "Tray icon");
            egui::ComboBox::from_id_salt("tray_icon")
                .width(FIELD_WIDTH - 70.0 - ui.spacing().item_spacing.x)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for preset in TRAY_PRESETS {
                        ui.selectable_value(
                            &mut self.config.tray.icon,
                            preset.name.into(),
                            preset.label,
                        );
                    }
                    if ui.selectable_label(custom, "Custom file…").clicked() {
                        if self.config.tray.custom_icon.is_empty() {
                            pick_file = true; // nothing to switch back to yet
                        } else {
                            self.config.tray.icon = CUSTOM_ICON.into();
                        }
                    }
                });
            if ui.button("Browse…").clicked() {
                pick_file = true;
            }
        });
        if pick_file {
            self.choose_custom_icon();
        }
        indented(ui, |ui| {
            ui.weak(if self.config.tray.icon == CUSTOM_ICON {
                "Your .ico file, shown as is."
            } else {
                "Follows the taskbar's light or dark theme."
            });
        });
        ui.horizontal(|ui| {
            field_label(ui, "Tooltip");
            ui.add(
                egui::TextEdit::singleline(&mut self.config.tray.tooltip)
                    .char_limit(127)
                    .hint_text("none")
                    .desired_width(FIELD_WIDTH),
            );
        });
        indented(ui, |ui| {
            ui.weak("Shown when hovering the tray icon. Leave empty for none.");
        });
    }

    fn footer(&mut self, ui: &mut Ui) {
        if let Some(e) = &self.save_error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.horizontal(|ui| {
            if ui.link("Open config file").clicked()
                && let Err(e) = shell::edit(&self.paths.config)
            {
                self.set_error(format!("{e:#}"));
            }
            ui.weak("·");
            if ui.link("Open log").clicked()
                && let Err(e) = shell::open(&self.paths.log)
            {
                self.set_error(format!("{e:#}"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak("Changes apply immediately");
            });
        });
    }
}

/// Left-aligned label in the fixed-width label column.
pub(super) fn field_label(ui: &mut Ui, text: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(LABEL_WIDTH, 20.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(LABEL_WIDTH);
            ui.label(text);
        },
    );
}

pub(super) fn indented(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(LABEL_WIDTH + ui.spacing().item_spacing.x);
        add(ui);
    });
}

impl eframe::App for SettingsApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_recording(&ctx);
        ctx.request_repaint_after(LAYOUT_POLL);
        egui::CentralPanel::default_margins().show(ui, |ui| {
            if let Some(w) = &self.load_warning {
                ui.colored_label(Color32::from_rgb(0xE0, 0xA0, 0x30), w);
                ui.add_space(8.0);
            }
            self.hotkeys_section(ui);
            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);
            self.output_section(ui);
            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);
            self.appearance_section(ui);
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                self.footer(ui);
            });
        });
        self.autosave();
    }
}
