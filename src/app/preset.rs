//! Which preset a chat has, the menu to choose one, and the part of the settings about them.

use super::view::{line, long_text, parameters, setting, setting_in};
use super::{App, Mode, Own};
use crate::presets::{self, OWN, Preset};
use crate::store::{Config, Thinking};
use crate::theme::t;
use crate::ui::{Icon, Kind, button, choices, icon_button, input, panel, text};
use eframe::egui::{self, Align, Layout, Margin, ScrollArea, Ui, UiBuilder, vec2};
use std::time::{Duration, Instant};

impl App {
    fn named(&self, name: &str) -> Option<&Preset> {
        self.presets.all.iter().find(|p| p.name == name)
    }

    /// The preset that new chats get when the user has not chosen one.
    fn of_the_model(&self) -> Option<&Preset> {
        self.presets.all.iter().find(|p| self.snapshot.online() && p.is_for(&self.snapshot.model))
    }

    /// The preset of a chat, or of the one that is not started yet. Nothing is the settings.
    fn preset_of(&self, id: Option<&str>) -> Option<&Preset> {
        if let Some(c) = id.and_then(|id| self.chats.iter().find(|c| c.id == id)) {
            return self.named(c.preset.as_deref()?);
        }
        match self.last_preset() {
            "" => self.of_the_model(),
            // It may have been deleted.
            name => self.named(name).or(self.of_the_model()),
        }
    }

    fn last_preset(&self) -> &str {
        if self.view.mode == Mode::Code { &self.config.code_preset } else { &self.config.chat_preset }
    }

    pub fn preset(&self) -> Option<&Preset> {
        self.preset_of(self.current.as_deref())
    }

    pub fn preset_name(&self) -> &str {
        self.preset().map_or(OWN, |p| &p.name)
    }

    /// What a new chat remembers.
    pub fn new_preset(&self) -> Option<String> {
        self.preset_of(None).map(|p| p.name.clone())
    }

    /// The settings with the preset of a chat over them.
    pub fn config_for(&self, id: Option<&str>) -> Config {
        let mut c = self.config.clone();
        if let Some(p) = self.preset_of(id) {
            p.apply(&mut c);
            c.thinking = self.level(Some(p));
        }
        c
    }

    /// The level that the user has chosen for this preset, or the one it asks for.
    pub fn level(&self, p: Option<&Preset>) -> Thinking {
        p.and_then(|p| self.config.preset_thinking.get(&p.name).copied().or(p.thinking)).unwrap_or(self.config.thinking)
    }

    /// What the agent is told beside its own instructions.
    pub fn told(&self, id: &str) -> String {
        let p = self.preset_of(Some(id)).filter(|p| !p.instructions.trim().is_empty());
        p.map(|p| format!("\n\nThe user has chosen these instructions for you:\n{}", p.instructions.trim())).unwrap_or_default()
    }

    /// For the open chat, or for the next new ones.
    pub fn choose_preset(&mut self, name: &str) {
        self.view.focus_input = true;
        if let Some(c) = self.current.clone().and_then(|id| self.chats.iter_mut().find(|c| c.id == id)) {
            c.preset = Some(name.to_owned()).filter(|n| n != OWN);
            self.disk.save(c);
            return;
        }
        let automatic = self.of_the_model().map_or(OWN, |p| &p.name) == name;
        let chosen = if automatic { String::new() } else { name.to_owned() };
        let mut config = self.config.clone();
        match self.view.mode {
            Mode::Code => config.code_preset = chosen,
            Mode::Chat => config.chat_preset = chosen,
        }
        self.set_config(config);
    }

    /// Keeps the lists of presets and skills like their folders, as long as one of them is shown.
    pub fn watch_own(&mut self, ui: &Ui) {
        const EVERY: Duration = Duration::from_secs(1);
        if self.view.watched.is_none_or(|t| t.elapsed() >= EVERY) {
            self.view.watched = Some(Instant::now());
            self.disk.load_skills();
        }
        ui.ctx().request_repaint_after(EVERY);
    }

    /// Name, first line, and a note for each choice.
    pub fn preset_lines(&self) -> Vec<[String; 3]> {
        let own = [OWN.to_owned(), "the instructions and parameters of your settings".to_owned(), String::new()];
        let first = |p: &Preset| p.instructions.lines().next().filter(|l| !l.is_empty()).map_or_else(|| p.facts(), str::to_owned);
        let note = |p: &Preset| if self.snapshot.online() && p.is_for(&self.snapshot.model) { "for this model".to_owned() } else { String::new() };
        std::iter::once(own).chain(self.presets.all.iter().map(|p| [p.name.clone(), first(p), note(p)])).collect()
    }

    pub fn preset_menu(&mut self, ui: &mut Ui) {
        let t = t();
        let now = self.preset_name().to_owned();
        let label = format!("as {now}");
        let r = button(&label).trailing(Icon::Down).kind(if now == OWN { Kind::Quiet } else { Kind::On }).show(ui);
        let mut picked = None;
        egui::Popup::menu(&r).gap(4.0).frame(panel(t.surface, t.line, Margin::same(4))).show(|ui| {
            self.watch_own(ui);
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for [name, about, note] in self.preset_lines() {
                    if line(ui, [&name, &about, &note], 130.0, 560.0, name == now, true).clicked() {
                        picked = Some(name);
                        ui.close();
                    }
                }
            });
        });
        r.on_hover_text("who the model is in this chat: instructions and parameters under one name");
        if let Some(name) = picked {
            self.choose_preset(&name);
        }
    }

    /// The presets in the settings. `c` is what is being changed there.
    pub fn preset_settings(&mut self, ui: &mut Ui, c: &Config) {
        let t = t();
        self.watch_own(ui);
        let about = "instructions and parameters under one name. choose one below the message box, or with /preset. what it does \
                     not say stays as it is here. a preset can never change access, the web or a program";
        text(ui, about, t.small, t.muted);
        ui.add_space(6.0);
        let width = ui.available_width();
        let now = self.preset_name().to_owned();
        let levels = self.levels().to_vec();
        let (mut saved, mut chosen, mut deleted, mut level) = (None, None, None, None);
        for p in &self.presets.all {
            let key = format!("preset {}", p.name);
            let open = self.view.tools_open.contains(&key);
            let asked = self.view.confirm.as_ref() == Some(&key);
            let first = p.instructions.lines().next().unwrap_or_default();
            // The spaces are for the buttons.
            let note = match p.file() {
                _ if asked => " ".repeat(18),
                Some(_) if p.name == now => "in use    ".to_owned(),
                Some(_) => " ".repeat(4),
                None if p.name == now => "in use".to_owned(),
                None => "built in".to_owned(),
            };
            let row = line(ui, [&p.name, first, &note], 130f32.min(width * 0.35), width, open, true);
            if row.clicked() {
                if open { self.view.tools_open.remove(&key) } else { self.view.tools_open.insert(key.clone()) };
            }
            if let Some(file) = p.file() {
                let place = row.rect.with_min_x(row.rect.right() - 130.0).shrink2(vec2(3.0, 0.0));
                let mut side = ui.new_child(UiBuilder::new().id_salt(("delete", &key)).max_rect(place).layout(Layout::right_to_left(Align::Center)));
                side.spacing_mut().item_spacing.x = 2.0;
                if !asked {
                    if icon_button(Icon::Trash, &format!("delete {}", p.name)).show(&mut side).clicked() {
                        self.view.confirm = Some(key.clone());
                    }
                } else if button("keep").kind(Kind::Quiet).show(&mut side).clicked() {
                    self.view.confirm = None;
                } else if button("delete").kind(Kind::Small).show(&mut side).clicked() {
                    self.view.confirm = None;
                    deleted = Some((p.name.clone(), file.to_owned()));
                }
            }
            if open {
                let mut draft = self.view.preset_drafts.get(&p.name).unwrap_or(p).clone();
                let shown = if draft.thinking == p.thinking { self.level(Some(p)) } else { draft.thinking.unwrap_or(c.thinking) };
                let shown = shown.closest(&self.snapshot.levels);
                panel(t.surface, t.line, Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let new = draft != *p;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if button("save preset").icon(Icon::Check).kind(Kind::Small).enabled(new).show(ui).clicked() {
                            saved = Some(draft.clone());
                        }
                        let tip = "for the open chat, or for new ones when none is open";
                        if p.name != now && button("use").kind(Kind::Small).show(ui).on_hover_text(tip).clicked() {
                            chosen = Some(p.name.clone());
                        }
                        if new {
                            text(ui, "not saved yet", t.small, t.muted);
                        }
                    });
                    ui.add_space(4.0);
                    ui.push_id(&key, |ui| {
                        long_text(ui, &mut draft.instructions, "the instructions of your settings", t.ink);
                        ui.add_space(4.0);
                        // What the model gets with this preset: its own values, and the others from the settings.
                        let mut before = c.clone();
                        draft.apply(&mut before);
                        let mut after = before.clone();
                        setting(ui, "thinking", &mut |ui| {
                            let all: Vec<_> = levels.iter().map(|l| (*l, l.name())).collect();
                            if let Some(l) = choices(ui, shown, &all).filter(|l| *l != shown) {
                                draft.thinking = Some(l);
                                level = Some(p.name.clone());
                            }
                        });
                        parameters(ui, &mut after);
                        draft.take(&before, &after);
                        let mut model = draft.model.clone().unwrap_or_default();
                        setting_in(ui, vec2(ui.available_width(), 32.0), "by itself with", &mut |ui| {
                            input(ui, &mut model, "no model", 150.0);
                            ui.add_space(6.0);
                            text(ui, "a part of the name of a model", t.small, t.muted);
                        });
                        draft.model = Some(model).filter(|m| !m.is_empty());
                    });
                    if (draft != *p) != new {
                        ui.ctx().request_repaint();
                    }
                    // What is not saved is still there when this is opened again.
                    if draft != *p { self.view.preset_drafts.insert(p.name.clone(), draft) } else { self.view.preset_drafts.remove(&p.name) };
                });
            }
            let ignored = p.ignored();
            if !ignored.is_empty() {
                text(ui, format!("{} also asks for this, which a preset can't change: {ignored}", p.name), t.small, t.warning);
            }
        }
        for (file, why) in &self.presets.broken {
            text(ui, format!("{file} can't be used: {why}"), t.small, t.warning);
        }
        if let Some(p) = saved {
            self.disk.save_preset(p);
        }
        if let Some((name, file)) = deleted {
            self.disk.remove_preset(file);
            self.view.preset_drafts.remove(&name);
            let mut config = self.config.clone();
            config.preset_thinking.remove(&name);
            for chosen in [&mut config.chat_preset, &mut config.code_preset] {
                if *chosen == name {
                    chosen.clear();
                }
            }
            self.set_config(config);
        }
        if let Some(name) = level {
            // The one chosen at the message box would hide it.
            let mut config = self.config.clone();
            config.preset_thinking.remove(&name);
            self.set_config(config);
        }
        if let Some(name) = chosen {
            self.choose_preset(&name);
        }
        ui.add_space(4.0);
        let online = self.snapshot.online();
        let model = self.snapshot.model.clone();
        let named = !self.view.preset_name.trim().is_empty();
        let (mut save, mut folder) = (false, false);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            input(ui, &mut self.view.preset_name, "name of a new preset", 180.0);
            let ready = named;
            save = button("save as preset").icon(Icon::Plus).kind(Kind::Small).enabled(ready).show(ui).on_hover_text("with the instructions and parameters of this page").clicked();
            folder = button("open folder").icon(Icon::Folder).kind(Kind::Small).show(ui).clicked();
        });
        if online && named {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let all = [(false, "only when chosen".to_owned()), (true, format!("by itself with {}", model.chars().take(24).collect::<String>()))];
                self.view.preset_model = choices(ui, self.view.preset_model, &all).unwrap_or(self.view.preset_model);
            });
        }
        if save {
            let p = Preset::of(&self.view.preset_name, c, (online && self.view.preset_model).then_some(model));
            match presets::refused(&p.name) {
                Some(why) => self.problem = Some(format!("the preset was not saved: {why}")),
                None => {
                    // Open, because its instructions are its own from now on.
                    self.view.tools_open.insert(format!("preset {}", p.name));
                    self.view.preset_drafts.remove(&p.name);
                    self.disk.save_preset(p);
                    self.view.preset_name.clear();
                }
            }
        }
        if folder {
            self.open_own(self.own_folder(Own::Presets));
        }
    }
}
