//! Top-level app state, its tick loop, the tab bar and closing to the tray.

use std::any::Any;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use futures::future::{Either, select};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, h_flex, v_flex};
use gpui_kit::{
    Context, ExternalPaths, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div,
};
use serde::{Deserialize, Serialize};
use vc_audio::{
    AudioControl, DeviceList, DeviceRef, Endpoint, Passthrough, Processor, Selection, SessionInfo,
    Shared, StreamStatus, db_to_gain, start_blocker,
};
use vc_engine::{Controls, Pipeline, Provider, StreamSettings, StreamStats, Streamer};

use crate::config::{Config, DevicesConfig, PerfConfig, Prefs, SaveTracker, SavedDevice};
use vc_models::{Library, ModelEntry};

use crate::convert::Converter;
use crate::engine::{EngineProcessor, ErrorSlot};
use crate::files;
use crate::help::{self, HelpState, ui::ToggleHelp};
use crate::hotkey::{self, Combo, Hotkeys};
use crate::import::{DropAction, DropRoute, Importer, Notice, classify_drop, route_drop};
use crate::instance::Primary;
use crate::model::{self, ModelSlot, provider_label};
use crate::paths::AppDirs;
use crate::source::{VoiceSource, restart_source, start_source, wanted_source};
use crate::status_bar::{self, StatusSnapshot};
use crate::switch::{PendingSwitch, SwitchPlan, pitch_for, plan_switch};
use crate::tabs::convert::{self, ConvertUi, ConvertWidgets};
use crate::tabs::models::{self, ModelsUi, ModelsWidgets};
use crate::tabs::settings::{self, SettingsWidgets};
use crate::tabs::voice::{self, VoiceWidgets, start_hint};
use crate::theme;
use crate::tray::{CloseAction, Tray, TrayCommand, close_action, tray_state};
use crate::update::client::LATEST_URL;
use crate::update::schedule::{check_due, unix_now};
use crate::update::state::{Action, Phase, UpdateState};
use crate::update::version::Version;
use crate::update::worker::{Command, Updater, WorkerConfig};
use crate::update::{self, install};
use crate::widgets::MeterState;
use crate::window::{self, MainWindow, Show, WakeRx, Waker};

/// Window title, including the app version.
pub fn window_title() -> String {
    format!("VoiceChanger {}", env!("CARGO_PKG_VERSION"))
}

/// First line of an error message, trimmed and cut to 120 characters; "unknown error" if empty.
pub fn short_reason(e: Option<&str>) -> String {
    const MAX_CHARS: usize = 120;
    let line = e.and_then(|e| e.lines().next()).unwrap_or_default().trim();
    if line.is_empty() {
        return "unknown error".into();
    }
    match line.char_indices().nth(MAX_CHARS) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line.into(),
    }
}

/// Banner text for a session that stopped with `status`; `None` while it is running.
/// `processor_error` is the voice processor's error message, if any.
pub fn banner_text(
    status: StreamStatus,
    sel: &Selection,
    processor_error: Option<&str>,
) -> Option<String> {
    let device = |which| match which {
        Endpoint::Input => ("input", sel.input.name.as_str()),
        Endpoint::Cable => ("cable output", sel.cable.name.as_str()),
        Endpoint::Monitor => (
            "monitor",
            sel.monitor.as_ref().map_or("", |m| m.name.as_str()),
        ),
    };
    match status {
        StreamStatus::Running => None,
        StreamStatus::DeviceLost { which } => {
            let (role, name) = device(which);
            Some(format!(
                "Audio stopped: the {role} device \"{name}\" was disconnected. \
                 Pick another device in Settings and press Start."
            ))
        }
        StreamStatus::Failed { which } => {
            let (role, name) = device(which);
            Some(format!(
                "Audio stopped: the {role} device \"{name}\" reported an error. \
                 Press Start to try again."
            ))
        }
        StreamStatus::ProcessorFailed => Some(format!(
            "Voice conversion stopped: {}. Details are in the log. Press Start to try again.",
            short_reason(processor_error)
        )),
    }
}

/// The tabs of the main window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Voice,
    Models,
    Convert,
    Settings,
}

impl Tab {
    /// All tabs, in display order.
    pub const ALL: [Tab; 4] = [Tab::Voice, Tab::Models, Tab::Convert, Tab::Settings];

    /// Label shown in the tab bar.
    pub fn label(self) -> &'static str {
        match self {
            Tab::Voice => "Voice",
            Tab::Models => "Models",
            Tab::Convert => "Convert",
            Tab::Settings => "Settings",
        }
    }

    /// The tab's element ids start with this: `tab-<slug>` in the tab bar, `<slug>-body`.
    pub fn slug(self) -> &'static str {
        match self {
            Tab::Voice => "voice",
            Tab::Models => "models",
            Tab::Convert => "convert",
            Tab::Settings => "settings",
        }
    }
}

/// How long the tick task waits: about 30 Hz while the window shows a running session, 10 Hz
/// while it shows background work, and twice a second otherwise (also in the tray).
pub fn tick_interval(visible: bool, running: bool, busy: bool) -> Duration {
    match (visible, running, busy) {
        (true, true, _) => Duration::from_millis(33),
        (true, false, true) => Duration::from_millis(100),
        _ => Duration::from_millis(500),
    }
}

/// Whether a tick redraws the window: never while it is hidden; otherwise while something
/// moves (meters, progress), after a wake, or when something shown changed.
pub fn needs_render(visible: bool, running: bool, busy: bool, woken: bool, changed: bool) -> bool {
    visible && (running || busy || woken || changed)
}

/// The longest step a meter decays by in one tick, in seconds.
const MAX_DT: f32 = 0.5;

/// What a tick compares before and after its polls to know whether the window must redraw.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    tab: Tab,
    banner: Option<String>,
    notices: usize,
    update_banner: Option<String>,
    update_open: bool,
    model_label: String,
    pending: bool,
    help_open: bool,
}

/// Execution provider picked in Settings → Performance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderChoice {
    #[default]
    DirectMl,
    Cuda,
    Cpu,
}

/// Settings → Performance: where the model runs and how the stream is cut into blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerfSettings {
    pub provider: ProviderChoice,
    /// GPU index for DirectML and CUDA.
    pub gpu: i32,
    pub stream: StreamSettings,
}

impl PerfSettings {
    /// The engine provider for this choice and GPU.
    pub fn provider(&self) -> Provider {
        match self.provider {
            ProviderChoice::DirectMl => Provider::DirectMl { device: self.gpu },
            ProviderChoice::Cuda => Provider::Cuda { device: self.gpu },
            ProviderChoice::Cpu => Provider::Cpu,
        }
    }
}

/// Input gain and Output gain, in dB.
pub const GAIN_DB_RANGE: RangeInclusive<f32> = -20.0..=20.0;
/// Monitor volume, in dB.
pub const MONITOR_DB_RANGE: RangeInclusive<f32> = -40.0..=0.0;
/// GPU index for DirectML and CUDA.
pub const GPU_RANGE: RangeInclusive<i32> = 0..=7;

/// Voice tab controls, applied live to the running stream.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    /// Pitch shift in semitones.
    pub pitch: i32,
    pub input_db: f32,
    pub output_db: f32,
    /// Noise gate threshold in dB.
    pub gate_db: f32,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            pitch: 0,
            input_db: 0.0,
            output_db: 0.0,
            gate_db: -50.0,
        }
    }
}

/// Device list and the user's choices, kept apart from the UI so it can be tested without hardware.
#[derive(Clone, Debug, PartialEq)]
pub struct AppState {
    pub devices: DeviceList,
    pub selection: Selection,
    /// Monitor volume in dB.
    pub monitor_db: f32,
    /// Messages from the last Refresh, e.g. a selected device that disappeared.
    pub notes: Vec<String>,
    pub perf: PerfSettings,
    pub voice: VoiceSettings,
}

impl AppState {
    /// The saved choices matched against `devices`. A saved device that is gone falls back to its default
    /// with a note; a device that was never saved takes its default silently.
    pub fn from_config(devices: DeviceList, config: &Config) -> Self {
        let saved = &config.devices;
        let device = |d: &Option<SavedDevice>| d.clone().map(DeviceRef::from).unwrap_or_default();
        let mut selection = Selection {
            input: device(&saved.input),
            cable: device(&saved.cable),
            monitor: saved.monitor.clone().map(DeviceRef::from),
            monitor_enabled: saved.monitor_enabled,
        };
        if selection.monitor.is_none() {
            selection.monitor = Selection::defaults(&devices).monitor;
        }
        let notes = selection.reconcile(&devices);
        Self {
            devices,
            selection,
            monitor_db: saved.monitor_db,
            notes,
            perf: config.perf.to_settings(),
            voice: config.voice,
        }
    }

    /// The saved form of this state, with the preferences kept outside it.
    pub fn to_config(&self, prefs: &Prefs) -> Config {
        let device = |r: &DeviceRef| (!r.is_empty()).then(|| SavedDevice::from(r));
        let sel = &self.selection;
        Config {
            devices: DevicesConfig {
                input: device(&sel.input),
                cable: device(&sel.cable),
                monitor: sel.monitor.as_ref().and_then(device),
                monitor_enabled: sel.monitor_enabled,
                monitor_db: self.monitor_db,
            },
            perf: PerfConfig::from_settings(&self.perf),
            voice: self.voice,
            last_model: prefs.last_model.clone(),
            pitch_by_model: prefs.pitch_by_model.clone(),
            hotkey: prefs.hotkey.clone(),
            start_minimised: prefs.start_minimised,
            updates: prefs.updates.clone(),
            ..Config::default()
        }
    }

    /// Applies a fresh device list and keeps the reconcile notes.
    pub fn refresh_with(&mut self, devices: DeviceList) {
        self.devices = devices;
        self.notes = self.selection.reconcile(&self.devices);
    }
}

/// The application: all state, owned by the UI thread. GPUI draws it as the window's view.
pub struct VcApp {
    pub(crate) tab: Tab,
    pub(crate) state: AppState,
    /// The audio-control thread, which makes every cpal call.
    pub(crate) audio: AudioControl,
    /// The running session's sample rates; `Some` while running.
    pub(crate) session_info: Option<SessionInfo>,
    /// What the running session sends; `Some` while running.
    pub(crate) session_source: Option<VoiceSource>,
    /// Bypass: send the original voice although a model is chosen. Never saved; off at launch.
    pub(crate) bypass: bool,
    /// Created once and reused by every session.
    shared: Arc<Shared>,
    /// Why audio stopped or could not start, shown on the Voice tab.
    pub(crate) banner: Option<String>,
    pub(crate) input_meter: MeterState,
    pub(crate) output_meter: MeterState,
    pub(crate) model: ModelSlot<Pipeline>,
    /// The library model whose generator is loading, to swap in when ready.
    pub(crate) pending: Option<PendingSwitch>,
    /// Pitch and gate, read by the streamer once per block.
    controls: Arc<Controls>,
    /// Inference timings written by the streamer.
    pub(crate) stats: Arc<StreamStats>,
    /// Why the voice processor failed, for the banner.
    processor_error: ErrorSlot,
    /// Set by a block, context or crossfade change; the stream restarts after this frame.
    pub(crate) restart_requested: bool,
    /// Set once the dead-audio-thread banner has been shown, so dismissing it sticks.
    audio_dead_shown: bool,
    /// Where the settings, models and logs live.
    pub(crate) dirs: AppDirs,
    /// The saved preferences that live outside `state`.
    pub(crate) prefs: Prefs,
    /// Writes the settings a moment after they change.
    save: SaveTracker,
    /// The imported voice models.
    pub(crate) library: Library,
    /// Inspects and copies imported files in the background.
    pub(crate) importer: Importer,
    /// Messages on the Models tab, oldest first.
    pub(crate) notices: Vec<Notice>,
    /// The PyTorch file handed to the Convert tab.
    pub(crate) convert_file: Option<PathBuf>,
    /// Inspects and converts PyTorch models in the background.
    pub(crate) converter: Converter,
    /// The Convert tab's open pickers.
    pub(crate) convert_ui: ConvertUi,
    /// The open Import… picker's answer.
    pub(crate) import_pick_rx: Option<Receiver<Option<PathBuf>>>,
    /// Renaming, delete confirmation and the icon picker on the Models tab.
    pub(crate) models_ui: ModelsUi,
    /// The Models tab's rename and default-pitch fields.
    pub(crate) models_widgets: ModelsWidgets,
    /// The Convert tab's name and pitch fields.
    pub(crate) convert_widgets: ConvertWidgets,
    /// The Voice tab's Model list and sliders.
    pub(crate) voice_widgets: VoiceWidgets,
    /// The Settings tab's device and provider lists, sliders and GPU field.
    pub(crate) settings_widgets: SettingsWidgets,
    /// The global Start/Stop hotkey.
    pub(crate) hotkeys: Hotkeys,
    /// Set… was pressed; the next key combination becomes the hotkey.
    pub(crate) recording_hotkey: bool,
    /// Why the hotkey could not be parsed, recorded or registered.
    pub(crate) hotkey_error: Option<String>,
    /// The About panel is open.
    pub(crate) show_about: bool,
    /// The Help window: open or not and on which topic.
    pub(crate) help: HelpState,
    /// The update check, offer, download and install.
    pub(crate) updates: UpdateState,
    /// Checks and downloads updates in the background.
    pub(crate) updater: Updater,
    /// When the window opened; the first automatic check waits a moment after it.
    started: Instant,
    /// When `main` started, for the start-up time in the log.
    launched: Instant,
    /// The first frame was drawn and its time logged.
    drawn: bool,
    /// When the last tick ran; meters decay by the time since.
    last_tick: Instant,
    /// The selection and provider the last tick saw; a change restarts or reloads.
    seen_selection: Selection,
    seen_provider: Provider,
    /// The single-instance guard; it hears a second launch.
    instance: Option<Primary>,
    /// The window's handle and the end-session watch.
    window: MainWindow,
    /// Keeps keyboard focus in the window, so F1 and a recorded hotkey reach the root when no
    /// control has it.
    pub(crate) focus: FocusHandle,
    /// Keeps the tick task's channel open while the app lives.
    _waker: Waker,
    /// The tick task.
    _ticker: Option<Task<()>>,
    /// The theme follows Windows' light/dark setting; quitting runs `shutdown`.
    _subscriptions: Vec<Subscription>,
    /// The tray icon and its menu; `None` when it could not be made, and after exit.
    tray: Option<Tray>,
    /// The window is hidden and only the tray icon shows.
    pub(crate) in_tray: bool,
    /// The app is exiting: the next close request is not turned into "hide".
    quitting: bool,
    /// `shutdown` has run.
    shut_down: bool,
}

/// What `main` hands the app: its folders, the loaded settings, any notes from loading them and
/// the single-instance guard (`None` when the check failed), and whether this is the first run.
pub struct Startup {
    pub dirs: AppDirs,
    pub config: Config,
    pub notes: Vec<String>,
    pub instance: Option<Primary>,
    pub first_run: bool,
    /// When `main` started.
    pub launched: Instant,
}

impl VcApp {
    /// Builds the app in its window, starts the tick task and shows the window, unless it
    /// starts in the tray.
    pub fn new(startup: Startup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first_run = startup.first_run;
        let shared = Arc::new(Shared::new());
        let audio = AudioControl::spawn(shared.clone());
        let state = AppState::from_config(audio.list().unwrap_or_default(), &startup.config);
        let (library, library_note) = Library::open(startup.dirs.models.clone());
        let notes: Vec<&str> = startup
            .notes
            .iter()
            .chain(&library_note)
            .chain(&state.notes)
            .map(String::as_str)
            .collect();
        let hwnd = window::hwnd_of(window);
        if let Some(hwnd) = hwnd {
            window::set_icon(hwnd);
        }
        let (waker, wake_rx) = window::waker();
        let main_window = MainWindow::new(hwnd, waker.clone());
        // The window is never hidden without a tray icon and a handle to bring it back.
        let tray = if main_window.can_hide() {
            Tray::new(waker.clone())
                .inspect_err(|e| tracing::error!("no tray icon: {e}"))
                .ok()
        } else {
            tracing::warn!("no window handle: closing the window exits the app");
            None
        };
        let mut hotkeys = Hotkeys::new(waker.clone());
        // A saved hotkey that fails is kept, so it is tried again next launch.
        let hotkey_error = startup.config.hotkey.as_deref().and_then(|s| {
            Combo::parse(s)
                .map_err(|e| e.to_string())
                .and_then(|c| hotkeys.set(Some(c)))
                .err()
        });
        let hotkey_note = hotkey_error.as_ref().map(|e| format!("Hotkey: {e}"));
        let notes: Vec<&str> = notes.into_iter().chain(hotkey_note.as_deref()).collect();
        let banner = (!notes.is_empty()).then(|| notes.join(" "));
        let mut instance = startup.instance;
        if let Some(primary) = &mut instance {
            let waker = waker.clone();
            if let Err(e) = primary.listen(move || waker.wake()) {
                tracing::warn!("cannot listen for a second launch: {e}");
            }
        }
        let update_waker = waker.clone();
        let updater = Updater::spawn(
            WorkerConfig {
                latest_url: LATEST_URL.into(),
                dir: startup.dirs.updates.clone(),
                current: Version::current(),
                running_exe: std::env::current_exe().ok(),
            },
            Box::new(move || update_waker.wake()),
        );
        theme::follow_system(window, cx);
        let voice_widgets = VoiceWidgets::new(window, cx);
        let models_widgets = ModelsWidgets::new(window, cx);
        let convert_widgets = ConvertWidgets::new(window, cx);
        let settings_widgets = SettingsWidgets::new(window, cx);
        let mut subscriptions = vec![
            cx.observe_window_appearance(window, |_, window, cx| {
                theme::follow_system(window, cx);
            }),
            cx.on_app_quit(|app, _| {
                app.shutdown();
                async {}
            }),
        ];
        subscriptions.extend(voice_widgets.subscribe(window, cx));
        subscriptions.extend(models_widgets.subscribe(window, cx));
        subscriptions.extend(convert_widgets.subscribe(window, cx));
        subscriptions.extend(settings_widgets.subscribe(window, cx));
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |app, cx| app.should_close(cx))
                .unwrap_or(true)
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let start_minimised = startup.config.start_minimised;
        let mut app = Self {
            tab: Tab::default(),
            seen_selection: state.selection.clone(),
            seen_provider: state.perf.provider(),
            state,
            audio,
            session_info: None,
            session_source: None,
            bypass: false,
            shared,
            banner,
            input_meter: MeterState::default(),
            output_meter: MeterState::default(),
            model: ModelSlot::default(),
            pending: None,
            controls: Arc::new(Controls::new()),
            stats: Arc::new(StreamStats::new()),
            processor_error: ErrorSlot::default(),
            restart_requested: false,
            audio_dead_shown: false,
            dirs: startup.dirs,
            prefs: Prefs::from_config(&startup.config),
            save: SaveTracker::new(startup.config),
            library,
            importer: Importer::new(Arc::new(|p| {
                vc_engine::inspect_model(p).map_err(|e| e.to_string())
            })),
            notices: Vec::new(),
            convert_file: None,
            converter: Converter::new(Arc::new(vc_convert::inspect), Arc::new(vc_convert::convert)),
            convert_ui: ConvertUi::default(),
            import_pick_rx: None,
            models_ui: ModelsUi::default(),
            models_widgets,
            convert_widgets,
            voice_widgets,
            settings_widgets,
            hotkeys,
            recording_hotkey: false,
            hotkey_error,
            show_about: false,
            help: HelpState::at_startup(first_run),
            updates: UpdateState::default(),
            updater,
            started: Instant::now(),
            launched: startup.launched,
            drawn: false,
            last_tick: Instant::now(),
            instance,
            window: main_window,
            focus,
            _waker: waker,
            _ticker: None,
            _subscriptions: subscriptions,
            tray,
            in_tray: false,
            quitting: false,
            shut_down: false,
        };
        // Load the last model; the app never starts streaming by itself.
        if let Some(id) = app.prefs.last_model.clone()
            && app.library.get(&id).is_some()
        {
            app.select_model(&id);
        }
        // A fresh install opens Help once; saving now makes the next start a normal one.
        if first_run {
            let cfg = app.state.to_config(&app.prefs);
            app.write_config(cfg);
        }
        app._ticker = Some(spawn_ticker(wake_rx, cx));
        if start_minimised && app.tray.is_some() {
            // The window was opened hidden and stays so; the tray icon brings it up.
            app.in_tray = true;
        } else if let Some(hwnd) = hwnd {
            let how = if start_minimised {
                Show::Minimised
            } else {
                Show::Normal
            };
            // Once the window is built, so it shows its first frame.
            cx.defer_in(window, move |_, _, _| window::show(hwnd, how));
        }
        app
    }

    /// Opens the Import… picker; its answer is polled in `tick`.
    pub(crate) fn pick_import(&mut self) {
        self.import_pick_rx = Some(files::pick_file(
            "Import a voice model",
            "Voice models",
            &["onnx", "pth", "zip"],
        ));
    }

    /// Imports, offers to convert or rejects a dropped or picked file.
    pub(crate) fn receive_file(&mut self, path: PathBuf) {
        match classify_drop(&path) {
            DropAction::Import(path) => self.importer.enqueue(path),
            DropAction::OfferConvert(path) => self.notices.push(Notice::OfferConvert(path)),
            DropAction::Reject(msg) => self.notices.push(Notice::Error(msg)),
        }
    }

    /// Takes files dropped on the window. A PyTorch file dropped on the Convert tab is converted;
    /// anything else opens the Models tab.
    pub(crate) fn handle_drops(&mut self, dropped: Vec<PathBuf>) {
        for path in dropped {
            match route_drop(self.tab == Tab::Convert, &path) {
                DropRoute::Convert(path) => self.convert_file = Some(path),
                DropRoute::Library(path) => {
                    self.tab = Tab::Models;
                    self.receive_file(path);
                }
            }
        }
    }

    /// Opens the file handed to the Convert tab and takes the converter's answers.
    fn poll_convert(&mut self) {
        if !self.converter.is_converting()
            && let Some(path) = self.convert_file.take()
        {
            self.converter.open(path);
        }
        self.converter.poll(&mut self.library);
    }

    /// Picks up the Import… picker's answer and the importer's results.
    fn poll_import(&mut self) {
        if let Some(rx) = &self.import_pick_rx {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.import_pick_rx = None;
                    self.receive_file(path);
                }
                Ok(None) | Err(TryRecvError::Disconnected) => self.import_pick_rx = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        for result in self.importer.poll(&mut self.library) {
            self.notices.push(match result {
                Ok(id) => {
                    let name = self.library.get(&id).map_or(id.as_str(), |e| &e.name);
                    Notice::Info(format!("Imported \"{name}\"."))
                }
                Err(msg) => Notice::Error(msg),
            });
        }
    }

    /// Writes the settings; a failure is logged and not retried until they change again.
    fn write_config(&mut self, cfg: Config) {
        let path = self.dirs.settings_file();
        if let Err(e) = cfg.save(&path) {
            tracing::warn!("cannot save {}: {e}", path.display());
        }
        self.save.mark_saved(cfg);
    }

    /// Makes the original voice the active choice. The loaded pipeline stays in the slot, so
    /// picking its model again is instant.
    pub(crate) fn select_original(&mut self) {
        self.prefs.last_model = None;
        self.bypass = false;
        self.pending = None;
    }

    /// Makes the library model `id` the active one: loads it, or loads its generator to swap in
    /// (also while running). The newest request wins.
    pub(crate) fn select_model(&mut self, id: &str) {
        let Some(entry) = self.library.get(id).cloned() else {
            return;
        };
        if !self.library.file_exists(&entry) {
            self.banner = Some(format!("The model file for \"{}\" is missing.", entry.name));
            return;
        }
        if self.model.info().is_some_and(|info| info.id == id) {
            // Already loaded, also after Original voice: nothing to load.
            self.pending = None;
            if self.prefs.last_model.as_deref() != Some(id) {
                self.activate(&entry);
            }
            return;
        }
        let (path, perf) = (self.library.model_path(&entry), self.state.perf);
        match plan_switch(self.model.info().is_some(), self.model.is_in_session()) {
            SwitchPlan::LoadAll => {
                self.pending = None;
                self.model = match model::spawn_load(
                    entry.id.clone(),
                    entry.name.clone(),
                    path,
                    Some(entry.sample_rate),
                    perf.provider(),
                    perf.stream,
                ) {
                    Ok(rx) => ModelSlot::loading(entry.name.clone(), rx),
                    Err(e) => ModelSlot::Failed(e.to_string()),
                };
                self.activate(&entry);
            }
            SwitchPlan::Swap | SwitchPlan::SwapWithRestart => {
                match model::spawn_generator_load(
                    entry.id.clone(),
                    entry.name.clone(),
                    path,
                    entry.sample_rate,
                    perf.provider(),
                    perf.stream,
                ) {
                    // Replacing the pending switch drops the older loader's receiver.
                    Ok(rx) => {
                        self.pending = Some(PendingSwitch {
                            id: entry.id.clone(),
                            name: entry.name.clone(),
                            rx,
                        });
                    }
                    Err(e) => {
                        self.banner = Some(format!("Could not switch to \"{}\": {e}", entry.name));
                    }
                }
            }
        }
    }

    /// Remembers `entry` as the last model and sets its pitch.
    fn activate(&mut self, entry: &ModelEntry) {
        self.prefs.last_model = Some(entry.id.clone());
        self.state.voice.pitch =
            pitch_for(&entry.id, &self.prefs.pitch_by_model, entry.default_pitch);
    }

    /// Swaps in a pending generator once it is loaded, with a quick stop and start when a session
    /// holds the model. A failed load keeps the old voice.
    fn poll_switch(&mut self) {
        let Some(pending) = &self.pending else {
            return;
        };
        let result = match pending.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err("the model loader stopped unexpectedly".to_string())
            }
            Ok(result) => result,
        };
        let Some(pending) = self.pending.take() else {
            return;
        };
        let (generator, info) = match result {
            Ok(loaded) => loaded,
            Err(msg) => {
                self.banner = Some(format!("Could not switch to \"{}\": {msg}", pending.name));
                return;
            }
        };
        let in_session = self.model.is_in_session();
        if in_session {
            self.stop();
        }
        if let Some((p, slot_info)) = self.model.ready_mut() {
            drop(p.swap_generator(generator));
            *slot_info = info;
            if let Some(entry) = self.library.get(&pending.id).cloned() {
                self.activate(&entry);
            }
        } else {
            self.banner = Some("Could not switch: the model was unloaded.".to_string());
        }
        if in_session {
            self.start();
        }
    }

    /// Saves the pitch slider's value for the active model.
    pub(crate) fn pitch_changed(&mut self) {
        if let Some(id) = &self.prefs.last_model {
            self.prefs
                .pitch_by_model
                .insert(id.clone(), self.state.voice.pitch);
        }
    }

    /// Picks up the loader's result.
    fn poll_model(&mut self) {
        if let Some(Err(msg)) = self.model.poll() {
            self.banner = Some(format!("Could not load the model: {msg}"));
        }
    }

    /// Re-enumerates the audio devices.
    pub(crate) fn refresh_devices(&mut self) {
        self.state
            .refresh_with(self.audio.list().unwrap_or_default());
    }

    pub(crate) fn is_running(&self) -> bool {
        self.session_info.is_some()
    }

    /// The running session converts the voice.
    pub(crate) fn is_converting(&self) -> bool {
        self.session_source == Some(VoiceSource::Model)
    }

    /// The chosen library model. `None` is the original voice, also when the saved model is gone.
    pub(crate) fn chosen_model(&self) -> Option<&ModelEntry> {
        let id = self.prefs.last_model.as_deref()?;
        self.library.get(id)
    }

    pub(crate) fn model_chosen(&self) -> bool {
        self.chosen_model().is_some()
    }

    /// What the user wants sent to the cable.
    fn wanted(&self) -> VoiceSource {
        wanted_source(self.model_chosen(), self.bypass)
    }

    /// Streams the wanted voice with the current selection. Does nothing when a model is wanted
    /// but not ready: the original voice is only sent when the user chose it.
    pub(crate) fn start(&mut self) {
        if let Some(source) = start_source(self.wanted(), self.model.is_ready()) {
            self.start_with(source);
        }
    }

    /// Starts a session that sends `source`; on failure, the banner says why.
    fn start_with(&mut self, source: VoiceSource) {
        self.banner = None;
        let processor: Box<dyn Processor> = match source {
            VoiceSource::Original => Box::new(Passthrough),
            VoiceSource::Model => {
                let Some(pipeline) = self.model.take() else {
                    return;
                };
                let streamer = Streamer::new(
                    pipeline,
                    self.state.perf.stream,
                    self.controls.clone(),
                    self.stats.clone(),
                );
                Box::new(EngineProcessor::new(streamer, self.processor_error.clone()))
            }
        };
        *self
            .processor_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        match self.audio.start(&self.state.selection, processor) {
            Ok(info) => {
                self.session_info = Some(info);
                self.session_source = Some(source);
            }
            Err((e, back)) => {
                self.recover(back);
                let text = format!("Could not start audio: {e}");
                self.banner = Some(match self.banner.take() {
                    Some(lost) => format!("{text}. {lost}"),
                    None => text,
                });
            }
        }
    }

    /// The hotkey stops a running session, or starts one when Start could be pressed.
    fn toggle_from_hotkey(&mut self) {
        if self.is_running() {
            self.stop();
        } else if let Some(hint) = self.start_blocked() {
            self.banner = Some(format!("Hotkey: cannot start. {hint}"));
        } else {
            self.start();
        }
    }

    /// Stops audio, takes the model back and clears the meters.
    pub(crate) fn stop(&mut self) {
        if self.session_info.take().is_some() {
            self.session_source = None;
            let back = self.audio.stop();
            self.recover(back);
        }
        self.input_meter.reset();
        self.output_meter.reset();
    }

    /// Returns the pipeline inside a stopped session's processor to the model slot. A session that
    /// sent the original voice has nothing to give back.
    fn recover(&mut self, p: Option<Box<dyn Processor>>) {
        if !self.model.is_in_session() {
            return;
        }
        let ep = p.and_then(|p| {
            (p as Box<dyn Any>)
                .downcast::<EngineProcessor<Pipeline>>()
                .ok()
        });
        match ep {
            Some(ep) => self.model.give_back(ep.into_inner()),
            None => {
                self.model.lost();
                self.banner = Some(MODEL_LOST.to_string());
            }
        }
    }

    /// Stops a session whose device was lost or failed, and says why in the banner.
    fn poll_status(&mut self) {
        if !self.is_running() {
            return;
        }
        let error = self
            .processor_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(text) = banner_text(
            self.shared.status(),
            &self.state.selection,
            error.as_deref(),
        ) {
            self.stop();
            self.banner = Some(match self.banner.take() {
                Some(lost) => format!("{text} {lost}"),
                None => text,
            });
            self.refresh_devices();
        }
    }

    /// Applies the Voice tab controls to the stream; they take effect on the next block.
    fn push_voice(&self) {
        let voice = self.state.voice;
        self.controls.set_pitch(voice.pitch as f32);
        self.controls.set_gate_db(voice.gate_db);
        self.shared.set_input_gain(db_to_gain(voice.input_db));
        self.shared.set_output_gain(db_to_gain(voice.output_db));
    }

    /// What the status bar shows; `None` unless running.
    fn status_snapshot(&self) -> Option<StatusSnapshot> {
        self.session_source?;
        let latency = Duration::from_micros(self.shared.latency_us.load(Relaxed));
        let underruns = self.shared.underruns.load(Relaxed);
        if !self.is_converting() {
            // The inference stats are left over from the last converted session.
            return Some(StatusSnapshot {
                latency,
                original: true,
                inference: Duration::ZERO,
                block: Duration::ZERO,
                ratio: 0.0,
                provider: String::new(),
                late_blocks: 0,
                underruns,
            });
        }
        Some(StatusSnapshot {
            latency,
            original: false,
            inference: self.stats.inference(),
            block: self.stats.block(),
            ratio: self.stats.ratio(),
            provider: self
                .model
                .info()
                .map(|info| provider_label(info.requested, info.active))
                .unwrap_or_default(),
            late_blocks: self.stats.late_blocks(),
            underruns,
        })
    }

    /// Asks the update thread for the latest release, unless a check or download is under way.
    /// The check time is saved either way, so a busy updater does not make the schedule spin.
    pub(crate) fn check_for_updates(&mut self, manual: bool) {
        self.prefs.updates.last_check = unix_now();
        if self.updates.can_check() {
            self.updates.checking(manual);
            self.updater.send(Command::Check { manual });
        }
    }

    /// Carries out what the update state asked for.
    pub(crate) fn run_update_action(&mut self, action: Option<Action>, cx: &mut Context<Self>) {
        match action {
            Some(Action::Send(command)) => self.updater.send(command),
            Some(Action::Install(path)) => self.install_update(&path, cx),
            None => {}
        }
    }

    /// Stops audio, saves the settings, starts the installer and closes the window.
    /// If the installer cannot start, the app stays open and the window says why.
    fn install_update(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.stop();
        self.write_config(self.state.to_config(&self.prefs));
        match install::spawn_installer(path, &self.dirs.logs.join("update-install.log")) {
            Ok(()) => {
                self.updates.phase = Phase::Installing;
                self.quit(cx);
            }
            Err(e) => {
                tracing::warn!("cannot start the installer {}: {e}", path.display());
                self.updates.error = Some(format!("Could not start the installer: {e}"));
                self.updates.window_open = true;
            }
        }
    }

    /// Takes the update thread's messages and starts an automatic check when one is due.
    fn poll_updates(&mut self, cx: &mut Context<Self>) {
        for msg in self.updater.poll() {
            let action = self
                .updates
                .apply(msg, &self.prefs.updates, Version::current());
            self.run_update_action(action, cx);
        }
        let prefs = &self.prefs.updates;
        if check_due(
            prefs.auto_check,
            prefs.last_check,
            unix_now(),
            self.started.elapsed(),
        ) {
            self.check_for_updates(false);
        }
    }

    /// Why Start cannot be pressed now, as on the Voice tab; `None` when it can.
    pub(crate) fn start_blocked(&self) -> Option<&'static str> {
        start_hint(
            self.audio.is_alive(),
            start_blocker(&self.state.devices, &self.state.selection),
            start_source(self.wanted(), self.model.is_ready()).is_some(),
        )
    }

    /// Brings the window back from the tray, or to the front.
    fn show_window(&mut self, cx: &mut Context<Self>) {
        self.in_tray = false;
        if let Some(hwnd) = self.window.hwnd() {
            window::show(hwnd, Show::Normal);
        }
        cx.notify();
    }

    /// Hides the window; the tray icon is the way back.
    fn hide_to_tray(&mut self) {
        self.in_tray = true;
        if let Some(hwnd) = self.window.hwnd() {
            window::hide(hwnd);
        }
    }

    /// Really exits: saves, stops audio and ends the app.
    fn quit(&mut self, cx: &mut Context<Self>) {
        self.quitting = true;
        self.shutdown();
        cx.quit();
    }

    /// Saves unsaved settings, stops audio and removes the tray icon. Runs once: Exit, the
    /// close button without a tray, the updater and Windows ending the session all come here.
    pub(crate) fn shutdown(&mut self) {
        if self.shut_down {
            return;
        }
        self.shut_down = true;
        let cfg = self.state.to_config(&self.prefs);
        if self.save.needs_save(&cfg) {
            self.write_config(cfg);
        }
        self.stop();
        self.audio.shutdown();
        self.tray = None;
    }

    /// The close button hides the window to the tray, or exits. `true` lets GPUI close it,
    /// which ends the app.
    pub(crate) fn should_close(&mut self, cx: &mut Context<Self>) -> bool {
        match close_action(self.quitting, self.in_tray, self.tray.is_some()) {
            CloseAction::Hide => {
                self.hide_to_tray();
                false
            }
            CloseAction::Exit => {
                self.quitting = true;
                self.shutdown();
                cx.notify();
                true
            }
        }
    }

    /// Start from the tray menu. If it is blocked or fails, the banner says why and the
    /// window opens on the Voice tab.
    fn start_from_tray(&mut self, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        match self.start_blocked() {
            Some(hint) => self.banner = Some(format!("Tray: cannot start. {hint}")),
            None => self.start(),
        }
        if !self.is_running() {
            self.tab = Tab::Voice;
            self.show_window(cx);
        }
    }

    /// Flips Bypass from the tray. Bypass only exists for a chosen model.
    fn toggle_bypass(&mut self) {
        if self.model_chosen() {
            self.bypass = !self.bypass;
        }
    }

    /// Carries out the tray's commands, a second launch's "show" and Windows ending the session.
    fn poll_tray(&mut self, cx: &mut Context<Self>) {
        let commands = self.tray.as_mut().map(Tray::poll).unwrap_or_default();
        for command in commands {
            match command {
                TrayCommand::Open => self.show_window(cx),
                TrayCommand::Start => self.start_from_tray(cx),
                TrayCommand::Stop => self.stop(),
                TrayCommand::Bypass => self.toggle_bypass(),
                TrayCommand::Exit => self.quit(cx),
            }
        }
        if self.instance.as_ref().is_some_and(Primary::take_show) {
            self.show_window(cx);
        }
        if self.window.take_end_session() {
            self.quit(cx);
        }
    }

    /// Shows the app's state on the tray icon.
    fn sync_tray(&mut self) {
        let sent = match self.session_source {
            Some(VoiceSource::Original) => Some("Original voice"),
            Some(VoiceSource::Model) => self.model.info().map(|info| info.name.as_str()),
            None => None,
        };
        let state = tray_state(
            self.is_running(),
            self.start_blocked().is_some(),
            sent,
            self.bypass,
            self.model_chosen(),
        );
        if let Some(tray) = &mut self.tray {
            tray.sync(state);
        }
    }

    /// Background work the window shows moving: loading, importing, converting, a picker, the
    /// updater, or settings waiting to be saved.
    pub(crate) fn is_busy(&self) -> bool {
        self.model.is_loading()
            || self.pending.is_some()
            || self.importer.is_busy()
            || self.import_pick_rx.is_some()
            || self.models_ui.icon_pick.is_some()
            || self.converter.is_busy()
            || self.convert_ui.is_waiting()
            || self.updates.busy()
            || self.save.is_pending()
    }

    fn shown(&self) -> Shown {
        Shown {
            tab: self.tab,
            banner: self.banner.clone(),
            notices: self.notices.len(),
            update_banner: self.updates.banner_text(),
            update_open: self.updates.window_open,
            model_label: self.model.label(),
            pending: self.pending.is_some(),
            help_open: self.help.open,
        }
    }

    /// How long the tick task waits before the next tick.
    fn next_tick(&self) -> Duration {
        tick_interval(!self.in_tray, self.is_running(), self.is_busy())
    }

    /// Polls everything that changes outside the window: audio, the model loaders, the importer
    /// and converter, the updater, the tray, the hotkey and the save timer. Redraws only while
    /// the window is visible and something moves, changed or woke the app.
    pub(crate) fn tick(&mut self, woken: bool, cx: &mut Context<Self>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(MAX_DT);
        self.last_tick = now;
        let before = self.shown();
        let busy_before = self.is_busy();

        if !self.audio_dead_shown && !self.audio.is_alive() {
            self.audio_dead_shown = true;
            self.banner = Some(AUDIO_DEAD.to_string());
        }
        self.poll_status();
        self.poll_model();
        self.poll_switch();
        self.poll_import();
        models::poll_icon_pick(self);
        convert::poll_picks(self);
        self.poll_convert();
        self.poll_updates(cx);
        self.poll_tray(cx);
        if self.shut_down {
            return;
        }
        self.shared
            .set_monitor_gain(db_to_gain(self.state.monitor_db));
        if self.hotkeys.take_pressed() {
            self.toggle_from_hotkey();
        }
        self.push_voice();
        if self.is_running() {
            self.input_meter
                .update(self.shared.input_meter.load().peak, dt);
            self.output_meter
                .update(self.shared.output_meter.load().peak, dt);
        }

        // Bypass only exists for a chosen model (it may just have been deleted).
        if !self.model_chosen() {
            self.bypass = false;
        }
        // A switch of the source (the model became ready, Bypass, Original voice), or a
        // device, block, context or crossfade change since the last tick, restarts the
        // stream. The model is kept. A volume change is not a selection change, so it doesn't
        // restart the session.
        if let Some(running) = self.session_source {
            let forced = self.state.selection != self.seen_selection || self.restart_requested;
            if let Some(source) =
                restart_source(running, self.wanted(), self.model.is_ready(), forced)
            {
                self.stop();
                self.start_with(source);
            }
        }
        self.restart_requested = false;
        self.seen_selection = self.state.selection.clone();
        // A new provider or GPU needs a fresh session. The slot is always emptied, so a pipeline on
        // the old provider is never reused; it is reloaded only for a chosen model.
        let provider = self.state.perf.provider();
        if provider != self.seen_provider && !self.is_running() {
            self.pending = None;
            self.model = ModelSlot::Empty;
            if let Some(id) = self.chosen_model().map(|entry| entry.id.clone()) {
                self.select_model(&id);
            }
        }
        self.seen_provider = provider;

        let cfg = self.state.to_config(&self.prefs);
        if self.save.poll(&cfg, Instant::now()) {
            self.write_config(cfg);
        }
        self.sync_tray();

        let changed = self.shown() != before;
        let busy = busy_before || self.is_busy();
        if needs_render(!self.in_tray, self.is_running(), busy, woken, changed) {
            cx.notify();
        }
    }

    /// The tab bar: one button per tab, and "? Help" at the right.
    fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = Tab::ALL.map(|t| {
            Button::new(format!("tab-{}", t.slug()))
                .label(t.label())
                .ghost()
                .selected(self.tab == t)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.tab = t;
                    cx.notify();
                }))
        });
        h_flex()
            .id("tab-bar")
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(tabs)
            .child(div().flex_1())
            .child(help::ui::tab_bar_button(self, cx))
    }

    /// The open tab's body.
    fn tab_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let body = div()
            .id(format!("{}-body", self.tab.slug()))
            .test_support()
            .p_3();
        match self.tab {
            Tab::Voice => {
                VoiceWidgets::sync(self, window, cx);
                body.child(voice::render(self, window, cx))
            }
            Tab::Models => {
                ModelsWidgets::sync(self, window, cx);
                body.child(models::render(self, cx))
            }
            Tab::Convert => {
                ConvertWidgets::sync(self, window, cx);
                body.child(convert::render(self, window, cx))
            }
            Tab::Settings => {
                SettingsWidgets::sync(self, window, cx);
                body.child(settings::render(self, window, cx))
            }
        }
    }
}

/// Runs `tick` on a timer, and at once when a [`Waker`] fires, until the app is gone.
fn spawn_ticker(mut wake_rx: WakeRx, cx: &mut Context<VcApp>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            let Ok(wait) = this.update(cx, |app, _| app.next_tick()) else {
                break;
            };
            let timer = cx.background_executor().timer(wait);
            let woken = match select(pin!(timer), pin!(wake_rx.next())).await {
                Either::Left(_) => false,
                Either::Right((true, _)) => true,
                Either::Right((false, _)) => break,
            };
            wake_rx.drain();
            if this.update(cx, |app, cx| app.tick(woken, cx)).is_err() {
                break;
            }
        }
    })
}

impl Render for VcApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.drawn {
            self.drawn = true;
            tracing::info!("window shown in {} ms", self.launched.elapsed().as_millis());
        }
        let body = self.tab_body(window, cx);
        let status = self.status_snapshot().map(|s| status_bar::render(&s, cx));
        let help_panel = self.help.open.then(|| help::ui::help_panel(self, cx));
        let update_panel = self
            .updates
            .window_open
            .then(|| update::ui::update_panel(self, cx));
        let about_panel = self.show_about.then(|| settings::about_panel(self, cx));
        v_flex()
            .id("app")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(theme::SANS)
            .on_drop(cx.listener(|app, paths: &ExternalPaths, _, cx| {
                app.handle_drops(paths.paths().to_vec());
                cx.notify();
            }))
            .on_key_down(cx.listener(|app, ev: &KeyDownEvent, _, cx| {
                if app.recording_hotkey {
                    let m = ev.keystroke.modifiers;
                    let mods = hotkey::modifiers(m.control, m.alt, m.shift);
                    settings::record(app, &ev.keystroke.key, mods);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|app, _: &ToggleHelp, _, cx| {
                if help::ui::f1_toggles(app.recording_hotkey) {
                    app.help.toggle(app.tab);
                    cx.notify();
                }
            }))
            .children(update::ui::banner(self, cx))
            .child(self.tab_bar(cx))
            .child(
                div()
                    .id("tab-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .children(status)
            .children(help_panel)
            .children(update_panel)
            .children(about_panel)
    }
}

/// Banner and Start hint when the audio-control thread has died.
pub(crate) const AUDIO_DEAD: &str = "The audio thread stopped unexpectedly. Restart VoiceChanger.";

/// Banner text when a stopped session did not hand the model back.
const MODEL_LOST: &str = "The model was unloaded; choose it again from the Model list.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::UpdatesConfig;
    use vc_audio::{DEFAULT_MONITOR_DB, DeviceInfo};

    #[test]
    fn slider_ranges() {
        assert_eq!(GAIN_DB_RANGE, -20.0..=20.0);
        assert_eq!(MONITOR_DB_RANGE, -40.0..=0.0);
        assert_eq!(GPU_RANGE, 0..=7);
    }

    #[test]
    fn window_title_has_version() {
        assert_eq!(
            window_title(),
            format!("VoiceChanger {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn tabs_in_order() {
        assert_eq!(
            Tab::ALL.map(Tab::label),
            ["Voice", "Models", "Convert", "Settings"]
        );
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn vc_app_state_defaults() {
        let list = DeviceList::from_names(
            names(&["USB Mic", "Microphone (Realtek)"]),
            names(&["Headphones", "CABLE Input (VB-Audio Virtual Cable)"]),
            Some("USB Mic".into()),
            Some("Headphones".into()),
        );
        let mut state = AppState::from_config(list.clone(), &Config::default());
        assert_eq!(state.devices, list);
        assert_eq!(state.selection, Selection::defaults(&list));
        assert_eq!(state.monitor_db, DEFAULT_MONITOR_DB);
        assert!(state.notes.is_empty());

        let unplugged = DeviceList::from_names(
            names(&["Microphone (Realtek)"]),
            names(&["Headphones", "CABLE Input (VB-Audio Virtual Cable)"]),
            Some("Microphone (Realtek)".into()),
            Some("Headphones".into()),
        );
        state.refresh_with(unplugged.clone());
        assert_eq!(state.devices, unplugged);
        assert_eq!(state.selection.input.name, "Microphone (Realtek)");
        assert_eq!(state.notes.len(), 1);
    }

    fn device(name: &str) -> DeviceRef {
        DeviceRef {
            id: format!("{{id}}.{name}"),
            name: name.into(),
        }
    }

    fn selection() -> Selection {
        Selection {
            input: device("USB Mic"),
            cable: device("CABLE Input (VB-Audio Virtual Cable)"),
            monitor: Some(device("Headphones")),
            monitor_enabled: true,
        }
    }

    #[test]
    fn banner_text_device_lost_input() {
        assert_eq!(
            banner_text(
                StreamStatus::DeviceLost {
                    which: Endpoint::Input
                },
                &selection(),
                None
            )
            .as_deref(),
            Some(
                "Audio stopped: the input device \"USB Mic\" was disconnected. \
                 Pick another device in Settings and press Start."
            )
        );
    }

    #[test]
    fn banner_text_failed_cable() {
        assert_eq!(
            banner_text(
                StreamStatus::Failed {
                    which: Endpoint::Cable
                },
                &selection(),
                None
            )
            .as_deref(),
            Some(
                "Audio stopped: the cable output device \"CABLE Input (VB-Audio Virtual Cable)\" \
                 reported an error. Press Start to try again."
            )
        );
    }

    #[test]
    fn banner_text_running_none() {
        assert_eq!(banner_text(StreamStatus::Running, &selection(), None), None);
    }

    #[test]
    fn banner_text_processor_failed() {
        assert_eq!(
            banner_text(
                StreamStatus::ProcessorFailed,
                &selection(),
                Some("inference failed: x\nmore")
            )
            .as_deref(),
            Some(
                "Voice conversion stopped: inference failed: x. Details are in the log. \
                 Press Start to try again."
            )
        );
    }

    #[test]
    fn perf_provider_mapping() {
        let mut perf = PerfSettings::default();
        assert_eq!(perf.provider, ProviderChoice::DirectMl);
        assert_eq!(perf.gpu, 0);
        assert_eq!(perf.stream, StreamSettings::default());
        assert_eq!(perf.provider(), Provider::DirectMl { device: 0 });
        perf.gpu = 2;
        assert_eq!(perf.provider(), Provider::DirectMl { device: 2 });
        perf.provider = ProviderChoice::Cuda;
        assert_eq!(perf.provider(), Provider::Cuda { device: 2 });
        perf.provider = ProviderChoice::Cpu;
        assert_eq!(perf.provider(), Provider::Cpu);
    }

    #[test]
    fn voice_defaults() {
        let voice = VoiceSettings::default();
        assert_eq!(voice.pitch, 0);
        assert_eq!(voice.input_db, 0.0);
        assert_eq!(voice.output_db, 0.0);
        assert_eq!(voice.gate_db, -50.0);
        let state = AppState::from_config(
            DeviceList::from_names(vec![], vec![], None, None),
            &Config::default(),
        );
        assert_eq!(state.voice, voice);
    }

    fn info(id: &str, name: &str) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            name: name.into(),
        }
    }

    fn saved(id: &str, name: &str) -> Option<SavedDevice> {
        Some(SavedDevice {
            id: id.into(),
            name: name.into(),
        })
    }

    /// One mic, a cable and headphones, each with its own endpoint ID.
    fn id_list() -> DeviceList {
        DeviceList::new(
            vec![
                info("{mic}", "USB Mic"),
                info("{rtk}", "Microphone (Realtek)"),
            ],
            vec![
                info("{hp}", "Headphones"),
                info("{cable}", "CABLE Input (VB-Audio Virtual Cable)"),
            ],
            Some(DeviceRef {
                id: "{rtk}".into(),
                name: "Microphone (Realtek)".into(),
            }),
            Some(DeviceRef {
                id: "{hp}".into(),
                name: "Headphones".into(),
            }),
        )
    }

    fn saved_config() -> Config {
        Config {
            devices: DevicesConfig {
                input: saved("{mic}", "USB Mic"),
                cable: saved("{cable}", "CABLE Input (VB-Audio Virtual Cable)"),
                monitor: saved("{hp}", "Headphones"),
                monitor_enabled: true,
                monitor_db: -7.5,
            },
            perf: PerfConfig {
                provider: ProviderChoice::Cpu,
                gpu: 1,
                block_ms: 300,
                context_ms: 400,
                crossfade_ms: 60,
            },
            voice: VoiceSettings {
                pitch: -4,
                input_db: 3.0,
                output_db: -2.0,
                gate_db: -42.0,
            },
            last_model: Some("ana".into()),
            pitch_by_model: [("ana".to_string(), -4)].into(),
            hotkey: Some("Ctrl+Alt+V".into()),
            start_minimised: true,
            updates: UpdatesConfig {
                auto_check: false,
                auto_download: true,
                last_check: 1_763_100_000,
                skipped_version: Some("1.0.1".into()),
            },
            ..Config::default()
        }
    }

    #[test]
    fn state_from_config_restores() {
        let mut config = saved_config();
        // Same endpoint, renamed since the last launch.
        config.devices.input = saved("{mic}", "Old Mic Name");
        let state = AppState::from_config(id_list(), &config);
        assert!(state.notes.is_empty(), "{:?}", state.notes);
        assert_eq!(
            state.selection,
            Selection {
                input: DeviceRef {
                    id: "{mic}".into(),
                    name: "USB Mic".into(),
                },
                cable: DeviceRef {
                    id: "{cable}".into(),
                    name: "CABLE Input (VB-Audio Virtual Cable)".into(),
                },
                monitor: Some(DeviceRef {
                    id: "{hp}".into(),
                    name: "Headphones".into(),
                }),
                monitor_enabled: true,
            }
        );
        assert_eq!(state.monitor_db, -7.5);
        assert_eq!(state.perf, config.perf.to_settings());
        assert_eq!(state.voice, config.voice);
        assert_eq!(state.devices, id_list());
    }

    #[test]
    fn state_from_config_missing_device_notes() {
        let mut config = saved_config();
        config.devices.input = saved("{gone}", "Unplugged Mic");
        let state = AppState::from_config(id_list(), &config);
        assert_eq!(
            state.notes,
            [
                "Input \"Unplugged Mic\" is no longer available; switched to \
                 \"Microphone (Realtek)\"."
            ]
        );
        assert_eq!(state.selection.input.id, "{rtk}");
        assert_eq!(state.selection.cable.id, "{cable}");
    }

    #[test]
    fn state_from_config_without_saved_devices_takes_defaults() {
        let state = AppState::from_config(id_list(), &Config::default());
        assert!(state.notes.is_empty(), "{:?}", state.notes);
        assert_eq!(state.selection, Selection::defaults(&id_list()));
    }

    #[test]
    fn to_config_round_trip() {
        let config = saved_config();
        let state = AppState::from_config(id_list(), &config);
        assert_eq!(state.to_config(&Prefs::from_config(&config)), config);
    }

    #[test]
    fn short_reason_truncates_and_defaults() {
        assert_eq!(short_reason(Some("  boom  \nsecond line")), "boom");
        assert_eq!(short_reason(None), "unknown error");
        assert_eq!(short_reason(Some("")), "unknown error");
        assert_eq!(short_reason(Some("   \nnext")), "unknown error");
        let long = "é".repeat(130);
        assert_eq!(short_reason(Some(&long)), format!("{}…", "é".repeat(120)));
        let exact = "a".repeat(120);
        assert_eq!(short_reason(Some(&exact)), exact);
    }

    #[test]
    fn tick_interval_rates() {
        let ms = |visible, running, busy| tick_interval(visible, running, busy).as_millis();
        // (visible, running, busy)
        assert_eq!(ms(true, true, true), 33);
        assert_eq!(ms(true, true, false), 33);
        assert_eq!(ms(true, false, true), 100);
        assert_eq!(ms(true, false, false), 500);
        // Hidden in the tray: the slow rate, also while running or busy.
        assert_eq!(ms(false, true, true), 500);
        assert_eq!(ms(false, true, false), 500);
        assert_eq!(ms(false, false, true), 500);
        assert_eq!(ms(false, false, false), 500);
    }

    #[test]
    fn needs_render_cases() {
        // (visible, running, busy, woken, changed)
        assert!(
            !needs_render(true, false, false, false, false),
            "nothing moved"
        );
        assert!(needs_render(true, true, false, false, false));
        assert!(needs_render(true, false, true, false, false));
        assert!(needs_render(true, false, false, true, false));
        assert!(needs_render(true, false, false, false, true));
        for (running, busy, woken, changed) in [
            (true, true, true, true),
            (true, false, false, false),
            (false, false, true, false),
            (false, false, false, true),
        ] {
            assert!(
                !needs_render(false, running, busy, woken, changed),
                "hidden: {running} {busy} {woken} {changed}"
            );
        }
    }

    mod window {
        use std::cell::Cell;
        use std::rc::Rc;

        use gpui_kit::{Entity, TestAppContext};

        use super::super::*;
        use crate::testutil::{click, shown, test_app};

        #[gpui_kit::test]
        fn drops_route_like_before(cx: &mut TestAppContext) {
            let (_tmp, _w, app) = test_app(cx);
            app.update(cx, |app, _| {
                app.tab = Tab::Convert;
                app.handle_drops(vec![PathBuf::from(r"C:\x\Ana.pth")]);
                assert_eq!(app.convert_file, Some(PathBuf::from(r"C:\x\Ana.pth")));
                assert_eq!(app.tab, Tab::Convert, "a PyTorch file stays on Convert");

                app.tab = Tab::Voice;
                assert!(!app.importer.is_busy());
                app.handle_drops(vec![PathBuf::from(r"C:\x\Bo.onnx")]);
                assert_eq!(app.tab, Tab::Models);
                assert!(app.importer.is_busy(), "the model is queued for import");
            });
        }

        #[gpui_kit::test]
        fn tab_bar_switches_tabs(cx: &mut TestAppContext) {
            let (_tmp, w, app) = test_app(cx);
            assert!(shown(cx, w, "voice-body"));
            assert!(!shown(cx, w, "models-body"));
            click(cx, w, "tab-models");
            assert!(shown(cx, w, "models-body"));
            assert!(!shown(cx, w, "voice-body"));
            assert_eq!(app.read_with(cx, |app, _| app.tab), Tab::Models);
            for t in Tab::ALL {
                click(cx, w, &format!("tab-{}", t.slug()));
                assert!(shown(cx, w, &format!("{}-body", t.slug())), "{t:?}");
            }
        }

        #[gpui_kit::test]
        fn help_button_toggles(cx: &mut TestAppContext) {
            let (_tmp, w, app) = test_app(cx);
            let open = |cx: &mut TestAppContext| app.read_with(cx, |app, _| app.help.open);
            assert!(!open(cx), "not a first run");
            click(cx, w, "help-button");
            assert!(open(cx));
            click(cx, w, "help-button");
            assert!(!open(cx));
        }

        /// Counts the app's notifies, which are its redraws.
        fn count_renders(
            cx: &mut TestAppContext,
            app: &Entity<VcApp>,
        ) -> (Rc<Cell<u32>>, Subscription) {
            let count = Rc::new(Cell::new(0));
            let seen = Rc::clone(&count);
            let sub = cx.update(|cx| cx.observe(app, move |_, _| seen.set(seen.get() + 1)));
            (count, sub)
        }

        #[gpui_kit::test]
        fn hidden_tick_does_not_render(cx: &mut TestAppContext) {
            let (_tmp, _w, app) = test_app(cx);
            cx.run_until_parked();
            let (renders, _sub) = count_renders(cx, &app);
            app.update(cx, |app, cx| {
                app.in_tray = true;
                // Something shown changes too: hidden, it is still not drawn.
                app.tab = Tab::Settings;
                app.tick(true, cx);
            });
            cx.run_until_parked();
            assert_eq!(renders.get(), 0);
        }

        #[gpui_kit::test]
        fn visible_woken_tick_renders(cx: &mut TestAppContext) {
            let (_tmp, _w, app) = test_app(cx);
            cx.run_until_parked();
            let (renders, _sub) = count_renders(cx, &app);
            app.update(cx, |app, cx| app.tick(true, cx));
            cx.run_until_parked();
            assert!(renders.get() > 0, "a wake redraws a visible window");
        }

        #[gpui_kit::test]
        fn close_without_tray_exits(cx: &mut TestAppContext) {
            let (_tmp, _w, app) = test_app(cx);
            app.update(cx, |app, cx| {
                assert!(app.tray.is_none(), "headless windows have no tray icon");
                assert!(app.should_close(cx), "the window closes");
                assert!(app.quitting && app.shut_down, "the app shut down");
                assert!(!app.in_tray);
                app.shutdown();
            });
        }
    }
}
