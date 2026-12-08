mod common;

use common::keyboard::button;
use exchange::host_input::HostInputEvent;

#[test]
fn window_pointer_motion_and_button_edges_require_capture() {
    let mut pointer = gui::window_pointer::WindowPointer::default();
    let motion = egui::Event::MouseMoved(egui::vec2(3.0, -2.0));
    assert_eq!(pointer.translate(&motion, false), None);
    assert_eq!(
        pointer.translate(&motion, true),
        Some(HostInputEvent::MouseMotion {
            port: 0,
            dx: 3,
            dy: -2
        })
    );
    for (raw, index) in [
        (egui::PointerButton::Primary, 0),
        (egui::PointerButton::Secondary, 1),
    ] {
        for pressed in [true, false] {
            assert_eq!(
                pointer.translate(&button(raw, pressed), true),
                Some(HostInputEvent::MouseButtons {
                    port: 0,
                    left: pressed && index == 0,
                    right: pressed && index == 1,
                    middle: false
                })
            );
        }
    }
}

#[test]
fn window_pointer_ignores_uncaptured_and_unmapped_button_edges() {
    let mut pointer = gui::window_pointer::WindowPointer::default();
    assert_eq!(
        pointer.translate(&button(egui::PointerButton::Primary, true), false),
        None
    );
    for raw in [egui::PointerButton::Middle, egui::PointerButton::Extra1] {
        for pressed in [true, false] {
            assert_eq!(pointer.translate(&button(raw, pressed), true), None);
        }
    }
}
