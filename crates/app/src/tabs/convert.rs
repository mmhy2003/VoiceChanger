//! Convert tab: choose a PyTorch model, check what it holds, convert it into the library, then use
//! or export it.
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, NumberInputEvent, StepAction};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
    px,
};
use vc_convert::Inspection;
use vc_models::PITCH_RANGE;

use crate::app::{Tab, VcApp};
use crate::convert::{Form, State, file_name, overall, stage_label};
use crate::files;
use crate::help::{self, Id, Topic};
use crate::tabs::voice::khz;
use crate::theme::MONO;
use crate::widgets::{self, parse_number, step_number};

/// Width of the labels of the summary and the form, in points.
const LABEL_WIDTH: f32 = 120.0;

/// The Convert tab's stateful controls: the new model's name and default pitch.
pub struct ConvertWidgets {
    pub name: Entity<InputState>,
    pub pitch: Entity<InputState>,
}

impl ConvertWidgets {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            name: cx.new(|cx| InputState::new(window, cx)),
            pitch: cx.new(|cx| InputState::new(window, cx).default_value("0")),
        }
    }

    /// Typing a name writes it to the form; typing a pitch writes the number typed, and − and
    /// + (or the Up and Down keys) step it. Both are clamped to the pitch range.
    pub fn subscribe(&self, window: &mut Window, cx: &mut Context<VcApp>) -> Vec<Subscription> {
        vec![
            cx.subscribe_in(&self.name, window, |app, state, e: &InputEvent, _, cx| {
                if !matches!(e, InputEvent::Change) {
                    return;
                }
                let typed = state.read(cx).value().to_string();
                if let Some(form) = ready_form(&mut app.converter.state) {
                    form.name = typed;
                    cx.notify();
                }
            }),
            cx.subscribe_in(&self.pitch, window, |app, state, e: &InputEvent, _, cx| {
                if !matches!(e, InputEvent::Change) {
                    return;
                }
                let typed = parse_number(&state.read(cx).value(), &PITCH_RANGE);
                if let (Some(v), Some(form)) = (typed, ready_form(&mut app.converter.state)) {
                    form.pitch = v;
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &self.pitch,
                window,
                |app, state, e: &NumberInputEvent, window, cx| {
                    let NumberInputEvent::Step(action) = e;
                    let Some(form) = ready_form(&mut app.converter.state) else {
                        return;
                    };
                    let delta = match action {
                        StepAction::Increment => 1,
                        StepAction::Decrement => -1,
                    };
                    form.pitch = step_number(form.pitch, delta, &PITCH_RANGE);
                    let shown = form.pitch.to_string();
                    state.update(cx, |s, cx| s.set_value(shown, window, cx));
                    cx.notify();
                },
            ),
        ]
    }

    /// Shows the form's name and pitch once a file is Ready. A pitch being typed is left alone.
    pub fn sync(app: &mut VcApp, window: &mut Window, cx: &mut Context<VcApp>) {
        let State::Ready { form, .. } = &app.converter.state else {
            return;
        };
        let (name, pitch) = (form.name.clone(), form.pitch);
        let widgets = &app.convert_widgets;
        if widgets.name.read(cx).value().as_ref() != name {
            widgets
                .name
                .update(cx, |s, cx| s.set_value(name, window, cx));
        }
        let field = widgets.pitch.read(cx);
        let typing = field.focus_handle(cx).is_focused(window);
        if !typing && parse_number(&field.value(), &PITCH_RANGE) != Some(pitch) {
            widgets
                .pitch
                .update(cx, |s, cx| s.set_value(pitch.to_string(), window, cx));
        }
    }
}

/// The Convert tab's open pickers.
#[derive(Default)]
pub struct ConvertUi {
    /// The Choose file… picker's answer.
    pub pick_rx: Option<Receiver<Option<PathBuf>>>,
    /// The icon picker's answer.
    pub icon_pick_rx: Option<Receiver<Option<PathBuf>>>,
    /// The Export .onnx… dialog's answer.
    pub export_pick_rx: Option<Receiver<Option<PathBuf>>>,
}

impl ConvertUi {
    /// A picker is open.
    pub fn is_waiting(&self) -> bool {
        self.pick_rx.is_some() || self.icon_pick_rx.is_some() || self.export_pick_rx.is_some()
    }
}

/// What a click on the Convert tab asks for.
enum Action {
    Choose,
    PickIcon,
    ClearIcon,
    Convert,
    Cancel,
    UseNow(String),
    ShowModels,
    Export(String),
    Another,
    OpenLogs,
}

/// The Convert card in the converter's state: choose a file, reading it, the summary and form,
/// converting, done, or the problem.
pub fn render(
    app: &mut VcApp,
    _window: &mut Window,
    cx: &mut Context<VcApp>,
) -> impl IntoElement + use<> {
    let app = &*app;
    let picking = app.convert_ui.pick_rx.is_some();
    let picking_icon = app.convert_ui.icon_pick_rx.is_some();
    let picking_export = app.convert_ui.export_pick_rx.is_some();
    let card = widgets::card("card-convert", "Convert", Some(Topic::Convert), cx);
    match &app.converter.state {
        State::Empty => card.child(choose(picking, cx)),
        State::Inspecting { path, .. } => card.child(choose(picking, cx)).child(
            h_flex()
                .id("convert-reading")
                .test_support()
                .gap_2()
                .child(Spinner::new().small())
                .child(format!("Reading {}…", file_name(path))),
        ),
        State::Ready { inspection, form } => {
            let start = Button::new("convert-start")
                .label("Convert")
                .primary()
                .disabled(form.name.trim().is_empty())
                .on_click(act(cx, || Action::Convert));
            card.child(summary(inspection, cx))
                .child(form_view(app, form, true, picking_icon, cx))
                .child(h_flex().child(help::ui::tip("convert-start", start, Id::ConvertButton)))
        }
        State::Converting {
            inspection,
            form,
            progress,
            ..
        } => {
            let done = overall(*progress);
            card.child(summary(inspection, cx))
                .child(form_view(app, form, false, true, cx))
                .child(
                    div()
                        .id("convert-stage")
                        .test_support()
                        .child(stage_label(progress.stage)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .id("convert-progress")
                                .test_support()
                                .flex_1()
                                .gap_2()
                                .child(div().flex_1().child(
                                    Progress::new("convert-progress-bar").value(done * 100.0),
                                ))
                                .child(
                                    div()
                                        .font_family(MONO)
                                        .text_sm()
                                        .child(format!("{:.0}%", done * 100.0)),
                                ),
                        )
                        .child(
                            Button::new("convert-cancel")
                                .label("Cancel")
                                .small()
                                .on_click(act(cx, || Action::Cancel)),
                        ),
                )
        }
        State::Done {
            id,
            name,
            note,
            export_rx,
        } => {
            let exporting = export_rx.is_some();
            let tip = |el_id: &str, button: Button| help::ui::tip(el_id, button, Id::AfterConvert);
            let (use_id, export_id) = (id.clone(), id.clone());
            let buttons = h_flex()
                .gap_2()
                .flex_wrap()
                .child(tip(
                    "convert-use-now",
                    Button::new("convert-use-now")
                        .label("Use now")
                        .primary()
                        .on_click(act(cx, move || Action::UseNow(use_id.clone()))),
                ))
                .child(tip(
                    "convert-show-models",
                    Button::new("convert-show-models")
                        .label("Show in Models")
                        .on_click(act(cx, || Action::ShowModels)),
                ))
                .child(tip(
                    "convert-export",
                    Button::new("convert-export")
                        .label("Export .onnx…")
                        .disabled(exporting || picking_export)
                        .on_click(act(cx, move || Action::Export(export_id.clone()))),
                ))
                .child(tip(
                    "convert-another",
                    Button::new("convert-another")
                        .label("Convert another…")
                        .disabled(picking)
                        .on_click(act(cx, || Action::Another)),
                ))
                .children(exporting.then(|| {
                    div()
                        .id("convert-exporting")
                        .test_support()
                        .child(Spinner::new().small())
                }));
            card.child(
                div()
                    .id("convert-added")
                    .test_support()
                    .text_color(cx.theme().success)
                    .child(format!("Added \"{name}\" to your models.")),
            )
            .children(
                note.as_ref()
                    .map(|note| div().id("convert-note").test_support().child(note.clone())),
            )
            .child(buttons)
        }
        State::Problem { file, message } => {
            let another = Button::new("convert-choose-another")
                .label("Choose another file…")
                .disabled(picking)
                .on_click(act(cx, || Action::Choose));
            card.child(
                div()
                    .id("convert-problem-file")
                    .test_support()
                    .child(file.clone()),
            )
            .child(
                div()
                    .id("convert-problem-message")
                    .test_support()
                    .text_color(cx.theme().danger)
                    .child(message.clone()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("convert-open-logs")
                            .label("Open logs folder")
                            .on_click(act(cx, || Action::OpenLogs)),
                    )
                    .child(help::ui::tip(
                        "convert-choose-another",
                        another,
                        Id::ChooseFile,
                    )),
            )
        }
    }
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

/// Choose file… and the drop hint.
fn choose(picking: bool, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let button = Button::new("convert-choose")
        .label("Choose file…")
        .primary()
        .disabled(picking)
        .on_click(act(cx, || Action::Choose));
    h_flex()
        .gap_2()
        .child(help::ui::tip("convert-choose", button, Id::ChooseFile))
        .child(
            div()
                .id("convert-drop-hint")
                .test_support()
                .text_color(cx.theme().muted_foreground)
                .child("or drop a .pth or .zip file on the window"),
        )
}

/// A label in the summary and form column.
fn label(text: &'static str) -> impl IntoElement {
    div().w(px(LABEL_WIDTH)).flex_none().child(text)
}

/// What the file holds, one row per line of [`summary_lines`].
fn summary(inspection: &Inspection, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let rows = summary_lines(inspection).into_iter().map(|(name, value)| {
        h_flex()
            .gap_3()
            .child(
                div()
                    .w(px(LABEL_WIDTH))
                    .flex_none()
                    .text_color(muted)
                    .child(name),
            )
            .child(div().flex_1().min_w_0().child(value))
    });
    v_flex()
        .id("convert-summary")
        .test_support()
        .gap_1()
        .pb_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .children(rows)
}

/// Name, default pitch and icon of the new model; inert while converting (`enabled` false).
fn form_view(
    app: &VcApp,
    form: &Form,
    enabled: bool,
    picking_icon: bool,
    cx: &mut Context<VcApp>,
) -> impl IntoElement + use<> {
    let tip = |id: &str, el| help::ui::tip(id, el, Id::ConvertForm);
    let name = div().id("convert-name").test_support().w(px(200.)).child(
        Input::new(&app.convert_widgets.name)
            .small()
            .disabled(!enabled),
    );
    let pitch = widgets::number_field("convert-pitch", &app.convert_widgets.pitch, enabled);
    let icon = Button::new("convert-icon")
        .label("Choose…")
        .small()
        .disabled(!enabled || picking_icon)
        .on_click(act(cx, || Action::PickIcon));
    let chosen = form.icon.as_ref().map(|path| {
        let clear = Button::new("convert-icon-clear")
            .label("Clear")
            .small()
            .disabled(!enabled)
            .on_click(act(cx, || Action::ClearIcon));
        h_flex()
            .gap_2()
            .child(div().font_family(MONO).text_sm().child(file_name(path)))
            .child(tip("convert-icon-clear", clear.into_any_element()))
    });
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .gap_3()
                .child(label("Name"))
                .child(tip("convert-name", name.into_any_element())),
        )
        .child(
            h_flex()
                .gap_3()
                .child(label("Default pitch"))
                .child(tip("convert-pitch", pitch.into_any_element())),
        )
        .child(
            h_flex()
                .gap_3()
                .child(label("Icon"))
                .child(tip("convert-icon", icon.into_any_element()))
                .children(chosen),
        )
}

/// The form of the file being read or converted, if any.
fn ready_form(state: &mut State) -> Option<&mut Form> {
    match state {
        State::Ready { form, .. } => Some(form),
        _ => None,
    }
}

/// Carries out a click.
fn apply(app: &mut VcApp, action: Action) {
    match action {
        Action::Choose => pick_model(app),
        Action::PickIcon => {
            app.convert_ui.icon_pick_rx = Some(files::pick_file(
                "Choose an icon",
                "Images",
                &["png", "jpg", "jpeg"],
            ));
        }
        Action::ClearIcon => {
            if let Some(form) = ready_form(&mut app.converter.state) {
                form.icon = None;
            }
        }
        Action::Convert => app.converter.start(&app.library),
        Action::Cancel => app.converter.cancel(),
        Action::UseNow(id) => app.select_model(&id),
        Action::ShowModels => app.tab = Tab::Models,
        Action::Export(id) => {
            app.convert_ui.export_pick_rx = Some(files::save_file(
                "Export the ONNX model",
                format!("{id}.onnx"),
                "ONNX models",
                &["onnx"],
            ));
        }
        Action::Another => {
            app.converter.reset();
            pick_model(app);
        }
        Action::OpenLogs => files::open_folder(&app.dirs.logs),
    }
}

/// Opens the Choose file… picker; its answer becomes `convert_file`.
fn pick_model(app: &mut VcApp) {
    app.convert_ui.pick_rx = Some(files::pick_file(
        "Choose a PyTorch model",
        "PyTorch models",
        &["pth", "zip"],
    ));
}

/// The picker's path once it answers; `None` while it is open, when cancelled or when it is gone.
fn take_pick(rx: &mut Option<Receiver<Option<PathBuf>>>) -> Option<PathBuf> {
    let answer = match rx.as_ref()?.try_recv() {
        Err(TryRecvError::Empty) => return None,
        Ok(path) => path,
        Err(TryRecvError::Disconnected) => None,
    };
    *rx = None;
    answer
}

/// Picks up the answers of the file, icon and export dialogs.
pub(crate) fn poll_picks(app: &mut VcApp) {
    if let Some(path) = take_pick(&mut app.convert_ui.pick_rx) {
        app.convert_file = Some(path);
    }
    if let Some(icon) = take_pick(&mut app.convert_ui.icon_pick_rx)
        && let Some(form) = ready_form(&mut app.converter.state)
    {
        form.icon = Some(icon);
    }
    if let Some(dest) = take_pick(&mut app.convert_ui.export_pick_rx)
        && let State::Done { id, .. } = &app.converter.state
        && let Some(entry) = app.library.get(id)
    {
        let src = app.library.model_path(entry);
        app.converter.export(src, dest);
    }
}

/// The summary of an inspected file, as (label, value) rows.
pub fn summary_lines(i: &Inspection) -> Vec<(&'static str, String)> {
    let fp16 = if i.fp16 { " (fp16)" } else { "" };
    let mut lines = vec![
        ("Version", format!("RVC {}", i.version)),
        ("Sample rate", khz(i.sample_rate)),
        ("Pitch (F0)", if i.f0 { "Yes" } else { "No" }.to_string()),
        ("Speakers", i.speakers.to_string()),
        (
            "File",
            format!("{} · {:.1} MB{fp16}", i.pth_name, i.file_size as f64 / 1e6),
        ),
    ];
    if let Some(info) = &i.info {
        lines.push(("Training info", info.clone()));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspection() -> Inspection {
        Inspection {
            source: PathBuf::from(r"C:\x\Ana v2.pth"),
            pth_name: "Ana v2.pth".into(),
            file_size: 52_400_000,
            fp16: true,
            version: "v2".into(),
            sample_rate: 40000,
            f0: true,
            speakers: 1,
            info: Some("300epoch".into()),
            sha256: "ab".repeat(32),
        }
    }

    fn lines(rows: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
        rows.iter().map(|&(k, v)| (k, v.to_string())).collect()
    }

    #[test]
    fn summary_lines_cases() {
        assert_eq!(
            summary_lines(&inspection()),
            lines(&[
                ("Version", "RVC v2"),
                ("Sample rate", "40 kHz"),
                ("Pitch (F0)", "Yes"),
                ("Speakers", "1"),
                ("File", "Ana v2.pth · 52.4 MB (fp16)"),
                ("Training info", "300epoch"),
            ])
        );
        let plain = Inspection {
            pth_name: "bo.pth".into(),
            file_size: 55_049_999,
            fp16: false,
            sample_rate: 48000,
            speakers: 109,
            info: None,
            ..inspection()
        };
        assert_eq!(
            summary_lines(&plain),
            lines(&[
                ("Version", "RVC v2"),
                ("Sample rate", "48 kHz"),
                ("Pitch (F0)", "Yes"),
                ("Speakers", "109"),
                ("File", "bo.pth · 55.0 MB"),
            ])
        );
    }

    mod view {
        use std::sync::mpsc::{self, Sender};

        use gpui_kit::component::ThemeMode;
        use gpui_kit::component::input::InputEvent;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
        use vc_convert::{Cancel, ConvertError, Progress, Stage};
        use vc_models::StagedModel;

        use super::super::*;
        use crate::testutil::{TempDir, click, shown, test_app};
        use crate::theme;

        /// Whether the control `id` in the current frame is disabled.
        fn disabled(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str) -> bool {
            cx.update_window(w, |_, window, cx| {
                window.render_frame(cx);
                window.find(id.to_owned()).disabled() == Some(true)
            })
            .expect("the test window is open")
        }

        /// The app on the Convert tab.
        fn convert_app(cx: &mut TestAppContext) -> (TempDir, AnyWindowHandle, Entity<VcApp>) {
            let (tmp, w, app) = test_app(cx);
            app.update(cx, |app, cx| {
                app.tab = Tab::Convert;
                cx.notify();
            });
            (tmp, w, app)
        }

        fn set_state(cx: &mut TestAppContext, app: &Entity<VcApp>, state: State) {
            app.update(cx, |app, cx| {
                app.converter.state = state;
                cx.notify();
            });
        }

        fn ready(name: &str, icon: Option<PathBuf>) -> State {
            State::Ready {
                inspection: super::inspection(),
                form: Form {
                    name: name.into(),
                    pitch: 0,
                    icon,
                },
            }
        }

        /// The senders that keep a Converting state's workers "running".
        type Workers = (
            Sender<Progress>,
            Sender<Result<(StagedModel, u32), ConvertError>>,
        );

        fn converting(cancel: Cancel) -> (State, Workers) {
            let (progress_tx, progress_rx) = mpsc::channel();
            let (tx, rx) = mpsc::channel();
            let state = State::Converting {
                inspection: super::inspection(),
                form: Form {
                    name: "Ana v2".into(),
                    pitch: 0,
                    icon: None,
                },
                progress: Progress {
                    stage: Stage::Fill,
                    fraction: 0.5,
                },
                cancel,
                progress_rx,
                rx,
            };
            (state, (progress_tx, tx))
        }

        fn done(id: &str, note: Option<&str>) -> State {
            State::Done {
                id: id.into(),
                name: "Ana v2".into(),
                note: note.map(str::to_string),
                export_rx: None,
            }
        }

        fn form(cx: &mut TestAppContext, app: &Entity<VcApp>) -> Option<Form> {
            app.read_with(cx, |app, _| match &app.converter.state {
                State::Ready { form, .. } => Some(form.clone()),
                _ => None,
            })
        }

        /// Types `text` into `field` the way an edit does: the new value, then a Change.
        fn type_into(
            cx: &mut TestAppContext,
            w: AnyWindowHandle,
            field: &Entity<InputState>,
            text: &str,
        ) {
            cx.update_window(w, |_, window, cx| {
                field.update(cx, |state, cx| {
                    state.set_value(text.to_string(), window, cx);
                    cx.emit(InputEvent::Change);
                });
            })
            .expect("the test window is open");
            cx.run_until_parked();
        }

        #[gpui_kit::test]
        fn convert_renders_five_states_in_both_themes(cx: &mut TestAppContext) {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let (tmp, w, app) = convert_app(cx);
                cx.update(|cx| theme::apply(mode, cx));
                let all = [
                    "convert-choose",
                    "convert-drop-hint",
                    "convert-reading",
                    "convert-summary",
                    "convert-name",
                    "convert-pitch",
                    "convert-icon",
                    "convert-icon-clear",
                    "convert-start",
                    "convert-stage",
                    "convert-progress",
                    "convert-cancel",
                    "convert-added",
                    "convert-note",
                    "convert-use-now",
                    "convert-show-models",
                    "convert-export",
                    "convert-another",
                    "convert-exporting",
                    "convert-problem-file",
                    "convert-problem-message",
                    "convert-open-logs",
                    "convert-choose-another",
                ];
                let check = |cx: &mut TestAppContext, state: &str, ids: &[&str]| {
                    for id in ["convert-body", "card-convert", "card-convert-help"] {
                        assert!(shown(cx, w, id), "{id} when {state} in {mode:?}");
                    }
                    for id in all {
                        assert_eq!(
                            shown(cx, w, id),
                            ids.contains(&id),
                            "{id} when {state} in {mode:?}"
                        );
                    }
                };

                check(cx, "empty", &["convert-choose", "convert-drop-hint"]);

                let (_tx, rx) = mpsc::channel();
                set_state(
                    cx,
                    &app,
                    State::Inspecting {
                        path: PathBuf::from(r"C:\x\Ana v2.pth"),
                        rx,
                    },
                );
                check(
                    cx,
                    "inspecting",
                    &["convert-choose", "convert-drop-hint", "convert-reading"],
                );

                let form_ids = [
                    "convert-summary",
                    "convert-name",
                    "convert-pitch",
                    "convert-icon",
                ];
                set_state(cx, &app, ready("Ana v2", None));
                check(cx, "ready", &[&form_ids[..], &["convert-start"]].concat());
                set_state(cx, &app, ready("Ana v2", Some(tmp.path().join("a.png"))));
                check(
                    cx,
                    "ready with an icon",
                    &[&form_ids[..], &["convert-icon-clear", "convert-start"]].concat(),
                );

                let (state, _workers) = converting(Cancel::new());
                set_state(cx, &app, state);
                let moving = ["convert-stage", "convert-progress", "convert-cancel"];
                check(cx, "converting", &[&form_ids[..], &moving].concat());
                for id in ["convert-pitch-inc", "convert-icon"] {
                    assert!(disabled(cx, w, id), "{id} while converting in {mode:?}");
                }

                let after = [
                    "convert-added",
                    "convert-use-now",
                    "convert-show-models",
                    "convert-export",
                    "convert-another",
                ];
                set_state(cx, &app, done("ana-v2", None));
                check(cx, "done", &after);
                set_state(cx, &app, done("ana-v2", Some("Could not set the icon.")));
                check(
                    cx,
                    "done with a note",
                    &[&after[..], &["convert-note"]].concat(),
                );
                let (_tx, export_rx) = mpsc::channel();
                set_state(
                    cx,
                    &app,
                    State::Done {
                        id: "ana-v2".into(),
                        name: "Ana v2".into(),
                        note: None,
                        export_rx: Some(export_rx),
                    },
                );
                check(
                    cx,
                    "exporting",
                    &[&after[..], &["convert-exporting"]].concat(),
                );
                assert!(disabled(cx, w, "convert-export"), "{mode:?}");
                assert!(!disabled(cx, w, "convert-another"), "{mode:?}");

                set_state(
                    cx,
                    &app,
                    State::Problem {
                        file: "Ana v2.pth".into(),
                        message: "This is not an RVC model.".into(),
                    },
                );
                check(
                    cx,
                    "problem",
                    &[
                        "convert-problem-file",
                        "convert-problem-message",
                        "convert-open-logs",
                        "convert-choose-another",
                    ],
                );
            }
        }

        #[gpui_kit::test]
        fn convert_disabled_while_name_blank(cx: &mut TestAppContext) {
            let (_tmp, w, app) = convert_app(cx);
            set_state(cx, &app, ready("Ana v2", None));
            assert!(!disabled(cx, w, "convert-start"));
            set_state(cx, &app, ready("  ", None));
            assert!(disabled(cx, w, "convert-start"));
            set_state(cx, &app, ready("", None));
            assert!(disabled(cx, w, "convert-start"));
        }

        #[gpui_kit::test]
        fn name_field_writes_form(cx: &mut TestAppContext) {
            let (_tmp, w, app) = convert_app(cx);
            set_state(cx, &app, ready("Ana v2", None));
            assert!(shown(cx, w, "convert-name"));
            let field = app.read_with(cx, |app, _| app.convert_widgets.name.clone());
            let text = cx.read(|cx| field.read(cx).value());
            assert_eq!(text.as_ref(), "Ana v2", "the default name is shown");

            type_into(cx, w, &field, "Bea");
            assert_eq!(form(cx, &app).map(|f| f.name), Some("Bea".into()));
            type_into(cx, w, &field, " ");
            assert!(disabled(cx, w, "convert-start"));

            // The next file shows its own name.
            set_state(cx, &app, ready("Cy", None));
            assert!(shown(cx, w, "convert-name"));
            let text = cx.read(|cx| field.read(cx).value());
            assert_eq!(text.as_ref(), "Cy");
        }

        #[gpui_kit::test]
        fn pitch_field_clamps(cx: &mut TestAppContext) {
            let (_tmp, w, app) = convert_app(cx);
            set_state(cx, &app, ready("Ana v2", None));
            let pitch = |cx: &mut TestAppContext| form(cx, &app).map(|f| f.pitch);
            click(cx, w, "convert-pitch-inc");
            assert_eq!(pitch(cx), Some(1));
            click(cx, w, "convert-pitch-dec");
            click(cx, w, "convert-pitch-dec");
            assert_eq!(pitch(cx), Some(-1));

            let field = app.read_with(cx, |app, _| app.convert_widgets.pitch.clone());
            type_into(cx, w, &field, "99");
            assert_eq!(pitch(cx), Some(24));
            click(cx, w, "convert-pitch-inc");
            assert_eq!(pitch(cx), Some(24), "steps stop at the end");
            let text = cx.read(|cx| field.read(cx).value());
            assert_eq!(text.as_ref(), "24");
            type_into(cx, w, &field, "abc");
            assert_eq!(pitch(cx), Some(24), "text that is not a number is ignored");
        }

        #[gpui_kit::test]
        fn show_models_switches_tab(cx: &mut TestAppContext) {
            let (_tmp, w, app) = convert_app(cx);
            set_state(cx, &app, done("ana-v2", None));
            click(cx, w, "convert-show-models");
            assert_eq!(app.read_with(cx, |app, _| app.tab), Tab::Models);
            assert!(shown(cx, w, "models-body"));
        }

        #[gpui_kit::test]
        fn use_now_selects_model(cx: &mut TestAppContext) {
            let (_tmp, w, app) = convert_app(cx);
            let id = app.update(cx, |app, _| {
                app.library
                    .add_bytes("Ana v2", b"x", 40000, true)
                    .expect("add a model")
                    .id
            });
            set_state(cx, &app, done(&id, None));
            click(cx, w, "convert-use-now");
            let last = app.read_with(cx, |app, _| app.prefs.last_model.clone());
            assert_eq!(last, Some(id));
        }

        #[gpui_kit::test]
        fn cancel_while_converting_cancels(cx: &mut TestAppContext) {
            let (_tmp, w, app) = convert_app(cx);
            let cancel = Cancel::new();
            let (state, _workers) = converting(cancel.clone());
            set_state(cx, &app, state);
            assert!(!cancel.is_cancelled());
            click(cx, w, "convert-cancel");
            assert!(cancel.is_cancelled());
        }

        #[gpui_kit::test]
        fn clear_icon_clears(cx: &mut TestAppContext) {
            let (tmp, w, app) = convert_app(cx);
            set_state(cx, &app, ready("Ana v2", Some(tmp.path().join("a.png"))));
            click(cx, w, "convert-icon-clear");
            assert_eq!(form(cx, &app).and_then(|f| f.icon), None);
            assert!(!shown(cx, w, "convert-icon-clear"));
        }
    }
}
