//! Offline guide panels shared by the views that offer Help.

use egui::text::{LayoutJob, TextFormat};
use egui::{Panel, ScrollArea, TextStyle, Ui};

const SIDE_WIDTH: f32 = 300.0;
const SCROLL_ID: &str = "guide_scroll";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Guide {
    Game,
    #[cfg(not(target_arch = "wasm32"))]
    Library,
    Configurations,
    Studio,
}

impl Guide {
    fn markdown(self) -> &'static str {
        match self {
            Self::Game => include_str!("../../../../docs/player.md"),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Library => include_str!("../../../../docs/game-library.md"),
            Self::Configurations => include_str!("../../../../docs/configurations.md"),
            Self::Studio => include_str!("../../../../docs/debugger.md"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Placement {
    Side,
    Below,
}

#[derive(Debug)]
struct OpenGuide {
    guide: Guide,
    placement: Option<Placement>,
    scroll: f32,
}

#[derive(Debug, Default)]
pub(crate) struct Help {
    open: Option<OpenGuide>,
}

impl Help {
    pub(super) fn retain_for(&mut self, guide: Option<Guide>) {
        if self.open.as_ref().map(|open| open.guide) != guide {
            self.open = None;
        }
    }

    pub(super) fn button(&mut self, ui: &mut Ui, guide: Guide) {
        if ui
            .add(egui::Button::new("Help").selected(self.open.is_some()))
            .on_hover_text("Read the guide for this view.")
            .clicked()
        {
            self.open = self.open.is_none().then_some(OpenGuide {
                guide,
                placement: None,
                scroll: 0.0,
            });
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        placement: Placement,
        header_action: impl FnOnce(&mut Ui),
    ) {
        let Some(open) = &mut self.open else {
            return;
        };
        let id = ("context_help", open.guide, placement);
        let max_height = ui.available_height() * 0.28;
        let panel = match placement {
            Placement::Side => Panel::right(id).exact_size(SIDE_WIDTH),
            Placement::Below => Panel::bottom(id),
        };
        let close = panel
            .show(ui, |ui| {
                if placement == Placement::Below {
                    ui.set_max_height(max_height);
                }
                let close = ui
                    .horizontal_wrapped(|ui| {
                        let close = ui
                            .button("Close")
                            .on_hover_text("Close the guide.")
                            .clicked();
                        header_action(ui);
                        close
                    })
                    .inner;
                ui.separator();

                let mut scroll = ScrollArea::vertical()
                    .id_salt(SCROLL_ID)
                    .auto_shrink([false, false])
                    .max_height(ui.available_height());
                if open.placement != Some(placement) {
                    // A reopened guide starts fresh. A resize carries its previous offset.
                    let id = ui.make_persistent_id(egui::IdSalt::new(SCROLL_ID));
                    egui::scroll_area::State::default().store(ui.ctx(), id);
                    scroll = scroll.vertical_scroll_offset(open.scroll);
                    open.placement = Some(placement);
                }
                let output = scroll.show(ui, |ui| render_markdown(ui, open.guide.markdown()));
                open.scroll = output.state.clamped_offset().y;
                close
            })
            .inner;
        if close {
            self.open = None;
        }
    }
}

fn render_markdown(ui: &mut Ui, markdown: &str) {
    ui.set_max_width(ui.available_width().min(620.0));
    let mut lines = markdown.lines().peekable();
    while let Some(line) = lines.next().map(str::trim) {
        if line.is_empty() {
            ui.add_space(5.0);
        } else if let Some(title) = line.strip_prefix("# ") {
            ui.heading(title);
        } else if let Some(title) = line.strip_prefix("## ") {
            ui.strong(title);
        } else {
            let item = list_item(line);
            let mut text = String::from(item.map_or(line, |(_, text)| text));
            while let Some(next) = lines.peek().copied() {
                let next_text = next.trim();
                if next_text.is_empty()
                    || next_text.starts_with('#')
                    || list_item(next_text).is_some()
                    || (item.is_some() && next == next_text)
                {
                    break;
                }
                text.push(' ');
                text.push_str(next_text);
                lines.next();
            }
            if let Some((marker, _)) = item {
                ui.horizontal_top(|ui| {
                    ui.label(marker);
                    ui.add(egui::Label::new(inline_text(ui, &text)).wrap());
                });
            } else {
                ui.label(inline_text(ui, &text));
            }
        }
    }
}

fn list_item(line: &str) -> Option<(&str, &str)> {
    if let Some(text) = line.strip_prefix("- ") {
        return Some(("•", text));
    }
    let (number, text) = line.split_once(". ")?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((&line[..=number.len()], text))
}

fn inline_text(ui: &Ui, mut text: &str) -> LayoutJob {
    let visuals = ui.visuals();
    let body = TextFormat::simple(TextStyle::Body.resolve(ui.style()), visuals.text_color());
    let strong = TextFormat::simple(body.font_id.clone(), visuals.strong_text_color());
    let code = TextFormat {
        font_id: TextStyle::Monospace.resolve(ui.style()),
        background: visuals.code_bg_color,
        ..body.clone()
    };
    let mut job = LayoutJob::default();
    while let Some(start) = text.find(['*', '`']) {
        let (prefix, rest) = text.split_at(start);
        job.append(prefix, 0.0, body.clone());
        let marked = rest
            .strip_prefix("**")
            .and_then(|rest| rest.split_once("**"))
            .map(|(value, rest)| (value, rest, &strong))
            .or_else(|| {
                rest.strip_prefix('`')
                    .and_then(|rest| rest.split_once('`'))
                    .map(|(value, rest)| (value, rest, &code))
            });
        if let Some((value, rest, format)) = marked {
            job.append(value, 0.0, format.clone());
            text = rest;
        } else {
            job.append(&rest[..1], 0.0, body.clone());
            text = &rest[1..];
        }
    }
    job.append(text, 0.0, body);
    job
}
