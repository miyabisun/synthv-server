//! Synthesizer V Studio 2 (`.svp`, schema version 204) JSON builder and modifier.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::protocol::{ProtocolError, ValidatedNoteInput, validate_bpm, validate_meter};

/// Default Miyamai Moca AI 2 database specification observed on Synthesizer V Studio 2.3.1.
pub const DEFAULT_VOICE_NAME: &str = "Miyamai Moca AI 2";
pub const DEFAULT_VOICE_LANGUAGE: &str = "japanese";
pub const DEFAULT_VOICE_BACKEND: &str = "SVR3";
pub const DEFAULT_VOICE_VERSION: &str = "201";

/// Render configuration embedded in `.svp` files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvpRenderConfig {
    pub destination: String,
    pub filename: String,
    pub num_channels: u8,
    pub aspiration_format: String,
    pub bit_depth: u16,
    pub sample_rate: u32,
    pub export_mix_down: bool,
}

impl SvpRenderConfig {
    /// Creates a standard 48 kHz / 24-bit mono mixdown render configuration.
    #[must_use]
    pub fn mono_48k_24bit(destination: impl Into<String>, filename: impl Into<String>) -> Self {
        Self {
            destination: destination.into(),
            filename: filename.into(),
            num_channels: 1,
            aspiration_format: "noAspiration".to_owned(),
            bit_depth: 24,
            sample_rate: 48_000,
            export_mix_down: true,
        }
    }

    /// Serializes to the `.svp` v204 `renderConfig` JSON object.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "destination": self.destination,
            "filename": self.filename,
            "numChannels": self.num_channels,
            "aspirationFormat": self.aspiration_format,
            "bitDepth": self.bit_depth,
            "sampleRate": self.sample_rate,
            "exportMixDown": self.export_mix_down,
            "exportPitch": false,
            "bypassPan": false,
            "bypassGain": false,
            "bypassEffects": false
        })
    }
}

/// Specification for generating a single-track `.svp` project.
#[derive(Debug, Clone)]
pub struct SvpTrackSpec {
    pub name: String,
    pub voice_name: String,
    pub language: String,
    pub notes: Vec<ValidatedNoteInput>,
}

fn build_track_json(idx: usize, track: &SvpTrackSpec) -> Value {
    let group_uuid = Uuid::new_v4().to_string();
    let ref_uuid = Uuid::new_v4().to_string();
    let notes_json: Vec<Value> = track
        .notes
        .iter()
        .map(|n| {
            let note_uuid = Uuid::new_v4().simple().to_string();
            json!({
                "uuid": &note_uuid[..16],
                "musicalType": n.musical_type.as_deref().unwrap_or("singing"),
                "lyrics": n.lyrics,
                "phonemes": n.phonemes.as_deref().unwrap_or(""),
                "accent": "",
                "onset": n.onset,
                "duration": n.duration,
                "pitch": n.pitch,
                "detune": n.detune.unwrap_or(0),
                "attributes": {
                    "muted": false,
                    "evenSyllableDuration": true
                },
                "takes": {
                    "activeTakeId": 0,
                    "takes": [{
                        "id": 0,
                        "seedDuration": 0,
                        "seedPitch": 0,
                        "seedTimbre": 0,
                        "liked": false
                    }]
                }
            })
        })
        .collect();

    json!({
        "name": track.name,
        "dispColor": "ff7db235",
        "dispOrder": idx,
        "renderEnabled": false,
        "mixer": {
            "gainDecibel": 0.0,
            "pan": 0.0,
            "mute": false,
            "solo": false,
            "display": true,
            "fxPresetName": ""
        },
        "mainGroup": {
            "name": "main",
            "uuid": group_uuid,
            "parameters": empty_parameters(),
            "vocalModes": {},
            "pitchControls": [],
            "notes": notes_json,
            "musicalScale": {"type": "Major", "root": "C"}
        },
        "mainRef": {
            "uuid": ref_uuid,
            "groupID": group_uuid,
            "blickAbsoluteBegin": 0,
            "blickAbsoluteEnd": -1,
            "blickOffset": 0,
            "pitchOffset": 0,
            "mute": false,
            "isInstrumental": false,
            "database": {
                "name": track.voice_name,
                "language": track.language,
                "languageOverride": "",
                "backendType": DEFAULT_VOICE_BACKEND,
                "version": DEFAULT_VOICE_VERSION
            },
            "dictionary": "",
            "voice": {
                "vocalModeInherited": true,
                "vocalModePreset": "",
                "vocalModeParams": {},
                "choirSeatingSeparation": 0.7
            }
        },
        "groups": []
    })
}

/// Builds a valid Synthesizer V Studio 2 (version 204) `.svp` JSON document.
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if tempo, meter, or tracks are invalid.
pub fn build_svp_project(
    bpm: f64,
    numerator: u32,
    denominator: u32,
    tracks: &[SvpTrackSpec],
    render_config: &SvpRenderConfig,
) -> Result<Value, ProtocolError> {
    let bpm = validate_bpm(bpm)?;
    let (numerator, denominator) = validate_meter(numerator, denominator)?;
    if tracks.is_empty() {
        return Err(ProtocolError::InvalidInput(
            "at least one track is required to build an .svp project".to_owned(),
        ));
    }

    let track_values: Vec<Value> = tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| build_track_json(idx, track))
        .collect();

    Ok(json!({
        "version": 204,
        "uuid": Uuid::new_v4().to_string(),
        "time": {
            "meter": [{"index": 0, "numerator": numerator, "denominator": denominator}],
            "tempo": [{"position": 0, "bpm": bpm}],
            "startTimeSeconds": 0.0
        },
        "library": [],
        "tracks": track_values,
        "renderConfig": render_config.to_json(),
        "projectMixer": {
            "gainDecibel": 0.0,
            "pan": 0.0,
            "mute": false,
            "solo": false,
            "display": true
        },
        "loopBegin": 0,
        "loopEnd": 0,
        "loopEnabled": false
    }))
}

/// Updates the `renderConfig` of an existing `.svp` JSON string.
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if the input is not a valid JSON object.
pub fn patch_svp_render_config(
    raw_svp: &str,
    render_config: &SvpRenderConfig,
) -> Result<String, ProtocolError> {
    let mut doc: Value = serde_json::from_str(raw_svp)
        .map_err(|e| ProtocolError::InvalidInput(format!("invalid .svp JSON: {e}")))?;
    let Some(obj) = doc.as_object_mut() else {
        return Err(ProtocolError::InvalidInput(
            ".svp root must be a JSON object".to_owned(),
        ));
    };
    obj.insert("renderConfig".to_owned(), render_config.to_json());
    serde_json::to_string_pretty(&doc)
        .map_err(|e| ProtocolError::InvalidInput(format!("failed to serialize .svp: {e}")))
}

fn empty_parameters() -> Value {
    json!({
        "pitchDelta": {"mode": "cubic", "points": []},
        "vibratoEnv": {"mode": "cubic", "points": []},
        "loudness": {"mode": "cubic", "points": []},
        "tension": {"mode": "cubic", "points": []},
        "breathiness": {"mode": "cubic", "points": []},
        "voicing": {"mode": "cubic", "points": []},
        "gender": {"mode": "cubic", "points": []},
        "toneShift": {"mode": "cubic", "points": []},
        "mouthOpening": {"mode": "cubic", "points": []}
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::BLICKS_PER_BEAT;

    #[test]
    fn builds_valid_v204_svp_with_miyamai_moca() {
        let rc = SvpRenderConfig::mono_48k_24bit("/tmp/out", "moca_test");
        let spec = SvpTrackSpec {
            name: "Lead Vocal".to_owned(),
            voice_name: DEFAULT_VOICE_NAME.to_owned(),
            language: DEFAULT_VOICE_LANGUAGE.to_owned(),
            notes: vec![ValidatedNoteInput {
                lyrics: "ら".to_owned(),
                phonemes: None,
                onset: 0,
                duration: BLICKS_PER_BEAT,
                pitch: 60,
                detune: None,
                pitch_auto_mode: None,
                musical_type: None,
            }],
        };
        let doc = build_svp_project(120.0, 4, 4, &[spec], &rc).unwrap();
        assert_eq!(doc["version"], 204, "schema version should be 204");
        assert_eq!(
            doc["tracks"][0]["mainRef"]["database"]["name"], DEFAULT_VOICE_NAME,
            "voice database should be Miyamai Moca AI 2"
        );
        assert_eq!(
            doc["tracks"][0]["mainGroup"]["notes"][0]["lyrics"], "ら",
            "note lyrics should be preserved"
        );
        assert_eq!(
            doc["renderConfig"]["destination"], "/tmp/out",
            "render destination should be set"
        );
    }

    #[test]
    fn patches_existing_svp_render_config() {
        let original = r#"{"version": 204, "tracks": [], "renderConfig": {"destination": ""}}"#;
        let rc = SvpRenderConfig::mono_48k_24bit("/tmp/exports", "song1");
        let patched = patch_svp_render_config(original, &rc).unwrap();
        let parsed: Value = serde_json::from_str(&patched).unwrap();
        assert_eq!(
            parsed["renderConfig"]["destination"], "/tmp/exports",
            "patched destination should match"
        );
        assert_eq!(
            parsed["renderConfig"]["filename"], "song1",
            "patched filename should match"
        );
    }
}
