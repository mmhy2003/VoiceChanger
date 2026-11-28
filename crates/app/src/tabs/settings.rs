//! Settings tab: audio devices, monitor, Refresh, warnings, Performance and General.
#![expect(dead_code, reason = "drawn again in step 12")]

use vc_audio::is_virtual_cable;

use crate::app::{ProviderChoice, VcApp};
use crate::hotkey::{RecordOutcome, record_key};
use crate::paths::AppDirs;

const VB_CABLE_URL: &str = "https://vb-audio.com/Cable/";

/// Applies a key press made while recording the hotkey.
fn record(app: &mut VcApp, name: &str, mods: global_hotkey::hotkey::Modifiers) {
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
}
