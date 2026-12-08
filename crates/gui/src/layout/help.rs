//! Offline guide panels shared by the views that offer Help.

use std::ops::Range;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Panel, ScrollArea, TextStyle, TextWrapMode, Ui, WidgetText};

const SIDE_WIDTH: f32 = 300.0;
const SCROLL_ID: &str = "guide_scroll";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Guide {
    Game,
    Library,
    Configurations,
    #[cfg(not(target_arch = "wasm32"))]
    Studio,
}

impl Guide {
    fn markdown(self) -> &'static str {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Self::Game => include_str!("../../../../docs/player.md"),
            #[cfg(target_arch = "wasm32")]
            Self::Game => include_str!("../../../../docs/player-browser.md"),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Library => include_str!("../../../../docs/game-library.md"),
            #[cfg(target_arch = "wasm32")]
            Self::Library => include_str!("../../../../docs/game-library-browser.md"),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Configurations => include_str!("../../../../docs/configurations.md"),
            #[cfg(target_arch = "wasm32")]
            Self::Configurations => include_str!("../../../../docs/configurations-browser.md"),
            #[cfg(not(target_arch = "wasm32"))]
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
    document: GuideDocument,
    placement: Option<Placement>,
    scroll: f32,
}

#[derive(Debug, Default)]
pub struct Help {
    open: Option<Box<OpenGuide>>,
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
            self.open = self.open.is_none().then(|| {
                Box::new(OpenGuide {
                    guide,
                    document: GuideDocument::parse(guide.markdown()),
                    placement: None,
                    scroll: 0.0,
                })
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
                let output = scroll.show(ui, |ui| open.document.show(ui));
                open.scroll = output.state.clamped_offset().y;
                close
            })
            .inner;
        if close {
            self.open = None;
        }
    }
}

#[derive(Debug)]
enum Block {
    Space,
    Title(&'static str),
    Heading(&'static str),
    Paragraph(InlineText),
    Item(&'static str, InlineText),
}

#[derive(Debug, Default)]
struct GuideDocument {
    blocks: Vec<Block>,
    font_cache_probe: Option<WidgetText>,
    formats: Option<[TextFormat; 3]>,
}

impl GuideDocument {
    fn parse(markdown: &'static str) -> Self {
        let mut blocks = Vec::new();
        let mut lines = markdown.lines().peekable();
        while let Some(line) = lines.next().map(str::trim) {
            let block = if line.is_empty() {
                Block::Space
            } else if let Some(title) = line.strip_prefix("# ") {
                Block::Title(title)
            } else if let Some(title) = line.strip_prefix("## ") {
                Block::Heading(title)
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
                let text = InlineText::parse(&text);
                match item {
                    Some((marker, _)) => Block::Item(marker, text),
                    None => Block::Paragraph(text),
                }
            };
            blocks.push(block);
        }
        Self {
            blocks,
            ..Self::default()
        }
    }

    fn show(&mut self, ui: &mut Ui) {
        ui.set_max_width(ui.available_width().min(620.0));
        let paragraph_wrap = ui.wrap_mode();
        let formats = inline_formats(ui);
        // egui evicts this layout along with its other layouts when it replaces
        // the font atlas. It also uses different layouts at different pixel scales.
        let probe = ui.fonts_mut(|fonts| fonts.layout_job(LayoutJob::default()));
        let reuse_layouts = self.formats.as_ref() == Some(&formats)
            && matches!(&self.font_cache_probe, Some(WidgetText::Galley(previous))
                if std::ptr::eq(previous.as_ref(), probe.as_ref()));

        for block in &mut self.blocks {
            match block {
                Block::Space => ui.add_space(5.0),
                Block::Title(title) => {
                    ui.heading(*title);
                }
                Block::Heading(title) => {
                    ui.strong(*title);
                }
                Block::Paragraph(text) => {
                    text.show(ui, paragraph_wrap, &formats, reuse_layouts);
                }
                Block::Item(marker, text) => {
                    ui.horizontal_top(|ui| {
                        ui.label(*marker);
                        text.show(ui, TextWrapMode::Wrap, &formats, reuse_layouts);
                    });
                }
            }
        }
        self.formats = Some(formats);
        self.font_cache_probe = Some(probe.into());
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

fn inline_formats(ui: &Ui) -> [TextFormat; 3] {
    let visuals = ui.visuals();
    let body = TextFormat::simple(TextStyle::Body.resolve(ui.style()), visuals.text_color());
    let strong = TextFormat::simple(body.font_id.clone(), visuals.strong_text_color());
    let code = TextFormat {
        font_id: TextStyle::Monospace.resolve(ui.style()),
        background: visuals.code.bg_color,
        ..body.clone()
    };
    [body, strong, code]
}

#[derive(Clone, Copy, Debug)]
enum InlineStyle {
    Body,
    Strong,
    Code,
}

#[derive(Debug, Default)]
struct InlineText {
    text: String,
    sections: Vec<(Range<usize>, InlineStyle)>,
    layout: Option<WidgetText>,
}

impl InlineText {
    fn parse(mut text: &str) -> Self {
        let mut inline = Self::default();
        while let Some(start) = text.find(['*', '`']) {
            let (prefix, rest) = text.split_at(start);
            inline.append(prefix, InlineStyle::Body);
            let marked = rest
                .strip_prefix("**")
                .and_then(|rest| rest.split_once("**"))
                .map(|(value, rest)| (value, rest, InlineStyle::Strong))
                .or_else(|| {
                    rest.strip_prefix('`')
                        .and_then(|rest| rest.split_once('`'))
                        .map(|(value, rest)| (value, rest, InlineStyle::Code))
                });
            if let Some((value, rest, style)) = marked {
                inline.append(value, style);
                text = rest;
            } else {
                inline.append(&rest[..1], InlineStyle::Body);
                text = &rest[1..];
            }
        }
        inline.append(text, InlineStyle::Body);
        inline
    }

    fn append(&mut self, text: &str, style: InlineStyle) {
        let start = self.text.len();
        self.text.push_str(text);
        self.sections.push((start..self.text.len(), style));
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        wrap_mode: TextWrapMode,
        formats: &[TextFormat; 3],
        reuse_layouts: bool,
    ) {
        // Use the rounded width that egui stores in a completed text layout.
        let wrap = TextWrapping::from_wrap_mode_and_width(wrap_mode, ui.available_width().round());
        let halign = ui.layout().horizontal_placement();
        let justify = ui.layout().horizontal_justify();
        if !reuse_layouts
            || !matches!(&self.layout, Some(WidgetText::Galley(galley))
                if galley.job.wrap == wrap && galley.job.halign == halign && galley.job.justify == justify)
        {
            let mut job = LayoutJob {
                wrap,
                halign,
                justify,
                ..LayoutJob::default()
            };
            for (range, style) in &self.sections {
                job.append(
                    &self.text[range.clone()],
                    0.0,
                    formats[*style as usize].clone(),
                );
            }
            self.layout = Some(ui.fonts_mut(|fonts| fonts.layout_job(job)).into());
        }
        if let Some(text) = &self.layout {
            ui.label(text.clone());
        }
    }
}
