//! MCP tools over streamable HTTP at `/mcp` for Synthesizer V Studio 2 Pro.

use std::sync::Arc;

use axum::Router;
use rmcp::{
    ErrorData, ServerHandler,
    handler::server::{router::tool::ToolRouter, tool::ToolCallContext, wrapper::Parameters},
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock as Content,
        Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
    },
    schemars,
    service::{RequestContext, RoleServer},
    tool, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    bridge::Bridge,
    export::{ExportRequest, Exporter},
    protocol::{
        AutomationPoint, BLICKS_PER_BEAT, ProtocolError, ValidatedNoteInput, ValidatedNoteUpdate,
        lookup_parameter_spec, resolve_blicks, validate_bpm, validate_duration,
        validate_export_name, validate_group_index, validate_meter, validate_parameter_value,
        validate_pitch, validate_track_id,
    },
    svp::{
        DEFAULT_VOICE_LANGUAGE, DEFAULT_VOICE_NAME, SvpRenderConfig, SvpTrackSpec,
        build_svp_project,
    },
};

const INSTRUCTIONS: &str = "Synthesizer V Studio 2 Pro MCP bridge on Mac Studio (default voice: \
Miyamai Moca AI 2). Track, group, and note IDs are 1-based. Positions and durations can be given \
either in raw blicks (`SV.QUARTER` = 705600000 per beat) or in quarter-note beats (`*_beats`). \
Call `synthv_status` first to verify Synthesizer V Studio 2 Pro and its Lua bridge are running.";

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyArgs {}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTempoArgs {
    /// Position in blicks (mutually exclusive with `position_beats`).
    pub position: Option<u64>,
    /// Position in quarter-note beats (mutually exclusive with `position`).
    pub position_beats: Option<f64>,
    /// Tempo in BPM (10..=999).
    pub bpm: f64,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveTempoArgs {
    /// Position in blicks (mutually exclusive with `position_beats`).
    pub position: Option<u64>,
    /// Position in quarter-note beats (mutually exclusive with `position`).
    pub position_beats: Option<f64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetMeterArgs {
    /// 0-based measure index.
    pub measure: u32,
    /// Beats per measure (1..=64).
    pub numerator: u32,
    /// Note value per beat (1, 2, 4, 8, 16, or 32).
    pub denominator: u32,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveMeterArgs {
    /// 0-based measure index.
    pub measure: u32,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddTrackArgs {
    /// Display name for the new track.
    pub name: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackIdArgs {
    /// 1-based track ID.
    pub track_id: u32,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateTrackArgs {
    /// 1-based track ID.
    pub track_id: u32,
    /// New track name.
    pub name: Option<String>,
    /// Mixer gain in decibels.
    pub gain_db: Option<f64>,
    /// Mixer pan (-1.0 left to 1.0 right).
    pub pan: Option<f64>,
    /// Mute state.
    pub muted: Option<bool>,
    /// Solo state.
    pub solo: Option<bool>,
    /// Optional voice attributes passed to `NoteGroupReference:setVoice`.
    pub voice: Option<Value>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetNotesArgs {
    /// 1-based track ID.
    pub track_id: u32,
    /// 1-based group reference index (defaults to 1 = main group).
    pub group_index: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteInputArg {
    /// Lyrics text (e.g. Japanese hiragana/romaji or English word).
    pub lyrics: String,
    /// Optional phoneme override string.
    pub phonemes: Option<String>,
    /// Note onset in blicks (mutually exclusive with `onset_beats`).
    pub onset: Option<u64>,
    /// Note onset in quarter-note beats (mutually exclusive with `onset`).
    pub onset_beats: Option<f64>,
    /// Note duration in blicks (mutually exclusive with `duration_beats`).
    pub duration: Option<u64>,
    /// Note duration in quarter-note beats (mutually exclusive with `duration`).
    pub duration_beats: Option<f64>,
    /// MIDI note number (0..=127, middle C = 60).
    pub pitch: i64,
    /// Optional fine pitch detune in cents.
    pub detune: Option<i32>,
    /// Optional auto-pitch mode toggle.
    pub pitch_auto_mode: Option<bool>,
    /// Optional musical type (`singing` or `rap`).
    pub musical_type: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddNotesArgs {
    /// 1-based track ID.
    pub track_id: u32,
    /// 1-based group reference index (defaults to 1 = main group).
    pub group_index: Option<u32>,
    /// Notes to append to the group.
    pub notes: Vec<NoteInputArg>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteUpdateArg {
    /// 1-based note index within the group.
    pub note_id: u32,
    pub lyrics: Option<String>,
    pub phonemes: Option<String>,
    pub onset: Option<u64>,
    pub onset_beats: Option<f64>,
    pub duration: Option<u64>,
    pub duration_beats: Option<f64>,
    pub pitch: Option<i64>,
    pub detune: Option<i32>,
    pub pitch_auto_mode: Option<bool>,
    pub musical_type: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateNotesArgs {
    /// 1-based track ID.
    pub track_id: u32,
    /// 1-based group reference index (defaults to 1 = main group).
    pub group_index: Option<u32>,
    /// Partial updates for existing notes.
    pub notes: Vec<NoteUpdateArg>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveNotesArgs {
    /// 1-based track ID.
    pub track_id: u32,
    /// 1-based group reference index (defaults to 1 = main group).
    pub group_index: Option<u32>,
    /// 1-based note IDs to delete. Omit when `clear_all` is true.
    pub note_ids: Option<Vec<u32>>,
    /// Remove all notes in the group when true.
    pub clear_all: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetParameterArgs {
    /// 1-based track ID.
    pub track_id: u32,
    /// 1-based group reference index (defaults to 1 = main group).
    pub group_index: Option<u32>,
    /// Parameter type (e.g. `pitchDelta`, `loudness`, `tension`, `breathiness`, `voicing`, `gender`, `vibratoEnv`, `toneShift`, `mouthOpening`, `vocalMode_<Name>`).
    pub parameter: String,
    /// Optional range start in blicks.
    pub begin: Option<u64>,
    /// Optional range end in blicks.
    pub end: Option<u64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParameterPointArg {
    pub position: Option<u64>,
    pub position_beats: Option<f64>,
    pub value: f64,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetParameterPointsArgs {
    /// 1-based track ID.
    pub track_id: u32,
    /// 1-based group reference index (defaults to 1 = main group).
    pub group_index: Option<u32>,
    /// Parameter type name.
    pub parameter: String,
    /// Control points to write.
    pub points: Vec<ParameterPointArg>,
    /// Clear all existing points before inserting when true.
    pub replace_all: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveParameterPointsArgs {
    /// 1-based track ID.
    pub track_id: u32,
    /// 1-based group reference index (defaults to 1 = main group).
    pub group_index: Option<u32>,
    /// Parameter type name.
    pub parameter: String,
    /// Exact point position in blicks to remove.
    pub position: Option<u64>,
    /// Exact point position in beats to remove.
    pub position_beats: Option<f64>,
    /// Range start in blicks (must be paired with `end`).
    pub begin: Option<u64>,
    /// Range end in blicks (must be paired with `begin`).
    pub end: Option<u64>,
    /// Remove all points when true.
    pub remove_all: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GenerateSvpArgs {
    /// Base filename (without `.svp` or path separators).
    pub filename: String,
    /// Tempo in BPM (default 120.0).
    pub bpm: Option<f64>,
    /// Meter numerator (default 4).
    pub numerator: Option<u32>,
    /// Meter denominator (default 4).
    pub denominator: Option<u32>,
    /// Track name (default `Lead Vocal`).
    pub track_name: Option<String>,
    /// Voice database name (default `Miyamai Moca AI 2`).
    pub voice_name: Option<String>,
    /// Voice language (default `japanese`).
    pub language: Option<String>,
    /// Notes to include in the track.
    pub notes: Vec<NoteInputArg>,
    /// Open the generated `.svp` file in Synthesizer V Studio 2 Pro immediately when true.
    pub open_in_synthv: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportWavArgs {
    /// Base output filename (`.wav` optional, no path separators).
    pub filename: String,
    /// Maximum seconds to wait for WAV rendering to finish (default 120, range 5..=600).
    pub timeout_secs: Option<u64>,
}

#[derive(Clone)]
struct Tools {
    bridge: Arc<dyn Bridge>,
    exporter: Arc<dyn Exporter>,
    tool_router: ToolRouter<Self>,
}

fn json_ok(value: &Value) -> CallToolResult {
    CallToolResult::success(vec![Content::text(
        serde_json::to_string_pretty(value).unwrap_or_default(),
    )])
}

fn tool_error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![Content::text(message.into())])
}

fn map_bridge_result(res: Result<Value, ProtocolError>) -> CallToolResult {
    match res {
        Ok(data) => json_ok(&data),
        Err(err) => tool_error(err.to_string()),
    }
}

fn validate_note_inputs(notes: &[NoteInputArg]) -> Result<Vec<ValidatedNoteInput>, ProtocolError> {
    if notes.is_empty() {
        return Err(ProtocolError::InvalidInput(
            "notes array must not be empty".to_owned(),
        ));
    }
    let mut out = Vec::with_capacity(notes.len());
    for (idx, n) in notes.iter().enumerate() {
        let onset = resolve_blicks(n.onset, n.onset_beats, &format!("notes[{idx}].onset"))?;
        let duration = validate_duration(resolve_blicks(
            n.duration,
            n.duration_beats,
            &format!("notes[{idx}].duration"),
        )?)?;
        let pitch = validate_pitch(n.pitch)?;
        out.push(ValidatedNoteInput {
            lyrics: n.lyrics.clone(),
            phonemes: n.phonemes.clone(),
            onset,
            duration,
            pitch,
            detune: n.detune,
            pitch_auto_mode: n.pitch_auto_mode,
            musical_type: n.musical_type.clone(),
        });
    }
    Ok(out)
}

fn validate_note_updates(
    notes: &[NoteUpdateArg],
) -> Result<Vec<ValidatedNoteUpdate>, ProtocolError> {
    if notes.is_empty() {
        return Err(ProtocolError::InvalidInput(
            "notes array must not be empty".to_owned(),
        ));
    }
    let mut out = Vec::with_capacity(notes.len());
    for (idx, n) in notes.iter().enumerate() {
        if n.note_id == 0 {
            return Err(ProtocolError::InvalidInput(format!(
                "notes[{idx}].note_id is 1-based and must be >= 1"
            )));
        }
        let onset = match (n.onset, n.onset_beats) {
            (None, None) => None,
            (b, bt) => Some(resolve_blicks(b, bt, &format!("notes[{idx}].onset"))?),
        };
        let duration = match (n.duration, n.duration_beats) {
            (None, None) => None,
            (b, bt) => Some(validate_duration(resolve_blicks(
                b,
                bt,
                &format!("notes[{idx}].duration"),
            )?)?),
        };
        let pitch = match n.pitch {
            None => None,
            Some(p) => Some(validate_pitch(p)?),
        };
        if n.lyrics.is_none()
            && n.phonemes.is_none()
            && onset.is_none()
            && duration.is_none()
            && pitch.is_none()
            && n.detune.is_none()
            && n.pitch_auto_mode.is_none()
            && n.musical_type.is_none()
        {
            return Err(ProtocolError::InvalidInput(format!(
                "notes[{idx}] must specify at least one field to update"
            )));
        }
        out.push(ValidatedNoteUpdate {
            note_id: n.note_id,
            lyrics: n.lyrics.clone(),
            phonemes: n.phonemes.clone(),
            onset,
            duration,
            pitch,
            detune: n.detune,
            pitch_auto_mode: n.pitch_auto_mode,
            musical_type: n.musical_type.clone(),
        });
    }
    Ok(out)
}

#[tool_router]
impl Tools {
    fn new(bridge: Arc<dyn Bridge>, exporter: Arc<dyn Exporter>) -> Self {
        Self {
            bridge,
            exporter,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Check whether Synthesizer V Studio 2 Pro and its Lua bridge are running, including PID, memory RSS, and editor version."
    )]
    async fn synthv_status(&self, Parameters(_): Parameters<EmptyArgs>) -> CallToolResult {
        let status = self.bridge.status().await;
        json_ok(&json!(status))
    }

    #[tool(
        description = "Ensure Synthesizer V Studio 2 Pro is running and its Lua bridge is started (auto-launching the app and triggering Scripts > SynthV Server > Start Bridge if needed)."
    )]
    async fn synthv_ensure_ready(&self, Parameters(_): Parameters<EmptyArgs>) -> CallToolResult {
        match self.bridge.ensure_ready().await {
            Ok(status) => json_ok(&json!(status)),
            Err(err) => tool_error(err.to_string()),
        }
    }

    #[tool(
        description = "Get current Synthesizer V Studio 2 project metadata (filename, duration, tempo marks, meter marks, track count, blicks per beat)."
    )]
    async fn synthv_get_project(&self, Parameters(_): Parameters<EmptyArgs>) -> CallToolResult {
        map_bridge_result(self.bridge.send("get_project", json!({})).await)
    }

    #[tool(description = "Add or update a tempo mark on the project time axis.")]
    async fn synthv_set_tempo(&self, Parameters(args): Parameters<SetTempoArgs>) -> CallToolResult {
        let position = match resolve_blicks(args.position, args.position_beats, "position") {
            Ok(p) => p,
            Err(e) => return tool_error(e.to_string()),
        };
        let bpm = match validate_bpm(args.bpm) {
            Ok(b) => b,
            Err(e) => return tool_error(e.to_string()),
        };
        map_bridge_result(
            self.bridge
                .send("set_tempo", json!({"position": position, "bpm": bpm}))
                .await,
        )
    }

    #[tool(description = "Remove a tempo mark at the specified position.")]
    async fn synthv_remove_tempo(
        &self,
        Parameters(args): Parameters<RemoveTempoArgs>,
    ) -> CallToolResult {
        let position = match resolve_blicks(args.position, args.position_beats, "position") {
            Ok(p) => p,
            Err(e) => return tool_error(e.to_string()),
        };
        map_bridge_result(
            self.bridge
                .send("remove_tempo", json!({"position": position}))
                .await,
        )
    }

    #[tool(description = "Add or update a time signature (meter) mark at a measure index.")]
    async fn synthv_set_meter(&self, Parameters(args): Parameters<SetMeterArgs>) -> CallToolResult {
        let (numerator, denominator) = match validate_meter(args.numerator, args.denominator) {
            Ok(v) => v,
            Err(e) => return tool_error(e.to_string()),
        };
        map_bridge_result(
            self.bridge
                .send(
                    "set_meter",
                    json!({
                        "measure": args.measure,
                        "numerator": numerator,
                        "denominator": denominator,
                    }),
                )
                .await,
        )
    }

    #[tool(description = "Remove a time signature (meter) mark at a measure index.")]
    async fn synthv_remove_meter(
        &self,
        Parameters(args): Parameters<RemoveMeterArgs>,
    ) -> CallToolResult {
        map_bridge_result(
            self.bridge
                .send("remove_meter", json!({"measure": args.measure}))
                .await,
        )
    }

    #[tool(
        description = "List all tracks in the current project with note counts, mixer settings, and voice info."
    )]
    async fn synthv_list_tracks(&self, Parameters(_): Parameters<EmptyArgs>) -> CallToolResult {
        map_bridge_result(self.bridge.send("list_tracks", json!({})).await)
    }

    #[tool(description = "Add a new track to the current project.")]
    async fn synthv_add_track(&self, Parameters(args): Parameters<AddTrackArgs>) -> CallToolResult {
        let name = args.name.unwrap_or_else(|| "Vocal Track".to_owned());
        map_bridge_result(self.bridge.send("add_track", json!({"name": name})).await)
    }

    #[tool(
        description = "Update a track's name, mixer settings (gain_db, pan, muted, solo), or voice attributes."
    )]
    async fn synthv_update_track(
        &self,
        Parameters(args): Parameters<UpdateTrackArgs>,
    ) -> CallToolResult {
        let track_id = match validate_track_id(args.track_id) {
            Ok(id) => id,
            Err(e) => return tool_error(e.to_string()),
        };
        if let Some(pan) = args.pan
            && (!pan.is_finite() || !(-1.0..=1.0).contains(&pan))
        {
            return tool_error("pan must be within -1.0..=1.0");
        }
        if let Some(gain_db) = args.gain_db
            && (!gain_db.is_finite() || !(-96.0..=24.0).contains(&gain_db))
        {
            return tool_error("gain_db must be within -96.0..=24.0");
        }
        map_bridge_result(
            self.bridge
                .send(
                    "update_track",
                    json!({
                        "track_id": track_id,
                        "name": args.name,
                        "gain_db": args.gain_db,
                        "pan": args.pan,
                        "muted": args.muted,
                        "solo": args.solo,
                        "voice": args.voice,
                    }),
                )
                .await,
        )
    }

    #[tool(description = "Remove a track from the current project by its 1-based track ID.")]
    async fn synthv_remove_track(
        &self,
        Parameters(args): Parameters<TrackIdArgs>,
    ) -> CallToolResult {
        let track_id = match validate_track_id(args.track_id) {
            Ok(id) => id,
            Err(e) => return tool_error(e.to_string()),
        };
        map_bridge_result(
            self.bridge
                .send("remove_track", json!({"track_id": track_id}))
                .await,
        )
    }

    #[tool(description = "Get all notes in a track (defaults to group_index 1 = main group).")]
    async fn synthv_get_notes(&self, Parameters(args): Parameters<GetNotesArgs>) -> CallToolResult {
        let track_id = match validate_track_id(args.track_id) {
            Ok(id) => id,
            Err(e) => return tool_error(e.to_string()),
        };
        let group_index = match validate_group_index(args.group_index) {
            Ok(idx) => idx,
            Err(e) => return tool_error(e.to_string()),
        };
        map_bridge_result(
            self.bridge
                .send(
                    "get_notes",
                    json!({"track_id": track_id, "group_index": group_index}),
                )
                .await,
        )
    }

    #[tool(
        description = "Add one or more notes with lyrics, onset, duration, and MIDI pitch to a track."
    )]
    async fn synthv_add_notes(&self, Parameters(args): Parameters<AddNotesArgs>) -> CallToolResult {
        let track_id = match validate_track_id(args.track_id) {
            Ok(id) => id,
            Err(e) => return tool_error(e.to_string()),
        };
        let group_index = match validate_group_index(args.group_index) {
            Ok(idx) => idx,
            Err(e) => return tool_error(e.to_string()),
        };
        let notes = match validate_note_inputs(&args.notes) {
            Ok(v) => v,
            Err(e) => return tool_error(e.to_string()),
        };
        map_bridge_result(
            self.bridge
                .send(
                    "add_notes",
                    json!({
                        "track_id": track_id,
                        "group_index": group_index,
                        "notes": notes,
                    }),
                )
                .await,
        )
    }

    #[tool(
        description = "Update lyrics, phonemes, timing, pitch, or attributes of existing notes by 1-based note_id."
    )]
    async fn synthv_update_notes(
        &self,
        Parameters(args): Parameters<UpdateNotesArgs>,
    ) -> CallToolResult {
        let track_id = match validate_track_id(args.track_id) {
            Ok(id) => id,
            Err(e) => return tool_error(e.to_string()),
        };
        let group_index = match validate_group_index(args.group_index) {
            Ok(idx) => idx,
            Err(e) => return tool_error(e.to_string()),
        };
        let notes = match validate_note_updates(&args.notes) {
            Ok(v) => v,
            Err(e) => return tool_error(e.to_string()),
        };
        map_bridge_result(
            self.bridge
                .send(
                    "update_notes",
                    json!({
                        "track_id": track_id,
                        "group_index": group_index,
                        "notes": notes,
                    }),
                )
                .await,
        )
    }

    #[tool(
        description = "Remove specific notes by 1-based note_ids or clear all notes in a track group."
    )]
    async fn synthv_remove_notes(
        &self,
        Parameters(args): Parameters<RemoveNotesArgs>,
    ) -> CallToolResult {
        let track_id = match validate_track_id(args.track_id) {
            Ok(id) => id,
            Err(e) => return tool_error(e.to_string()),
        };
        let group_index = match validate_group_index(args.group_index) {
            Ok(idx) => idx,
            Err(e) => return tool_error(e.to_string()),
        };
        let clear_all = args.clear_all.unwrap_or(false);
        let note_ids = args.note_ids.unwrap_or_default();
        if !clear_all && note_ids.is_empty() {
            return tool_error("provide non-empty note_ids or set clear_all=true");
        }
        if note_ids.contains(&0) {
            return tool_error("note_ids are 1-based and must be >= 1");
        }
        map_bridge_result(
            self.bridge
                .send(
                    "remove_notes",
                    json!({
                        "track_id": track_id,
                        "group_index": group_index,
                        "note_ids": note_ids,
                        "clear_all": clear_all,
                    }),
                )
                .await,
        )
    }

    #[tool(
        description = "Read automation control points for a vocal tuning parameter (pitchDelta, loudness, tension, breathiness, voicing, gender, vibratoEnv, toneShift, mouthOpening, vocalMode_*)."
    )]
    async fn synthv_get_parameter(
        &self,
        Parameters(args): Parameters<GetParameterArgs>,
    ) -> CallToolResult {
        let track_id = match validate_track_id(args.track_id) {
            Ok(id) => id,
            Err(e) => return tool_error(e.to_string()),
        };
        let group_index = match validate_group_index(args.group_index) {
            Ok(idx) => idx,
            Err(e) => return tool_error(e.to_string()),
        };
        if let Err(e) = lookup_parameter_spec(&args.parameter) {
            return tool_error(e.to_string());
        }
        map_bridge_result(
            self.bridge
                .send(
                    "get_parameter",
                    json!({
                        "track_id": track_id,
                        "group_index": group_index,
                        "parameter": args.parameter,
                        "begin": args.begin,
                        "end": args.end,
                    }),
                )
                .await,
        )
    }

    #[tool(description = "Add or replace automation control points for a vocal tuning parameter.")]
    async fn synthv_set_parameter_points(
        &self,
        Parameters(args): Parameters<SetParameterPointsArgs>,
    ) -> CallToolResult {
        let track_id = match validate_track_id(args.track_id) {
            Ok(id) => id,
            Err(e) => return tool_error(e.to_string()),
        };
        let group_index = match validate_group_index(args.group_index) {
            Ok(idx) => idx,
            Err(e) => return tool_error(e.to_string()),
        };
        if args.points.is_empty() {
            return tool_error("points array must not be empty");
        }
        let mut points = Vec::with_capacity(args.points.len());
        for (idx, pt) in args.points.iter().enumerate() {
            let pos = match resolve_blicks(
                pt.position,
                pt.position_beats,
                &format!("points[{idx}].position"),
            ) {
                Ok(p) => p,
                Err(e) => return tool_error(e.to_string()),
            };
            let val = match validate_parameter_value(&args.parameter, pt.value) {
                Ok(v) => v,
                Err(e) => return tool_error(e.to_string()),
            };
            points.push(AutomationPoint {
                position: pos,
                value: val,
            });
        }
        map_bridge_result(
            self.bridge
                .send(
                    "set_parameter_points",
                    json!({
                        "track_id": track_id,
                        "group_index": group_index,
                        "parameter": args.parameter,
                        "points": points,
                        "replace_all": args.replace_all.unwrap_or(false),
                    }),
                )
                .await,
        )
    }

    #[tool(
        description = "Remove automation control points by position, blick range, or remove_all=true."
    )]
    async fn synthv_remove_parameter_points(
        &self,
        Parameters(args): Parameters<RemoveParameterPointsArgs>,
    ) -> CallToolResult {
        let track_id = match validate_track_id(args.track_id) {
            Ok(id) => id,
            Err(e) => return tool_error(e.to_string()),
        };
        let group_index = match validate_group_index(args.group_index) {
            Ok(idx) => idx,
            Err(e) => return tool_error(e.to_string()),
        };
        if let Err(e) = lookup_parameter_spec(&args.parameter) {
            return tool_error(e.to_string());
        }
        let remove_all = args.remove_all.unwrap_or(false);
        let position = match (args.position, args.position_beats) {
            (None, None) => None,
            (b, bt) => match resolve_blicks(b, bt, "position") {
                Ok(p) => Some(p),
                Err(e) => return tool_error(e.to_string()),
            },
        };
        let has_range = args.begin.is_some() || args.end.is_some();
        if has_range && (args.begin.is_none() || args.end.is_none()) {
            return tool_error("both begin and end must be provided for range removal");
        }
        if !remove_all && position.is_none() && !has_range {
            return tool_error(
                "specify position/position_beats, begin+end range, or remove_all=true",
            );
        }
        map_bridge_result(
            self.bridge
                .send(
                    "remove_parameter_points",
                    json!({
                        "track_id": track_id,
                        "group_index": group_index,
                        "parameter": args.parameter,
                        "position": position,
                        "begin": args.begin,
                        "end": args.end,
                        "remove_all": remove_all,
                    }),
                )
                .await,
        )
    }

    #[tool(
        description = "Generate a Synthesizer V Studio 2 (.svp) project file preconfigured with Miyamai Moca AI 2 and renderConfig pointing to the server export directory."
    )]
    async fn synthv_generate_svp(
        &self,
        Parameters(args): Parameters<GenerateSvpArgs>,
    ) -> CallToolResult {
        let stem = match validate_export_name(&args.filename) {
            Ok(s) => s,
            Err(e) => return tool_error(e.to_string()),
        };
        let notes = match validate_note_inputs(&args.notes) {
            Ok(n) => n,
            Err(e) => return tool_error(e.to_string()),
        };
        let export_dir = self.exporter.export_dir();
        let rc = SvpRenderConfig::mono_48k_24bit(export_dir.display().to_string(), stem.clone());
        let spec = SvpTrackSpec {
            name: args.track_name.unwrap_or_else(|| "Lead Vocal".to_owned()),
            voice_name: args
                .voice_name
                .unwrap_or_else(|| DEFAULT_VOICE_NAME.to_owned()),
            language: args
                .language
                .unwrap_or_else(|| DEFAULT_VOICE_LANGUAGE.to_owned()),
            notes,
        };
        let doc = match build_svp_project(
            args.bpm.unwrap_or(120.0),
            args.numerator.unwrap_or(4),
            args.denominator.unwrap_or(4),
            &[spec],
            &rc,
        ) {
            Ok(d) => d,
            Err(e) => return tool_error(e.to_string()),
        };

        if let Err(e) = tokio::fs::create_dir_all(export_dir).await {
            return tool_error(format!("failed to create export dir: {e}"));
        }
        let svp_path = export_dir.join(format!("{stem}.svp"));
        let content = serde_json::to_string_pretty(&doc).unwrap_or_default();
        if let Err(e) = tokio::fs::write(&svp_path, content).await {
            return tool_error(format!("failed to write .svp file: {e}"));
        }

        let mut opened = false;
        if args.open_in_synthv.unwrap_or(false) {
            let status = self.bridge.status().await;
            let Some(pid) = status.synthv.pid.filter(|_| status.synthv.running) else {
                return tool_error(format!(
                    "wrote {} but Synthesizer V Studio 2 Pro is not running",
                    svp_path.display()
                ));
            };
            let Ok(pid_i32) = i32::try_from(pid) else {
                return tool_error(format!("invalid SynthV pid {pid}"));
            };
            let path_clone = svp_path.clone();
            let res = tokio::task::spawn_blocking(move || {
                crate::macos_ax::open_svp_file(pid_i32, &path_clone)
            })
            .await;
            match res {
                Ok(Ok(())) => opened = true,
                Ok(Err(e)) => {
                    return tool_error(format!(
                        "wrote {} but failed to open in Synthesizer V Studio 2 Pro: {e}",
                        svp_path.display()
                    ));
                }
                Err(e) => {
                    return tool_error(format!(
                        "wrote {} but AX open task failed: {e}",
                        svp_path.display()
                    ));
                }
            }
        }

        json_ok(&json!({
            "path": svp_path.display().to_string(),
            "render_destination": export_dir.display().to_string(),
            "render_filename": stem,
            "opened": opened,
            "ticks_per_beat": BLICKS_PER_BEAT,
        }))
    }

    #[tool(
        description = "Render and export the current Synthesizer V Studio 2 Pro project to a WAV file, verifying non-empty playable RIFF/WAVE output."
    )]
    async fn synthv_export_wav(
        &self,
        Parameters(args): Parameters<ExportWavArgs>,
    ) -> CallToolResult {
        // Pre-flight: ensure SynthV and bridge are alive and project has at least one note.
        let tracks_val = match self.bridge.send("list_tracks", json!({})).await {
            Ok(v) => v,
            Err(e) => return tool_error(e.to_string()),
        };
        let total_notes: u64 = tracks_val.as_array().map_or(0, |arr| {
            arr.iter()
                .filter_map(|t| t.get("note_count").and_then(Value::as_u64))
                .sum()
        });
        if total_notes == 0 {
            return tool_error(
                "cannot export WAV: project has no notes (all tracks are empty)".to_owned(),
            );
        }

        let req = ExportRequest {
            filename: args.filename,
            timeout_secs: args.timeout_secs.unwrap_or(120),
        };
        match self.exporter.export_wav(req).await {
            Ok(result) => json_ok(&json!(result)),
            Err(e) => tool_error(e.to_string()),
        }
    }
}

impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ListToolsResult, ErrorData>> + Send + '_ {
        std::future::ready(Ok(ListToolsResult::with_all_items(
            self.tool_router.list_all(),
        )))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let ctx = ToolCallContext::new(self, request, context);
        self.tool_router.call(ctx).await
    }
}

/// Stateless `/mcp` endpoint for Synthesizer V Studio 2 Pro.
pub fn endpoint<S: Clone + Send + Sync + 'static>(
    bridge: Arc<dyn Bridge>,
    exporter: Arc<dyn Exporter>,
) -> Router<S> {
    let tools = Tools::new(bridge, exporter);
    let service = StreamableHttpService::new(
        move || Ok(tools.clone()),
        Arc::new(NeverSessionManager::default()),
        StreamableHttpServerConfig::default()
            .disable_allowed_hosts()
            .with_legacy_session_mode(false),
    );
    Router::new().nest_service("/mcp", service)
}
