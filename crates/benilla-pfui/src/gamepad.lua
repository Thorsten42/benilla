-- ClassicAPI's C_GamePad, as the 3.80.2 client has it: 23 functions, on the glue screens too. No
-- gamepad is ever connected here (`pfui_host::gamepad`), so a device's state is nil and its battery
-- unknown, and a vibration, a light and an SDL mapping reach nothing.
--
-- Deviation: the configs and the light colour set from Lua last until the interface reloads and
-- are never saved, because no device here would read them.
--
-- A config merges into the one its id already has, field by field, as `Config::MergeRecord` does; a
-- name of a button, an axis, a stick or a label style that is none of theirs is left out. Argument
-- errors are the generated readers'. They name '?' in the seven functions the newer client runs in a
-- protected call, and the function in the others.
-- Follows ClassicAPI's `gamepad/Api.cpp`, `gamepad/Config.cpp` and `gamepad/Names.cpp`.
local shared = ...
local single, cvar = shared.single, shared.cvar
local floor, getn, insert = math.floor, table.getn, table.insert
local strsub, strfind, strlower, strupper = string.sub, string.find, string.lower, string.upper

local COMBINED, POWER_UNKNOWN = 5, 5
local FLT_MAX = 3.4028234663852886e38
local UINT32 = "outside of expected range 0 to 4294967295"

-- Buttons by their index from 0: the binding names, and the names a config file may use instead.
local BUTTONS = {
  "PADDUP", "PADDRIGHT", "PADDDOWN", "PADDLEFT", "PAD1", "PAD2", "PAD3", "PAD4", "PAD5", "PAD6",
  "PADLSTICK", "PADRSTICK", "PADLSHOULDER", "PADRSHOULDER", "PADLTRIGGER", "PADRTRIGGER",
  "PADLSTICKUP", "PADLSTICKRIGHT", "PADLSTICKDOWN", "PADLSTICKLEFT", "PADRSTICKUP",
  "PADRSTICKRIGHT", "PADRSTICKDOWN", "PADRSTICKLEFT", "PADPADDLE1", "PADPADDLE2", "PADPADDLE3",
  "PADPADDLE4", "PADFORWARD", "PADBACK", "PADSYSTEM", "PADSOCIAL",
}
local BUTTON_CONFIGS = {
  "Up", "Right", "Down", "Left", "Face1", "Face2", "Face3", "Face4", "Face5", "Face6", "LStickIn",
  "RStickIn", "LShoulder", "RShoulder", "LTrigger", "RTrigger", "LStickUp", "LStickRight",
  "LStickDown", "LStickLeft", "RStickUp", "RStickRight", "RStickDown", "RStickLeft", "Paddle1",
  "Paddle2", "Paddle3", "Paddle4", "Forward", "Back", "System", "Social",
}
local AXES = {
  "LStickX", "LStickY", "RStickX", "RStickY", "GStickX", "GStickY", "PStickX", "PStickY",
  "LTrigger", "RTrigger",
}
local STICKS = { "Left", "Right", "Gyro", "Pad", "Movement", "Camera", "Look", "Cursor" }
local STYLES = { "Generic", "Letters", "Reverse", "Shapes" }

-- The index from 1 of `name` in `list`, any case.
local function find(list, name)
  if name == nil then return nil end
  name = strlower(name)
  for i = 1, getn(list) do
    if strlower(list[i]) == name then return i end
  end
end
local function button(name) return find(BUTTONS, name) or find(BUTTON_CONFIGS, name) end

---------------------------------------------------------------------------------------------------
-- argument readers
---------------------------------------------------------------------------------------------------

-- `at` says where a value was read: the function a message names, the stack slot, and the field.
local function bad(at, usage, what)
  if what then usage = what .. " - " .. usage end
  if at.field then usage = "Current Field: [" .. at.field .. "], " .. usage end
  local text = "bad argument #" .. at.slot .. " to '" .. (at.name or "?") .. "' (" .. usage .. ")"
  error(at.name and text or strsub(text, 1, 199), 0)
end
local function number(v)
  local n = tonumber(v)
  if n and n == n then return n end
end
local function uint32(v, at, usage, optional)
  if v == nil then
    if optional then return nil end
    bad(at, usage)
  end
  local n = number(v)
  if not (n and n >= 0 and n <= 4294967295) then bad(at, usage, UINT32) end
  return floor(n)
end
local function finiteFloat(v, at, usage, optional)
  if v == nil then
    if optional then return nil end
    bad(at, usage)
  end
  local n = number(v)
  if not n or n == math.huge or n == -math.huge then bad(at, usage, "must be a finite number") end
  if n < -FLT_MAX or n > FLT_MAX then
    bad(at, usage, "outside of expected range -3.402823e+38 to 3.402823e+38")
  end
  return single(n)
end
-- A string, or a number as its text, up to its first NUL.
local function text(v, at, usage, optional)
  if v == nil and optional then return nil end
  if type(v) ~= "string" and type(v) ~= "number" then bad(at, usage) end
  v = tostring(v)
  local nul = strfind(v, "%z")
  if nul then return strsub(v, 1, nul - 1) end
  return v
end

---------------------------------------------------------------------------------------------------
-- configs
---------------------------------------------------------------------------------------------------

-- The configs set from Lua, each `{ vendor, product, record }`, by vendor and then product.
local configs = {}
local function place(vendor, product)
  for i = 1, getn(configs) do
    local c = configs[i]
    if c.vendor == vendor and c.product == product then return i, c end
    if c.vendor > vendor or c.vendor == vendor and c.product > product then return i end
  end
  return getn(configs) + 1
end

-- A `GamePadConfigID` table's two numbers, 0 for a missing one.
local function configID(id, slot, usage, vendorPath, productPath)
  if type(id) ~= "table" then
    bad({ slot = slot, field = vendorPath and "configID" }, usage)
  end
  local vendor = uint32(id.vendorID, { slot = slot + 1, field = vendorPath or "vendorID" }, usage, true)
  local product =
    uint32(id.productID, { slot = slot + 1, field = productPath or "productID" }, usage, true)
  return vendor or 0, product or 0
end
local function pushID(vendor, product)
  return { vendorID = vendor ~= 0 and vendor or nil, productID = product ~= 0 and product or nil }
end

-- What `new` has replaces what `old` has.
local function take(old, new)
  for key, value in pairs(new) do old[key] = value end
end
local function merge(record, lists)
  for list, entries in pairs(lists) do
    for index, entry in pairs(entries) do
      local old = record[list][index]
      if old then take(old, entry) else record[list][index] = entry end
    end
  end
end

local SET_USAGE = "Usage: C_GamePad.SetConfig(config)"
-- One array of a config: every element read by `fn(element, field)`, where `field(key, read)` reads
-- one of the element's fields.
local function array(config, key, fn)
  local list = config[key]
  if type(list) ~= "table" then bad({ slot = 2, field = key }, SET_USAGE) end
  local i = 1
  while list[i] ~= nil do
    local element = list[i]
    if type(element) ~= "table" then bad({ slot = 3, field = key }, SET_USAGE) end
    fn(function(name, read, required)
      return read(element[name], { slot = 4, field = key .. "," .. name }, SET_USAGE, not required)
    end)
    i = i + 1
  end
end
local function readConfig(config)
  if type(config) ~= "table" then bad({ slot = 1 }, SET_USAGE) end
  local own, out = {}, { rawButtons = {}, rawAxes = {}, axes = {}, sticks = {} }
  local function put(list, index, entry) merge(out, { [list] = { [index] = entry } }) end
  own.comment = text(config.comment, { slot = 2, field = "comment" }, SET_USAGE, true)
  local name = text(config.name, { slot = 2, field = "name" }, SET_USAGE, true)
  own.name = name and strsub(name, 1, 255)
  local vendor, product =
    configID(config.configID, 2, SET_USAGE, "configID,vendorID", "configID,productID")
  own.labelStyle =
    find(STYLES, text(config.labelStyle, { slot = 2, field = "labelStyle" }, SET_USAGE, true))
  array(config, "rawButtonMappings", function(field)
    local raw = field("rawIndex", uint32, true)
    local entry = { button = button(field("button", text)) }
    local axis, value = find(AXES, field("axis", text)), field("axisValue", finiteFloat)
    if axis and value then entry.axis, entry.axisValue = axis, value end
    entry.comment = field("comment", text)
    put("rawButtons", raw, entry)
  end)
  array(config, "rawAxisMappings", function(field)
    local raw = field("rawIndex", uint32, true)
    local entry = { axis = find(AXES, field("axis", text)) }
    entry.comment = field("comment", text)
    put("rawAxes", raw, entry)
  end)
  array(config, "axisConfigs", function(field)
    local axis = find(AXES, field("axis", text, true))
    local entry = {}
    for _, key in ipairs({ "shift", "scale", "deadzone" }) do entry[key] = field(key, finiteFloat) end
    local threshold = field("buttonThreshold", finiteFloat)
    local pos, neg = field("buttonPos", text), field("buttonNeg", text)
    entry.comment = field("comment", text)
    if not axis then return end
    -- The three of the axis's buttons change together.
    if threshold and (pos or neg) then
      entry.buttons = { threshold, button(pos), button(neg) }
    end
    put("axes", axis, entry)
  end)
  array(config, "stickConfigs", function(field)
    local stick = find(STICKS, field("stick", text, true))
    local entry = { axisX = find(AXES, field("axisX", text)), axisY = find(AXES, field("axisY", text)) }
    for _, key in ipairs({ "deadzone", "deadzoneX", "deadzoneY" }) do
      entry[key] = field(key, finiteFloat)
    end
    entry.comment = field("comment", text)
    if stick then put("sticks", stick, entry) end
  end)
  return vendor, product, own, out
end

-- `list`'s entries by index as an array, each made by `fn(entry, index)`.
local function sorted(list, fn)
  local keys, out = {}, {}
  for index in pairs(list) do insert(keys, index) end
  table.sort(keys)
  for i, index in ipairs(keys) do out[i] = fn(list[index], index) end
  return out
end
local function pushRecord(c)
  local record = c.record
  return {
    comment = record.own.comment,
    name = record.own.name ~= "" and record.own.name or nil,
    configID = pushID(c.vendor, c.product),
    labelStyle = STYLES[record.own.labelStyle or 0],
    rawButtonMappings = sorted(record.rawButtons, function(m, raw)
      return {
        rawIndex = raw, button = BUTTONS[m.button or 0], axis = AXES[m.axis or 0],
        axisValue = m.axisValue, comment = m.comment,
      }
    end),
    rawAxisMappings = sorted(record.rawAxes, function(m, raw)
      return { rawIndex = raw, axis = AXES[m.axis or 0], comment = m.comment }
    end),
    axisConfigs = sorted(record.axes, function(a, axis)
      local buttons = a.buttons or {}
      return {
        axis = AXES[axis], shift = a.shift, scale = a.scale, deadzone = a.deadzone,
        buttonThreshold = buttons[1], buttonPos = BUTTONS[buttons[2] or 0],
        buttonNeg = BUTTONS[buttons[3] or 0], comment = a.comment,
      }
    end),
    stickConfigs = sorted(record.sticks, function(s, stick)
      return {
        stick = STICKS[stick], axisX = AXES[s.axisX or 0], axisY = AXES[s.axisY or 0],
        deadzone = s.deadzone, deadzoneX = s.deadzoneX, deadzoneY = s.deadzoneY,
        comment = s.comment,
      }
    end),
  }
end

---------------------------------------------------------------------------------------------------
-- C_GamePad
---------------------------------------------------------------------------------------------------

C_GamePad = C_GamePad or {}
local pad = C_GamePad

-- Whether support is on, and whether it ever was: the config names of the buttons are their binding
-- names from then on.
local everOn = false
local function enabled()
  local value = cvar("GamePadEnable") or "0"
  local on = (tonumber(value) or 0) ~= 0 or strlower(value) == "true"
  everOn = everOn or on
  return on
end
function pad.IsEnabled() return enabled() end
function pad.GetActiveDeviceID()
  local id = tonumber(cvar("GamePadSingleActiveID") or "0") or 0
  return id ~= 0 and id or COMBINED
end
function pad.GetCombinedDeviceID() return COMBINED end
function pad.GetAllDeviceIDs() return {} end

function pad.GetAllConfigIDs()
  local out = {}
  for i = 1, getn(configs) do out[i] = pushID(configs[i].vendor, configs[i].product) end
  return out
end
function pad.GetConfig(id)
  local _, c = place(configID(id, 1, "Usage: local config = C_GamePad.GetConfig(configID)"))
  return c and pushRecord(c) or nil
end
function pad.SetConfig(config)
  local vendor, product, own, lists = readConfig(config)
  local at, c = place(vendor, product)
  if not c then
    c = {
      vendor = vendor, product = product,
      record = { own = {}, rawButtons = {}, rawAxes = {}, axes = {}, sticks = {} },
    }
    insert(configs, at, c)
  end
  take(c.record.own, own)
  merge(c.record, lists)
end
function pad.DeleteConfig(id)
  local at, c = place(configID(id, 1, "Usage: C_GamePad.DeleteConfig(configID)"))
  if c then table.remove(configs, at) end
end
function pad.ApplyConfigs() end

function pad.GetDeviceMappedState(id)
  uint32(id, { slot = 1 }, "Usage: local state = C_GamePad.GetDeviceMappedState([deviceID])", true)
  return nil
end
function pad.GetDeviceRawState(id)
  uint32(id, { slot = 1 }, "Usage: local rawState = C_GamePad.GetDeviceRawState(deviceID)")
  return nil
end
function pad.GetPowerLevel(id)
  uint32(id, { name = "GetPowerLevel", slot = 1 },
    "Usage: local powerLevel = C_GamePad.GetPowerLevel([deviceID])", true)
  return POWER_UNKNOWN
end

-- The light's colour, 8 bits a channel; black until one is set, as no device ever took the
-- faction's.
local light
function pad.GetLedColor()
  local out = {}
  local mixin = rawget(getfenv(0), "ColorMixin")
  if type(mixin) == "table" then take(out, mixin) end
  local scale = single(0.003921569)
  for i, key in ipairs({ "r", "g", "b" }) do out[key] = single((light and light[i] or 0) * scale) end
  return out
end
function pad.SetLedColor(color)
  local channels = {}
  for i, key in ipairs({ "r", "g", "b" }) do
    local n = type(color) == "table" and number(color[key])
    if not (n and n >= -FLT_MAX and n <= FLT_MAX) then
      bad({ name = "SetLedColor", slot = 1 }, "Usage: C_GamePad.SetLedColor(color)")
    end
    n = single(n)
    channels[i] = floor(single(single(math.max(0, math.min(1, n)) * 255) + 0.5))
  end
  light = channels
end
function pad.ClearLedColor() light = nil end

function pad.SetVibration(kind, intensity)
  local usage = "Usage: C_GamePad.SetVibration(vibrationType, intensity)"
  text(kind, { name = "SetVibration", slot = 1 }, usage)
  finiteFloat(intensity, { name = "SetVibration", slot = 2 }, usage)
end
function pad.StopVibration() end
-- The platform is a number whose low byte is 0 or 1.
function pad.AddSDLMapping(platform, mapping)
  local usage = "Usage: local success = C_GamePad.AddSDLMapping(platform, mapping)"
  local n = number(platform)
  if not n or math.mod(math.mod(n < 0 and math.ceil(n) or floor(n), 256) + 256, 256) > 1 then
    bad({ name = "AddSDLMapping", slot = 1 }, usage)
  end
  text(mapping, { name = "AddSDLMapping", slot = 2 }, usage)
  return false
end

function pad.ButtonBindingToIndex(name)
  name = text(name, { name = "ButtonBindingToIndex", slot = 1 },
    "Usage: local buttonIndex = C_GamePad.ButtonBindingToIndex(bindingName)")
  local at = strupper(strsub(name, 1, 3)) == "PAD" and find(BUTTONS, name)
  return at and at - 1 or nil
end
-- An index is compared on its low byte: 256 is the first again.
local function named(name, argument, result, list)
  local usage = "Usage: local " .. result .. " = C_GamePad." .. name .. "(" .. argument .. ")"
  pad[name] = function(index)
    index = uint32(index, { name = name, slot = 1 }, usage)
    return (type(list) == "function" and list() or list)[math.mod(index, 256) + 1]
  end
end
named("ButtonIndexToBinding", "buttonIndex", "bindingName", BUTTONS)
named("ButtonIndexToConfigName", "buttonIndex", "configName", function()
  enabled()
  return everOn and BUTTONS or BUTTON_CONFIGS
end)
named("AxisIndexToConfigName", "axisIndex", "configName", AXES)
named("StickIndexToConfigName", "stickIndex", "configName", STICKS)
