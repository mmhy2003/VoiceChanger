# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project uses `X.Y.Z` versions as described in [AGENTS.md](AGENTS.md).

## [Unreleased]

## [1.4.0] - 2026-11-28

### Changed
- The window is drawn with GPUI and GPUI Kit instead of egui: a card layout with a cyberpunk theme that follows the Windows light/dark setting, the Geist fonts, icons instead of text symbols, and Help, About and Update as panels inside the window. Every control, text, shortcut and setting is kept. The window now opens at 760×600 and needs a graphics card with DirectX 11.

## [1.3.0] - 2026-11-15

### Added
- In-app help: every control explains itself when you hover it, with its range and default. The Help window (**? Help** in the tab bar, **F1**, or the **?** next to a heading) has Getting started, a page for each part of the app and Troubleshooting. It opens by itself the first time VoiceChanger starts on a fresh install.

### Fixed
- Models tab: the reorder buttons show up and down triangles again instead of empty squares.
- The update banner's close button shows ✖ instead of an empty square.
- The resampler's error message writes `->` instead of an arrow that showed as an empty square.

## [1.2.0] - 2026-11-15

### Added
- Original voice and Bypass: the Voice tab's Model list now starts with **Original voice (no model)**, so Start works without a voice model and sends your microphone to the virtual cable unchanged. With a voice selected, **Bypass: send my original voice** (Voice tab and tray menu) flips a running voice to your original voice and back without unloading the model; the audio restarts with a short gap. The status line, the status bar and the tray tooltip say when the original voice is being sent.
- Setup offers to install VB-CABLE: when no virtual cable is found, a **Virtual audio cable** page offers to download VB-CABLE from vb-audio.com and install it (Windows asks for approval). Setup offers a restart only if the cable does not show up afterwards. VB-CABLE is not bundled; silent installs and in-app updates never install it.

### Changed
- Audio devices are named as in Windows, e.g. `Microphone (Realtek(R) Audio)`, in Settings and in messages, so two microphones can be told apart. Virtual Audio Cable lines are recognised as virtual cables again.

## [1.1.0] - 2026-11-14

### Added
- In-app updates: VoiceChanger checks GitHub Releases every 6 hours (Settings → General, on by default) and shows new versions with their release notes. **Update now** downloads the installer, checks it against `SHA256SUMS.txt` (and its signature once releases are signed), installs it silently and reopens the app; models and settings are kept. **Later**, **Skip this version** and optional background downloads.
- App logo and icon: the new logo is the icon of the app, its window and taskbar button, shortcuts, the installer and Apps & features, and heads the README. `cargo xtask gen-icon` regenerates the icon from `assets/logo/voicechanger.png`.
- System tray icon: closing the window now hides VoiceChanger to the system tray and the voice keeps running. Click the icon to open the window; right-click it for **Open VoiceChanger**, **Start**, **Stop** and **Exit**. The icon shows a green dot while running, and only Exit closes the app. Launching VoiceChanger again shows the running copy's window, and "Start minimised" is now "Start in the tray".

### Changed
- The installer accepts `/RELAUNCH` to start VoiceChanger after a silent install.
- Settings → Audio devices: the rows are now labelled Microphone, Virtual mic and Monitor.

## [1.0.0] - 2026-11-13

### Added
- Project setup: Rust workspace (`app`, `audio`, `engine`, `models`, `convert`), MIT licence, contributor guides, agent guides and CI on Windows.
- Audio skeleton: Voice / Models / Convert / Settings tabs, microphone, virtual cable and monitor selection, mic passthrough with live level meters, and a clean stop with a message when a device is unplugged.
- Inference engine: ONNX Runtime (DirectML, CUDA or CPU with automatic fallback) running ContentVec, RMVPE and RVC v2 WebUI ONNX exports, `cargo xtask fetch-models` for pinned base models, and the `vc-convert` CLI for offline WAV conversion.
- Real-time voice conversion: pick an RVC v2 ONNX model on the Voice tab, live pitch, input/output gain and noise gate, SOLA crossfaded blocks with Performance settings (provider, block, extra context, crossfade), a status bar with measured latency, inference time and provider, and `vc-convert --stream` for benchmarking.
- Model library and saved settings: import RVC v2 ONNX models by picker or drag-and-drop into `%APPDATA%\VoiceChanger\models`, rename, delete, reorder, default pitch and icons on the Models tab, switch models while running, `.pth` hand-off to the Convert tab, settings remembered in `%APPDATA%\VoiceChanger\config\settings.toml` (devices by endpoint ID, last model, pitch per model, all controls), a global Start/Stop hotkey, start minimised, daily rotating logs in `%LOCALAPPDATA%\VoiceChanger\logs` and an About box.
- Convert tab: turn PyTorch RVC v2 `.pth` models (or a `.zip` holding one) into ONNX inside the app, with no Python. A restricted reader that never runs file contents, embedded weight-free 32/40/48 kHz templates, a CPU check before the model is added, progress and Cancel, then Use now / Show in Models / Export .onnx….
- Windows installer (`Setup-VoiceChanger-X.Y.Z.exe`, per-user, no VC++ runtime needed, VB-CABLE check, keeps your models and settings on upgrade, `unins000.exe /VERYSILENT /PURGEDATA` also removes them) and automatic GitHub Releases with SHA-256 checksums. Every build installs, upgrades and uninstalls the installer on a clean CI runner (`voicechanger.exe --self-test` runs the bundled models) before it can be released.

### Changed
- The content encoder is now RVC's MIT HuBERT base model instead of the GPL-3.0 ContentVec export.
