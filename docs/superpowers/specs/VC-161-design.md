# VC-161: Use GPUI instead of egui

## Goal
VoiceChanger's window is drawn with GPUI and GPUI Kit instead of egui/eframe, with the look of mockup v2 (cards, cyberpunk theme, dark and light). Every control, text, shortcut and behaviour of 1.3.0 is kept; `settings.toml` and the installer do not change.

## Decisions
| Decision | Chosen | Rejected |
|---|---|---|
| Where controls come from | GPUI + GPUI Kit (`gpui-kit`, formerly gpui-component; Apache-2.0, crates.io) | Own widgets on raw GPUI (several times the work); another library |
| Look | Direction C: regrouped cards + team cyberpunk theme (mockup v2, approved) | A: same layout re-skinned; B: cards with the neutral theme |
| Theme choice | Follows the Windows light/dark setting, as today. No setting. | System/Dark/Light option in Settings |
| Fonts | Geist + Geist Mono embedded in the exe (OFL-1.1, already allowed) | Segoe UI + Consolas |
| Delivery | One task, one PR into `develop`, egui removed in the same PR | A logic-only refactor first, then the port |

Consequences of these choices that I decided:
- **Symbols become icons.** `⏶ ⏷ ■ ▶ ✖ ⚠` are drawn as GPUI Kit icons, not text, because Geist has no such glyphs. Labels stay ("Stop", "Start").
- **Window size.** Default 760 × 600 (was 720 × 520), minimum 560 × 420. Below 680 wide the two-column cards (Controls / Levels) stack in one column. Each tab scrolls vertically.
- **Help, About and Update** are in-window floating panels as in the mockup (not separate OS windows), so they keep working like today's egui windows. Help stays non-modal; About and Update close with ✕, and ✕ on Update still means "Later".
- The mockup uses Segoe UI as a stand-in; the app uses Geist. Uppercase tracking applies to buttons, tabs and card titles only.

## Architecture
Only `crates/app` changes. `vc-audio`, `vc-engine`, `vc-convert`, `vc-models`, the installer and CI workflows are untouched.

**State stays, drawing is replaced.** `VcApp` remains the single owner of app state on the UI thread (it holds the non-`Send` `AudioSession`). It becomes a GPUI entity that implements `Render`. Today's `update()` splits in two:
- `tick(&mut self, dt)`: everything `update` does that is not drawing (poll audio status, meters, model slot, importer, converter, updater, tray, hotkey, pickers, restart request). Driven by a GPUI timer task: about 30 Hz while the window is visible and audio runs, the current 0.5 s rate while hidden in the tray or idle. It calls `cx.notify()` only when something shown changed.
- `render()`: builds the tab bar, the current tab, the status bar and the open panels from state. No side effects.

**Modules** (same files, same responsibilities):
| File | Change |
|---|---|
| `main.rs` | GPUI `Application` start, window options (title, size, icon), theme and font registration. Logging, `--self-test` and the single-instance check stay first and unchanged. |
| `app.rs` | `Render` impl, `tick`, tab bar, file-drop handler, close handling. Pure logic and its tests stay. |
| `theme.rs` (new) | The cyberpunk palette for dark and light as a GPUI Kit theme; switches when Windows' appearance changes. Dark: graphite `#17191f`, cyan accent with glow, no shadows. Light: lavender surfaces, soft shadows, no glow, `cyan-ink`/`green-ink` for text and filled buttons (WCAG AA). Pink = destructive, amber = warning, green = meters/success. |
| `tabs/{voice,models,convert,settings}.rs` | Each `show(ui, app)` becomes `render(app, window, cx) -> impl IntoElement`. The `Action` enums and `apply` functions stay; click handlers produce the same actions. Pure helpers (`start_hint`, `status_line`, `khz`, `summary_lines`, `about_lines`, `needs_restart`, `pitch_edit`, `delete_blocked`, …) are not touched. |
| `widgets.rs` | `MeterState`/`level_to_fraction` stay; `meter` is redrawn. Adds the shared pieces the tabs repeat: `card(title, help_topic)`, `labelled_slider(label, value, range, suffix)`, `number_field` (replaces egui `DragValue` for Default pitch and GPU: a small numeric input with step buttons, clamped to the range). |
| `help/ui.rs` | `tip(element, Id)` wraps an element in a GPUI Kit tooltip (short text + range line, max 300 px), also on disabled controls. `heading` becomes the card title's `?`. Help panel with the eight topic chips. F1 is a GPUI key binding, inert with modifiers or while recording a hotkey. `help/mod.rs` and `content.rs` are unchanged. |
| `update/ui.rs` | Banner, panel and the Settings rows redrawn. All other `update/*` files unchanged. |
| `status_bar.rs` | `parts()` and the text functions stay; `show` redrawn in Geist Mono, warnings in amber. |
| `hotkey.rs` | `Combo` stops using `egui::Key`/`egui::Modifiers`: it stores `global_hotkey`'s `Code` and `Modifiers` directly, and recording maps a GPUI keystroke to them. The saved text format ("Ctrl+Alt+V") is unchanged, so existing settings load. |
| `window.rs` | `hwnd_of` stays (GPUI windows expose a raw window handle). `Waker` becomes a channel sender whose receiver is awaited by a GPUI foreground task, replacing the posted-paint trick that worked around eframe/winit. The end-session subclass (`SetWindowSubclass`) stays. Hide/show for the tray uses `ShowWindow`/`SetForegroundWindow` on the HWND through `windows-sys`, because GPUI has no cross-version "hide window" call. |
| `tray.rs`, `instance.rs`, `files.rs` (rfd dialogs), `config.rs`, `convert.rs`, `import.rs`, `model.rs`, `engine.rs`, `switch.rs`, `source.rs`, `paths.rs`, `self_test.rs` | Unchanged, except type names where they mention `Waker`. |
| `glyphs.rs` | The guard now checks that every character in UI strings has a glyph in the bundled Geist / Geist Mono files (read with a font parser, dev-dependency). |
| `assets/fonts/` | Geist and Geist Mono (regular, semibold, bold as needed) with their OFL licence text; added to `about.toml`/notices. |

**Screens** follow mockup v2:
- *Voice*: Voice card (model select + Start/Stop on one row, state line, Bypass, hints), Controls card (4 sliders), Levels card (2 meters, status line). The device banner sits above the Voice card.
- *Models*: Models card (Import…, Open folder, sample-rate prompt, notices), Library card (one row per model: reorder, avatar/icon, name or rename field, rate tag, Default pitch, Icon…, Rename, Delete, "file missing", inline delete confirmation).
- *Convert*: one card showing the five states (Empty, Inspecting/Ready, Converting, Done, Problem).
- *Settings*: Audio devices, Performance and General cards.
- Tab bar with "? Help" at the right, update banner above it, status bar below (only while running, as today).

## Data and interfaces
- `crates/app/Cargo.toml`: remove `eframe`, `egui_extras`, dev `winit`; add `gpui-kit` pinned to a minor line (it re-exports the matching GPUI). `image` stays only if still needed for the tray icon and icon import. `raw-window-handle`, `tray-icon`, `global-hotkey`, `rfd`, `windows-sys` stay.
- `deny.toml`: drop the egui-only entries that become unused (the `ttf-parser` advisory ignore and `Ubuntu-font-1.0`, if nothing else needs them); add what the GPUI tree needs, each with a reason comment and in the PR description. `allow-git` stays empty: GPUI must come from crates.io.
- `settings.toml` and `CONFIG_VERSION`: unchanged.
- `AGENTS.md` ("Rust + egui (eframe)" → GPUI), `README.md` (screenshots/wording, requirements) and `CHANGELOG.md` (`[Unreleased]` → `### Changed`) are updated.

## Error handling and edge cases
- **Hidden in the tray.** The timer task keeps ticking at the slow rate; hotkey, tray menu, second launch and updater wake the app through the `Waker` channel. No busy loop: nothing renders while hidden.
- **Close button**: GPUI's should-close hook runs the existing `close_action` logic (hide to tray or quit). Windows shutdown/log-off still goes through the end-session watch and saves settings.
- **File drops** (`.onnx`, `.pth`, `.zip`) use GPUI's external-paths drop on the root element and feed the existing `handle_drops` logic.
- **Slider semantics.** Performance sliders request a restart only when a drag ends or a non-drag change happens (`needs_restart`), and Default pitch saves on release (`pitch_edit`). If GPUI Kit's slider does not report drag end, `labelled_slider` tracks mouse-up itself.
- **Disabled controls keep their tips**; if GPUI Kit suppresses hover on disabled widgets, `tip` wraps them in an enabled container.
- **Model icons** load from disk through GPUI's image element; a missing or unreadable file falls back to the avatar letter.
- **GPU requirement.** GPUI on Windows renders with DirectX 11. If the window cannot be created, the app logs the error and shows a native message box instead of exiting silently.

## Risks to settle first (step 1 of the plan, before any porting)
I could not build in this stage, so these are checked by a small spike and the plan adapts to the result:
1. `cargo deny check` passes for the `gpui-kit` tree from crates.io on `x86_64-pc-windows-msvc` (licences, advisories, no git sources). If it cannot pass without git sources, stop and ask.
2. A hidden GPUI window on Windows still runs timers and foreground tasks, and `ShowWindow` hide/show works with its HWND.
3. GPUI's test support can open a headless window in CI on `windows-latest`.
4. Release exe size and cold start stay acceptable for the installer (report the numbers in the PR).

## Testing
Tests first, real behaviour, all automated in CI (no manual checklist).
- All existing pure-logic tests stay and must pass unchanged (about 590 in the workspace).
- egui-based tests are replaced one for one with GPUI test-context tests: every Help topic renders; `?` opens its topic; F1 toggles only without modifiers and not while recording; tips attach to enabled and disabled controls; hotkey key mapping (`Combo` parse/format round trip for every supported key, old saved strings still parse).
- New: each tab renders in each of its states without panic in dark and light (Voice stopped/running/original/no models; Models with rename, delete confirmation, missing file, notices; Convert's five states; Settings with and without a cable, recording a hotkey); clicking Start/Stop, a model row and a tab changes state through the same actions as before; `tick` with a hidden window performs no render; the `Waker` wakes a waiting task from another thread; `number_field` clamps to its range; theme colours meet WCAG AA for text on surfaces in both modes; the glyph guard against the bundled fonts.
- `window.rs`: the winit-specific test is removed with winit; hide/show and end-session tests run against a GPUI window.
- Quality gate unchanged: fmt, clippy `-D warnings`, `cargo test --workspace` with `VC_REQUIRE_ASSETS=1`, `cargo deny check`, release build, installer test (`--self-test`).

## Out of scope
- New features, new settings (including a theme picker), changed texts or changed defaults.
- Changes to audio, engine, convert, models crates, the updater logic, the tray menu, the installer or the release process.
- Cross-platform support (the app stays Windows only).
- Version bump and release (done in the release PR as usual).
- Animations beyond what GPUI Kit components do by default.