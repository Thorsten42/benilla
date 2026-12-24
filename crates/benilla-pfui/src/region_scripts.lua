-- Scripts on textures and font strings, as the 3.80.2 client has them: `region:SetScript`,
-- `GetScript`, `HookScript` and `HasScript` over eight scripts, OnLoad, OnShow, OnHide, OnEnter,
-- OnLeave, OnMouseDown, OnMouseUp and OnMouseWheel; any other name raises `%s doesn't have a "%s"
-- script`, as a frame's do. SetScript takes a function or nil and turns no input on. A region has
-- only the extrinsic binding, so a GetScript or HookScript naming another answers nil or false.
-- The engine reads a handler through the returned `handlerOf(region, script)` and runs it as a
-- frame's script (`pfui_host::region_input`): the pointer's enter, leave, press, release and
-- wheel, the show walk's OnShow and OnHide, and the XML loader's OnLoad. `broken` is what an XML
-- handler that does not compile leaves in its slot.
-- Follows ClassicAPI's `frame/RegionScripts.cpp`.
local tables, wrap, follow, broken = ...
local error, type, tostring, tonumber, ipairs = error, type, tostring, tonumber, ipairs
local strlower, floor = string.lower, math.floor

local NAMES = {
  onload = 'OnLoad', onshow = 'OnShow', onhide = 'OnHide', onenter = 'OnEnter',
  onleave = 'OnLeave', onmousedown = 'OnMouseDown', onmouseup = 'OnMouseUp',
  onmousewheel = 'OnMouseWheel',
}
local handlers = setmetatable({}, { __mode = 'k' })

local function isString(v) return type(v) == 'string' or type(v) == 'number' end
local function displayName(self) return self:GetName() or '<unnamed>' end
local function slot(name) return NAMES[strlower(tostring(name))] end
-- A binding type as the engine reads it: none is the extrinsic one (1), a number its low byte, one
-- out of the int32 range none at all.
local function binding(v)
  local n = tonumber(v)
  if not n then return 1 end
  if not (n >= -2147483648 and n <= 2147483647) then return -1 end
  if n >= 0 then n = floor(n) else n = -floor(-n) end
  return n - floor(n / 256) * 256
end
local function noScript(self, name)
  error(displayName(self) .. ' doesn\'t have a "' .. tostring(name) .. '" script', 0)
end

for _, methods in ipairs({ tables.texture, tables.fontstring }) do
  function methods:HasScript(name)
    if not isString(name) then error('Usage: ' .. displayName(self) .. ':HasScript("type")', 0) end
    if slot(name) then return 1 end
    return nil
  end
  function methods:GetScript(name, bindingType)
    if not isString(name) then error('Usage: ' .. displayName(self) .. ':GetScript("type")', 0) end
    local key = slot(name)
    if not key then noScript(self, name) end
    if binding(bindingType) ~= 1 then return nil end
    local own = handlers[self]
    local handler = own and own[key]
    -- A failed compile's slot answers nil, as a frame's does (`0x7748b9`).
    if handler == broken then return nil end
    return handler
  end
  function methods:SetScript(name, handler)
    if not isString(name) or (type(handler) ~= 'function' and handler ~= nil) then
      error('Usage: ' .. displayName(self) .. ':SetScript("type", function)', 0)
    end
    local key = slot(name)
    if not key then noScript(self, name) end
    local own = handlers[self]
    if not own then
      own = {}
      handlers[self] = own
    end
    if key == 'OnShow' or key == 'OnHide' then
      local other = own[key == 'OnShow' and 'OnHide' or 'OnShow']
      follow(self, handler ~= nil or other ~= nil)
    end
    own[key] = handler
  end
  function methods:HookScript(name, hook, bindingType)
    if not isString(name) or type(hook) ~= 'function' then
      error(displayName(self) ..
        ':HookScript(): Usage: ("frameScriptTypeName", function[, bindingType])', 0)
    end
    local key = slot(name)
    if not key then
      error(displayName(self) .. ':HookScript(): Doesn\'t have a "' .. tostring(name) .. '" script', 0)
    end
    if binding(bindingType) ~= 1 then return false end
    local old = self:GetScript(key)
    if type(old) == 'function' then
      self:SetScript(key, wrap(old, hook))
    else
      self:SetScript(key, hook)
    end
    return true
  end
end

return function(region, script)
  local own = handlers[region]
  return own and own[script]
end
