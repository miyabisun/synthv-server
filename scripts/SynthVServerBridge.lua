-- SynthVServerBridge.lua
-- Resident Lua 5.4 bridge for Synthesizer V Studio 2 Pro <-> synthv-server.
-- Place in:
--   ~/Library/Application Support/Dreamtonics/Synthesizer V Studio 2/scripts/

local BRIDGE_VERSION = "0.1.1"
local BRIDGE_DIR = os.getenv("SYNTHV_BRIDGE_DIR") or "/tmp/synthv-server"
local PENDING_REQUEST_PATH = BRIDGE_DIR .. "/requests/pending.json"
local RESPONSES_DIR = BRIDGE_DIR .. "/responses"
local HEARTBEAT_PATH = BRIDGE_DIR .. "/heartbeat.json"
local STOP_FLAG_PATH = BRIDGE_DIR .. "/stop"
local POLL_INTERVAL_MS = 100
local HEARTBEAT_EVERY_TICKS = 10

local tick_count = 0

-- ==========================================================================
-- Minimal UTF-8 safe JSON encoder / decoder (Lua 5.4)
-- ==========================================================================

local json = {}
json.null = {}

local function is_array(tbl)
  local max_idx = 0
  local count = 0
  for k, _ in pairs(tbl) do
    if type(k) ~= "number" or k < 1 or math.floor(k) ~= k then
      return false
    end
    if k > max_idx then
      max_idx = k
    end
    count = count + 1
  end
  return count > 0 and max_idx == count
end

local function escape_str(s)
  local map = {
    ['\\'] = '\\\\',
    ['"'] = '\\"',
    ['\b'] = '\\b',
    ['\f'] = '\\f',
    ['\n'] = '\\n',
    ['\r'] = '\\r',
    ['\t'] = '\\t',
  }
  return (s:gsub('[\\"\b\f\n\r\t]', map):gsub('[%z\1-\31]', function(c)
    return string.format('\\u%04x', string.byte(c))
  end))
end

function json.encode(val)
  if val == nil or val == json.null then
    return "null"
  end
  local t = type(val)
  if t == "boolean" then
    return val and "true" or "false"
  elseif t == "number" then
    if val ~= val or val == math.huge or val == -math.huge then
      return "null"
    end
    if math.type(val) == "integer" then
      return string.format("%d", val)
    end
    return tostring(val)
  elseif t == "string" then
    return '"' .. escape_str(val) .. '"'
  elseif t == "table" then
    if val.__json_array then
      local parts = {}
      for i = 1, #val do
        parts[i] = json.encode(val[i])
      end
      return "[" .. table.concat(parts, ",") .. "]"
    end
    if is_array(val) then
      local parts = {}
      for i = 1, #val do
        parts[i] = json.encode(val[i])
      end
      return "[" .. table.concat(parts, ",") .. "]"
    end
    local parts = {}
    for k, v in pairs(val) do
      if k ~= "__json_array" then
        parts[#parts + 1] = '"' .. escape_str(tostring(k)) .. '":' .. json.encode(v)
      end
    end
    return "{" .. table.concat(parts, ",") .. "}"
  end
  error("unsupported JSON type: " .. t)
end

local function make_array(tbl)
  tbl = tbl or {}
  tbl.__json_array = true
  return tbl
end

local function skip_ws(str, pos)
  local _, e = str:find("^[ \t\r\n]*", pos)
  return (e or pos - 1) + 1
end

local function parse_value(str, pos)
  pos = skip_ws(str, pos)
  local c = str:sub(pos, pos)
  if c == "" then
    error("unexpected end of JSON input")
  elseif c == "{" then
    local obj = {}
    pos = skip_ws(str, pos + 1)
    if str:sub(pos, pos) == "}" then
      return obj, pos + 1
    end
    while true do
      pos = skip_ws(str, pos)
      if str:sub(pos, pos) ~= '"' then
        error("expected string key at position " .. pos)
      end
      local key
      key, pos = parse_value(str, pos)
      pos = skip_ws(str, pos)
      if str:sub(pos, pos) ~= ":" then
        error("expected ':' at position " .. pos)
      end
      local val
      val, pos = parse_value(str, pos + 1)
      if val ~= json.null then
        obj[key] = val
      end
      pos = skip_ws(str, pos)
      local sep = str:sub(pos, pos)
      if sep == "}" then
        return obj, pos + 1
      elseif sep == "," then
        pos = pos + 1
      else
        error("expected ',' or '}' at position " .. pos)
      end
    end
  elseif c == "[" then
    local arr = {}
    pos = skip_ws(str, pos + 1)
    if str:sub(pos, pos) == "]" then
      return arr, pos + 1
    end
    while true do
      local val
      val, pos = parse_value(str, pos)
      arr[#arr + 1] = (val == json.null) and nil or val
      pos = skip_ws(str, pos)
      local sep = str:sub(pos, pos)
      if sep == "]" then
        return arr, pos + 1
      elseif sep == "," then
        pos = pos + 1
      else
        error("expected ',' or ']' at position " .. pos)
      end
    end
  elseif c == '"' then
    local out = {}
    pos = pos + 1
    while pos <= #str do
      local ch = str:sub(pos, pos)
      if ch == '"' then
        return table.concat(out), pos + 1
      elseif ch == "\\" then
        local esc = str:sub(pos + 1, pos + 1)
        if esc == '"' or esc == "\\" or esc == "/" then
          out[#out + 1] = esc
          pos = pos + 2
        elseif esc == "b" then
          out[#out + 1] = "\b"
          pos = pos + 2
        elseif esc == "f" then
          out[#out + 1] = "\f"
          pos = pos + 2
        elseif esc == "n" then
          out[#out + 1] = "\n"
          pos = pos + 2
        elseif esc == "r" then
          out[#out + 1] = "\r"
          pos = pos + 2
        elseif esc == "t" then
          out[#out + 1] = "\t"
          pos = pos + 2
        elseif esc == "u" then
          local hex = str:sub(pos + 2, pos + 5)
          local code = tonumber(hex, 16)
          if not code then
            error("invalid unicode escape at position " .. pos)
          end
          pos = pos + 6
          if code >= 0xD800 and code <= 0xDBFF and str:sub(pos, pos + 1) == "\\u" then
            local low = tonumber(str:sub(pos + 2, pos + 5), 16)
            if low and low >= 0xDC00 and low <= 0xDFFF then
              code = 0x10000 + ((code - 0xD800) * 0x400) + (low - 0xDC00)
              pos = pos + 6
            end
          end
          out[#out + 1] = utf8.char(code)
        else
          error("invalid escape sequence '\\" .. esc .. "' at position " .. pos)
        end
      else
        out[#out + 1] = ch
        pos = pos + 1
      end
    end
    error("unterminated string")
  elseif str:sub(pos, pos + 3) == "true" then
    return true, pos + 4
  elseif str:sub(pos, pos + 4) == "false" then
    return false, pos + 5
  elseif str:sub(pos, pos + 3) == "null" then
    return json.null, pos + 4
  else
    local num_str = str:match("^-?%d+%.?%d*[eE]?[+-]?%d*", pos)
    if not num_str or #num_str == 0 then
      error("unexpected token at position " .. pos)
    end
    local num = tonumber(num_str)
    if not num then
      error("invalid number at position " .. pos)
    end
    return num, pos + #num_str
  end
end

function json.decode(str)
  local val, _ = parse_value(str, 1)
  return val
end

-- ==========================================================================
-- File I/O helpers
-- ==========================================================================

local function atomic_write(path, content)
  local tmp = path .. ".tmp"
  local f = io.open(tmp, "wb")
  if not f then
    return false
  end
  f:write(content)
  f:close()
  os.rename(tmp, path)
  return true
end

local function write_heartbeat(status)
  local host = SV:getHostInfo()
  local payload = {
    status = status,
    timestamp = os.time(),
    editor_version = host.hostVersion,
    host_version_number = host.hostVersionNumber,
    os_type = host.osType,
    bridge_version = BRIDGE_VERSION,
  }
  atomic_write(HEARTBEAT_PATH, json.encode(payload))
end

local function write_response(req_id, ok, data, err_code, err_msg)
  local resp = {
    id = req_id,
    ok = ok,
  }
  if ok then
    resp.data = data
  else
    resp.error = {
      code = err_code or "bridge_error",
      message = tostring(err_msg or "unknown error"),
    }
  end
  local path = RESPONSES_DIR .. "/" .. req_id .. ".json"
  atomic_write(path, json.encode(resp))
end

local function make_err(code, message)
  return { __bridge_err = true, code = code, message = message }
end

-- ==========================================================================
-- SynthV helper functions
-- ==========================================================================

local function get_track_checked(project, track_id)
  local id = tonumber(track_id)
  if not id or id < 1 or id > project:getNumTracks() then
    error(make_err("invalid_track", "track_id out of range: " .. tostring(track_id)))
  end
  return project:getTrack(id)
end

local function get_group_checked(project, track, group_index, create_if_missing)
  if group_index ~= nil and tonumber(group_index) == nil then
    error(make_err("invalid_group", "group_index must be an integer: " .. tostring(group_index)))
  end
  local idx = tonumber(group_index)
  if not idx or idx == 1 then
    -- Synthesizer V Studio 2 forbids addNote on the track's main group (isMain() == true).
    -- Pick the first non-main NoteGroupReference, creating one on write if needed.
    for i = 1, track:getNumGroups() do
      local ref = track:getGroupReference(i)
      if not ref:isMain() then
        return ref:getTarget(), ref, i
      end
    end
    if create_if_missing then
      local group = SV:create("NoteGroup")
      local ref = SV:create("NoteGroupReference")
      project:addNoteGroup(group)
      ref:setTarget(group)
      local new_idx = track:addGroupReference(ref)
      return group, ref, new_idx
    end
    local ref = track:getGroupReference(1)
    return ref:getTarget(), ref, 1
  end
  if idx < 1 or idx > track:getNumGroups() then
    error(make_err("invalid_group", "group_index out of range: " .. tostring(idx)))
  end
  local ref = track:getGroupReference(idx)
  return ref:getTarget(), ref, idx
end

local function serialize_note(note, idx)
  return {
    note_id = idx,
    lyrics = note:getLyrics(),
    phonemes = note:getPhonemes(),
    onset = note:getOnset(),
    duration = note:getDuration(),
    pitch = note:getPitch(),
    detune = note:getDetune(),
    pitch_auto_mode = note:getPitchAutoMode(),
    musical_type = note:getMusicalType(),
    attributes = note:getAttributes(),
  }
end

-- ==========================================================================
-- Command handlers
-- ==========================================================================

local handlers = {}

function handlers.get_project(_)
  local project = SV:getProject()
  local timeAxis = project:getTimeAxis()
  local tempos = make_array()
  for _, tm in ipairs(timeAxis:getAllTempoMarks()) do
    tempos[#tempos + 1] = {
      position = tm.position,
      position_seconds = tm.positionSeconds,
      bpm = tm.bpm,
    }
  end
  local meters = make_array()
  for _, mm in ipairs(timeAxis:getAllMeasureMarks()) do
    meters[#meters + 1] = {
      position = mm.position,
      position_blick = mm.positionBlick,
      numerator = mm.numerator,
      denominator = mm.denominator,
    }
  end
  return {
    filename = project:getFileName(),
    duration = project:getDuration(),
    track_count = project:getNumTracks(),
    ticks_per_beat = SV.QUARTER,
    tempo_marks = tempos,
    measure_marks = meters,
  }
end

function handlers.set_tempo(params)
  local project = SV:getProject()
  project:newUndoRecord()
  local timeAxis = project:getTimeAxis()
  timeAxis:addTempoMark(params.position, params.bpm)
  return { position = params.position, bpm = params.bpm }
end

function handlers.remove_tempo(params)
  local project = SV:getProject()
  project:newUndoRecord()
  local timeAxis = project:getTimeAxis()
  local removed = timeAxis:removeTempoMark(params.position)
  return { position = params.position, removed = removed }
end

function handlers.set_meter(params)
  local project = SV:getProject()
  project:newUndoRecord()
  local timeAxis = project:getTimeAxis()
  timeAxis:addMeasureMark(params.measure, params.numerator, params.denominator)
  return {
    measure = params.measure,
    numerator = params.numerator,
    denominator = params.denominator,
  }
end

function handlers.remove_meter(params)
  local project = SV:getProject()
  project:newUndoRecord()
  local timeAxis = project:getTimeAxis()
  local removed = timeAxis:removeMeasureMark(params.measure)
  return { measure = params.measure, removed = removed }
end

function handlers.list_tracks(_)
  local project = SV:getProject()
  local tracks = make_array()
  for i = 1, project:getNumTracks() do
    local track = project:getTrack(i)
    local total_notes = 0
    local num_groups = track:getNumGroups()
    for g = 1, num_groups do
      local group = track:getGroupReference(g):getTarget()
      total_notes = total_notes + group:getNumNotes()
    end
    local mixer = track:getMixer()
    local voice = nil
    if num_groups >= 1 then
      voice = track:getGroupReference(1):getVoice()
    end
    tracks[#tracks + 1] = {
      track_id = i,
      name = track:getName(),
      group_count = num_groups,
      note_count = total_notes,
      bounced = track:isBounced(),
      mixer = {
        gain_db = mixer:getGainDecibel(),
        pan = mixer:getPan(),
        muted = mixer:isMuted(),
        solo = mixer:isSolo(),
      },
      voice = voice,
    }
  end
  return tracks
end

function handlers.add_track(params)
  local project = SV:getProject()
  project:newUndoRecord()
  local track = SV:create("Track")
  local name = params.name or "Vocal Track"
  track:setName(name)
  local track_id = project:addTrack(track)
  return {
    track_id = track_id,
    name = track:getName(),
  }
end

function handlers.update_track(params)
  local project = SV:getProject()
  local track = get_track_checked(project, params.track_id)
  project:newUndoRecord()
  if params.name ~= nil then
    track:setName(params.name)
  end
  local mixer = track:getMixer()
  if params.gain_db ~= nil then
    mixer:setGainDecibel(params.gain_db)
  end
  if params.pan ~= nil then
    mixer:setPan(params.pan)
  end
  if params.muted ~= nil then
    mixer:setMuted(params.muted)
  end
  if params.solo ~= nil then
    mixer:setSolo(params.solo)
  end
  if params.voice ~= nil and track:getNumGroups() >= 1 then
    track:getGroupReference(1):setVoice(params.voice)
  end
  return {
    track_id = params.track_id,
    name = track:getName(),
    mixer = {
      gain_db = mixer:getGainDecibel(),
      pan = mixer:getPan(),
      muted = mixer:isMuted(),
      solo = mixer:isSolo(),
    },
  }
end

function handlers.remove_track(params)
  local project = SV:getProject()
  get_track_checked(project, params.track_id)
  if project:getNumTracks() <= 1 then
    error(make_err("cannot_remove_last_track", "Synthesizer V projects require at least one track"))
  end
  project:newUndoRecord()
  project:removeTrack(params.track_id)
  return {
    removed_track_id = params.track_id,
    remaining_tracks = project:getNumTracks(),
  }
end

function handlers.get_notes(params)
  local project = SV:getProject()
  local track = get_track_checked(project, params.track_id)
  local group, _, resolved_idx = get_group_checked(project, track, params.group_index, false)
  local notes = make_array()
  for i = 1, group:getNumNotes() do
    notes[#notes + 1] = serialize_note(group:getNote(i), i)
  end
  return {
    track_id = params.track_id,
    group_index = resolved_idx,
    notes = notes,
  }
end

function handlers.add_notes(params)
  if type(params.notes) ~= "table" or #params.notes == 0 then
    error(make_err("invalid_input", "notes array must not be empty"))
  end
  local project = SV:getProject()
  local track = get_track_checked(project, params.track_id)
  project:newUndoRecord()
  local group, _, resolved_idx = get_group_checked(project, track, params.group_index, true)
  local added_ids = make_array()
  for _, item in ipairs(params.notes) do
    local note = SV:create("Note")
    note:setLyrics(item.lyrics or "la")
    if item.phonemes ~= nil then
      note:setPhonemes(item.phonemes)
    end
    note:setTimeRange(item.onset, item.duration)
    note:setPitch(item.pitch)
    if item.detune ~= nil then
      note:setDetune(item.detune)
    end
    if item.pitch_auto_mode ~= nil then
      note:setPitchAutoMode(item.pitch_auto_mode)
    end
    if item.musical_type ~= nil then
      note:setMusicalType(item.musical_type)
    end
    local idx = group:addNote(note)
    added_ids[#added_ids + 1] = idx
  end
  return {
    track_id = params.track_id,
    group_index = resolved_idx,
    added_note_ids = added_ids,
    total_notes = group:getNumNotes(),
  }
end

function handlers.update_notes(params)
  local project = SV:getProject()
  local track = get_track_checked(project, params.track_id)
  local group, _, resolved_idx = get_group_checked(project, track, params.group_index, false)
  if type(params.notes) ~= "table" or #params.notes == 0 then
    error(make_err("invalid_input", "notes array must not be empty"))
  end
  local num_notes = group:getNumNotes()
  for _, item in ipairs(params.notes) do
    if not item.note_id or item.note_id < 1 or item.note_id > num_notes then
      error(make_err("invalid_note", "note_id out of range: " .. tostring(item.note_id)))
    end
  end
  project:newUndoRecord()
  local updated_ids = make_array()
  for _, item in ipairs(params.notes) do
    local note = group:getNote(item.note_id)
    if item.lyrics ~= nil then
      note:setLyrics(item.lyrics)
    end
    if item.phonemes ~= nil then
      note:setPhonemes(item.phonemes)
    end
    if item.onset ~= nil then
      note:setOnset(item.onset)
    end
    if item.duration ~= nil then
      note:setDuration(item.duration)
    end
    if item.pitch ~= nil then
      note:setPitch(item.pitch)
    end
    if item.detune ~= nil then
      note:setDetune(item.detune)
    end
    if item.pitch_auto_mode ~= nil then
      note:setPitchAutoMode(item.pitch_auto_mode)
    end
    if item.musical_type ~= nil then
      note:setMusicalType(item.musical_type)
    end
    updated_ids[#updated_ids + 1] = item.note_id
  end
  return {
    track_id = params.track_id,
    group_index = resolved_idx,
    updated_note_ids = updated_ids,
  }
end

function handlers.remove_notes(params)
  local project = SV:getProject()
  local track = get_track_checked(project, params.track_id)
  local group, _, resolved_idx = get_group_checked(project, track, params.group_index, false)
  project:newUndoRecord()
  local removed = 0
  if params.clear_all then
    for i = group:getNumNotes(), 1, -1 do
      group:removeNote(i)
      removed = removed + 1
    end
  else
    local seen = {}
    local ids = {}
    local num_notes = group:getNumNotes()
    for _, id in ipairs(params.note_ids or {}) do
      if id < 1 or id > num_notes then
        error(make_err("invalid_note", "note_id out of range: " .. tostring(id)))
      end
      if not seen[id] then
        seen[id] = true
        ids[#ids + 1] = id
      end
    end
    table.sort(ids, function(a, b) return a > b end)
    for _, id in ipairs(ids) do
      group:removeNote(id)
      removed = removed + 1
    end
  end
  return {
    track_id = params.track_id,
    group_index = resolved_idx,
    removed_count = removed,
    remaining_notes = group:getNumNotes(),
  }
end

function handlers.get_parameter(params)
  local project = SV:getProject()
  local track = get_track_checked(project, params.track_id)
  local group, _, resolved_idx = get_group_checked(project, track, params.group_index, false)
  local auto = group:getParameter(params.parameter)
  if not auto then
    error(make_err("invalid_parameter", "parameter not available: " .. tostring(params.parameter)))
  end
  local raw_points
  if params.begin ~= nil and params["end"] ~= nil then
    raw_points = auto:getPoints(params.begin, params["end"])
  else
    raw_points = auto:getAllPoints()
  end
  local points = make_array()
  for _, pt in ipairs(raw_points) do
    points[#points + 1] = { position = pt[1], value = pt[2] }
  end
  return {
    track_id = params.track_id,
    group_index = resolved_idx,
    parameter = auto:getType(),
    definition = auto:getDefinition(),
    points = points,
  }
end

function handlers.set_parameter_points(params)
  if type(params.parameter) ~= "string" or params.parameter == "" then
    error(make_err("invalid_parameter", "parameter name must not be empty"))
  end
  local project = SV:getProject()
  local track = get_track_checked(project, params.track_id)
  project:newUndoRecord()
  local group, _, resolved_idx = get_group_checked(project, track, params.group_index, true)
  local auto = group:getParameter(params.parameter)
  if not auto then
    error(make_err("invalid_parameter", "parameter not available: " .. tostring(params.parameter)))
  end
  if params.replace_all then
    auto:removeAll()
  end
  local added = 0
  for _, pt in ipairs(params.points or {}) do
    auto:add(pt.position, pt.value)
    added = added + 1
  end
  return {
    track_id = params.track_id,
    group_index = resolved_idx,
    parameter = auto:getType(),
    points_written = added,
  }
end

function handlers.remove_parameter_points(params)
  local project = SV:getProject()
  local track = get_track_checked(project, params.track_id)
  local group, _, resolved_idx = get_group_checked(project, track, params.group_index, false)
  local auto = group:getParameter(params.parameter)
  if not auto then
    error(make_err("invalid_parameter", "parameter not available: " .. tostring(params.parameter)))
  end
  project:newUndoRecord()
  local removed = false
  if params.remove_all then
    auto:removeAll()
    removed = true
  elseif params.begin ~= nil and params["end"] ~= nil then
    removed = auto:remove(params.begin, params["end"])
  elseif params.position ~= nil then
    removed = auto:remove(params.position)
  else
    error(make_err("invalid_input", "specify position, begin+end, or remove_all"))
  end
  return {
    track_id = params.track_id,
    group_index = resolved_idx,
    parameter = auto:getType(),
    removed = removed,
  }
end

-- ==========================================================================
-- Polling loop
-- ==========================================================================

local function process_pending_request()
  local f = io.open(PENDING_REQUEST_PATH, "rb")
  if not f then
    return
  end
  local raw = f:read("*all")
  f:close()
  os.remove(PENDING_REQUEST_PATH)

  if not raw or raw == "" then
    return
  end

  local ok_parse, req = pcall(json.decode, raw)
  if not ok_parse or type(req) ~= "table" or not req.id then
    return
  end

  local handler = handlers[req.action]
  if not handler then
    write_response(req.id, false, nil, "unknown_action", "unknown action: " .. tostring(req.action))
    return
  end

  local ok_run, result = pcall(handler, req.params or {})
  if ok_run then
    write_response(req.id, true, result)
  else
    if type(result) == "table" and result.__bridge_err then
      write_response(req.id, false, nil, result.code, result.message)
    else
      write_response(req.id, false, nil, "lua_error", tostring(result))
    end
  end
end

local function should_stop()
  local f = io.open(STOP_FLAG_PATH, "rb")
  if f then
    f:close()
    os.remove(STOP_FLAG_PATH)
    return true
  end
  return false
end

local function poll()
  SV:setTimeout(POLL_INTERVAL_MS, function()
    if should_stop() then
      write_heartbeat("stopped")
      SV:finish()
      return
    end

    tick_count = tick_count + 1
    if tick_count % HEARTBEAT_EVERY_TICKS == 0 then
      write_heartbeat("running")
    end

    process_pending_request()
    poll()
  end)
end

function getClientInfo()
  return {
    name = "Start Bridge",
    author = "synthv-server",
    category = "SynthV Server",
    versionNumber = 1,
    minEditorVersion = 65540,
  }
end

function main()
  os.remove(STOP_FLAG_PATH)
  os.execute('mkdir -p "' .. BRIDGE_DIR .. '/requests" "' .. RESPONSES_DIR .. '"')
  write_heartbeat("running")
  poll()
end
