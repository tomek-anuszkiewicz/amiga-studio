use super::{
    with_inbox, KeyCommand, KeyRoute, KeyboardInbox, KeyboardPolicy, KeyboardRouter, F12_POSITION,
};
use crate::host_keys::{frontend_key_position, host_key_name};
use crate::player_config::{FrontendAction, FrontendBindings};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioKeyCommand {
    ToggleView,
    StepInstruction,
    HistoryBack,
    StepCck,
    StepField,
    StepLine,
    Microcode,
    Recording,
}

#[derive(Debug, Clone)]
pub struct StudioKeyboardPolicy {
    pub developer: bool,
    pub can_edit: bool,
}

#[derive(Clone, Copy)]
enum StudioModifier {
    Any,
    Unshifted,
    Shift,
    Alt,
}

const STUDIO_SHORTCUTS: &[(&str, StudioModifier, StudioKeyCommand)] = &[
    (
        "F10",
        StudioModifier::Unshifted,
        StudioKeyCommand::StepInstruction,
    ),
    ("F10", StudioModifier::Shift, StudioKeyCommand::HistoryBack),
    ("F11", StudioModifier::Unshifted, StudioKeyCommand::StepCck),
    ("F11", StudioModifier::Shift, StudioKeyCommand::StepField),
    ("F8", StudioModifier::Any, StudioKeyCommand::Microcode),
    ("KeyT", StudioModifier::Alt, StudioKeyCommand::Recording),
];

impl StudioKeyCommand {
    pub(crate) fn shortcut_name(
        self,
        studio_active: bool,
        bindings: &FrontendBindings,
    ) -> Option<String> {
        if self == Self::ToggleView {
            return Some(host_key_name(F12_POSITION));
        }
        if !studio_active {
            return None;
        }
        let &(position, modifier, _) = STUDIO_SHORTCUTS
            .iter()
            .find(|(_, _, action)| *action == self)?;
        if FrontendAction::EDITABLE_KEYS
            .into_iter()
            .any(|action| frontend_key_position(bindings.binding(action)) == Some(position))
        {
            return None;
        }
        let key = host_key_name(position);
        Some(match modifier {
            StudioModifier::Shift => format!("Shift+{key}"),
            StudioModifier::Alt => format!("Alt+{key}"),
            StudioModifier::Any | StudioModifier::Unshifted => key,
        })
    }
}

impl KeyboardRouter {
    pub(super) fn studio_command(
        &self,
        physical: &str,
        policy: &KeyboardPolicy,
    ) -> Option<StudioKeyCommand> {
        if !policy.studio.developer || policy.running || !policy.studio.can_edit {
            return None;
        }
        let shift = self.held("ShiftLeft") || self.held("ShiftRight");
        let alt = self.held("AltLeft") || self.held("AltRight");
        STUDIO_SHORTCUTS
            .iter()
            .find_map(|&(position, modifier, command)| {
                (position == physical
                    && match modifier {
                        StudioModifier::Any => true,
                        StudioModifier::Unshifted => !shift,
                        StudioModifier::Shift => shift,
                        StudioModifier::Alt => alt,
                    })
                .then_some(command)
            })
    }

    pub(super) fn switch_view(&mut self, policy: &mut KeyboardPolicy) {
        if !policy.studio.developer {
            policy.pause_pending = true;
        }
        self.suspend();
        policy.studio.developer = !policy.studio.developer;
    }
}

impl KeyboardInbox {
    pub(super) fn retain_queued_view(&self, mut policy: KeyboardPolicy) -> KeyboardPolicy {
        // F12 changes routing immediately, before the GUI applies the queued command.
        if let Some(previous) = &self.policy {
            if previous.studio.developer != policy.studio.developer
                && self.pending.iter().any(|decision| {
                    matches!(
                        decision.route,
                        KeyRoute::Command {
                            action: KeyCommand::Studio(StudioKeyCommand::ToggleView),
                            pressed: true,
                        }
                    )
                })
            {
                policy.studio.developer = previous.studio.developer;
            }
        }
        policy
    }
}

const TEXT_EDITORS_ID: &str = "session_text_editors";

pub fn begin_editor_collection(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove_temp::<Vec<EditorRegion>>(egui::Id::unique(TEXT_EDITORS_ID)));
}

#[derive(Clone)]
struct EditorRegion {
    id: egui::Id,
    rect: egui::Rect,
    layer: egui::LayerId,
}

pub fn text_edit(ui: &mut egui::Ui, edit: egui::TextEdit<'_>) -> egui::Response {
    let response = ui.add(edit);
    if response.enabled() && response.interact_rect.is_positive() {
        ui.ctx().data_mut(|data| {
            data.get_temp_mut_or_default::<Vec<EditorRegion>>(egui::Id::unique(TEXT_EDITORS_ID))
                .push(EditorRegion {
                    id: response.id,
                    rect: response.interact_rect,
                    layer: response.layer_id,
                });
        });
    }
    response
}

/// Give a visible editor the first key even when the click and key precede the next frame.
pub fn receive_pointer_press(ctx: &egui::Context, position: egui::Pos2) {
    let layer = ctx.layer_id_at(position);
    let editor_id = ctx.data(|data| {
        data.get_temp::<Vec<EditorRegion>>(egui::Id::unique(TEXT_EDITORS_ID))
            .and_then(|editors| {
                editors
                    .iter()
                    .find(|editor| Some(editor.layer) == layer && editor.rect.contains(position))
                    .map(|editor| editor.id)
            })
    });
    if let Some(id) = editor_id {
        // TextEdit processes text before applying focus from a click in the same frame.
        ctx.memory_mut(|memory| memory.request_focus(id));
        with_inbox(ctx, |inbox| {
            if let Some(policy) = &mut inbox.policy {
                policy.gui_owns_input = true;
                inbox.suspend_guest();
            }
        });
    }
}
