//! The page that a new user sees first. All of it is also in the settings, and can be skipped.

use super::App;
use super::view::{beside, centered, divider, field, heading, several, welcome};
use crate::agent;
use crate::process;
use crate::store::SERVER;
use crate::theme::t;
use crate::ui::{Icon, Kind, button, input, text};
use eframe::egui::{CentralPanel, Frame, Panel, ScrollArea, Ui};

const PI: &str = "npm install -g @earendil-works/pi-coding-agent";

impl App {
    /// Opens the page for a new user.
    pub fn set_up(&mut self) {
        self.view.settings = None;
        self.view.agent = agent::is_there(&crate::store::expand(&self.config.agent_command));
        self.view.setup = Some(Box::new(self.config.clone()));
    }

    pub fn first_steps(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(mut c) = self.view.setup.take() else { return };
        let plain = Frame::new().fill(t.bg);
        let (mut done, mut more) = (false, false);
        Panel::bottom("setup_foot").exact_size(66.0).resizable(false).show_separator_line(false).frame(plain).show(ui, |ui| {
            centered(ui, t.empty, |ui| {
                divider(ui);
                ui.horizontal(|ui| {
                    done = button("start").icon(Icon::Check).show(ui).clicked();
                    more = button("all settings").show(ui).on_hover_text("everything else that can be changed").clicked();
                    if let Some(p) = &self.problem {
                        text(ui, p.as_str(), t.small, t.error);
                    }
                });
            });
        });
        CentralPanel::default().frame(plain).show(ui, |ui| {
            ScrollArea::vertical().id_salt("setup").auto_shrink(false).show(ui, |ui| {
                welcome(ui, 0.04, "Welcome to Huli", "A few things to start with. Skip what you like, all of it is in the settings too.");
                ui.add_space(18.0);
                centered(ui, t.empty, |ui| {
                    field(ui, "your name", "for the greeting. the model does not get it", &mut |ui, w| {
                        input(ui, &mut c.user_name, "none", w);
                    });
                    divider(ui);
                    heading(ui, "model");
                    self.model_steps(ui, &mut c);
                    divider(ui);
                    heading(ui, "look");
                    self.theme_choice(ui);
                    ui.add_space(4.0);
                    self.layout_choice(ui);
                    ui.add_space(4.0);
                    self.letter_settings(ui);
                    (c.theme, c.colors) = (self.config.theme.clone(), self.config.colors.clone());
                    (c.layout, c.letters) = (self.config.layout.clone(), self.config.letters.clone());
                    divider(ui);
                    heading(ui, "code mode");
                    if self.view.agent {
                        text(ui, "pi is installed, so the model can also work in the folders of your projects", t.small, t.muted);
                    } else {
                        text(ui, "to let the model work in your projects, install the pi coding agent:", t.small, t.muted);
                        ui.horizontal(|ui| {
                            text(ui, PI, t.small, t.ink);
                            crate::markdown::copy_button(ui, PI);
                        });
                    }
                    divider(ui);
                    heading(ui, "folders");
                    self.folder_settings(ui, &mut c);
                    ui.add_space(16.0);
                });
            });
        });
        if done || more {
            self.set_config(*c);
            self.view.focus_input = true;
            if more {
                self.toggle_settings();
            }
        } else {
            self.view.setup = Some(c);
        }
    }

    /// Finds the server that runs, or helps to start one.
    fn model_steps(&mut self, ui: &mut Ui, c: &mut crate::store::Config) {
        let t = t();
        if self.snapshot.online() {
            let model = if self.snapshot.model.is_empty() { "a server" } else { &self.snapshot.model };
            text(ui, format!("found {model} on port {}, so there is nothing to do", self.config.port), t.small, t.added);
            return;
        }
        text(ui, "no model server runs yet. huli can start it", t.small, t.muted);
        field(ui, "program", "rustingstrata, or your own script", &mut |ui, w| {
            input(ui, &mut c.server_command, SERVER, w);
        });
        several(ui, "other programs", "one in each line, such as scripts for other models", "none", &mut c.other_servers);
        let mut choose = false;
        if process::takes_model(c) {
            field(ui, "model file", "a gguf file. the first part, if it has several", &mut |ui, w| {
                input(ui, &mut c.model_file, "none yet", w - 86.0);
                choose = button("choose").kind(Kind::Small).enabled(!self.choosing).show(ui).clicked();
            });
        }
        if choose {
            self.choose_model(false);
        }
        beside(ui, "", &mut |ui| {
            if self.server.is_some() {
                self.stop_button(ui, Kind::Small);
            } else if button("start server").icon(Icon::Power).kind(Kind::Small).show(ui).clicked() {
                self.set_config(c.clone());
                self.start_server();
            }
        });
    }
}
