//! Bridge IPC protocol types, unit conversions, and input validation.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// Synthesizer V Studio blicks per quarter note (`SV.QUARTER`).
pub const BLICKS_PER_BEAT: u64 = 705_600_000;

/// Built-in automation parameter specifications in Synthesizer V Studio 2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterSpec {
    pub name: &'static str,
    pub min: f64,
    pub max: f64,
    pub default_value: f64,
}

/// Known built-in parameter types from the official Dreamtonics Scripting API and v2 `.svp` schema.
pub const BUILTIN_PARAMETERS: &[ParameterSpec] = &[
    ParameterSpec {
        name: "pitchDelta",
        min: -1200.0,
        max: 1200.0,
        default_value: 0.0,
    },
    ParameterSpec {
        name: "vibratoEnv",
        min: 0.0,
        max: 2.0,
        default_value: 1.0,
    },
    ParameterSpec {
        name: "loudness",
        min: -48.0,
        max: 12.0,
        default_value: 0.0,
    },
    ParameterSpec {
        name: "tension",
        min: -1.0,
        max: 1.0,
        default_value: 0.0,
    },
    ParameterSpec {
        name: "breathiness",
        min: -1.0,
        max: 1.0,
        default_value: 0.0,
    },
    ParameterSpec {
        name: "voicing",
        min: 0.0,
        max: 1.0,
        default_value: 1.0,
    },
    ParameterSpec {
        name: "gender",
        min: -1.0,
        max: 1.0,
        default_value: 0.0,
    },
    ParameterSpec {
        name: "toneShift",
        min: -400.0,
        max: 400.0,
        default_value: 0.0,
    },
    ParameterSpec {
        name: "mouthOpening",
        min: 0.0,
        max: 1.0,
        default_value: 1.0,
    },
];

/// Request envelope sent from `synthv-server` to the Lua bridge.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BridgeRequest {
    pub id: String,
    pub action: String,
    pub params: Value,
}

/// Error payload returned by the Lua bridge.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BridgeErrorPayload {
    pub code: String,
    pub message: String,
}

/// Response envelope written by the Lua bridge.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BridgeResponse {
    pub id: String,
    pub ok: bool,
    #[serde(default)]
    pub data: Option<Value>,
    #[serde(default)]
    pub error: Option<BridgeErrorPayload>,
}

/// Heartbeat written periodically by the Lua bridge.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BridgeHeartbeat {
    pub status: String,
    pub timestamp: u64,
    #[serde(default)]
    pub editor_version: Option<String>,
    #[serde(default)]
    pub host_version_number: Option<u64>,
    #[serde(default)]
    pub os_type: Option<String>,
    #[serde(default)]
    pub bridge_version: Option<String>,
}

/// Structured error for validation and bridge communication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    InvalidInput(String),
    SynthVNotRunning,
    BridgeNotRunning(String),
    Timeout(String),
    BridgeError { code: String, message: String },
    Io(String),
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::SynthVNotRunning => {
                write!(f, "Synthesizer V Studio 2 Pro is not running on the host")
            }
            Self::BridgeNotRunning(detail) => write!(
                f,
                "SynthV Lua bridge is not running ({detail}); start Scripts > SynthV Server > Start Bridge in Synthesizer V Studio 2 Pro"
            ),
            Self::Timeout(detail) => write!(f, "timed out waiting for SynthV Lua bridge: {detail}"),
            Self::BridgeError { code, message } => {
                write!(f, "SynthV bridge error [{code}]: {message}")
            }
            Self::Io(msg) => write!(f, "bridge I/O error: {msg}"),
        }
    }
}

impl std::error::Error for ProtocolError {}

/// Validated note for insertion.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ValidatedNoteInput {
    pub lyrics: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phonemes: Option<String>,
    pub onset: u64,
    pub duration: u64,
    pub pitch: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detune: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch_auto_mode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub musical_type: Option<String>,
}

/// Validated partial note update.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ValidatedNoteUpdate {
    pub note_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lyrics: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phonemes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detune: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch_auto_mode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub musical_type: Option<String>,
}

/// Validated automation point.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutomationPoint {
    pub position: u64,
    pub value: f64,
}

/// Validates a 1-based track index.
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if `track_id == 0`.
pub fn validate_track_id(track_id: u32) -> Result<u32, ProtocolError> {
    if track_id == 0 {
        return Err(ProtocolError::InvalidInput(
            "track_id is 1-based and must be >= 1".to_owned(),
        ));
    }
    Ok(track_id)
}

/// Validates a 1-based group index (defaults to 1 = main group).
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if `group_index == Some(0)`.
pub fn validate_group_index(group_index: Option<u32>) -> Result<u32, ProtocolError> {
    match group_index {
        None => Ok(1),
        Some(0) => Err(ProtocolError::InvalidInput(
            "group_index is 1-based and must be >= 1".to_owned(),
        )),
        Some(idx) => Ok(idx),
    }
}

/// Converts beats (quarter notes) into Synthesizer V blicks.
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if `beats` is non-finite or negative.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
pub fn beats_to_blicks(beats: f64) -> Result<u64, ProtocolError> {
    if !beats.is_finite() || beats < 0.0 {
        return Err(ProtocolError::InvalidInput(
            "beats must be a finite non-negative number".to_owned(),
        ));
    }
    let blicks = (beats * (BLICKS_PER_BEAT as f64)).round();
    if blicks > (u64::MAX as f64) {
        return Err(ProtocolError::InvalidInput(
            "beats value overflows blicks range".to_owned(),
        ));
    }
    Ok(blicks as u64)
}

/// Resolves a time value given either as raw blicks or in beats.
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if both or neither are provided, or if beats is invalid.
pub fn resolve_blicks(
    blicks: Option<u64>,
    beats: Option<f64>,
    field_name: &str,
) -> Result<u64, ProtocolError> {
    match (blicks, beats) {
        (Some(b), None) => Ok(b),
        (None, Some(bt)) => beats_to_blicks(bt),
        (Some(_), Some(_)) => Err(ProtocolError::InvalidInput(format!(
            "specify either {field_name} (blicks) or {field_name}_beats, not both"
        ))),
        (None, None) => Err(ProtocolError::InvalidInput(format!(
            "either {field_name} (blicks) or {field_name}_beats is required"
        ))),
    }
}

/// Validates a MIDI pitch value (0..=127).
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if pitch exceeds 127.
pub fn validate_pitch(pitch: i64) -> Result<u8, ProtocolError> {
    u8::try_from(pitch)
        .ok()
        .filter(|&p| p <= 127)
        .ok_or_else(|| {
            ProtocolError::InvalidInput(format!("pitch must be in 0..=127, got {pitch}"))
        })
}

/// Validates a note duration (must be > 0).
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if duration is 0.
pub fn validate_duration(duration: u64) -> Result<u64, ProtocolError> {
    if duration == 0 {
        return Err(ProtocolError::InvalidInput(
            "duration must be greater than 0".to_owned(),
        ));
    }
    Ok(duration)
}

/// Validates BPM (finite and in 10.0..=999.0).
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if out of range.
pub fn validate_bpm(bpm: f64) -> Result<f64, ProtocolError> {
    if !bpm.is_finite() || !(10.0..=999.0).contains(&bpm) {
        return Err(ProtocolError::InvalidInput(format!(
            "bpm must be finite and within 10..=999, got {bpm}"
        )));
    }
    Ok(bpm)
}

/// Validates time signature numerator and denominator.
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if invalid.
pub fn validate_meter(numerator: u32, denominator: u32) -> Result<(u32, u32), ProtocolError> {
    if numerator == 0 || numerator > 64 {
        return Err(ProtocolError::InvalidInput(format!(
            "meter numerator must be in 1..=64, got {numerator}"
        )));
    }
    if !matches!(denominator, 1 | 2 | 4 | 8 | 16 | 32) {
        return Err(ProtocolError::InvalidInput(format!(
            "meter denominator must be a power of two (1, 2, 4, 8, 16, 32), got {denominator}"
        )));
    }
    Ok((numerator, denominator))
}

/// Looks up a built-in parameter spec or validates a `vocalMode_*` parameter name.
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if the parameter type is unrecognized.
pub fn lookup_parameter_spec(param_type: &str) -> Result<ParameterSpec, ProtocolError> {
    if let Some(spec) = BUILTIN_PARAMETERS.iter().find(|p| p.name == param_type) {
        return Ok(*spec);
    }
    if let Some(mode_name) = param_type.strip_prefix("vocalMode_")
        && !mode_name.is_empty()
        && mode_name.len() <= 64
    {
        return Ok(ParameterSpec {
            name: "vocalMode",
            min: 0.0,
            max: 150.0,
            default_value: 0.0,
        });
    }
    Err(ProtocolError::InvalidInput(format!(
        "unsupported parameter type '{param_type}'; expected one of pitchDelta, vibratoEnv, loudness, tension, breathiness, voicing, gender, toneShift, mouthOpening, or vocalMode_<Name>"
    )))
}

/// Validates a parameter value against the parameter's specification.
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if non-finite or out of range.
pub fn validate_parameter_value(param_type: &str, value: f64) -> Result<f64, ProtocolError> {
    let spec = lookup_parameter_spec(param_type)?;
    if !value.is_finite() || value < spec.min || value > spec.max {
        return Err(ProtocolError::InvalidInput(format!(
            "value {value} for '{param_type}' is out of range [{}, {}]",
            spec.min, spec.max
        )));
    }
    Ok(value)
}

/// Validates an export base filename (no path separators or traversal).
///
/// # Errors
/// Returns `ProtocolError::InvalidInput` if empty, contains traversal, or unsafe characters.
pub fn validate_export_name(name: &str) -> Result<String, ProtocolError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 120 {
        return Err(ProtocolError::InvalidInput(
            "export filename must be 1..=120 characters".to_owned(),
        ));
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
        || trimmed.starts_with('.')
    {
        return Err(ProtocolError::InvalidInput(format!(
            "export filename '{trimmed}' must not contain path separators or leading dots"
        )));
    }
    let stem = trimmed.strip_suffix(".wav").unwrap_or(trimmed);
    if stem.is_empty() {
        return Err(ProtocolError::InvalidInput(
            "export filename stem cannot be empty".to_owned(),
        ));
    }
    Ok(stem.to_owned())
}

/// Checks whether a heartbeat timestamp is fresh relative to `now_secs`.
#[must_use]
pub fn is_heartbeat_fresh(heartbeat: &BridgeHeartbeat, now_secs: u64, max_age_secs: u64) -> bool {
    heartbeat.status == "running" && now_secs.saturating_sub(heartbeat.timestamp) <= max_age_secs
}

/// Extracts `data` from a `BridgeResponse`, validating matching `expected_id`.
///
/// # Errors
/// Returns `ProtocolError::BridgeError` or `ProtocolError::Io` on mismatch or error response.
pub fn decode_bridge_response(
    response: BridgeResponse,
    expected_id: &str,
) -> Result<Value, ProtocolError> {
    if response.id != expected_id {
        return Err(ProtocolError::Io(format!(
            "response id mismatch: expected '{expected_id}', got '{}'",
            response.id
        )));
    }
    if response.ok {
        Ok(response.data.unwrap_or(Value::Null))
    } else {
        let err = response.error.unwrap_or(BridgeErrorPayload {
            code: "unknown".to_owned(),
            message: "bridge returned ok=false without error details".to_owned(),
        });
        Err(ProtocolError::BridgeError {
            code: err.code,
            message: err.message,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn beats_to_blicks_converts_accurately() {
        assert_eq!(
            beats_to_blicks(0.0).unwrap(),
            0,
            "0 beats should equal 0 blicks"
        );
        assert_eq!(
            beats_to_blicks(1.0).unwrap(),
            BLICKS_PER_BEAT,
            "1 beat should equal BLICKS_PER_BEAT"
        );
        assert_eq!(
            beats_to_blicks(0.5).unwrap(),
            BLICKS_PER_BEAT / 2,
            "half beat should equal half BLICKS_PER_BEAT"
        );
        assert!(
            beats_to_blicks(-1.0).is_err(),
            "negative beats must be rejected"
        );
        assert!(
            beats_to_blicks(f64::NAN).is_err(),
            "NaN beats must be rejected"
        );
    }

    #[test]
    fn resolve_blicks_enforces_exclusive_input() {
        assert_eq!(
            resolve_blicks(Some(0), None, "onset").unwrap(),
            0,
            "zero blicks must be accepted"
        );
        assert_eq!(
            resolve_blicks(None, Some(2.0), "onset").unwrap(),
            BLICKS_PER_BEAT * 2,
            "beats should convert to blicks"
        );
        assert!(
            resolve_blicks(Some(10), Some(1.0), "onset").is_err(),
            "specifying both blicks and beats must fail"
        );
        assert!(
            resolve_blicks(None, None, "onset").is_err(),
            "omitting both blicks and beats must fail"
        );
    }

    #[test]
    fn validates_track_pitch_duration_bpm_and_meter() {
        assert!(validate_track_id(0).is_err(), "track_id 0 must fail");
        assert_eq!(validate_track_id(1).unwrap(), 1, "track_id 1 must pass");
        assert!(validate_pitch(-1).is_err(), "negative pitch must fail");
        assert!(validate_pitch(128).is_err(), "pitch > 127 must fail");
        assert_eq!(validate_pitch(60).unwrap(), 60, "middle C must pass");
        assert!(validate_duration(0).is_err(), "zero duration must fail");
        assert!(validate_bpm(0.0).is_err(), "zero bpm must fail");
        assert!(validate_bpm(120.0).is_ok(), "120 bpm must pass");
        assert!(validate_meter(4, 4).is_ok(), "4/4 must pass");
        assert!(
            validate_meter(4, 3).is_err(),
            "non-power-of-two denom must fail"
        );
        assert!(validate_meter(0, 4).is_err(), "zero numerator must fail");
    }

    #[test]
    fn validates_parameters_and_vocal_modes() {
        assert!(
            validate_parameter_value("pitchDelta", 200.0).is_ok(),
            "valid pitchDelta should pass"
        );
        assert!(
            validate_parameter_value("pitchDelta", 1500.0).is_err(),
            "out-of-range pitchDelta should fail"
        );
        assert!(
            validate_parameter_value("tension", -0.5).is_ok(),
            "valid tension should pass"
        );
        assert!(
            validate_parameter_value("vocalMode_Soft", 100.0).is_ok(),
            "valid vocalMode should pass"
        );
        assert!(
            validate_parameter_value("vocalMode_Soft", 200.0).is_err(),
            "out-of-range vocalMode should fail"
        );
        assert!(
            validate_parameter_value("unknownParam", 0.0).is_err(),
            "unknown parameter should fail"
        );
    }

    #[test]
    fn validates_export_names_against_traversal() {
        assert_eq!(
            validate_export_name("moca_take1.wav").unwrap(),
            "moca_take1",
            ".wav suffix should be stripped to stem"
        );
        assert_eq!(
            validate_export_name("宮舞モカ_テスト").unwrap(),
            "宮舞モカ_テスト",
            "UTF-8 Japanese filename should be allowed"
        );
        assert!(
            validate_export_name("../escape").is_err(),
            "parent traversal must be rejected"
        );
        assert!(
            validate_export_name("dir/file").is_err(),
            "slash in filename must be rejected"
        );
        assert!(
            validate_export_name(".hidden").is_err(),
            "leading dot must be rejected"
        );
        assert!(
            validate_export_name("").is_err(),
            "empty filename must be rejected"
        );
    }

    #[test]
    fn heartbeat_freshness_checks_status_and_age() {
        let hb = BridgeHeartbeat {
            status: "running".to_owned(),
            timestamp: 1000,
            editor_version: Some("2.3.1".to_owned()),
            host_version_number: Some(131_841),
            os_type: Some("macOS".to_owned()),
            bridge_version: Some("0.1.0".to_owned()),
        };
        assert!(
            is_heartbeat_fresh(&hb, 1003, 5),
            "recent running heartbeat should be fresh"
        );
        assert!(
            !is_heartbeat_fresh(&hb, 1010, 5),
            "stale heartbeat should not be fresh"
        );
        let stopped = BridgeHeartbeat {
            status: "stopped".to_owned(),
            ..hb
        };
        assert!(
            !is_heartbeat_fresh(&stopped, 1000, 5),
            "stopped heartbeat must not be fresh"
        );
    }

    #[test]
    fn decode_bridge_response_validates_id_and_errors() {
        let ok_resp = BridgeResponse {
            id: "req-1".to_owned(),
            ok: true,
            data: Some(json!({"tracks": 1})),
            error: None,
        };
        assert_eq!(
            decode_bridge_response(ok_resp, "req-1").unwrap(),
            json!({"tracks": 1}),
            "matching ok response should return data"
        );

        let mismatch = BridgeResponse {
            id: "req-2".to_owned(),
            ok: true,
            data: None,
            error: None,
        };
        assert!(
            decode_bridge_response(mismatch, "req-1").is_err(),
            "mismatched response id must fail"
        );

        let err_resp = BridgeResponse {
            id: "req-1".to_owned(),
            ok: false,
            data: None,
            error: Some(BridgeErrorPayload {
                code: "invalid_track".to_owned(),
                message: "track not found".to_owned(),
            }),
        };
        assert_eq!(
            decode_bridge_response(err_resp, "req-1").unwrap_err(),
            ProtocolError::BridgeError {
                code: "invalid_track".to_owned(),
                message: "track not found".to_owned(),
            },
            "bridge error should propagate code and message"
        );
    }
}
