//! Models tab: import, the sample-rate prompt, notices and the library: reorder, icons, rename,
//! default pitch and delete.
#![expect(dead_code, reason = "drawn again in step 10")]

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

use vc_models::LibraryError;

use crate::app::VcApp;
use crate::files;
use crate::import::Notice;
use crate::model::ModelSlot;

/// The sample rates RVC v2 models use.
const RATES: [u32; 3] = [32000, 40000, 48000];

/// The Models tab's own UI state.
#[derive(Default)]
pub struct ModelsUi {
    /// The model being renamed and the name typed so far.
    pub renaming: Option<(String, String)>,
    /// The model whose Delete waits for confirmation.
    pub confirm_delete: Option<String>,
    /// The model whose icon is being picked, and the picker's answer.
    pub icon_pick: Option<(String, Receiver<Option<PathBuf>>)>,
    /// The model whose default pitch is being dragged, and the value so far (saved on release).
    pub pitch_drag: Option<(String, i32)>,
}

/// What a click on a library row asks for.
enum Action {
    Select(String),
    MoveUp(String),
    MoveDown(String),
    Pitch(String, i32),
    PickIcon(String),
    StartRename(String, String),
    SaveRename,
    CancelRename,
    AskDelete(String),
    Delete(String),
    CancelDelete,
}

/// Side of a model icon, in points.
const ICON_SIZE: f32 = 24.0;

/// Carries out a row action; library errors become notices.
fn apply(app: &mut VcApp, action: Action) {
    match action {
        Action::Select(id) => app.select_model(&id),
        Action::MoveUp(id) => {
            let result = app.library.move_up(&id);
            report(app, "move", &id, result);
        }
        Action::MoveDown(id) => {
            let result = app.library.move_down(&id);
            report(app, "move", &id, result);
        }
        Action::Pitch(id, pitch) => {
            let result = app.library.set_default_pitch(&id, pitch);
            report(app, "set the pitch of", &id, result);
        }
        Action::PickIcon(id) => {
            let rx = files::pick_file("Choose an icon", "Images", &["png", "jpg", "jpeg"]);
            app.models_ui.icon_pick = Some((id, rx));
        }
        Action::StartRename(id, current) => app.models_ui.renaming = Some((id, current)),
        Action::SaveRename => {
            if let Some((id, new_name)) = app.models_ui.renaming.clone() {
                let result = app.library.rename(&id, &new_name);
                if report(app, "rename", &id, result) {
                    app.models_ui.renaming = None;
                }
            }
        }
        Action::CancelRename => app.models_ui.renaming = None,
        Action::AskDelete(id) => {
            let is_active = app.prefs.last_model.as_deref() == Some(id.as_str());
            match delete_blocked(is_active, app.is_running()) {
                Some(reason) => app.notices.push(Notice::Error(reason.to_string())),
                None => app.models_ui.confirm_delete = Some(id),
            }
        }
        Action::Delete(id) => {
            app.models_ui.confirm_delete = None;
            delete(app, &id);
        }
        Action::CancelDelete => app.models_ui.confirm_delete = None,
    }
}

/// Deletes a model and its file. The active model can only go while stopped; a slot that holds
/// the model is emptied first so the file is not in use.
fn delete(app: &mut VcApp, id: &str) {
    let is_active = app.prefs.last_model.as_deref() == Some(id);
    if let Some(reason) = delete_blocked(is_active, app.is_running()) {
        app.notices.push(Notice::Error(reason.to_string()));
        return;
    }
    // After "Original voice" the slot may still hold this model; its file must not be in use.
    let loaded = app.model.info().is_some_and(|info| info.id == id);
    if is_active || loaded {
        app.model = ModelSlot::Empty;
        app.pending = None;
    }
    // A switch to the deleted model would swap in a voice the library no longer has.
    if app.pending.as_ref().is_some_and(|p| p.id == id) {
        app.pending = None;
    }
    let result = app.library.remove(id);
    if report(app, "delete", id, result) {
        if is_active {
            app.prefs.last_model = None;
        }
        app.prefs.pitch_by_model.remove(id);
    }
}

/// Turns a library error into a notice; true on success.
fn report(app: &mut VcApp, action: &str, id: &str, result: Result<(), LibraryError>) -> bool {
    match result {
        Ok(()) => true,
        Err(e) => {
            let name = app.library.get(id).map_or(id, |e| e.name.as_str());
            app.notices
                .push(Notice::Error(format!("Could not {action} \"{name}\": {e}")));
            false
        }
    }
}

/// Picks up the icon picker's answer and makes the image the model's icon.
fn poll_icon_pick(app: &mut VcApp) {
    let Some((id, rx)) = &app.models_ui.icon_pick else {
        return;
    };
    let path = match rx.try_recv() {
        Err(TryRecvError::Empty) => return,
        Ok(path) => path,
        Err(TryRecvError::Disconnected) => None,
    };
    let id = id.clone();
    app.models_ui.icon_pick = None;
    let Some(path) = path else {
        return;
    };
    let result = app.library.set_icon(&id, &path);
    report(app, "set the icon of", &id, result);
}

/// The default pitch to save after an edit of model `id`'s pitch field, if any. While dragging,
/// the value is only held in `drag`; it is saved when the drag ends. Typing and arrow keys save
/// at once.
pub fn pitch_edit(
    drag: &mut Option<(String, i32)>,
    id: &str,
    value: i32,
    changed: bool,
    dragged: bool,
    drag_stopped: bool,
) -> Option<i32> {
    if drag_stopped {
        return drag
            .take_if(|(dragging, _)| dragging == id)
            .map(|(_, held)| held);
    }
    match (changed, dragged) {
        (true, true) => {
            *drag = Some((id.to_string(), value));
            None
        }
        (true, false) => Some(value),
        _ => None,
    }
}

/// Why the model cannot be deleted now.
pub fn delete_blocked(is_active: bool, running: bool) -> Option<&'static str> {
    (is_active && running).then_some("Stop the voice before deleting the active model.")
}

/// The first letter or digit, upper-cased; "?" when there is none.
pub fn avatar_letter(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "?".to_string(), |c| c.to_uppercase().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_blocked_cases() {
        assert_eq!(
            delete_blocked(true, true),
            Some("Stop the voice before deleting the active model.")
        );
        assert_eq!(delete_blocked(true, false), None);
        assert_eq!(delete_blocked(false, true), None);
        assert_eq!(delete_blocked(false, false), None);
    }

    #[test]
    fn pitch_edit_commits_once_per_drag() {
        let mut drag = None;
        // Dragging only holds the value.
        assert_eq!(pitch_edit(&mut drag, "a", 1, true, true, false), None);
        assert_eq!(pitch_edit(&mut drag, "a", 3, true, true, false), None);
        assert_eq!(drag, Some(("a".to_string(), 3)));
        // Nothing changes on a frame without input.
        assert_eq!(pitch_edit(&mut drag, "a", 3, false, true, false), None);
        // Releasing commits the last value.
        assert_eq!(pitch_edit(&mut drag, "a", 3, false, false, true), Some(3));
        assert_eq!(drag, None);
        // A click without movement commits nothing.
        assert_eq!(pitch_edit(&mut drag, "a", 0, false, false, true), None);
        // Typing or arrow keys commit at once.
        assert_eq!(pitch_edit(&mut drag, "a", -2, true, false, false), Some(-2));
        // Another row's release does not take this row's drag.
        assert_eq!(pitch_edit(&mut drag, "a", 5, true, true, false), None);
        assert_eq!(pitch_edit(&mut drag, "b", 0, false, false, true), None);
        assert_eq!(drag, Some(("a".to_string(), 5)));
    }

    #[test]
    fn avatar_letter_cases() {
        assert_eq!(avatar_letter("ana"), "A");
        assert_eq!(avatar_letter("  9lives"), "9");
        assert_eq!(avatar_letter("!!"), "?");
        assert_eq!(avatar_letter(""), "?");
    }
}
