# VC-161 — Use GPUI instead of egui: implementation plan

## Goal
The VoiceChanger window is drawn with GPUI and GPUI Kit (`gpui-kit`, crates.io) in the approved cyberpunk card look, dark and light. egui, eframe, egui_extras and winit are removed. Every control, text, shortcut and behaviour of 1.3.0 is kept, and so are `settings.toml` and the installer.

## Architecture
`VcApp` stays the single owner of app state on the UI thread. It becomes a GPUI entity (`impl Render`), mounted with `gpui_kit::open_window`, which wraps it in GPUI Kit's `Root`. `update()` splits into:
- `tick(woken, cx)`: all the polling, run by a foreground task. It runs on a timer: 33 ms while visible and running, 100 ms while visible and busy, 500 ms otherwise. It also runs at once when the `Waker` channel fires. It notifies only while the window is visible.
- `render`: no side effects.

GPUI Kit controls are stateful (`SliderState`, `SelectState`, `InputState`). Each tab holds a `…Widgets` struct, created in `VcApp::new`. Subscriptions turn control events into the existing `Action`s and `apply` functions, and `sync` pushes app values back into the controls.

## Repo facts (checked at `4c08b7b`)
- `crates/app` is the binary `voicechanger` with no lib. Its tests are unit tests in its modules; `testutil.rs` is `#[cfg(test)]`.
- egui is used in `main.rs`, `app.rs`, `window.rs`, `hotkey.rs`, `widgets.rs`, `glyphs.rs`, `status_bar.rs`, `help/ui.rs`, `update/ui.rs` and `tabs/*.rs`. `tray.rs` only imports `Waker`.
- `deny.toml` has egui-only entries: the RUSTSEC-2026-0192 ignore (ttf-parser, which may also come in through GPUI's SVG stack), `BSL-1.0`, `OFL-1.1` and `Ubuntu-font-1.0`. `about.toml` mirrors the licence list.
- `installer/notices.ps1` replaces each `<!-- licence: NAME -->` marker in `assets/notices-extra.md` with a licence file from `$licences`.
- `build.rs` embeds `assets/icon.ico` as icon resource 1. `ICON_PNG` (main.rs) is still used by `tray.rs`.
- CI (`windows-latest`) runs fmt, clippy `-D warnings`, `cargo test --workspace` with `VC_REQUIRE_ASSETS=1`, deny, the release build and the installer test. No check needs a container, so there is no megoocolab.toml step.
- Commits look like `feat(app): VC-161 …` and end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. The PR targets `develop`. Nothing from `docs/` or `.megoocolab/` is committed. A commit touches only the files its step lists (plus `Cargo.lock` where noted).

## Conventions for every step
- Run the step's tests with `cargo test -p voicechanger <filter>`. Then run the gate: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --workspace`. Add `cargo deny check` when dependencies change.
- **Dead code between steps:** an item made unused until a later step N gets `#[expect(dead_code, reason = "drawn again in step N")]`, and step N removes it. Never use `#[allow]`.
- Element ids are kebab-case and stable; tests find controls by id.
- Tests never click Import…, Choose file…, Icon…, Choose…, Export .onnx…, Open folder, Open logs folder or the VB-CABLE link. These open native dialogs.
- GPUI Kit names (`IconName`, theme colour fields, events) are checked against the version pinned in step 1. When a name below differs, use the real one and keep the behaviour.

## File map
| File | Change | Responsibility |
|---|---|---|
| `crates/app/Cargo.toml`, `Cargo.lock` | modify | add `gpui-kit` (+dev `test-support`), `futures`, dev `skrifa`; remove `eframe`, `egui_extras`, dev `winit` |
| `deny.toml`, `about.toml` | modify | licences/advisories for the GPUI tree; drop egui-only entries |
| `assets/fonts/` | new | Geist Regular/SemiBold/Bold, Geist Mono Regular/SemiBold, `OFL.txt` |
| `assets/notices-extra.md`, `installer/notices.ps1` | modify | Geist notice and the `geist` licence marker |
| `src/theme.rs` | new | palettes, WCAG, fonts, apply and follow the Windows appearance, glow/shadow |
| `src/main.rs` | modify | GPUI start, window options, native error box |
| `src/app.rs` | modify | Render, tick, tick_interval, needs_render, tab bar, drops, close, quit, shutdown |
| `src/window.rs` | modify | hwnd_of, channel Waker, show/hide/set_icon via windows-sys, end-session subclass |
| `src/hotkey.rs` | modify | Combo on global_hotkey Modifiers + Code; record_key(name, mods) |
| `src/widgets.rs` | modify | MeterState (kept), meter, card, panel, columns, SliderField, number_field, symbol icons |
| `src/help/ui.rs` | modify | tip, card ?, ? Help, F1, Help panel |
| `src/update/ui.rs` | modify | banner, Update panel, Settings rows |
| `src/status_bar.rs` | modify | render in Geist Mono, amber warnings |
| `src/tabs/*.rs` | modify | `render` + `…Widgets` per tab |
| `src/glyphs.rs` | modify | guard against the bundled fonts |
| `src/testutil.rs` | modify | GPUI test helpers, `test_app` |
| `AGENTS.md`, `README.md`, `CHANGELOG.md` | modify | docs |

## Reference code
Written against the GPUI Kit docs, not compiled. Where the compiler disagrees, keep the names, signatures and tests, and fix the body.

### R1. Test helpers (testutil.rs)
```rust
pub fn open<V: Render + 'static>(cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static) -> (AnyWindowHandle, Entity<V>); // headless 760x600 under Root
pub fn click(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str);
pub fn hover(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str);  // then advance past the tooltip delay
pub fn press(cx: &mut TestAppContext, w: AnyWindowHandle, keys: &str); // "f1", "ctrl-f1"
pub fn shown(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str) -> bool;
pub fn test_app(cx: &mut TestAppContext) -> (TempDir, AnyWindowHandle, Entity<VcApp>); // step 5
```
Build them on `gpui_kit::test::TestWindowExt` when the pinned release has it, else on `VisualTestContext`. `test_app` uses `AppDirs::under(tmp, tmp)`, `Config` with `updates.auto_check = false`, `instance: None` and `first_run: false`.

### R2. Waker, window calls, tick (step 5)
```rust
#[derive(Clone)] pub struct Waker(futures::channel::mpsc::UnboundedSender<()>);
pub struct WakeRx(futures::channel::mpsc::UnboundedReceiver<()>);
pub fn waker() -> (Waker, WakeRx);
impl Waker { pub fn wake(&self) { let _ = self.0.unbounded_send(()); } }
impl WakeRx { pub async fn next(&mut self) -> bool; /* false once all Wakers dropped */ pub fn drain(&mut self); }
pub enum Show { Normal, Minimised }
pub fn show(hwnd: isize, how: Show); // SW_SHOW / SW_SHOWMINIMIZED; Normal: SW_RESTORE if IsIconic, SetForegroundWindow
pub fn hide(hwnd: isize);            // SW_HIDE
pub fn is_visible(hwnd: isize) -> bool;
pub fn set_icon(hwnd: isize);        // LoadImageW(GetModuleHandleW(null), resource 1) -> WM_SETICON big+small
impl MainWindow { pub fn new(hwnd: Option<isize>, waker: Waker) -> Self; pub fn hwnd(&self) -> Option<isize>;
    pub fn take_end_session(&self) -> bool; pub fn can_hide(&self) -> bool /* hwnd.is_some() */; }

pub fn tick_interval(visible: bool, running: bool, busy: bool) -> Duration {
    match (visible, running, busy) {
        (true, true, _) => Duration::from_millis(33),
        (true, false, true) => Duration::from_millis(100),
        _ => Duration::from_millis(500),
    }
}
pub fn needs_render(visible: bool, running: bool, busy: bool, woken: bool, changed: bool) -> bool {
    visible && (running || busy || woken || changed)
}
// ticker: cx.spawn(async move |this, cx| loop {
//   let wait = this.update(cx, |a, _| tick_interval(!a.in_tray, a.is_running(), a.is_busy()))?;
//   let woken = select! { timer(wait) => false, w = rx.next() => if w { true } else { break } };
//   rx.drain(); this.update(cx, |a, cx| a.tick(woken, cx))?; });
```
`is_busy()` = `model.is_loading() || pending.is_some() || importer.is_busy() || import_pick_rx.is_some() || models_ui.icon_pick.is_some() || converter.is_busy() || convert_ui.is_waiting() || updates.busy() || save.is_pending()`.

`tick` measures `dt` since the last tick (capped at 0.5 s) and runs today's `update` body without `draw` or `handle_close`. Around the polls it compares a `Shown { tab, banner, notices: usize, update_banner, update_open, model_label, pending: bool, help_open }` (PartialEq) snapshot taken before and after. It calls `cx.notify()` when `needs_render(!in_tray, running, busy_before || busy_after, woken, changed)`.

### R3. Hotkey (step 4)
```rust
const COMBO_MODS: Modifiers = Modifiers::CONTROL.union(Modifiers::ALT).union(Modifiers::SHIFT);
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct Combo { pub mods: Modifiers, pub code: Code }
const KEYS: &[(Code, &str)] = &[/* today's 58 entries, same order and names, without the egui column */];
pub fn modifiers(ctrl: bool, alt: bool, shift: bool) -> Modifiers;
impl Combo {
    pub fn from_name(mods: Modifiers, name: &str) -> Result<Self, ComboError>; // case-insensitive; unknown key first, then needs modifier; drops non-COMBO_MODS bits
    pub fn parse(s: &str) -> Result<Self, ComboError>;
    pub fn hotkey(&self) -> HotKey; // HotKey::new(Some(mods), code)
}
fn display_name(name: &str) -> String; // "tab" -> "Tab"
pub fn record_key(name: &str, mods: Modifiers) -> RecordOutcome; // "escape" (any case) -> Cancel
```
egui's `Key::name()` and GPUI's `Keystroke::key` both match the KEYS names case-insensitively. `Display` and the error texts are unchanged.

### R4. Theme (step 2)
```rust
pub struct Palette { pub bg: u32, pub surface: u32, pub surface_2: u32, pub line: u32, pub fg: u32, pub muted: u32,
  pub accent: u32 /* cyan: borders, ring, glow */, pub accent_text: u32 /* text + filled buttons */,
  pub success_text: u32, pub warning_text: u32, pub danger_text: u32, pub violet: u32, pub on_accent: u32,
  pub glow: bool, pub shadow: bool }
pub const DARK: Palette = Palette { bg: 0x17191f, surface: 0x1e2129, surface_2: 0x272b35, line: 0x353a47,
  fg: 0xe8eaf0, muted: 0x9aa2b4, accent: 0x22d3ee, accent_text: 0x22d3ee, success_text: 0x34d399,
  warning_text: 0xfbbf24, danger_text: 0xf472b6, violet: 0xa78bfa, on_accent: 0x17191f, glow: true, shadow: false };
pub const LIGHT: Palette = Palette { bg: 0xf5f3fb, surface: 0xffffff, surface_2: 0xece8f6, line: 0xd9d3ea,
  fg: 0x1c1a27, muted: 0x5b5670, accent: 0x06b6d4, accent_text: 0x155e75, success_text: 0x166534,
  warning_text: 0x92400e, danger_text: 0x9d174d, violet: 0x7c3aed, on_accent: 0xffffff, glow: false, shadow: true };
pub const FONTS: [&[u8]; 5]; pub const SANS: &str = "Geist"; pub const MONO: &str = "Geist Mono";
pub fn palette(mode: ThemeMode) -> &'static Palette;
pub fn contrast(a: u32, b: u32) -> f32;                     // WCAG 2.1
pub fn register_fonts(cx: &mut App) -> Result<(), String>;  // text_system().add_fonts
pub fn apply(mode: ThemeMode, cx: &mut App);                // Theme::change, then Theme::update with the palette
pub fn mode_for(a: WindowAppearance) -> ThemeMode;          // Dark/VibrantDark -> Dark
pub fn follow_system(window: &mut Window, cx: &mut App);
pub fn elevation(cx: &App) -> Vec<BoxShadow>;                // dark: cyan glow 35% blur 12; light: 0 1 3 #1c1a27 8%
```
Theme mapping: primary = accent_text, primary foreground = on_accent, danger = danger_text, ring = accent, border/input = line, background/foreground = bg/fg, card/popover = surface, secondary/muted/accent = surface_2, muted foreground = muted, success and warning from the palette, font families SANS and MONO. If a WCAG pair fails, darken the light ink or lighten the dark ink (same hue) until it passes.

### R5. Widgets (step 6)
```rust
pub const STACK_BELOW: f32 = 680.0; pub fn stacks(width: f32) -> bool { width < STACK_BELOW }
pub fn card(id: &'static str, title: &'static str, help: Option<Topic>, cx: &mut Context<VcApp>) -> Div; // "?" = card-<slug>-help
pub fn panel(id: &'static str, title: SharedString, on_close: impl Fn(&mut VcApp, &mut Context<VcApp>) + 'static, cx: &mut Context<VcApp>) -> Div; // ✕ = <id>-close
pub fn columns(window: &Window, l: impl IntoElement, r: impl IntoElement) -> Div;
pub struct SliderField { pub state: Entity<SliderState>, pub dragging: bool }
pub enum SliderEdit { Changed(f32), Released(f32) }
impl SliderField { pub fn new(range: RangeInclusive<f32>, step: f32, value: f32, cx: &mut App) -> Self;
  pub fn sync(&self, value: f32, window: &mut Window, cx: &mut App); // only when !dragging and differs
  pub fn edit(&mut self, e: &SliderEvent) -> SliderEdit; }
pub fn labelled_slider(id: &'static str, label: &'static str, f: &SliderField, value_text: String, enabled: bool) -> Div;
pub fn parse_number(text: &str, range: &RangeInclusive<i32>) -> Option<i32>; // trimmed int, clamped
pub fn step_number(value: i32, delta: i32, range: &RangeInclusive<i32>) -> i32;
pub fn number_field(id: impl Into<ElementId>, state: &Entity<InputState>, enabled: bool) -> impl IntoElement; // <id>-dec / <id>-inc
pub const SYMBOL_ICONS: [(char, IconName); 7]; // ⏶ ChevronUp ⏷ ChevronDown ■ Square ▶ Play ✖ Close ⚠ TriangleAlert ★ Star
pub fn split_symbol(text: &str) -> (Option<IconName>, &str);
pub fn meter_text(shown: f32) -> String;
pub fn meter(id: &'static str, label: &'static str, shown: f32, cx: &App) -> Stateful<Div>;
```

## Steps
1. Spike: add GPUI Kit and settle the four risks
2. Bundle Geist fonts and add the cyberpunk theme
3. Glyph guard checks the bundled Geist fonts
4. Hotkey combos stop using egui key types
5. Run the app on GPUI: shell, tick loop, Waker, tray and close
6. Shared GPUI widgets
7. In-app help on GPUI
8. Update banner and Update panel on GPUI
9. Voice tab on GPUI
10. Models tab on GPUI
11. Convert tab on GPUI
12. Settings tab on GPUI
13. Docs, final gate, size and start-up numbers

Each step's full detail (files, tests first, commands, commit) is in the `steps` list, and that text goes to its build agent.

## Final verification
```
cargo xtask fetch-models
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
$env:VC_REQUIRE_ASSETS = "1"; cargo test --workspace
cargo deny check
cargo build --release
rg -n "egui|eframe|winit" crates Cargo.toml deny.toml about.toml AGENTS.md README.md   # no hits
```
Then wait for CI to pass on the PR: the installer test with `--self-test`, and the headless GPUI tests on windows-latest.

## Requirement → step
- GPUI Kit; egui removed in the same PR: 1, 5
- Theme dark/light following Windows, WCAG AA: 2, 5
- Geist embedded, notices, glyph guard: 2, 3
- Symbols drawn as icons: 3, 6, 9, 10, 12
- 760×600 / 560×420, stacking below 680, tabs scroll: 5, 6
- tick/render split, rates, no render while hidden: 5
- Waker channel, ShowWindow, end-session: 5
- Close hook, drops, start in tray, error box: 5
- Help/About/Update panels, ✕ on Update = Later: 7, 8, 12
- Hotkey on global_hotkey types, saved format unchanged: 4, 12
- Slider release semantics, number_field, disabled tips: 6, 7, 10, 12
- Model icons with avatar fallback: 10
- Risks 1–4: 1, 13
- Docs: 13
