-- Lua 5.4 unit test for scripts/SynthVServerBridge.lua using a mock SV API.

local tmp_dir = os.getenv("SYNTHV_BRIDGE_DIR")
assert(tmp_dir and #tmp_dir > 0, "SYNTHV_BRIDGE_DIR must be set")

-- Mock SV host objects matching Synthesizer V Studio 2 Scripting API.
local function new_automation(param_type)
  local points = {}
  return {
    getType = function() return param_type end,
    getDefinition = function() return { range = { -1200, 1200 }, defaultValue = 0 } end,
    getAllPoints = function()
      local out = {}
      for i, pt in ipairs(points) do out[i] = { pt[1], pt[2] } end
      return out
    end,
    getPoints = function(_, b, e)
      local out = {}
      for _, pt in ipairs(points) do
        if pt[1] >= b and pt[1] <= e then out[#out + 1] = { pt[1], pt[2] } end
      end
      return out
    end,
    add = function(_, b, v)
      points[#points + 1] = { b, v }
      return true
    end,
    remove = function(_, b, e)
      local removed = false
      for i = #points, 1, -1 do
        if e then
          if points[i][1] >= b and points[i][1] <= e then
            table.remove(points, i)
            removed = true
          end
        elseif points[i][1] == b then
          table.remove(points, i)
          removed = true
        end
      end
      return removed
    end,
    removeAll = function() points = {} end,
  }
end

local function new_note()
  local state = {
    lyrics = "la",
    phonemes = "",
    onset = 0,
    duration = 705600000,
    pitch = 60,
    detune = 0,
    pitch_auto = true,
    musical_type = "singing",
    attributes = {},
  }
  return {
    getLyrics = function() return state.lyrics end,
    setLyrics = function(_, v) state.lyrics = v end,
    getPhonemes = function() return state.phonemes end,
    setPhonemes = function(_, v) state.phonemes = v end,
    getOnset = function() return state.onset end,
    setOnset = function(_, v) state.onset = v end,
    getDuration = function() return state.duration end,
    setDuration = function(_, v) state.duration = v end,
    setTimeRange = function(_, o, d) state.onset = o; state.duration = d end,
    getPitch = function() return state.pitch end,
    setPitch = function(_, v) state.pitch = v end,
    getDetune = function() return state.detune end,
    setDetune = function(_, v) state.detune = v end,
    getPitchAutoMode = function() return state.pitch_auto end,
    setPitchAutoMode = function(_, v) state.pitch_auto = v end,
    getMusicalType = function() return state.musical_type end,
    setMusicalType = function(_, v) state.musical_type = v end,
    getAttributes = function() return state.attributes end,
  }
end

local function new_group()
  local notes = {}
  local params = {}
  return {
    getNumNotes = function() return #notes end,
    getNote = function(_, idx) return notes[idx] end,
    addNote = function(_, note)
      notes[#notes + 1] = note
      return #notes
    end,
    removeNote = function(_, idx) table.remove(notes, idx) end,
    getParameter = function(_, ptype)
      if not params[ptype] then params[ptype] = new_automation(ptype) end
      return params[ptype]
    end,
  }
end

local function new_track(name)
  local main_group = new_group()
  local voice = { name = "Miyamai Moca AI 2" }
  local mixer_state = { gain = 0.0, pan = 0.0, muted = false, solo = false }
  local main_ref = {
    getTarget = function() return main_group end,
    getVoice = function() return voice end,
    setVoice = function(_, v) voice = v end,
    isMain = function() return true end,
  }
  local group_refs = { main_ref }
  local mixer = {
    getGainDecibel = function() return mixer_state.gain end,
    setGainDecibel = function(_, v) mixer_state.gain = v end,
    getPan = function() return mixer_state.pan end,
    setPan = function(_, v) mixer_state.pan = v end,
    isMuted = function() return mixer_state.muted end,
    setMuted = function(_, v) mixer_state.muted = v end,
    isSolo = function() return mixer_state.solo end,
    setSolo = function(_, v) mixer_state.solo = v end,
  }
  return {
    getName = function() return name end,
    setName = function(_, n) name = n end,
    getNumGroups = function() return #group_refs end,
    getGroupReference = function(_, idx)
      assert(group_refs[idx], "invalid group ref index: " .. tostring(idx))
      return group_refs[idx]
    end,
    addGroupReference = function(_, ref)
      group_refs[#group_refs + 1] = ref
      return #group_refs
    end,
    getMixer = function() return mixer end,
    isBounced = function() return false end,
  }
end

local tracks = { new_track("宮舞モカ") }
local tempos = { { position = 0, positionSeconds = 0.0, bpm = 120.0 } }
local meters = { { position = 0, positionBlick = 0, numerator = 4, denominator = 4 } }

local time_axis = {
  getAllTempoMarks = function() return tempos end,
  addTempoMark = function(_, pos, bpm)
    tempos[#tempos + 1] = { position = pos, positionSeconds = 0.0, bpm = bpm }
  end,
  removeTempoMark = function(_, pos)
    for i = #tempos, 1, -1 do
      if tempos[i].position == pos then table.remove(tempos, i); return true end
    end
    return false
  end,
  getAllMeasureMarks = function() return meters end,
  addMeasureMark = function(_, m, num, den)
    meters[#meters + 1] = { position = m, positionBlick = 0, numerator = num, denominator = den }
  end,
  removeMeasureMark = function(_, m)
    for i = #meters, 1, -1 do
      if meters[i].position == m then table.remove(meters, i); return true end
    end
    return false
  end,
}

local project = {
  getFileName = function() return "test.svp" end,
  getDuration = function() return 1411200000 end,
  getNumTracks = function() return #tracks end,
  getTrack = function(_, idx) return tracks[idx] end,
  addTrack = function(_, t) tracks[#tracks + 1] = t; return #tracks end,
  removeTrack = function(_, idx) table.remove(tracks, idx) end,
  addNoteGroup = function(_, _) return 1 end,
  getTimeAxis = function() return time_axis end,
  newUndoRecord = function() end,
}

local pending_cb = nil
local finished = false

SV = {
  QUARTER = 705600000,
  getProject = function() return project end,
  getHostInfo = function()
    return { hostVersion = "2.3.1", hostVersionNumber = 131841, osType = "macOS" }
  end,
  create = function(_, kind)
    if kind == "Track" then return new_track("New Track") end
    if kind == "Note" then return new_note() end
    if kind == "NoteGroup" then return new_group() end
    if kind == "NoteGroupReference" then
      local target = nil
      return {
        setTarget = function(_, g) target = g end,
        getTarget = function() return target end,
        isMain = function() return false end,
      }
    end
    error("unknown create kind: " .. tostring(kind))
  end,
  setTimeout = function(_, _, cb) pending_cb = cb end,
  finish = function() finished = true end,
}

dofile("scripts/SynthVServerBridge.lua")
main()

local function call_bridge(id, payload_json)
  local req_path = tmp_dir .. "/requests/pending.json"
  local f = assert(io.open(req_path, "wb"))
  f:write(payload_json)
  f:close()
  assert(pending_cb, "poll callback must be scheduled")
  local cb = pending_cb
  pending_cb = nil
  cb()
  local resp_path = tmp_dir .. "/responses/" .. id .. ".json"
  local rf = assert(io.open(resp_path, "rb"), "response file missing for " .. id)
  local body = rf:read("*all")
  rf:close()
  os.remove(resp_path)
  return body
end

-- 1. get_project
local r1 = call_bridge("r1", '{"id":"r1","action":"get_project","params":{}}')
assert(r1:find('"ok":true', 1, true), "get_project failed: " .. r1)
assert(r1:find('"ticks_per_beat":705600000', 1, true), "ticks_per_beat missing: " .. r1)

-- 2. add_notes with Japanese lyrics + onset=0
local r2 = call_bridge("r2", '{"id":"r2","action":"add_notes","params":{"track_id":1,"group_index":1,"notes":[{"lyrics":"も","onset":0,"duration":705600000,"pitch":60},{"lyrics":"か","onset":705600000,"duration":705600000,"pitch":64}]}}')
assert(r2:find('"ok":true', 1, true), "add_notes failed: " .. r2)
assert(r2:find('"total_notes":2', 1, true), "expected 2 notes: " .. r2)

-- 3. update_notes including onset=0
local r3 = call_bridge("r3", '{"id":"r3","action":"update_notes","params":{"track_id":1,"group_index":1,"notes":[{"note_id":1,"lyrics":"み","onset":0,"pitch":62}]}}')
assert(r3:find('"ok":true', 1, true), "update_notes failed: " .. r3)

-- 4. get_notes verifies Japanese lyrics & pitch
local r4 = call_bridge("r4", '{"id":"r4","action":"get_notes","params":{"track_id":1,"group_index":1}}')
assert(r4:find('"lyrics":"み"', 1, true), "updated Japanese lyrics missing: " .. r4)
assert(r4:find('"pitch":62', 1, true), "updated pitch missing: " .. r4)

-- 5. parameter CRUD
local r5 = call_bridge("r5", '{"id":"r5","action":"set_parameter_points","params":{"track_id":1,"group_index":1,"parameter":"pitchDelta","points":[{"position":0,"value":150.5}],"replace_all":true}}')
assert(r5:find('"ok":true', 1, true), "set_parameter_points failed: " .. r5)
local r6 = call_bridge("r6", '{"id":"r6","action":"get_parameter","params":{"track_id":1,"group_index":1,"parameter":"pitchDelta"}}')
assert(r6:find('150.5', 1, true), "get_parameter missing value: " .. r6)
local r7 = call_bridge("r7", '{"id":"r7","action":"remove_parameter_points","params":{"track_id":1,"group_index":1,"parameter":"pitchDelta","remove_all":true}}')
assert(r7:find('"ok":true', 1, true), "remove_parameter_points failed: " .. r7)

-- 6. remove_notes descending order safety
local r8 = call_bridge("r8", '{"id":"r8","action":"remove_notes","params":{"track_id":1,"group_index":1,"note_ids":[1,2],"clear_all":false}}')
assert(r8:find('"remaining_notes":0', 1, true), "remove_notes should leave 0 notes: " .. r8)

-- 7. track add / update / remove + error on removing last track
local r9 = call_bridge("r9", '{"id":"r9","action":"add_track","params":{"name":"Harmony"}}')
assert(r9:find('"track_id":2', 1, true), "add_track failed: " .. r9)
local r10 = call_bridge("r10", '{"id":"r10","action":"remove_track","params":{"track_id":2}}')
assert(r10:find('"remaining_tracks":1', 1, true), "remove_track failed: " .. r10)
local r11 = call_bridge("r11", '{"id":"r11","action":"remove_track","params":{"track_id":1}}')
assert(r11:find('"ok":false', 1, true) and r11:find('cannot_remove_last_track', 1, true), "removing last track must error cleanly: " .. r11)

-- 8. unknown action does not crash poll loop
local r12 = call_bridge("r12", '{"id":"r12","action":"no_such_action","params":{}}')
assert(r12:find('"ok":false', 1, true) and r12:find('unknown_action', 1, true), "unknown action must return error: " .. r12)

-- 9. clean stop
local sf = assert(io.open(tmp_dir .. "/stop", "wb"))
sf:write("stop\n")
sf:close()
pending_cb()
assert(finished == true, "stop flag must invoke SV:finish()")

print("ALL LUA BRIDGE TESTS PASSED")
