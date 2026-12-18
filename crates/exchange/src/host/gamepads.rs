//! Native controller collection; keyboard and mouse use window events.

use crate::shared::queues::NATIVE_GAMEPADS;

pub fn collect_native_gamepad(
    gamepads: &mut crate::host::native_gamepads::NativeGamepads,
    observed: std::time::SystemTime,
) {
    let Ok(target) = NATIVE_GAMEPADS.lock() else {
        return;
    };
    let Some(sender) = &*target else {
        return;
    };
    let Ok(mut mailboxes) = sender.shared.mailboxes.lock() else {
        return;
    };
    let fresh = observed >= mailboxes.gamepads_started_at;
    let active = mailboxes.gamepads_active();
    gamepads.update_samples(&mut mailboxes.gamepad_samples);
    if mailboxes.sample_gamepads(None, active, fresh) {
        sender.repaint.request_repaint();
    }
}
