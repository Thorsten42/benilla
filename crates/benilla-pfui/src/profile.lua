-- The script profiler's globals over the host's records (`pfui_host::profile`): per function,
-- per addon, the handler runs and the event signals, a frame's scripts, and the owner tag the
-- debug tools label objects with. `scriptProfile` is read as the layer installs, so a change
-- takes effect at the next `/reload`.
--
-- Follows ClassicAPI's `profile/Cpu.cpp`, `profile/ScriptTime.cpp` and `profile/FrameTime.cpp`.
local bridge = ...

-- `Addons::ResolveRecord`: a number is an index (outside the list raises), a string a name, the
-- rest the usage error. Returns the resolved name.
local function resolve(addon, usage)
  if tonumber(addon) ~= nil then
    local n = tonumber(addon)
    local index = n >= 0 and math.floor(n) or math.ceil(n)
    local count = GetNumAddOns()
    if index < 1 or index > count then
      error(string.format('AddOn index must be in the range of 1 to %d', count), 0)
    end
    return (GetAddOnInfo(index))
  elseif type(addon) ~= 'string' then
    error(usage, 0)
  end
  return addon
end

-- `GetFunctionCPUUsage(func[, includeSubroutines])`: milliseconds and calls; the inclusive time
-- unless told not to.
function GetFunctionCPUUsage(func, includeSubroutines)
  if type(func) ~= 'function' then
    error('Usage: GetFunctionCPUUsage(function[, includeSubroutines])', 0)
  end
  return bridge.functionUsage(func, includeSubroutines)
end

function UpdateAddOnCPUUsage()
  bridge.updateAddOns()
end

-- `GetAddOnCPUUsage(index or "name")`: the addon's functions' own time as of the last
-- `UpdateAddOnCPUUsage`; an unknown name reads 0.
function GetAddOnCPUUsage(addon)
  local name = resolve(addon, 'Usage: GetAddOnCPUUsage(index or "name")')
  if not name then return 0 end
  return bridge.addOnUsage(name)
end

function ResetCPUUsage()
  bridge.reset()
end

-- `GetScriptCPUUsage()`: the time every handler run took, profiling on.
function GetScriptCPUUsage()
  return bridge.scriptUsage()
end

-- `GetEventCPUUsage([event])`: the time the frames' `OnEvent` runs took and the signals sent.
-- The argument is ignored: every event object's sum.
function GetEventCPUUsage()
  return bridge.eventUsage()
end

-- `GetFrameCPUUsage(frame[, includeChildren])`: the inclusive time and calls of the frame's
-- scripts, its child frames' with them unless told not to.
function GetFrameCPUUsage(frame, includeChildren)
  return bridge.frameUsage(frame, includeChildren)
end

function _classicapi_GcTagOf(value)
  return bridge.tagOf(value)
end
