//! Observe the rendered guide and drive it with the same wheel input as a reader.

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gui::EmulatorApp;

pub fn assert_start(h: &Harness<'_, EmulatorApp>, title: &str, passage: &str) -> egui::Rect {
    let close = h.get_by_label("Close").rect();
    let title = h.get_by_label(title).rect();
    let passage = h.get_by_label_contains(passage).rect();
    let viewport = h.ctx.content_rect();
    assert!(viewport.contains_rect(close));
    assert!(viewport.contains_rect(title));
    assert!(viewport.contains_rect(passage));
    assert!(
        title.top() >= close.bottom(),
        "The guide did not open at its beginning"
    );
    assert!(passage.top() > title.top());
    title
}

pub fn visible_text_rows(h: &Harness<'_, EmulatorApp>, passage: &str) -> Option<usize> {
    h.output().shapes.iter().find_map(|clipped| {
        let egui::Shape::Text(text) = &clipped.shape else {
            return None;
        };
        (text.galley.text().contains(passage)
            && clipped.clip_rect.contains_rect(text.visual_bounding_rect()))
        .then_some(text.galley.rows.len())
    })
}

pub fn scroll_to_section(h: &mut Harness<'_, EmulatorApp>, title: egui::Rect, section: &str) {
    let close = h.get_by_label("Close").rect();
    let viewport = h.ctx.content_rect();
    let position = title.center();
    for _ in 0..100 {
        if h.query_by_label(section).is_some_and(|node| {
            let rect = node.rect();
            viewport.contains_rect(rect)
                && rect.top() > close.bottom()
                && visible_text_rows(h, section).is_some()
        }) {
            assert_eq!(h.get_by_label("Close").rect(), close);
            return;
        }
        h.input_mut().events.extend([
            egui::Event::PointerMoved(position),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                delta: egui::vec2(0.0, -90.0),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.run_steps(3);
    }
    panic!("Could not scroll the guide to {section}");
}
