-- The modern frame methods: SetSize/GetSize, SetShown, HookScript (over `secure.lua`'s hook
-- wrapper), SetFormattedText, RegisterUnitEvent with its unit filters.
-- Follows ClassicAPI's `frame/Modern.cpp`, `frame/UnitEvent.cpp`, `frame/FormattedText.cpp` and
-- `frame/ScriptBindings.cpp`.
local native, unitEventName, hasFont, wrap, bindings, dispatchState = ...
-- pfUI replaces the global error function with a chat printer after this installs.
local error, type, tostring, select, pcall, format = error, type, tostring, select, pcall,
  string.format
local strlower, strfind = string.lower, string.find
local methods = {}
local filters = setmetatable({}, { __mode = 'k' })
methods.filters = filters
local register = native.RegisterEvent
local unregister = native.UnregisterEvent
local unregisterAll = native.UnregisterAllEvents

-- A number counts as a string and a numeric string as a number, as lua_isstring and
-- lua_isnumber take them.
local function isString(v) return type(v) == 'string' or type(v) == 'number' end
local function isNumber(v) return tonumber(v) ~= nil end

-- The name a client error shows: the object's, else "<unnamed>" (`ObjectDisplayName`).
local function displayName(self) return self:GetName() or '<unnamed>' end

-- Unit filters ------------------------------------------------------------------------------------

-- The unit-token table, with ClassicAPI's own (pettarget, markN, totemN).
local SINGLE = {}
for _, t in ipairs({ 'player', 'pet', 'vehicle', 'mouseover', 'target', 'targettarget',
  'softenemy', 'softfriend', 'softinteract', 'focus', 'focustarget', 'anytarget', 'anyinteract',
  'anyleftinteract', 'anyenemy', 'anyfriend', 'npc', 'questnpc', 'pettarget' }) do
  SINGLE[t] = true
end
local NUMBERED = { raid = 40, raidpet = 40, party = 4, partypet = 4, nameplate = 150, boss = 5,
  arena = 5, arenapet = 5, spectateda = 15, spectatedb = 15, spectatedpeta = 15,
  spectatedpetb = 15, commentator = 30, mark = 8, totem = 4 }

-- The table's name for `s` (lowercase), or nil when `s` is not a token: a numbered family takes
-- 1..count with no leading zero.
local function canonicalToken(s)
  s = strlower(tostring(s))
  if SINGLE[s] then return s end
  local _, _, prefix, digits = strfind(s, '^(%a+)([1-9]%d*)$')
  local count = prefix and NUMBERED[prefix]
  if count and string.len(digits) <= 3 and tonumber(digits) <= count then
    return prefix .. tonumber(digits)
  end
end

-- "<name>:RegisterUnitEvent(): <message>", the frame's name, else its type.
local function unitEventError(self, message)
  error((self:GetName() or self:GetObjectType()) .. ':RegisterUnitEvent(): ' .. message, 0)
end

local function sameUnits(a, b)
  if table.getn(a) ~= table.getn(b) then return false end
  for i = 1, table.getn(a) do if a[i] ~= b[i] then return false end end
  return true
end

-- One unit list per registration, overwritten by every register: no valid unit makes it plain.
-- True when the call made the registration or changed its units.
function methods:RegisterUnitEvent(kind, ...)
  if not isString(kind) then
    unitEventError(self, 'Usage: ("event", "unit1" [,"unit2", "unit3", "unit4"])')
  end
  kind = tostring(kind)
  -- Units from the third argument up to the first that is not a string or number; unknown
  -- tokens are dropped.
  local units = {}
  for i = 1, select('#', ...) do
    local unit = select(i, ...)
    if not isString(unit) then break end
    local token = canonicalToken(unit)
    if token then table.insert(units, token) end
  end
  local canonical = unitEventName(kind)
  if table.getn(units) > 0 and not canonical then
    unitEventError(self, 'Attempt to register unknown event "' .. kind .. '"')
  end
  -- The engine matches an event name without case.
  kind = canonical or kind
  local wasRegistered = self:IsEventRegistered(kind)
  local editsBefore = dispatchState(kind)
  register(self, kind)
  -- While its event is handed out the register waits, or cancelled a waiting removal: a known one.
  local edits, dispatching = dispatchState(kind)
  local registered = self:IsEventRegistered(kind)
  if not registered and not dispatching then
    unitEventError(self, 'Attempt to register unknown event "' .. kind .. '"')
  end
  local changed = registered and not wasRegistered or edits ~= editsBefore
  local key = canonical or kind
  local events = filters[self]
  local existing = events and events[key]
  if table.getn(units) == 0 then
    if existing then events[key] = nil; changed = true end
  elseif not existing or not sameUnits(existing, units) then
    if not events then events = {}; filters[self] = events end
    events[key] = units
    changed = true
  end
  return changed
end

-- A plain register makes the registration plain.
function methods:RegisterEvent(kind)
  register(self, kind)
  local events = filters[self]
  if events and isString(kind) then events[unitEventName(tostring(kind)) or kind] = nil end
end

function methods:UnregisterEvent(kind)
  unregister(self, kind)
  local events = filters[self]
  if events and isString(kind) then events[unitEventName(tostring(kind)) or kind] = nil end
end

function methods:UnregisterAllEvents()
  unregisterAll(self)
  filters[self] = nil
end

-- Size and visibility -------------------------------------------------------------------------------

function methods:SetSize(width, height)
  if not isNumber(width) or not isNumber(height) then
    error('Usage: region:SetSize(width, height)', 0)
  end
  self:SetWidth(width)
  self:SetHeight(height)
end

-- `ignoreRect` reaches the host's GetWidth/GetHeight, which answer only the set size with it.
function methods:GetSize(ignoreRect)
  return self:GetWidth(ignoreRect), self:GetHeight(ignoreRect)
end

function methods:SetShown(shown)
  if shown then self:Show() else self:Hide() end
end

-- SetFormattedText ------------------------------------------------------------------------------------

-- The format runs through the string library's own format, captured here, never through a
-- replaced `string.format`; its error is raised as is.
local function formatted(fmt, ...)
  local ok, text = pcall(format, fmt, ...)
  if not ok then error(text, 0) end
  return text or ''
end

function methods.FontStringSetFormattedText(self, fmt, ...)
  if type(self) ~= 'table' or not isString(fmt) then
    error('Usage: fontstring:SetFormattedText("format"[, ...])', 0)
  end
  if not hasFont(self) then
    error(displayName(self) .. ':SetFormattedText(): Font not set', 0)
  end
  self:SetText(formatted(fmt, ...))
end

function methods.ButtonSetFormattedText(self, fmt, ...)
  if type(self) ~= 'table' or not isString(fmt) then
    error('Usage: button:SetFormattedText("format"[, ...])', 0)
  end
  self:SetText(formatted(fmt, ...))
end

-- Hooks ---------------------------------------------------------------------------------------------

-- No handler: the hook becomes the handler. Otherwise the wrapper over (old, hook). A binding type
-- other than the frame's own (1) hooks the handler its frame type runs before (0) or after (2) it,
-- and answers false when there is none.
function methods:HookScript(kind, hook, bindingType)
  if not isString(kind) or type(hook) ~= 'function' then
    error(displayName(self) ..
      ':HookScript(): Usage: ("frameScriptTypeName", function[, bindingType])', 0)
  end
  kind = tostring(kind)
  if not self:HasScript(kind) then
    error(displayName(self) .. ':HookScript(): Doesn\'t have a "' .. kind .. '" script', 0)
  end
  local binding = bindings.binding(bindingType)
  if binding ~= 1 then return bindings.hook(self, kind, binding, hook, wrap) end
  local old = self:GetScript(kind)
  if type(old) == 'function' then
    self:SetScript(kind, wrap(old, hook))
  else
    self:SetScript(kind, hook)
  end
  return true
end

return methods
