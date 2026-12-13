-- StopSynthVServerBridge.lua
-- Signals SynthVServerBridge.lua to stop cleanly.

local BRIDGE_DIR = os.getenv("SYNTHV_BRIDGE_DIR") or "/tmp/synthv-server"
local STOP_FLAG_PATH = BRIDGE_DIR .. "/stop"

function getClientInfo()
  return {
    name = "Stop Bridge",
    author = "synthv-server",
    category = "SynthV Server",
    versionNumber = 1,
    minEditorVersion = 65540,
  }
end

function main()
  local f = io.open(STOP_FLAG_PATH, "wb")
  if f then
    f:write("stop\n")
    f:close()
  end
  SV:finish()
end
