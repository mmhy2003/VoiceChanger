//! Models tab: import, the sample-rate prompt, notices and the library: reorder, icons, rename,
//! default pitch and delete.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::SystemTime;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, NumberInputEvent, StepAction};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Entity, Focusable as _, FontWeight, Image,
    ImageFormat, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div, img, prelude::FluentBuilder as _, px,
};
use vc_models::{LibraryError, ModelEntry, PITCH_RANGE};

use crate::app::{Tab, VcApp};
use crate::files;
use crate::help::{self, Id, Topic};
use crate::import::{Notice, offer_convert_text};
use crate::model::ModelSlot;
use crate::tabs::voice::khz;
use crate::theme::MONO;
use crate::widgets::{self, parse_number, step_number};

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
    /// Icons read from disk, with the modification time they were read at; `None` when the
    /// file could not be read as an image.
    pub icons: HashMap<PathBuf, (SystemTime, Option<Arc<Image>>)>,
}

/// The Models tab's stateful controls: the rename field and one default-pitch field per model.
pub struct ModelsWidgets {
    pub rename: Entity<InputState>,
    pub pitch: HashMap<String, Entity<InputState>>,
}

impl ModelsWidgets {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            rename: cx.new(|cx| InputState::new(window, cx)),
            pitch: HashMap::new(),
        }
    }

    /// Typing in the rename field updates the name; Enter saves it.
    pub fn subscribe(&self, window: &mut Window, cx: &mut Context<VcApp>) -> Vec<Subscription> {
        vec![cx.subscribe_in(
            &self.rename,
            window,
            |app, state, e: &InputEvent, _, cx| match e {
                InputEvent::Change => {
                    let typed = state.read(cx).value().to_string();
                    if let Some((_, name)) = &mut app.models_ui.renaming {
                        *name = typed;
                    }
                }
                InputEvent::PressEnter { .. } => {
                    apply(app, Action::SaveRename);
                    cx.notify();
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        )]
    }

    /// Makes a pitch field for each new model, drops the fields of models that left the
    /// library, and shows each saved default pitch unless its field is being typed in.
    pub fn sync(app: &mut VcApp, window: &mut Window, cx: &mut Context<VcApp>) {
        let saved: Vec<(String, i32)> = app
            .library
            .entries()
            .iter()
            .map(|e| (e.id.clone(), e.default_pitch))
            .collect();
        let fields = &mut app.models_widgets.pitch;
        fields.retain(|id, _| saved.iter().any(|(kept, _)| kept == id));
        for (id, pitch) in saved {
            let Some(state) = fields.get(&id) else {
                let state = pitch_field(&id, pitch, window, cx);
                fields.insert(id, state);
                continue;
            };
            let field = state.read(cx);
            let typing = field.focus_handle(cx).is_focused(window);
            if !typing && parse_number(&field.value(), &PITCH_RANGE) != Some(pitch) {
                state.update(cx, |s, cx| s.set_value(pitch.to_string(), window, cx));
            }
        }
    }
}

/// A default-pitch field for model `id`: typing saves the number typed, and − and + (or the
/// Up and Down keys) step the saved value.
fn pitch_field(
    id: &str,
    pitch: i32,
    window: &mut Window,
    cx: &mut Context<VcApp>,
) -> Entity<InputState> {
    let state = cx.new(|cx| InputState::new(window, cx).default_value(pitch.to_string()));
    let typed_id = id.to_string();
    cx.subscribe_in(&state, window, move |app, state, e: &InputEvent, _, cx| {
        if !matches!(e, InputEvent::Change) {
            return;
        }
        if let Some(v) = parse_number(&state.read(cx).value(), &PITCH_RANGE) {
            save_pitch(app, &typed_id, v);
            cx.notify();
        }
    })
    .detach();
    let stepped_id = id.to_string();
    cx.subscribe_in(
        &state,
        window,
        move |app, state, e: &NumberInputEvent, window, cx| {
            let NumberInputEvent::Step(action) = e;
            let Some(current) = app.library.get(&stepped_id).map(|e| e.default_pitch) else {
                return;
            };
            let delta = match action {
                StepAction::Increment => 1,
                StepAction::Decrement => -1,
            };
            let v = step_number(current, delta, &PITCH_RANGE);
            state.update(cx, |s, cx| s.set_value(v.to_string(), window, cx));
            save_pitch(app, &stepped_id, v);
            cx.notify();
        },
    )
    .detach();
    state
}

/// Saves a typed or stepped default pitch through [`pitch_edit`].
fn save_pitch(app: &mut VcApp, id: &str, value: i32) {
    if let Some(pitch) = pitch_edit(&mut app.models_ui.pitch_drag, id, value, true, false, false) {
        apply(app, Action::Pitch(id.to_string(), pitch));
    }
}

/// The Models tab: the Models card (Import…, Open folder, the rate prompt and notices), then
/// the Library card with one row per model.
pub fn render(app: &mut VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let ui = &mut app.models_ui;
    let icons: Vec<_> = app
        .library
        .entries()
        .iter()
        .map(|e| {
            app.library
                .icon_path(e)
                .and_then(|path| icon_image(ui, &path))
        })
        .collect();
    let app = &*app;
    v_flex()
        .gap_3()
        .child(models_card(app, cx))
        .child(library_card(app, icons, cx))
}

/// Import…, Open folder, the sample-rate prompt and the notices.
fn models_card(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let import = Button::new("models-import")
        .label("Import…")
        .disabled(app.import_pick_rx.is_some())
        .on_click(cx.listener(|app, _, _, cx| {
            app.pick_import();
            cx.notify();
        }));
    let open = Button::new("models-open-folder")
        .label("Open folder")
        .on_click(cx.listener(|app, _, _, _| files::open_folder(app.library.root())));
    let notices: Vec<_> = app
        .notices
        .iter()
        .enumerate()
        .map(|(i, n)| notice(i, n, cx))
        .collect();
    widgets::card("card-models", "Models", Some(Topic::Models), cx)
        .child(
            h_flex()
                .gap_2()
                .child(help::ui::tip("models-import", import, Id::Import))
                .child(help::ui::tip("models-open-folder", open, Id::OpenFolder)),
        )
        .children(rate_prompt(app, cx))
        .children(notices)
}

/// Asks for the sample rate of an imported file that does not say it.
fn rate_prompt(app: &VcApp, cx: &mut Context<VcApp>) -> Option<impl IntoElement + use<>> {
    let src = app.importer.needs_rate()?;
    let file = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let rates = RATES.map(|sr| {
        Button::new(format!("models-rate-{sr}"))
            .label(khz(sr))
            .small()
            .on_click(cx.listener(move |app, _, _, cx| {
                app.importer.choose_rate(sr, &app.library);
                cx.notify();
            }))
    });
    let cancel = Button::new("models-rate-cancel")
        .label("Cancel")
        .small()
        .on_click(cx.listener(|app, _, _, cx| {
            app.importer.cancel_rate();
            cx.notify();
        }));
    Some(
        v_flex()
            .id("models-rate")
            .test_support()
            .gap_2()
            .p_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .child(format!("\"{file}\" does not say its sample rate. Pick it:"))
            .child(h_flex().gap_2().children(rates).child(cancel)),
    )
}

/// Notice `i`: an error in the danger colour, information, or the offer to convert a PyTorch
/// file, each with Dismiss.
fn notice(i: usize, notice: &Notice, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (text, colour, convert) = match notice {
        Notice::Error(msg) => (msg.clone(), Some(theme.danger), None),
        Notice::Info(msg) => (msg.clone(), None, None),
        Notice::OfferConvert(path) => (offer_convert_text(path), None, Some(path.clone())),
    };
    let border = colour.unwrap_or(theme.border);
    let radius = theme.radius;
    let convert = convert.map(|path| {
        Button::new(format!("notice-{i}-convert"))
            .label("Open in Convert")
            .small()
            .on_click(cx.listener(move |app, _, _, cx| {
                if i < app.notices.len() {
                    app.notices.remove(i);
                }
                app.convert_file = Some(path.clone());
                app.tab = Tab::Convert;
                cx.notify();
            }))
    });
    let dismiss = Button::new(format!("notice-{i}-dismiss"))
        .label("Dismiss")
        .small()
        .on_click(cx.listener(move |app, _, _, cx| {
            if i < app.notices.len() {
                app.notices.remove(i);
            }
            cx.notify();
        }));
    h_flex()
        .id(format!("notice-{i}"))
        .test_support()
        .gap_2()
        .p_2()
        .rounded(radius)
        .border_1()
        .border_color(border)
        .child(
            div()
                .flex_1()
                .when_some(colour, |d, c| d.text_color(c))
                .child(text),
        )
        .children(convert)
        .child(dismiss)
}

/// One row per model, or how to add the first one.
fn library_card(
    app: &VcApp,
    icons: Vec<Option<Arc<Image>>>,
    cx: &mut Context<VcApp>,
) -> impl IntoElement + use<> {
    let card = widgets::card("card-library", "Library", None, cx);
    let entries = app.library.entries();
    if entries.is_empty() {
        return card.child(
            div()
                .id("models-empty")
                .test_support()
                .text_color(cx.theme().muted_foreground)
                .child("No models yet. Import an RVC v2 .onnx file or drop one on the window."),
        );
    }
    let rows: Vec<_> = entries
        .iter()
        .zip(icons)
        .enumerate()
        .map(|(i, (entry, icon))| row(app, i, entry, icon, cx))
        .collect();
    card.children(rows)
}

/// A click handler that applies the action `make` builds.
fn act(
    cx: &mut Context<VcApp>,
    make: impl Fn() -> Action + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |app, _, _, cx| {
        apply(app, make());
        cx.notify();
    })
}

/// Model `entry`, at position `i`: reorder, icon, name or rename field, rate, default pitch,
/// Icon…, Rename and Delete, then the delete confirmation when asked.
fn row(
    app: &VcApp,
    i: usize,
    entry: &ModelEntry,
    icon: Option<Arc<Image>>,
    cx: &mut Context<VcApp>,
) -> impl IntoElement + use<> {
    let (danger, muted, border) = {
        let theme = cx.theme();
        (theme.danger, theme.muted_foreground, theme.border)
    };
    let id = entry.id.clone();
    let el = |part: &str| format!("model-{id}-{part}");
    let last = app.library.entries().len() - 1;
    let exists = app.library.file_exists(entry);
    let is_active = app.prefs.last_model.as_deref() == Some(id.as_str());
    let picking_icon = app.models_ui.icon_pick.is_some();
    let with = |make: fn(String) -> Action| {
        let id = id.clone();
        move || make(id.clone())
    };

    let mut reorder = |part: &str, icon: IconName, enabled: bool, action| {
        let button = Button::new(el(part))
            .icon(icon)
            .ghost()
            .xsmall()
            .disabled(!enabled)
            .on_click(act(cx, with(action)));
        help::ui::tip(&el(part), button, Id::Reorder)
    };
    let up = reorder("up", IconName::ChevronUp, exists && i > 0, Action::MoveUp);
    let down = reorder(
        "down",
        IconName::ChevronDown,
        exists && i < last,
        Action::MoveDown,
    );

    let renaming = app
        .models_ui
        .renaming
        .as_ref()
        .is_some_and(|(renaming, _)| *renaming == id);
    let name = if renaming {
        let field = div()
            .id(el("rename-field"))
            .test_support()
            .w(px(160.))
            .child(Input::new(&app.models_widgets.rename).small());
        let save = Button::new(el("save"))
            .label("Save")
            .small()
            .on_click(act(cx, || Action::SaveRename));
        let cancel = Button::new(el("cancel"))
            .label("Cancel")
            .small()
            .on_click(act(cx, || Action::CancelRename));
        h_flex().gap_1().child(field).child(save).child(cancel)
    } else {
        let button = Button::new(el("name"))
            .label(entry.name.clone())
            .ghost()
            .selected(is_active)
            .disabled(!exists)
            .on_click(act(cx, with(Action::Select)));
        h_flex().child(help::ui::tip(&el("name"), button, Id::ModelName))
    };

    let rate = div()
        .id(el("rate"))
        .test_support()
        .px_1()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(border)
        .text_xs()
        .font_family(MONO)
        .text_color(muted)
        .child(khz(entry.sample_rate));

    let pitch = app.models_widgets.pitch.get(&id).map(|state| {
        h_flex()
            .gap_1()
            .when(!exists, |row| row.opacity(0.5))
            .child(help::ui::tip(
                &el("pitch-label"),
                div().text_sm().child("Default pitch"),
                Id::DefaultPitch,
            ))
            .child(help::ui::tip(
                &el("pitch"),
                widgets::number_field(el("pitch"), state, exists),
                Id::DefaultPitch,
            ))
    });

    let icon_button = Button::new(el("icon"))
        .label("Icon…")
        .small()
        .disabled(!exists || picking_icon)
        .on_click(act(cx, with(Action::PickIcon)));
    let rename_id = id.clone();
    let rename_name = entry.name.clone();
    let rename = Button::new(el("rename"))
        .label("Rename")
        .small()
        .disabled(!exists)
        .on_click(cx.listener(move |app, _, window, cx| {
            apply(
                app,
                Action::StartRename(rename_id.clone(), rename_name.clone()),
            );
            app.models_widgets.rename.update(cx, |field, cx| {
                field.set_value(rename_name.clone(), window, cx);
                field.select_all(window, cx);
                field.focus(window, cx);
            });
            cx.notify();
        }));
    let delete = Button::new(el("delete"))
        .label("Delete")
        .small()
        .on_click(act(cx, with(Action::AskDelete)));
    let tip = |part: &str, button: Button| help::ui::tip(&el(part), button, Id::IconRenameDelete);

    let line = h_flex()
        .id(el("row"))
        .test_support()
        .flex_wrap()
        .gap_2()
        .child(up)
        .child(down)
        .child(icon_view(&id, icon, &entry.name, cx))
        .child(name)
        .child(rate)
        .children(pitch)
        .child(tip("icon", icon_button))
        .child(tip("rename", rename))
        .child(tip("delete", delete))
        .children((!exists).then(|| {
            div()
                .id(el("missing"))
                .test_support()
                .text_sm()
                .text_color(danger)
                .child("file missing")
        }));

    let confirm = (app.models_ui.confirm_delete.as_ref() == Some(&id)).then(|| {
        h_flex()
            .id(el("confirm"))
            .test_support()
            .gap_2()
            .p_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(danger)
            .child(div().flex_1().child(format!(
                "Delete \"{}\"? This removes the model file.",
                entry.name
            )))
            .child(
                Button::new(el("confirm-delete"))
                    .label("Delete")
                    .danger()
                    .small()
                    .on_click(act(cx, with(Action::Delete))),
            )
            .child(
                Button::new(el("confirm-cancel"))
                    .label("Cancel")
                    .small()
                    .on_click(act(cx, || Action::CancelDelete)),
            )
    });
    v_flex().gap_1().child(line).children(confirm)
}

/// The model's icon at 24 px (`-image`), or a round avatar with its first letter (`-avatar`).
fn icon_view(
    id: &str,
    icon: Option<Arc<Image>>,
    name: &str,
    cx: &mut Context<VcApp>,
) -> impl IntoElement + use<> {
    let size = px(ICON_SIZE);
    let el = |part: &str| format!("model-{id}-{part}");
    match icon {
        Some(image) => div()
            .id(el("image"))
            .test_support()
            .size(size)
            .flex_none()
            .child(img(image).size(size)),
        None => div()
            .id(el("avatar"))
            .test_support()
            .size(size)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(cx.theme().secondary)
            .font_weight(FontWeight::SEMIBOLD)
            .text_sm()
            .child(avatar_letter(name)),
    }
}

/// The image at `path`, read again when its modification time changed. A PNG or JPEG (by
/// extension) that decodes gives the image; anything else is cached as `None`.
fn icon_image(ui: &mut ModelsUi, path: &Path) -> Option<Arc<Image>> {
    let mtime = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    if let Some((seen, image)) = ui.icons.get(path)
        && *seen == mtime
    {
        return image.clone();
    }
    let image = read_icon(path).map(Arc::new);
    ui.icons.insert(path.to_path_buf(), (mtime, image.clone()));
    image
}

/// A PNG or JPEG file, checked by decoding it.
fn read_icon(path: &Path) -> Option<Image> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    let (format, decode) = match ext.as_str() {
        "png" => (ImageFormat::Png, image::ImageFormat::Png),
        "jpg" | "jpeg" => (ImageFormat::Jpeg, image::ImageFormat::Jpeg),
        _ => return None,
    };
    let bytes = std::fs::read(path).ok()?;
    image::load_from_memory_with_format(&bytes, decode).ok()?;
    Some(Image::from_bytes(format, bytes))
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
pub(crate) fn poll_icon_pick(app: &mut VcApp) {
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
    if report(app, "set the icon of", &id, result)
        && let Some(icon) = app.library.get(&id).and_then(|e| app.library.icon_path(e))
    {
        // The new image may have the old file name and modification time; read it again.
        app.models_ui.icons.remove(&icon);
    }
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

    /// Writes a `side`x`side` PNG to `path` and sets its modification time to `mtime`.
    fn write_png(path: &Path, side: u32, mtime: SystemTime) {
        image::RgbaImage::new(side, side)
            .save_with_format(path, image::ImageFormat::Png)
            .expect("write a png");
        std::fs::File::options()
            .write(true)
            .open(path)
            .and_then(|f| f.set_modified(mtime))
            .expect("set the mtime");
    }

    #[test]
    fn icon_cache_falls_back_and_reloads() {
        let dir = crate::testutil::TempDir::new("models-icon-cache");
        let mut ui = ModelsUi::default();
        let png = dir.path().join("ana.png");
        assert!(icon_image(&mut ui, &png).is_none(), "a missing file");

        std::fs::write(&png, b"not a png").unwrap();
        assert!(icon_image(&mut ui, &png).is_none(), "an unreadable image");

        let t0 = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        write_png(&png, 1, t0);
        let first = icon_image(&mut ui, &png).expect("a 1x1 png");
        let again = icon_image(&mut ui, &png).expect("still there");
        assert!(Arc::ptr_eq(&first, &again), "read once per mtime");

        write_png(&png, 2, t0 + std::time::Duration::from_secs(5));
        let reloaded = icon_image(&mut ui, &png).expect("a 2x2 png");
        assert!(!Arc::ptr_eq(&first, &reloaded), "a new mtime reloads");
        assert_ne!(first.bytes, reloaded.bytes);

        let jpg = dir.path().join("bo.jpg");
        image::RgbImage::new(1, 1)
            .save_with_format(&jpg, image::ImageFormat::Jpeg)
            .unwrap();
        assert!(icon_image(&mut ui, &jpg).is_some(), "a jpeg");
        let gif = dir.path().join("cy.gif");
        std::fs::write(&gif, b"GIF89a").unwrap();
        assert!(icon_image(&mut ui, &gif).is_none(), "not png or jpeg");
    }

    mod view {
        use std::time::{Duration, Instant};

        use gpui_kit::component::ThemeMode;
        use gpui_kit::component::input::InputEvent;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
        use vc_engine::ModelMeta;

        use super::super::*;
        use crate::app::Tab;
        use crate::import::Importer;
        use crate::testutil::{click, press, shown, test_app};
        use crate::theme;

        /// Whether the control `id` in the current frame is disabled.
        fn disabled(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str) -> bool {
            cx.update_window(w, |_, window, cx| {
                window.render_frame(cx);
                window.find(id.to_owned()).disabled() == Some(true)
            })
            .expect("the test window is open")
        }

        /// The app on the Models tab.
        fn models_app(
            cx: &mut TestAppContext,
        ) -> (crate::testutil::TempDir, AnyWindowHandle, Entity<VcApp>) {
            let (tmp, w, app) = test_app(cx);
            app.update(cx, |app, cx| {
                app.tab = Tab::Models;
                cx.notify();
            });
            (tmp, w, app)
        }

        /// Adds the model `name` to the library; returns its id.
        fn add(cx: &mut TestAppContext, app: &Entity<VcApp>, name: &str) -> String {
            app.update(cx, |app, cx| {
                cx.notify();
                app.library
                    .add_bytes(name, b"x", 40000, true)
                    .expect("add a model")
                    .id
            })
        }

        fn ids(cx: &mut TestAppContext, app: &Entity<VcApp>) -> Vec<String> {
            app.read_with(cx, |app, _| app.library.ids())
        }

        /// Waits until the importer asks for a sample rate.
        fn wait_for_rate(cx: &mut TestAppContext, app: &Entity<VcApp>) {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let waiting = app.update(cx, |app, cx| {
                    let _ = app.importer.poll(&mut app.library);
                    cx.notify();
                    app.importer.needs_rate().is_some()
                });
                if waiting {
                    return;
                }
                assert!(Instant::now() < deadline, "no rate prompt");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        #[gpui_kit::test]
        fn models_render_states_in_both_themes(cx: &mut TestAppContext) {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let (tmp, w, app) = models_app(cx);
                cx.update(|cx| theme::apply(mode, cx));

                // Empty.
                for id in [
                    "models-body",
                    "card-models",
                    "card-models-help",
                    "models-import",
                    "models-open-folder",
                    "card-library",
                    "models-empty",
                ] {
                    assert!(shown(cx, w, id), "{id} in {mode:?}");
                }
                assert!(!shown(cx, w, "models-rate"), "{mode:?}");
                assert!(!shown(cx, w, "notice-0"), "{mode:?}");

                // Two entries.
                let ana = add(cx, &app, "Ana");
                let bo = add(cx, &app, "Bo");
                assert!(!shown(cx, w, "models-empty"), "{mode:?}");
                for id in [&ana, &bo] {
                    for part in [
                        "up",
                        "down",
                        "avatar",
                        "name",
                        "rate",
                        "pitch",
                        "pitch-inc",
                        "pitch-dec",
                        "icon",
                        "rename",
                        "delete",
                    ] {
                        let id = format!("model-{id}-{part}");
                        assert!(shown(cx, w, &id), "{id} in {mode:?}");
                    }
                    assert!(!shown(cx, w, &format!("model-{id}-missing")));
                    assert!(!shown(cx, w, &format!("model-{id}-confirm")));
                }

                // Renaming.
                click(cx, w, &format!("model-{ana}-rename"));
                for part in ["rename-field", "save", "cancel"] {
                    assert!(shown(cx, w, &format!("model-{ana}-{part}")), "{mode:?}");
                }
                assert!(!shown(cx, w, &format!("model-{ana}-name")), "{mode:?}");
                click(cx, w, &format!("model-{ana}-cancel"));
                assert!(shown(cx, w, &format!("model-{ana}-name")), "{mode:?}");
                assert!(!shown(cx, w, &format!("model-{ana}-rename-field")));

                // Delete confirmation.
                click(cx, w, &format!("model-{bo}-delete"));
                for part in ["confirm", "confirm-delete", "confirm-cancel"] {
                    assert!(shown(cx, w, &format!("model-{bo}-{part}")), "{mode:?}");
                }
                click(cx, w, &format!("model-{bo}-confirm-cancel"));
                assert!(!shown(cx, w, &format!("model-{bo}-confirm")), "{mode:?}");

                // A missing file.
                let path = app.read_with(cx, |app, _| {
                    let entry = app.library.get(&bo).expect("Bo is listed");
                    app.library.model_path(entry)
                });
                std::fs::remove_file(path).expect("delete Bo's file");
                app.update(cx, |_, cx| cx.notify());
                assert!(shown(cx, w, &format!("model-{bo}-missing")), "{mode:?}");
                for part in ["name", "up", "pitch-inc", "icon", "rename"] {
                    let id = format!("model-{bo}-{part}");
                    assert!(disabled(cx, w, &id), "{id} disabled in {mode:?}");
                }
                assert!(!disabled(cx, w, &format!("model-{bo}-delete")), "{mode:?}");

                // Each notice kind.
                app.update(cx, |app, cx| {
                    app.notices.push(Notice::Error("Could not import.".into()));
                    app.notices.push(Notice::Info("Imported \"Ana\".".into()));
                    app.notices
                        .push(Notice::OfferConvert(PathBuf::from(r"C:\m\Cy.pth")));
                    cx.notify();
                });
                for i in 0..3 {
                    assert!(shown(cx, w, &format!("notice-{i}")), "{mode:?}");
                    assert!(shown(cx, w, &format!("notice-{i}-dismiss")), "{mode:?}");
                }
                assert!(!shown(cx, w, "notice-0-convert"), "{mode:?}");
                assert!(!shown(cx, w, "notice-1-convert"), "{mode:?}");
                assert!(shown(cx, w, "notice-2-convert"), "{mode:?}");
                click(cx, w, "notice-1-dismiss");
                let left = app.read_with(cx, |app, _| app.notices.len());
                assert_eq!(left, 2, "{mode:?}");

                // The rate prompt.
                let src = tmp.path().join("no-rate.onnx");
                std::fs::write(&src, b"x").unwrap();
                app.update(cx, |app, _| {
                    app.importer = Importer::new(Arc::new(|_| {
                        Ok(ModelMeta {
                            sample_rate: None,
                            f0: true,
                        })
                    }));
                    app.importer.enqueue(src.clone());
                });
                wait_for_rate(cx, &app);
                for id in [
                    "models-rate",
                    "models-rate-32000",
                    "models-rate-40000",
                    "models-rate-48000",
                    "models-rate-cancel",
                ] {
                    assert!(shown(cx, w, id), "{id} in {mode:?}");
                }
                click(cx, w, "models-rate-cancel");
                assert!(!shown(cx, w, "models-rate"), "{mode:?}");
                let waiting = app.read_with(cx, |app, _| app.importer.needs_rate().is_some());
                assert!(!waiting, "{mode:?}");
            }
        }

        #[gpui_kit::test]
        fn rate_button_imports_at_that_rate(cx: &mut TestAppContext) {
            let (tmp, w, app) = models_app(cx);
            let src = tmp.path().join("Dee.onnx");
            std::fs::write(&src, b"x").unwrap();
            app.update(cx, |app, _| {
                app.importer = Importer::new(Arc::new(|_| {
                    Ok(ModelMeta {
                        sample_rate: None,
                        f0: true,
                    })
                }));
                app.importer.enqueue(src.clone());
            });
            wait_for_rate(cx, &app);
            click(cx, w, "models-rate-32000");
            assert!(!shown(cx, w, "models-rate"));
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.read_with(cx, |app, _| app.library.entries().is_empty()) {
                assert!(Instant::now() < deadline, "the import did not finish");
                std::thread::sleep(Duration::from_millis(10));
                app.update(cx, |app, _| {
                    let _ = app.importer.poll(&mut app.library);
                });
            }
            let rate = app.read_with(cx, |app, _| app.library.entries()[0].sample_rate);
            assert_eq!(rate, 32000);
        }

        #[gpui_kit::test]
        fn reorder_buttons_move_rows(cx: &mut TestAppContext) {
            let (_tmp, w, app) = models_app(cx);
            let ana = add(cx, &app, "Ana");
            let bo = add(cx, &app, "Bo");
            assert!(
                disabled(cx, w, &format!("model-{ana}-up")),
                "first row's up"
            );
            assert!(!disabled(cx, w, &format!("model-{ana}-down")));
            assert!(!disabled(cx, w, &format!("model-{bo}-up")));
            assert!(
                disabled(cx, w, &format!("model-{bo}-down")),
                "last row's down"
            );

            click(cx, w, &format!("model-{bo}-up"));
            assert_eq!(ids(cx, &app), [bo.clone(), ana.clone()]);
            assert!(disabled(cx, w, &format!("model-{bo}-up")));
            click(cx, w, &format!("model-{bo}-down"));
            assert_eq!(ids(cx, &app), [ana, bo]);
        }

        #[gpui_kit::test]
        fn rename_saves_on_enter(cx: &mut TestAppContext) {
            let (_tmp, w, app) = models_app(cx);
            let ana = add(cx, &app, "Ana");
            click(cx, w, &format!("model-{ana}-rename"));
            cx.update_window(w, |_, window, cx| window.input("Bea", cx))
                .expect("the test window is open");
            press(cx, w, "enter");
            app.read_with(cx, |app, _| {
                assert_eq!(app.library.get(&ana).map(|e| e.name.as_str()), Some("Bea"));
                assert_eq!(app.models_ui.renaming, None);
            });
            assert!(shown(cx, w, &format!("model-{ana}-name")));
            assert!(!shown(cx, w, &format!("model-{ana}-rename-field")));
        }

        #[gpui_kit::test]
        fn rename_save_button_and_empty_name(cx: &mut TestAppContext) {
            let (_tmp, w, app) = models_app(cx);
            let ana = add(cx, &app, "Ana");
            click(cx, w, &format!("model-{ana}-rename"));
            cx.update_window(w, |_, window, cx| window.input("  ", cx))
                .expect("the test window is open");
            click(cx, w, &format!("model-{ana}-save"));
            app.read_with(cx, |app, _| {
                assert_eq!(app.library.get(&ana).map(|e| e.name.as_str()), Some("Ana"));
                assert!(app.models_ui.renaming.is_some(), "still renaming");
                assert_eq!(app.notices.len(), 1, "the error is a notice");
            });
            assert!(shown(cx, w, "notice-0"));
        }

        #[gpui_kit::test]
        fn delete_needs_confirmation(cx: &mut TestAppContext) {
            let (_tmp, w, app) = models_app(cx);
            let ana = add(cx, &app, "Ana");
            let path = app.read_with(cx, |app, _| {
                app.library
                    .model_path(app.library.get(&ana).expect("listed"))
            });
            click(cx, w, &format!("model-{ana}-delete"));
            assert_eq!(ids(cx, &app), std::slice::from_ref(&ana), "not deleted yet");
            click(cx, w, &format!("model-{ana}-confirm-cancel"));
            assert!(!shown(cx, w, &format!("model-{ana}-confirm")));
            assert_eq!(ids(cx, &app), std::slice::from_ref(&ana));

            click(cx, w, &format!("model-{ana}-delete"));
            click(cx, w, &format!("model-{ana}-confirm-delete"));
            assert!(ids(cx, &app).is_empty());
            assert!(!path.exists(), "the model file is removed");
            assert!(shown(cx, w, "models-empty"));
        }

        #[gpui_kit::test]
        fn name_click_selects_model(cx: &mut TestAppContext) {
            let (_tmp, w, app) = models_app(cx);
            let _ana = add(cx, &app, "Ana");
            let bo = add(cx, &app, "Bo");
            click(cx, w, &format!("model-{bo}-name"));
            let last = app.read_with(cx, |app, _| app.prefs.last_model.clone());
            assert_eq!(last, Some(bo));
        }

        #[gpui_kit::test]
        fn default_pitch_steps_and_clamps(cx: &mut TestAppContext) {
            let (_tmp, w, app) = models_app(cx);
            let ana = add(cx, &app, "Ana");
            let pitch = |cx: &mut TestAppContext| {
                app.read_with(cx, |app, _| app.library.get(&ana).map(|e| e.default_pitch))
            };
            click(cx, w, &format!("model-{ana}-pitch-inc"));
            assert_eq!(pitch(cx), Some(1));
            click(cx, w, &format!("model-{ana}-pitch-dec"));
            click(cx, w, &format!("model-{ana}-pitch-dec"));
            assert_eq!(pitch(cx), Some(-1));

            // Typing saves at once, clamped.
            let input = app.read_with(cx, |app, _| {
                app.models_widgets.pitch.get(&ana).expect("made").clone()
            });
            cx.update_window(w, |_, window, cx| {
                input.update(cx, |state, cx| {
                    state.set_value("99", window, cx);
                    cx.emit(InputEvent::Change);
                });
            })
            .expect("the test window is open");
            cx.run_until_parked();
            assert_eq!(pitch(cx), Some(24));

            // Steps past the end stay there.
            click(cx, w, &format!("model-{ana}-pitch-inc"));
            assert_eq!(pitch(cx), Some(24));
            let text = cx.read(|cx| input.read(cx).value());
            assert_eq!(text.as_ref(), "24");

            // A model that left the library drops its field.
            app.update(cx, |app, cx| {
                app.library.remove(&ana).expect("remove");
                cx.notify();
            });
            assert!(shown(cx, w, "models-empty"));
            let kept = app.read_with(cx, |app, _| app.models_widgets.pitch.len());
            assert_eq!(kept, 0);
        }

        #[gpui_kit::test]
        fn notice_convert_opens_convert(cx: &mut TestAppContext) {
            let (_tmp, w, app) = models_app(cx);
            let pth = PathBuf::from(r"C:\m\Cy.pth");
            app.update(cx, |app, cx| {
                app.notices.push(Notice::Info("Imported.".into()));
                app.notices.push(Notice::OfferConvert(pth.clone()));
                cx.notify();
            });
            click(cx, w, "notice-1-convert");
            app.read_with(cx, |app, _| {
                assert_eq!(app.tab, Tab::Convert);
                assert_eq!(app.notices, [Notice::Info("Imported.".into())]);
                assert_eq!(app.convert_file, Some(pth.clone()));
            });
        }

        #[gpui_kit::test]
        fn icon_shows_image_or_avatar(cx: &mut TestAppContext) {
            let (tmp, w, app) = models_app(cx);
            let ana = add(cx, &app, "Ana");
            assert!(shown(cx, w, &format!("model-{ana}-avatar")));
            assert!(!shown(cx, w, &format!("model-{ana}-image")));
            let png = tmp.path().join("face.png");
            super::write_png(&png, 1, SystemTime::now());
            app.update(cx, |app, cx| {
                app.library.set_icon(&ana, &png).expect("set the icon");
                cx.notify();
            });
            assert!(shown(cx, w, &format!("model-{ana}-image")));
            assert!(!shown(cx, w, &format!("model-{ana}-avatar")));
        }

        #[gpui_kit::test]
        fn icon_pick_sets_icon_and_reloads(cx: &mut TestAppContext) {
            let (tmp, w, app) = models_app(cx);
            let ana = add(cx, &app, "Ana");
            let png = tmp.path().join("face.png");
            super::write_png(&png, 1, SystemTime::now());
            let (tx, rx) = std::sync::mpsc::channel();
            app.update(cx, |app, cx| {
                app.models_ui.icon_pick = Some((ana.clone(), rx));
                cx.notify();
            });
            assert!(disabled(cx, w, &format!("model-{ana}-icon")), "one picker");
            // A stale cache entry for the icon's path is dropped when the icon is set.
            let root = app.read_with(cx, |app, _| app.library.root().to_path_buf());
            let icon = root.join("icons").join(format!("{ana}.png"));
            app.update(cx, |app, _| {
                app.models_ui
                    .icons
                    .insert(icon.clone(), (SystemTime::now(), None));
            });
            tx.send(Some(png)).unwrap();
            app.update(cx, |app, _| poll_icon_pick(app));
            app.read_with(cx, |app, _| {
                assert!(app.models_ui.icon_pick.is_none());
                assert!(!app.models_ui.icons.contains_key(&icon));
                let entry = app.library.get(&ana).expect("listed");
                assert_eq!(app.library.icon_path(entry), Some(icon.clone()));
            });
            assert!(shown(cx, w, &format!("model-{ana}-image")));
        }
    }
}
