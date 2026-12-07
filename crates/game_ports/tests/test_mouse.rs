use game_ports::Mouse;

#[test]
fn restored_mouse_phases_normalize_with_idle_and_moving_axes(
) -> Result<(), Box<dyn std::error::Error>> {
    let x_pins = [0x0a, 0x08, 0x00, 0x02];
    let y_pins = [0x05, 0x04, 0x00, 0x01];
    for x in [0u8, 1, 2, 3, 4, 255] {
        for y in [0u8, 1, 2, 3, 4, 255] {
            for dx in [-1i32, 0, 1] {
                for dy in [-1i32, 0, 1] {
                    let mut saved = serde_json::to_value(Mouse::new())?;
                    saved["phase_x"] = x.into();
                    saved["phase_y"] = y.into();
                    let mut mouse: Mouse = serde_json::from_value(saved)?;
                    mouse.move_rel(dx, dy);
                    let expected_x = (i32::from(x) + dx).rem_euclid(4) as usize;
                    let expected_y = (i32::from(y) + dy).rem_euclid(4) as usize;
                    assert_eq!(mouse.step_cck(), x_pins[expected_x] | y_pins[expected_y]);
                    let state = serde_json::to_value(mouse)?;
                    assert_eq!(state["phase_x"], expected_x);
                    assert_eq!(state["phase_y"], expected_y);
                    assert_eq!(state["pending_x"], 0);
                    assert_eq!(state["pending_y"], 0);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn mouse_motion_saturates_then_consumes_one_count_per_cck() -> Result<(), Box<dyn std::error::Error>>
{
    let mut mouse = Mouse::new();
    mouse.move_rel(i32::MAX, i32::MIN);
    mouse.move_rel(1, -1);
    assert_eq!(mouse.step_cck(), 0x09);
    let state = serde_json::to_value(mouse)?;
    assert_eq!(state["pending_x"], i32::MAX - 1);
    assert_eq!(state["pending_y"], i32::MIN + 1);
    Ok(())
}
