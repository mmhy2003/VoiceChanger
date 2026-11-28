//! Settings tab: audio devices, monitor, Refresh, warnings, Performance and General.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState, NumberInputEvent, StepAction};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::slider::SliderEvent;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _,
    Subscription, TestSupportExt as _, Window, div, px,
};
use vc_audio::{
    DeviceInfo, DeviceList, DeviceRef, Selection, feedback_warnings, is_virtual_cable,
    start_blocker,
};
use vc_engine::stream::settings::{BLOCK_MS, CONTEXT_MS, CROSSFADE_MS};

use crate::app::{GPU_RANGE, MONITOR_DB_RANGE, ProviderChoice, VcApp};
use crate::files;
use crate::help::{self, Id, Topic};
use crate::hotkey::{RecordOutcome, record_key};
use crate::paths::AppDirs;
use crate::update;
use crate::widgets::{self, SliderEdit, SliderField, parse_number, split_symbol, step_number};

const VB_CABLE_URL: &str = "https://vb-audio.com/Cable/";

/// The providers in the Provider list, in order.
const PROVIDERS: [ProviderChoice; 3] = [
    ProviderChoice::DirectMl,
    ProviderChoice::Cuda,
    ProviderChoice::Cpu,
];

/// One device in a device list; a recommended cable starts with the Star icon.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceChoice {
    title: SharedString,
    star: bool,
    device: DeviceRef,
}

impl DeviceChoice {
    /// `label` with a leading ★ split off as the icon.
    fn new(label: &str, d: &DeviceInfo) -> Self {
        let (icon, rest) = split_symbol(label);
        Self {
            title: rest.to_owned().into(),
            star: icon.is_some(),
            device: d.into(),
        }
    }

    fn row(&self) -> Div {
        h_flex()
            .gap_1()
            .children(self.star.then(|| Icon::new(IconName::Star).small()))
            .child(self.title.clone())
    }
}

impl SearchableListItem for DeviceChoice {
    type Value = DeviceRef;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn display_title(&self) -> Option<AnyElement> {
        Some(self.row().into_any_element())
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.row()
    }

    fn value(&self) -> &DeviceRef {
        &self.device
    }
}

/// One entry of the Provider list.
#[derive(Clone, Debug, PartialEq)]
pub struct ProviderItem {
    title: SharedString,
    choice: ProviderChoice,
}

impl SearchableListItem for ProviderItem {
    type Value = ProviderChoice;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &ProviderChoice {
        &self.choice
    }
}

type DeviceSelect = Entity<SelectState<Vec<DeviceChoice>>>;

/// What the device and provider lists last showed.
#[derive(Clone, Debug, PartialEq)]
struct Lists {
    devices: DeviceList,
    selection: Selection,
    provider: ProviderChoice,
}

/// The Settings tab's stateful controls and what they last showed.
pub struct SettingsWidgets {
    pub mic: DeviceSelect,
    pub cable: DeviceSelect,
    pub monitor: DeviceSelect,
    pub provider: Entity<SelectState<Vec<ProviderItem>>>,
    pub monitor_volume: SliderField,
    pub block: SliderField,
    pub context: SliderField,
    pub crossfade: SliderField,
    pub gpu: Entity<InputState>,
    shown: Option<Lists>,
}

fn ms_range(range: std::ops::RangeInclusive<u32>) -> std::ops::RangeInclusive<f32> {
    *range.start() as f32..=*range.end() as f32
}

impl SettingsWidgets {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let providers = PROVIDERS
            .map(|choice| ProviderItem {
                title: choice_label(choice).into(),
                choice,
            })
            .to_vec();
        let device = |window: &mut Window, cx: &mut App| {
            cx.new(|cx| SelectState::new(Vec::new(), None, window, cx))
        };
        let ms = |range, cx: &mut App| {
            let range = ms_range(range);
            let start = *range.start();
            SliderField::new(range, 10.0, start, cx)
        };
        Self {
            mic: device(window, cx),
            cable: device(window, cx),
            monitor: device(window, cx),
            provider: cx.new(|cx| SelectState::new(providers, None, window, cx)),
            monitor_volume: SliderField::new(MONITOR_DB_RANGE, 0.5, *MONITOR_DB_RANGE.end(), cx),
            block: ms(BLOCK_MS, cx),
            context: ms(CONTEXT_MS, cx),
            crossfade: ms(CROSSFADE_MS, cx),
            gpu: cx.new(|cx| InputState::new(window, cx).default_value("0")),
            shown: None,
        }
    }

    /// Turns the controls' events into app changes.
    pub fn subscribe(&self, window: &mut Window, cx: &mut Context<VcApp>) -> Vec<Subscription> {
        let device = |select: &DeviceSelect,
                      window: &mut Window,
                      cx: &mut Context<VcApp>,
                      apply: fn(&mut Selection, DeviceRef)| {
            cx.subscribe_in(
                select,
                window,
                move |app, _, e: &SelectEvent<Vec<DeviceChoice>>, _, cx| {
                    if let SelectEvent::Confirm(Some(d)) = e {
                        apply(&mut app.state.selection, d.clone());
                        cx.notify();
                    }
                },
            )
        };
        let perf = |field: &SliderField,
                    window: &mut Window,
                    cx: &mut Context<VcApp>,
                    apply: fn(&mut VcApp, u32),
                    pick: fn(&mut SettingsWidgets) -> &mut SliderField| {
            cx.subscribe_in(
                &field.state,
                window,
                move |app, _, e: &SliderEvent, _, cx| {
                    let running = app.is_running();
                    let (v, restart) = match pick(&mut app.settings_widgets).edit(e) {
                        SliderEdit::Changed(v) => (v, needs_restart(running, false, true, true)),
                        SliderEdit::Released(v) => (v, needs_restart(running, true, false, false)),
                    };
                    apply(app, v.round() as u32);
                    if restart {
                        app.restart_requested = true;
                    }
                    cx.notify();
                },
            )
        };
        vec![
            device(&self.mic, window, cx, |sel, d| sel.input = d),
            device(&self.cable, window, cx, |sel, d| sel.cable = d),
            device(&self.monitor, window, cx, |sel, d| sel.monitor = Some(d)),
            cx.subscribe_in(
                &self.provider,
                window,
                |app, _, e: &SelectEvent<Vec<ProviderItem>>, _, cx| {
                    if let SelectEvent::Confirm(Some(choice)) = e {
                        app.state.perf.provider = *choice;
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &self.monitor_volume.state,
                window,
                |app, _, e: &SliderEvent, _, cx| {
                    let (SliderEdit::Changed(v) | SliderEdit::Released(v)) =
                        app.settings_widgets.monitor_volume.edit(e);
                    app.state.monitor_db = v;
                    cx.notify();
                },
            ),
            perf(
                &self.block,
                window,
                cx,
                |app, v| app.state.perf.stream.block_ms = v,
                |w| &mut w.block,
            ),
            perf(
                &self.context,
                window,
                cx,
                |app, v| app.state.perf.stream.context_ms = v,
                |w| &mut w.context,
            ),
            perf(
                &self.crossfade,
                window,
                cx,
                |app, v| app.state.perf.stream.crossfade_ms = v,
                |w| &mut w.crossfade,
            ),
            cx.subscribe_in(&self.gpu, window, |app, state, e: &InputEvent, _, cx| {
                if !matches!(e, InputEvent::Change) {
                    return;
                }
                if let Some(v) = parse_number(&state.read(cx).value(), &GPU_RANGE) {
                    app.state.perf.gpu = v;
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &self.gpu,
                window,
                |app, state, e: &NumberInputEvent, window, cx| {
                    let NumberInputEvent::Step(action) = e;
                    let delta = match action {
                        StepAction::Increment => 1,
                        StepAction::Decrement => -1,
                    };
                    let v = step_number(app.state.perf.gpu, delta, &GPU_RANGE);
                    app.state.perf.gpu = v;
                    state.update(cx, |s, cx| s.set_value(v.to_string(), window, cx));
                    cx.notify();
                },
            ),
        ]
    }

    /// Shows the app's devices, selection and settings in the controls.
    pub fn sync(app: &mut VcApp, window: &mut Window, cx: &mut App) {
        let state = &app.state;
        let lists = Lists {
            devices: state.devices.clone(),
            selection: state.selection.clone(),
            provider: state.perf.provider,
        };
        let (monitor_db, stream, gpu) = (state.monitor_db, state.perf.stream, state.perf.gpu);
        let w = &mut app.settings_widgets;
        if w.shown.as_ref() != Some(&lists) {
            let (devices, sel) = (&lists.devices, &lists.selection);
            let outputs = |label: fn(&str) -> String| -> Vec<DeviceChoice> {
                devices
                    .outputs
                    .iter()
                    .map(|d| DeviceChoice::new(&label(&d.name), d))
                    .collect()
            };
            let inputs = devices
                .inputs
                .iter()
                .map(|d| DeviceChoice::new(&d.name, d))
                .collect();
            show(&w.mic, inputs, Some(&sel.input), window, cx);
            show(
                &w.cable,
                outputs(output_label),
                Some(&sel.cable),
                window,
                cx,
            );
            show(
                &w.monitor,
                outputs(|n| n.to_owned()),
                sel.monitor.as_ref(),
                window,
                cx,
            );
            w.provider.update(cx, |s, cx| {
                s.set_selected_value(&lists.provider, window, cx);
            });
            w.shown = Some(lists);
        }
        w.monitor_volume.sync(monitor_db, window, cx);
        w.block.sync(stream.block_ms as f32, window, cx);
        w.context.sync(stream.context_ms as f32, window, cx);
        w.crossfade.sync(stream.crossfade_ms as f32, window, cx);
        let field = w.gpu.read(cx);
        let typing = field.focus_handle(cx).is_focused(window);
        if !typing && parse_number(&field.value(), &GPU_RANGE) != Some(gpu) {
            w.gpu
                .update(cx, |s, cx| s.set_value(gpu.to_string(), window, cx));
        }
    }
}

/// Puts `items` in `select` with the item for `chosen` selected, or none.
fn show(
    select: &DeviceSelect,
    items: Vec<DeviceChoice>,
    chosen: Option<&DeviceRef>,
    window: &mut Window,
    cx: &mut App,
) {
    let picked = chosen.and_then(|c| items.iter().find(|i| c.same(&i.device)).cloned());
    select.update(cx, |s, cx| {
        s.set_items(items, window, cx);
        match picked {
            Some(item) => s.set_selected_value(&item.device, window, cx),
            None => s.set_selected_index(None, window, cx),
        }
    });
}

/// The Settings tab: the Audio devices, Performance and General cards.
pub fn render(
    app: &VcApp,
    _window: &mut Window,
    cx: &mut Context<VcApp>,
) -> impl IntoElement + use<> {
    v_flex()
        .gap_3()
        .child(devices_card(app, cx))
        .child(performance_card(app, cx))
        .child(general_card(app, cx))
}

/// A device list (`<id>` around the select `<id>-select`) with its tip.
fn device_select(
    id: &'static str,
    select: &DeviceSelect,
    enabled: bool,
    tip: Id,
) -> impl IntoElement + use<> {
    let el = div().id(id).test_support().flex_1().child(
        Select::new(select)
            .id(format!("{id}-select"))
            .placeholder("(none)")
            .disabled(!enabled),
    );
    help::ui::tip(id, el, tip).flex_1()
}

/// `label` (`<id>-label`) before `control`, on one row.
fn row(id: &str, label: &'static str, tip: Id, control: impl IntoElement) -> Div {
    let label = div().w(px(120.)).flex_none().child(label);
    h_flex()
        .gap_3()
        .child(help::ui::tip(&format!("{id}-label"), label, tip))
        .child(control)
}

/// Microphone, virtual mic, monitor, Refresh and what is wrong with the choice.
fn devices_card(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (warning, danger) = (theme.warning, theme.danger);
    let (w, state) = (&app.settings_widgets, &app.state);
    let sel = &state.selection;
    let mic = h_flex()
        .flex_1()
        .gap_2()
        .child(device_select("settings-mic", &w.mic, true, Id::Microphone))
        .children(app.is_running().then(|| {
            widgets::meter("settings-input-meter", "Level", app.input_meter.shown, cx).flex_1()
        }));
    let monitor_enabled = Checkbox::new("settings-monitor-enabled")
        .label("Monitor (hear yourself)")
        .checked(sel.monitor_enabled)
        .on_click(cx.listener(|app, checked: &bool, _, cx| {
            app.state.selection.monitor_enabled = *checked;
            cx.notify();
        }));
    let volume = widgets::labelled_slider(
        "settings-monitor-volume",
        "Volume",
        &w.monitor_volume,
        format!("{:.1} dB", state.monitor_db),
        sel.monitor_enabled,
    );
    let monitor = v_flex()
        .flex_1()
        .gap_2()
        .child(help::ui::tip(
            "settings-monitor-enabled",
            monitor_enabled,
            Id::Monitor,
        ))
        .child(device_select(
            "settings-monitor",
            &w.monitor,
            sel.monitor_enabled,
            Id::Monitor,
        ))
        .child(help::ui::tip(
            "settings-monitor-volume",
            volume,
            Id::MonitorVolume,
        ));
    let refresh = Button::new("settings-refresh")
        .label("Refresh")
        .on_click(cx.listener(|app, _, _, cx| {
            app.refresh_devices();
            cx.notify();
        }));
    let no_cable = (!state.devices.has_cable()).then(|| {
        v_flex()
            .id("settings-no-cable")
            .test_support()
            .gap_1()
            .child(div().text_color(warning).child(
                "No virtual audio cable found. Install VB-CABLE so other apps can use \
                 VoiceChanger as a microphone. You can still pick any output to test.",
            ))
            .child(
                Button::new("settings-vbcable")
                    .label("Download VB-CABLE (free)")
                    .link()
                    .on_click(|_, _, cx| cx.open_url(VB_CABLE_URL)),
            )
    });
    let warnings = feedback_warnings(sel)
        .into_iter()
        .enumerate()
        .map(move |(i, warn)| {
            widgets::icon_text(&format!("⚠ {}", warn.message()))
                .id(format!("settings-feedback-{i}"))
                .test_support()
                .text_color(warning)
        });
    let notes = state
        .notes
        .iter()
        .map(|note| div().child(note.clone()))
        .collect::<Vec<_>>();
    let blocker = start_blocker(&state.devices, sel).map(|blocker| {
        div()
            .id("settings-blocker")
            .test_support()
            .text_color(danger)
            .child(blocker)
    });
    widgets::card(
        "card-audio-devices",
        "Audio devices",
        Some(Topic::Devices),
        cx,
    )
    .child(row("settings-mic", "Microphone", Id::Microphone, mic))
    .child(row(
        "settings-cable",
        "Virtual mic",
        Id::VirtualMic,
        device_select("settings-cable", &w.cable, true, Id::VirtualMic),
    ))
    .child(row("settings-monitor", "Monitor", Id::Monitor, monitor))
    .child(div().child(help::ui::tip("settings-refresh", refresh, Id::Refresh)))
    .children(no_cable)
    .children(warnings)
    .children(notes)
    .children(blocker)
}

/// Provider, GPU, the block, context and crossfade sliders, and the inference warning.
fn performance_card(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let warning = cx.theme().warning;
    let (w, perf) = (&app.settings_widgets, app.state.perf);
    let enabled = !app.is_running() && !app.model.is_loading();
    let provider = div().id("settings-provider").test_support().child(
        Select::new(&w.provider)
            .id("settings-provider-select")
            .disabled(!enabled),
    );
    let gpu = (perf.provider != ProviderChoice::Cpu).then(|| {
        h_flex()
            .gap_2()
            .child(help::ui::tip(
                "settings-gpu-label",
                div().child("GPU"),
                Id::Gpu,
            ))
            .child(help::ui::tip(
                "settings-gpu",
                widgets::number_field("settings-gpu", &w.gpu, enabled),
                Id::Gpu,
            ))
    });
    let slider = |id: &'static str, label, f, ms: u32, tip| {
        help::ui::tip(
            id,
            widgets::labelled_slider(id, label, f, format!("{ms} ms"), true),
            tip,
        )
    };
    let stream = perf.stream;
    let inference = app
        .is_converting()
        .then(|| inference_warning(app.stats.ratio()))
        .flatten()
        .map(|text| {
            widgets::icon_text(&text)
                .id("settings-inference-warning")
                .test_support()
                .text_color(warning)
        });
    widgets::card(
        "card-performance",
        "Performance",
        Some(Topic::Performance),
        cx,
    )
    .child(row(
        "settings-provider",
        "Provider",
        Id::Provider,
        h_flex()
            .gap_3()
            .child(help::ui::tip("settings-provider", provider, Id::Provider))
            .children(gpu),
    ))
    .child(slider(
        "settings-block",
        "Block",
        &w.block,
        stream.block_ms,
        Id::Block,
    ))
    .child(slider(
        "settings-context",
        "Extra context",
        &w.context,
        stream.context_ms,
        Id::ExtraContext,
    ))
    .child(slider(
        "settings-crossfade",
        "Crossfade",
        &w.crossfade,
        stream.crossfade_ms,
        Id::Crossfade,
    ))
    .children(inference)
}

/// The hotkey, Start in the tray, updates, the logs folder and About.
fn general_card(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let danger = cx.theme().danger;
    let current = app.prefs.hotkey.as_deref().unwrap_or("Off");
    // A recording error is not about the saved hotkey, which stays active.
    let current =
        if app.hotkey_error.is_some() && app.prefs.hotkey.is_some() && !app.recording_hotkey {
            format!("{current} (not active)")
        } else {
            current.to_owned()
        };
    let set = Button::new("settings-hotkey-set")
        .label("Set…")
        .disabled(app.recording_hotkey)
        .on_click(cx.listener(|app, _, window, cx| {
            app.recording_hotkey = true;
            // The window's root hears the next key press.
            window.focus(&app.focus, cx);
            cx.notify();
        }));
    let clear = Button::new("settings-hotkey-clear")
        .label("Clear")
        .on_click(cx.listener(|app, _, _, cx| {
            // Clearing never fails.
            let _ = app.hotkeys.set(None);
            app.prefs.hotkey = None;
            app.hotkey_error = None;
            app.recording_hotkey = false;
            cx.notify();
        }));
    let hotkey = h_flex()
        .gap_2()
        .child(help::ui::tip(
            "settings-hotkey-label",
            div().child("Hotkey:"),
            Id::Hotkey,
        ))
        .child(help::ui::tip(
            "settings-hotkey",
            div().id("settings-hotkey").test_support().child(current),
            Id::Hotkey,
        ))
        .child(help::ui::tip("settings-hotkey-set", set, Id::Hotkey))
        .child(clear);
    let recording = app.recording_hotkey.then(|| {
        div()
            .id("settings-hotkey-recording")
            .test_support()
            .child("Press a key combination (Esc cancels)…")
    });
    let error = app.hotkey_error.clone().map(|error| {
        div()
            .id("settings-hotkey-error")
            .test_support()
            .text_color(danger)
            .child(error)
    });
    let start_in_tray = Checkbox::new("settings-start-in-tray")
        .label("Start in the tray")
        .checked(app.prefs.start_minimised)
        .on_click(cx.listener(|app, checked: &bool, _, cx| {
            app.prefs.start_minimised = *checked;
            cx.notify();
        }));
    let logs = Button::new("settings-open-logs")
        .label("Open logs folder")
        .on_click(cx.listener(|app, _, _, _| files::open_folder(&app.dirs.logs)));
    let about = Button::new("settings-about")
        .label("About…")
        .on_click(cx.listener(|app, _, _, cx| {
            app.show_about = true;
            cx.notify();
        }));
    widgets::card("card-general", "General", Some(Topic::General), cx)
        .child(hotkey)
        .children(recording)
        .children(error)
        .child(help::ui::tip(
            "settings-start-in-tray",
            start_in_tray,
            Id::StartInTray,
        ))
        .child(update::ui::settings_rows(app, cx))
        .child(
            h_flex()
                .gap_2()
                .child(help::ui::tip("settings-open-logs", logs, Id::OpenLogs))
                .child(help::ui::tip("settings-about", about, Id::About)),
        )
}

/// The About panel: the app's name, then version, licence, repository and folders.
pub fn about_panel(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let rows = about_lines(&app.dirs)
        .into_iter()
        .map(move |(label, value)| {
            let value = if label == "Repository" {
                let url = value.clone();
                Button::new("about-repository")
                    .label(value)
                    .link()
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .into_any_element()
            } else {
                div().child(value).into_any_element()
            };
            h_flex()
                .gap_3()
                .child(div().w(px(110.)).flex_none().text_color(muted).child(label))
                .child(div().min_w_0().child(value))
        });
    widgets::panel(
        "about-panel",
        "About VoiceChanger".into(),
        |app, _| app.show_about = false,
        cx,
    )
    .child(
        div()
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD)
            .child("VoiceChanger"),
    )
    .children(rows)
}

/// Applies a key press made while recording the hotkey.
pub(crate) fn record(app: &mut VcApp, name: &str, mods: global_hotkey::hotkey::Modifiers) {
    match record_key(name, mods) {
        RecordOutcome::Cancel => app.recording_hotkey = false,
        RecordOutcome::Invalid(msg) => app.hotkey_error = Some(msg),
        RecordOutcome::Combo(combo) => {
            match app.hotkeys.set(Some(combo)) {
                Ok(()) => {
                    app.prefs.hotkey = Some(combo.to_string());
                    app.hotkey_error = None;
                }
                Err(msg) => {
                    app.hotkey_error = Some(msg);
                    app.prefs.hotkey = None;
                }
            }
            app.recording_hotkey = false;
        }
    }
}

/// True when a running session must restart after this slider interaction.
pub fn needs_restart(running: bool, drag_stopped: bool, changed: bool, dragged: bool) -> bool {
    running && (drag_stopped || (changed && !dragged))
}

/// Shown while running when inference takes more than 60% of each block.
pub fn inference_warning(ratio: f32) -> Option<String> {
    (ratio > 0.6).then(|| {
        let percent = (ratio * 100.0).round();
        format!(
            "⚠ Inference takes {percent}% of each block. Raise the block size or pick a \
             faster provider to avoid dropouts."
        )
    })
}

fn choice_label(choice: ProviderChoice) -> &'static str {
    match choice {
        ProviderChoice::DirectMl => "DirectML",
        ProviderChoice::Cuda => "CUDA",
        ProviderChoice::Cpu => "CPU",
    }
}

fn name_or_none(name: &str) -> &str {
    if name.is_empty() { "(none)" } else { name }
}

/// Virtual cables are marked as the recommended output.
fn output_label(name: &str) -> String {
    if is_virtual_cable(name) {
        format!("★ {name} (recommended)")
    } else {
        name_or_none(name).to_string()
    }
}

/// The About box rows: version, licence, repository and the app's folders.
pub fn about_lines(dirs: &AppDirs) -> Vec<(&'static str, String)> {
    let folder = |p: &std::path::Path| p.display().to_string();
    vec![
        ("Version", env!("CARGO_PKG_VERSION").to_string()),
        ("Licence", env!("CARGO_PKG_LICENSE").to_string()),
        ("Repository", env!("CARGO_PKG_REPOSITORY").to_string()),
        ("Models folder", folder(&dirs.models)),
        ("Settings folder", folder(&dirs.config)),
        ("Logs folder", folder(&dirs.logs)),
    ]
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn perf_change_needs_restart() {
        // (running, drag_stopped, changed, dragged) -> restart
        assert!(!needs_restart(false, true, true, false));
        assert!(!needs_restart(false, false, true, false));
        assert!(!needs_restart(true, false, true, true));
        assert!(!needs_restart(true, false, false, true));
        assert!(!needs_restart(true, false, false, false));
        assert!(needs_restart(true, true, false, false));
        assert!(needs_restart(true, true, true, false));
        assert!(needs_restart(true, false, true, false));
    }

    #[test]
    fn inference_warning_text() {
        let w = inference_warning(0.65).expect("warning above 60%");
        assert!(w.contains("65%"), "{w}");
        assert_eq!(
            w,
            "⚠ Inference takes 65% of each block. Raise the block size or pick a faster \
             provider to avoid dropouts."
        );
        assert_eq!(inference_warning(0.6), None);
        assert_eq!(inference_warning(0.0), None);
    }

    #[test]
    fn about_lines_has_licence_and_folders() {
        let dirs = AppDirs::under(Path::new("C:/r"), Path::new("C:/l"));
        let folder = |p: &Path| p.display().to_string();
        assert_eq!(
            about_lines(&dirs),
            vec![
                ("Version", env!("CARGO_PKG_VERSION").to_string()),
                ("Licence", "MIT".to_string()),
                (
                    "Repository",
                    "https://github.com/mmhy2003/VoiceChanger".to_string()
                ),
                ("Models folder", folder(&dirs.models)),
                ("Settings folder", folder(&dirs.config)),
                ("Logs folder", folder(&dirs.logs)),
            ]
        );
    }

    mod view {
        use gpui_kit::component::ThemeMode;
        use gpui_kit::component::slider::SliderValue;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AnyWindowHandle, TestAppContext, px, size};
        use vc_audio::SessionInfo;

        use super::super::*;
        use crate::app::{AppState, Tab};
        use crate::config::Config;
        use crate::testutil::{TempDir, click, press, shown, test_app};
        use crate::theme;

        /// Whether the control `id` in the current frame is disabled.
        fn disabled(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str) -> bool {
            cx.update_window(w, |_, window, cx| {
                window.render_frame(cx);
                window.find(id.to_owned()).disabled() == Some(true)
            })
            .expect("the test window is open")
        }

        fn names(names: &[&str]) -> Vec<String> {
            names.iter().map(|n| n.to_string()).collect()
        }

        /// A mic, headphones and a VB-CABLE.
        fn with_cable() -> DeviceList {
            DeviceList::from_names(
                names(&["USB Mic"]),
                names(&["Headphones", "CABLE Input (VB-Audio Virtual Cable)"]),
                Some("USB Mic".into()),
                Some("Headphones".into()),
            )
        }

        /// The app on the Settings tab with no audio devices, as on the CI runner, in a window
        /// tall enough to show all three cards without scrolling.
        fn settings_app(cx: &mut TestAppContext) -> (TempDir, AnyWindowHandle, Entity<VcApp>) {
            let (tmp, w, app) = test_app(cx);
            cx.simulate_window_resize(w, size(px(760.), px(1600.)));
            app.update(cx, |app, cx| {
                app.state = AppState::from_config(
                    DeviceList::from_names(vec![], vec![], None, None),
                    &Config::default(),
                );
                app.tab = Tab::Settings;
                cx.notify();
            });
            (tmp, w, app)
        }

        fn always(cx: &mut TestAppContext, w: AnyWindowHandle, mode: ThemeMode) {
            for id in [
                "settings-body",
                "card-audio-devices",
                "card-audio-devices-help",
                "settings-mic",
                "settings-cable",
                "settings-monitor-enabled",
                "settings-monitor",
                "settings-monitor-volume",
                "settings-refresh",
                "card-performance",
                "card-performance-help",
                "settings-provider",
                "settings-block",
                "settings-context",
                "settings-crossfade",
                "card-general",
                "card-general-help",
                "settings-hotkey",
                "settings-hotkey-set",
                "settings-hotkey-clear",
                "settings-start-in-tray",
                "settings-auto-check",
                "settings-auto-download",
                "settings-check-updates",
                "settings-open-logs",
                "settings-about",
            ] {
                assert!(shown(cx, w, id), "{id} in {mode:?}");
            }
        }

        #[gpui_kit::test]
        fn settings_render_states_in_both_themes(cx: &mut TestAppContext) {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let (_tmp, w, app) = settings_app(cx);
                cx.update(|cx| theme::apply(mode, cx));

                // No cable: the warning, the link and the start blocker.
                always(cx, w, mode);
                assert!(shown(cx, w, "settings-no-cable"), "{mode:?}");
                assert!(shown(cx, w, "settings-vbcable"), "{mode:?}");
                assert!(shown(cx, w, "settings-blocker"), "{mode:?}");
                assert!(shown(cx, w, "settings-gpu"), "DirectML has a GPU field");
                assert!(!shown(cx, w, "settings-input-meter"), "stopped: no meter");

                // A cable, the monitor on the cable: a feedback warning.
                app.update(cx, |app, cx| {
                    app.state.refresh_with(with_cable());
                    app.state.selection = Selection::defaults(&app.state.devices);
                    let cable = app.state.selection.cable.clone();
                    app.state.selection.monitor = Some(cable);
                    app.state.selection.monitor_enabled = true;
                    cx.notify();
                });
                always(cx, w, mode);
                assert!(!shown(cx, w, "settings-no-cable"), "{mode:?}");
                assert!(shown(cx, w, "settings-feedback-0"), "{mode:?}");
                assert!(!disabled(cx, w, "settings-monitor-select"), "{mode:?}");
                let cable = app.read_with(cx, |app, cx| {
                    let select = app.settings_widgets.cable.read(cx);
                    select.selected_value().map(|d| d.name.clone())
                });
                assert_eq!(
                    cable.as_deref(),
                    Some("CABLE Input (VB-Audio Virtual Cable)")
                );

                // Monitor off.
                app.update(cx, |app, cx| {
                    app.state.selection.monitor_enabled = false;
                    cx.notify();
                });
                assert!(disabled(cx, w, "settings-monitor-select"), "{mode:?}");
                assert!(!shown(cx, w, "settings-feedback-0"), "{mode:?}");

                // CPU: no GPU field.
                app.update(cx, |app, cx| {
                    app.state.perf.provider = ProviderChoice::Cpu;
                    cx.notify();
                });
                assert!(!shown(cx, w, "settings-gpu"), "{mode:?}");

                // Recording a hotkey, with an error.
                app.update(cx, |app, cx| {
                    app.recording_hotkey = true;
                    app.hotkey_error = Some("Needs a modifier.".into());
                    cx.notify();
                });
                assert!(shown(cx, w, "settings-hotkey-recording"), "{mode:?}");
                assert!(shown(cx, w, "settings-hotkey-error"), "{mode:?}");
                assert!(disabled(cx, w, "settings-hotkey-set"), "{mode:?}");

                // About open.
                app.update(cx, |app, cx| {
                    app.show_about = true;
                    cx.notify();
                });
                assert!(shown(cx, w, "about-panel"), "{mode:?}");
                assert!(shown(cx, w, "about-repository"), "{mode:?}");
                always(cx, w, mode);
            }
        }

        #[gpui_kit::test]
        fn recording_takes_a_combo(cx: &mut TestAppContext) {
            let (_tmp, w, app) = settings_app(cx);
            click(cx, w, "settings-hotkey-set");
            assert!(app.read_with(cx, |app, _| app.recording_hotkey));
            assert!(shown(cx, w, "settings-hotkey-recording"));
            press(cx, w, "ctrl-alt-v");
            app.read_with(cx, |app, _| {
                assert!(!app.recording_hotkey, "recording ends");
                // The runner may not let the hotkey register; then it says why.
                assert!(
                    app.prefs.hotkey.as_deref() == Some("Ctrl+Alt+V") || app.hotkey_error.is_some(),
                    "{:?} {:?}",
                    app.prefs.hotkey,
                    app.hotkey_error
                );
            });
            assert!(!shown(cx, w, "settings-hotkey-recording"));
            click(cx, w, "settings-hotkey-clear");
            app.read_with(cx, |app, _| {
                assert_eq!(app.prefs.hotkey, None);
                assert_eq!(app.hotkey_error, None);
            });
        }

        #[gpui_kit::test]
        fn escape_cancels_recording(cx: &mut TestAppContext) {
            let (_tmp, w, app) = settings_app(cx);
            click(cx, w, "settings-hotkey-set");
            press(cx, w, "escape");
            app.read_with(cx, |app, _| {
                assert!(!app.recording_hotkey);
                assert_eq!(app.prefs.hotkey, None);
                assert_eq!(app.hotkey_error, None);
            });
        }

        #[gpui_kit::test]
        fn f1_inert_while_recording(cx: &mut TestAppContext) {
            let (_tmp, w, app) = settings_app(cx);
            cx.update(help::ui::bind_keys);
            click(cx, w, "settings-hotkey-set");
            press(cx, w, "f1");
            app.read_with(cx, |app, _| {
                assert!(!app.help.open, "F1 does not open Help");
                assert!(app.recording_hotkey, "still recording");
            });
            assert!(!shown(cx, w, "help-panel"));
        }

        #[gpui_kit::test]
        fn perf_release_requests_restart_only_when_running(cx: &mut TestAppContext) {
            let (_tmp, w, app) = settings_app(cx);
            assert!(shown(cx, w, "settings-block"));
            let block = app.read_with(cx, |app, _| app.settings_widgets.block.state.clone());
            let emit = |cx: &mut TestAppContext, e: SliderEvent| {
                block.update(cx, |_, cx| cx.emit(e));
                cx.run_until_parked();
            };
            let restart = |cx: &mut TestAppContext| {
                app.update(cx, |app, _| std::mem::take(&mut app.restart_requested))
            };

            // Stopped: nothing to restart.
            emit(cx, SliderEvent::Release(SliderValue::Single(300.0)));
            assert!(!restart(cx));
            let block_ms = app.read_with(cx, |app, _| app.state.perf.stream.block_ms);
            assert_eq!(block_ms, 300);

            // Running: a drag does not restart, letting go does.
            app.update(cx, |app, _| {
                app.session_info = Some(SessionInfo {
                    input_rate: 48000,
                    cable_rate: 48000,
                    monitor_rate: None,
                });
            });
            emit(cx, SliderEvent::Change(SliderValue::Single(400.0)));
            assert!(!restart(cx), "no restart while dragging");
            emit(cx, SliderEvent::Release(SliderValue::Single(410.0)));
            assert!(restart(cx), "letting go restarts");
            app.update(cx, |app, _| {
                assert_eq!(app.state.perf.stream.block_ms, 410);
                app.session_info = None;
            });
        }

        #[gpui_kit::test]
        fn gpu_field_clamps(cx: &mut TestAppContext) {
            let (_tmp, w, app) = settings_app(cx);
            let gpu = |cx: &mut TestAppContext| app.read_with(cx, |app, _| app.state.perf.gpu);
            click(cx, w, "settings-gpu-dec");
            assert_eq!(gpu(cx), 0, "never below 0");
            click(cx, w, "settings-gpu-inc");
            assert_eq!(gpu(cx), 1);

            let input = app.read_with(cx, |app, _| app.settings_widgets.gpu.clone());
            cx.update_window(w, |_, window, cx| {
                input.update(cx, |state, cx| {
                    state.set_value("99", window, cx);
                    cx.emit(InputEvent::Change);
                });
            })
            .expect("the test window is open");
            cx.run_until_parked();
            assert_eq!(gpu(cx), 7, "clamped to the last GPU");
            click(cx, w, "settings-gpu-inc");
            assert_eq!(gpu(cx), 7);
            let text = cx.read(|cx| input.read(cx).value());
            assert_eq!(text.as_ref(), "7");
        }

        #[gpui_kit::test]
        fn about_opens_and_closes(cx: &mut TestAppContext) {
            let (_tmp, w, app) = settings_app(cx);
            assert!(!shown(cx, w, "about-panel"));
            click(cx, w, "settings-about");
            assert!(app.read_with(cx, |app, _| app.show_about));
            assert!(shown(cx, w, "about-panel"));
            click(cx, w, "about-panel-close");
            assert!(!app.read_with(cx, |app, _| app.show_about));
            assert!(!shown(cx, w, "about-panel"));
        }

        #[gpui_kit::test]
        fn start_in_tray_toggles_pref(cx: &mut TestAppContext) {
            let (_tmp, w, app) = settings_app(cx);
            let pref =
                |cx: &mut TestAppContext| app.read_with(cx, |app, _| app.prefs.start_minimised);
            assert!(!pref(cx));
            click(cx, w, "settings-start-in-tray");
            assert!(pref(cx));
            click(cx, w, "settings-start-in-tray");
            assert!(!pref(cx));
        }

        #[gpui_kit::test]
        fn auto_download_disabled_without_auto_check(cx: &mut TestAppContext) {
            let (_tmp, w, app) = settings_app(cx);
            let prefs = |cx: &mut TestAppContext| {
                app.read_with(cx, |app, _| {
                    let u = &app.prefs.updates;
                    (u.auto_check, u.auto_download)
                })
            };
            // The test app turns automatic checks off.
            let (check, download) = prefs(cx);
            assert!(!check);
            assert!(disabled(cx, w, "settings-auto-download"));
            click(cx, w, "settings-auto-download");
            assert_eq!(prefs(cx).1, download, "a disabled box takes no click");

            click(cx, w, "settings-auto-check");
            assert!(prefs(cx).0);
            assert!(!disabled(cx, w, "settings-auto-download"));
            click(cx, w, "settings-auto-download");
            assert_eq!(prefs(cx).1, !download);
        }
    }
}
