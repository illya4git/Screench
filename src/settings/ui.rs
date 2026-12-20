//! The settings window. Every valid change is written to config.toml at
//! once; invalid input is flagged next to the field and not written.

use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, Ui};

use super::record::{Recorded, Recorder};
use super::store;
use crate::config::{Action, Config};
use crate::hotkey::Hotkey;
use crate::win::{hotkeys, shell};

const LABEL_WIDTH: f32 = 110.0;
const FIELD_WIDTH: f32 = 220.0;

pub struct SettingsApp {
    config_path: PathBuf,
    log_path: PathBuf,
    config: Config,
    /// What config.toml holds (as far as we know); used to detect edits.
    saved: Config,
    load_warning: Option<String>,
    recording: Option<(Action, Recorder)>,
    hotkey_error: Option<(Action, String)>,
    save_error: Option<String>,
}

fn label(action: Action) -> &'static str {
    match action {
        Action::CornerA => "Set corner A",
        Action::CornerB => "Set corner B",
        Action::Capture => "Capture",
    }
}

fn spec_mut(config: &mut Config, action: Action) -> &mut String {
    match action {
        Action::CornerA => &mut config.hotkeys.corner_a,
        Action::CornerB => &mut config.hotkeys.corner_b,
        Action::Capture => &mut config.hotkeys.capture,
    }
}

impl SettingsApp {
    pub fn new(_cc: &eframe::CreationContext<'_>, config_path: PathBuf, log_path: PathBuf) -> Self {
        let (config, load_warning) = store::load(&config_path);
        SettingsApp {
            config_path,
            log_path,
            saved: config.clone(),
            config,
            load_warning,
            recording: None,
            hotkey_error: None,
            save_error: None,
        }
    }

    fn start_recording(&mut self, ctx: &egui::Context, action: Action) {
        self.recording = None; // stop any other recording first
        self.hotkey_error = None;
        let ctx = ctx.clone();
        match Recorder::start(move || ctx.request_repaint()) {
            Ok(r) => self.recording = Some((action, r)),
            Err(e) => self.hotkey_error = Some((action, format!("{e:#}"))),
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
                Ok(()) => *spec_mut(&mut self.config, action) = hk.to_string(),
                Err(msg) => self.hotkey_error = Some((action, msg)),
            }
        }
    }

    fn check_binding(&self, action: Action, hk: Hotkey) -> Result<(), String> {
        let current = |a: Action| self.config.hotkeys.spec(a).parse::<Hotkey>().ok();
        for other in Action::ALL.into_iter().filter(|&a| a != action) {
            if current(other) == Some(hk) {
                return Err(format!("{hk} is already used for \"{}\"", label(other)));
            }
        }
        // Our own running instance holds the current bindings; only probe new ones.
        let held_by_us = Action::ALL.into_iter().any(|a| current(a) == Some(hk));
        if !held_by_us && !hotkeys::is_free(hk) {
            return Err(format!("{hk} is taken by another app or by Windows"));
        }
        Ok(())
    }

    /// Write the config if it changed and is valid.
    fn autosave(&mut self) {
        if self.config == self.saved || self.config.validate().is_err() {
            return;
        }
        match store::save(&self.config_path, &self.config) {
            Ok(()) => {
                self.saved = self.config.clone();
                self.save_error = None;
                self.load_warning = None;
            }
            Err(e) => self.save_error = Some(format!("Couldn't save: {e:#}")),
        }
    }

    fn hotkeys_section(&mut self, ui: &mut Ui) {
        ui.heading("Hotkeys");
        ui.add_space(4.0);
        for action in Action::ALL {
            ui.horizontal(|ui| {
                field_label(ui, label(action));
                let recording = matches!(&self.recording, Some((a, _)) if *a == action);
                let text = if recording {
                    RichText::new("Press keys…").italics()
                } else {
                    RichText::new(self.config.hotkeys.spec(action)).monospace()
                };
                let button = egui::Button::new(text).selected(recording);
                if ui.add_sized([FIELD_WIDTH, 24.0], button).clicked() {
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
    }

    fn footer(&mut self, ui: &mut Ui) {
        if let Some(e) = &self.save_error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.horizontal(|ui| {
            if ui.link("Open config file").clicked()
                && let Err(e) = shell::edit(&self.config_path)
            {
                self.save_error = Some(format!("{e:#}"));
            }
            ui.weak("·");
            if ui.link("Open log").clicked()
                && let Err(e) = shell::open(&self.log_path)
            {
                self.save_error = Some(format!("{e:#}"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak("Changes apply immediately");
            });
        });
    }
}

/// Left-aligned label in the fixed-width label column.
fn field_label(ui: &mut Ui, text: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(LABEL_WIDTH, 20.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(LABEL_WIDTH);
            ui.label(text);
        },
    );
}

fn indented(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(LABEL_WIDTH + ui.spacing().item_spacing.x);
        add(ui);
    });
}

impl eframe::App for SettingsApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_recording(&ctx);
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
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                self.footer(ui);
            });
        });
        self.autosave();
    }
}
