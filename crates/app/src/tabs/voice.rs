//! Voice tab: the Model list with the original voice, Start/Stop and Bypass, live voice controls,
//! level meters, status and the banner.
#![expect(dead_code, reason = "drawn again in step 9")]

use vc_audio::SessionInfo;

use crate::app::AUDIO_DEAD;

/// Shown under the sliders while the original voice is selected.
const CONVERTED_ONLY: &str = "Pitch and noise gate apply to converted voices only.";

/// The text beside the Model list: the model's state, or that nothing is converted.
pub fn model_state(model_chosen: bool, slot_label: String) -> String {
    if model_chosen {
        slot_label
    } else {
        "Original voice · no conversion".to_string()
    }
}

/// What was clicked in the Model list.
enum Pick {
    Original,
    Model(String),
}

/// Why Start is disabled, or `None` when it can be pressed: a dead audio thread first,
/// then the device `blocker`, then a chosen model that is not loaded.
pub fn start_hint(
    audio_alive: bool,
    blocker: Option<&'static str>,
    voice_ready: bool,
) -> Option<&'static str> {
    if !audio_alive {
        Some(AUDIO_DEAD)
    } else if blocker.is_some() {
        blocker
    } else if !voice_ready {
        Some("The model is not loaded")
    } else {
        None
    }
}

/// "Stopped", or the running session's voice and sample rates.
pub fn status_line(info: Option<SessionInfo>, original: bool) -> String {
    let Some(info) = info else {
        return "Stopped".to_string();
    };
    let monitor = info.monitor_rate.map_or_else(|| "off".to_string(), khz);
    let voice = if original { "original voice · " } else { "" };
    format!(
        "Running · {voice}input {} · cable {} · monitor {monitor}",
        khz(info.input_rate),
        khz(info.cable_rate)
    )
}

/// 48000 -> "48 kHz", 44100 -> "44.1 kHz".
pub(crate) fn khz(rate: u32) -> String {
    let text = format!("{:.1}", f64::from(rate) / 1000.0);
    format!("{} kHz", text.strip_suffix(".0").unwrap_or(&text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::ORIGINAL_VOICE;

    #[test]
    fn start_hint_order() {
        const BLOCKER: &str = "Pick a cable output";
        assert_eq!(start_hint(false, Some(BLOCKER), false), Some(AUDIO_DEAD));
        assert_eq!(start_hint(false, None, true), Some(AUDIO_DEAD));
        assert_eq!(start_hint(true, Some(BLOCKER), false), Some(BLOCKER));
        assert_eq!(start_hint(true, Some(BLOCKER), true), Some(BLOCKER));
        assert_eq!(
            start_hint(true, None, false),
            Some("The model is not loaded")
        );
        assert_eq!(start_hint(true, None, true), None);
    }

    #[test]
    fn start_hint_original_voice_needs_no_model() {
        use crate::source::{start_source, wanted_source};
        // (model_chosen, bypass), with a model that is not loaded.
        let ready = |chosen, bypass| start_source(wanted_source(chosen, bypass), false).is_some();
        assert_eq!(start_hint(true, None, ready(false, false)), None);
        assert_eq!(
            start_hint(true, None, ready(true, false)),
            Some("The model is not loaded")
        );
        // Bypass asks for the original voice, which needs no model.
        assert_eq!(start_hint(true, None, ready(true, true)), None);
    }

    #[test]
    fn model_state_original_and_model() {
        assert_eq!(ORIGINAL_VOICE, "Original voice (no model)");
        let slot = "Ana · 40 kHz · DirectML (GPU 0)".to_string();
        assert_eq!(
            model_state(false, slot.clone()),
            "Original voice · no conversion"
        );
        assert_eq!(model_state(true, slot.clone()), slot);
    }

    #[test]
    fn status_line_stopped() {
        assert_eq!(status_line(None, false), "Stopped");
    }

    #[test]
    fn status_line_running_monitor_off() {
        let info = SessionInfo {
            input_rate: 44100,
            cable_rate: 48000,
            monitor_rate: None,
        };
        assert_eq!(
            status_line(Some(info), false),
            "Running · input 44.1 kHz · cable 48 kHz · monitor off"
        );
    }

    #[test]
    fn status_line_running_monitor_on() {
        let info = SessionInfo {
            input_rate: 48000,
            cable_rate: 48000,
            monitor_rate: Some(96000),
        };
        assert_eq!(
            status_line(Some(info), false),
            "Running · input 48 kHz · cable 48 kHz · monitor 96 kHz"
        );
    }

    #[test]
    fn status_line_running_original() {
        let info = SessionInfo {
            input_rate: 48000,
            cable_rate: 48000,
            monitor_rate: None,
        };
        assert_eq!(
            status_line(Some(info), true),
            "Running · original voice · input 48 kHz · cable 48 kHz · monitor off"
        );
        assert_eq!(status_line(None, true), "Stopped");
    }
}
