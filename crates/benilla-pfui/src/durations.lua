-- ClassicAPI's duration objects (`C_DurationUtil`), their text bindings, the numeric formatter
-- (`C_StringUtil.CreateNumericRuleFormatter`), timer status bars and eased fills, and the
-- `Unit*Duration`/`GetTotemDuration` getters. The chunk returns its per-frame pass, which the
-- host runs after the frame's OnUpdate walk, beside C_Timer's: enabled bindings write their text,
-- timer and easing bars move their fill. The fill a bar shows apart from its value is the
-- engine's `set_display`.
-- Follows ClassicAPI's `text/NumericFormatter.cpp`, `duration/Object.cpp`,
-- `duration/TextBinding.cpp` and `statusbar/Display.cpp`.
local tables, engine = ...
local statusbar = tables.statusbar

local function finite(n) return type(n) == "number" and n == n and n ~= math.huge and n ~= -math.huge end
-- The remainder with the sign of the dividend, as C's fmod gives it.
local function fmod(a, b)
  local q = a / b
  if q >= 0 then q = math.floor(q) else q = math.ceil(q) end
  return a - b * q
end
local function strict(kind)
  return function() error("Attempt to modify a " .. kind, 0) end
end


---------------------------------------------------------------------------------------------------
-- Numeric formatter
---------------------------------------------------------------------------------------------------
-- Follows ClassicAPI's `text/NumericFormatter.cpp` (3.80.2's): breakpoints kept largest threshold
-- first (a new one after every one with the same or a larger threshold); FormatNumber takes the
-- first with threshold <= value, else "%.14g"; its step snaps the value, min and max clamp it, and
-- each component divides by div > 0, takes fmod by mod > 0 and snaps by its own step.
local NEAREST, UP, DOWN = 0, 1, 2
local breakpointsOf = setmetatable({}, { __mode = "k" })
local addressOf = setmetatable({}, { __mode = "k" })

-- `Snap`: r = fmod(x, step); Nearest adds a step when r >= step / 2, Up when r > 0, Down never,
-- and each takes r off, so a negative value moves toward zero.
local function snap(x, step, rounding)
  if not (step > 0) then return x end
  local r = fmod(x, step)
  if rounding == NEAREST then
    if step * 0.5 <= r then return x - r + step end
    return x - r
  elseif rounding == UP then
    if r > 0 then return x - r + step end
    return x - r
  elseif rounding == DOWN then
    return x - r
  end
  return x
end

local function usageError(slot, usage) error("bad argument #" .. slot .. " to '?' (Usage: " .. usage .. ")", 0) end
local function fieldError(slot, path, usage, notFinite)
  error("bad argument #" .. slot .. " to '?' (Current Field: [" .. path .. "], "
    .. (notFinite and "must be a finite number - " or "") .. "Usage: " .. usage .. ")", 0)
end
-- t[key] as a finite number: nil when missing, false when wrong.
local function readNumber(t, key)
  local v = t[key]
  if v == nil then return nil end
  local n = tonumber(v)
  if not n or not finite(n) then return false end
  return n
end
-- An Enum.NumericRuleFormatRounding value: truncated, 0 to 2; nil keeps the default.
local function readRounding(t)
  local v = t.rounding
  if v == nil then return NEAREST end
  local n = tonumber(v)
  if not n then return false end
  n = n >= 0 and math.floor(n) or math.ceil(n)
  if n < 0 or n > DOWN then return false end
  return n
end
-- A breakpoint, or false with the failing field's path and whether it was a number's.
local function readBreakpoint(t)
  if type(t) ~= "table" then return false end
  local bp = { components = {} }
  local v = readNumber(t, "threshold")
  if v == false then return false, "threshold", true end
  if v == nil then return false, "threshold" end
  bp.threshold = v
  v = readNumber(t, "step")
  if v == false then return false, "step", true end
  bp.step = v or 0
  v = readRounding(t)
  if v == false then return false, "rounding" end
  bp.rounding = v
  for _, key in ipairs({ "min", "max" }) do
    v = readNumber(t, key)
    if v == false then return false, key, true end
    bp[key] = v
  end
  local format = t.format
  if type(format) ~= "string" and type(format) ~= "number" then return false, "format" end
  format = tostring(format)
  local nul = string.find(format, "%z")
  bp.format = nul and string.sub(format, 1, nul - 1) or format
  local list = t.components
  if list ~= nil and type(list) ~= "table" then return false, "components" end
  local i = 1
  while list and list[i] ~= nil do
    local c = list[i]
    if type(c) ~= "table" then return false, "components" end
    local entry = {}
    for _, key in ipairs({ "div", "mod", "step" }) do
      v = readNumber(c, key)
      if v == false then return false, "components," .. key, true end
      entry[key] = v or 0
    end
    v = readRounding(c)
    if v == false then return false, "components,rounding" end
    entry.rounding = v
    table.insert(bp.components, entry)
    i = i + 1
  end
  return bp
end
-- After every breakpoint with the same or a larger threshold.
local function insertSorted(list, bp)
  local at = table.getn(list) + 1
  for i, other in ipairs(list) do
    if other.threshold < bp.threshold then at = i; break end
  end
  table.insert(list, at, bp)
end

local Formatter = {}
local FormatterMeta = {
  __index = Formatter,
  __newindex = function(self, key, value)
    if Formatter[key] ~= nil then error("Attempted to assign to read-only key " .. tostring(key), 0) end
    rawset(self, key, value)
  end,
  __tostring = function(self) return "NumericRuleFormatter: " .. (addressOf[self] or "?") end,
  __metatable = false,
}
local function newFormatter(list)
  local formatter = {}
  local _, _, address = string.find(tostring(formatter), "^table: (.*)$")
  setmetatable(formatter, FormatterMeta)
  breakpointsOf[formatter] = list or {}
  addressOf[formatter] = address
  return formatter
end
local function own(self, usage)
  local list = breakpointsOf[self]
  if not list then usageError(1, usage) end
  return list
end
function Formatter:AddBreakpoint(bp)
  local usage = "self:AddBreakpoint(breakpoint)"
  local list = own(self, usage)
  local read, path, notFinite = readBreakpoint(bp)
  if not read then
    if path then fieldError(3, path, usage, notFinite) end
    usageError(2, usage)
  end
  insertSorted(list, read)
end
function Formatter:SetBreakpoints(bps)
  local usage = "self:SetBreakpoints(breakpoints)"
  local list = own(self, usage)
  if type(bps) ~= "table" then usageError(2, usage) end
  local new, i = {}, 1
  while bps[i] ~= nil do
    local read, path, notFinite = readBreakpoint(bps[i])
    if not read then
      if path then fieldError(4, path, usage, notFinite) end
      usageError(3, usage)
    end
    insertSorted(new, read)
    i = i + 1
  end
  for k = table.getn(list), 1, -1 do table.remove(list, k) end
  for _, bp in ipairs(new) do table.insert(list, bp) end
end
function Formatter:ClearBreakpoints()
  local list = own(self, "self:ClearBreakpoints()")
  for i = table.getn(list), 1, -1 do table.remove(list, i) end
end
function Formatter:GetBreakpoints()
  local out = {}
  for i, bp in ipairs(own(self, "local breakpoints = self:GetBreakpoints()")) do
    local copy = { threshold = bp.threshold, step = bp.step, rounding = bp.rounding, min = bp.min,
      max = bp.max, format = bp.format, components = {} }
    for j, c in ipairs(bp.components) do
      copy.components[j] = { div = c.div, mod = c.mod, step = c.step, rounding = c.rounding }
    end
    out[i] = copy
  end
  return out
end
-- The breakpoints, not the fields.
function Formatter:Copy()
  local list = {}
  for i, bp in ipairs(own(self, "local copy = self:Copy()")) do list[i] = bp end
  return newFormatter(list)
end
-- The text for a finite value, or false and the format error.
local function formatValue(list, n)
  local chosen
  for _, bp in ipairs(list) do
    if bp.threshold <= n then chosen = bp; break end
  end
  if not chosen then return true, string.format("%.14g", n) end
  local value = snap(n, chosen.step, chosen.rounding)
  if chosen.min and not (chosen.min <= value) then value = chosen.min end
  if chosen.max and not (value <= chosen.max) then value = chosen.max end
  if table.getn(chosen.components) > 0 then
    local values = {}
    for i, c in ipairs(chosen.components) do
      local v = value
      if c.div > 0 then v = v / c.div end
      if c.mod > 0 then v = fmod(v, c.mod) end
      values[i] = snap(v, c.step, c.rounding)
    end
    return pcall(string.format, chosen.format, unpack(values))
  end
  return pcall(string.format, chosen.format, value)
end
function Formatter:FormatNumber(number)
  local usage = "local formatted = self:FormatNumber(number)"
  local list = own(self, usage)
  local n = tonumber(number)
  if n == nil then usageError(2, usage) end
  if not finite(n) then error("bad argument #2 to '?' (must be a finite number - Usage: " .. usage .. ")", 0) end
  local ok, text = formatValue(list, n)
  if not ok then error("NumericFormatter:FormatNumber(): " .. tostring(text), 0) end
  return text
end

C_StringUtil = C_StringUtil or {}
function C_StringUtil.CreateNumericRuleFormatter() return newFormatter() end
local function isFormatter(value) return type(value) == "table" and breakpointsOf[value] ~= nil end

---------------------------------------------------------------------------------------------------
-- Duration objects
---------------------------------------------------------------------------------------------------
-- Follows ClassicAPI's `duration/Object.cpp` (3.80.2's LuaDurationObject): times are whole
-- milliseconds in 32 bits, an argument truncated and wrapped past 2^32, compares unsigned. A span
-- is empty, from a start, from an end, or a start and an end; the first two keep a duration and a
-- mod rate stored as given. Base time divides the duration by the rate (0 reads as 1), keeping the
-- start of a span from a start and the end of a span from an end. Two Lua values on one span
-- compare equal; a copy is independent.
local TWO32 = 4294967296
local EMPTY, FROM_START, FROM_END, SPAN = 0, 1, 2, 3
local function u32(x)
  x = fmod(x, TWO32)
  if x < 0 then x = x + TWO32 end
  return x
end
local function trunc(x) if x >= 0 then return math.floor(x) end return math.ceil(x) end
local function nowMs() return u32(math.floor(GetTime() * 1000 + 0.5)) end

local spanOf = setmetatable({}, { __mode = "k" })
local Duration = {}
local DurationMeta = { __index = Duration, __newindex = strict("duration object"), __metatable = false }
DurationMeta.__eq = function(a, b) return spanOf[a] ~= nil and spanOf[a] == spanOf[b] end
local function wrap(span)
  local object = setmetatable({}, DurationMeta)
  spanOf[object] = span
  addressOf[object] = string.sub(tostring({}), 8)
  return object
end
DurationMeta.__tostring = function(self) return "LuaDurationObject: " .. (addressOf[self] or "?") end
local function newSpan() return { form = EMPTY, a = 0, b = 0, rate = 1 } end
local function set(s, form, a, b, rate) s.form, s.a, s.b, s.rate = form, a, b, rate end
local function isDuration(value) return type(value) == "table" and spanOf[value] ~= nil end
local function self_(self, usage)
  local s = isDuration(self) and spanOf[self]
  if not s then usageError(1, usage) end
  return s
end
-- A finite number of seconds as ms: truncated, wrapping past 2^32.
local function time(x, slot, usage)
  if not finite(x) then usageError(slot, usage) end
  return u32(trunc(x * 1000))
end
-- 1 when nil, else any finite number: zero and negative rates too.
local function rateArg(x, slot, usage)
  if x == nil then return 1 end
  if type(x) ~= "number" then usageError(slot, usage) end
  if not finite(x) then
    error("bad argument #" .. slot .. " to '?' (must be a finite number - Usage: " .. usage .. ")", 0)
  end
  return x
end
-- An Enum.DurationTimeModifier: nil is RealTime; a number's low byte, at most BaseTime.
local function modifierArg(x, slot, usage)
  if x == nil then return 0 end
  if type(x) == "number" and x > -2147483649 and x < 2147483648 then
    local byte = u32(trunc(x)) - 256 * math.floor(u32(trunc(x)) / 256)
    if byte <= 1 then return byte end
  end
  usageError(slot, usage)
end

-- The duration in base time: (int)(ms * 0.001 / rate * 1000), a rate of 0 read as 1.
local function scaled(s)
  local rate = s.rate == 0 and 1 or s.rate
  return u32(trunc(s.b * 0.001 / rate * 1000))
end
local function length(s, m) if m == 1 then return scaled(s) end return s.b end
local function startOf(s, m)
  if s.form == FROM_START or s.form == SPAN then return s.a end
  if s.form == FROM_END then return u32(s.a - length(s, m)) end
  return 0
end
local function endOf(s, m)
  if s.form == FROM_START then return u32(s.a + length(s, m)) end
  if s.form == FROM_END then return s.a end
  if s.form == SPAN then return s.b end
  return 0
end
local function totalOf(s, m)
  if s.form == FROM_START or s.form == FROM_END then return length(s, m) end
  if s.form == SPAN then return s.b - s.a end
  return 0
end
local function remainingOf(s, m, now)
  local a, e = startOf(s, m), endOf(s, m)
  if a < e and now < e then
    if a < now then return e - now end
    return totalOf(s, m)
  end
  return 0
end
local function elapsedOf(s, m, now)
  local a, e = startOf(s, m), endOf(s, m)
  if a < e and a < now then
    if now < e then return now - a end
    return totalOf(s, m)
  end
  return 0
end
local function remainingPct(s, m, now)
  local t = totalOf(s, m)
  if t == 0 then return 0 end
  return remainingOf(s, m, now) / t
end
local function elapsedPct(s, m, now)
  local t = totalOf(s, m)
  if t == 0 then return 1 end
  return elapsedOf(s, m, now) / t
end

function Duration:SetTimeFromStart(startTime, duration, rate)
  local usage = "self:SetTimeFromStart(startTime, duration [, modRate])"
  local s = self_(self, usage)
  set(s, FROM_START, time(startTime, 2, usage), time(duration, 3, usage), rateArg(rate, 4, usage))
end
function Duration:SetTimeFromEnd(endTime, duration, rate)
  local usage = "self:SetTimeFromEnd(endTime, duration [, modRate])"
  local s = self_(self, usage)
  set(s, FROM_END, time(endTime, 2, usage), time(duration, 3, usage), rateArg(rate, 4, usage))
end
-- An end before the start is the start.
function Duration:SetTimeSpan(startTime, endTime)
  local usage = "self:SetTimeSpan(startTime, endTime)"
  local s = self_(self, usage)
  local a, b = time(startTime, 2, usage), time(endTime, 3, usage)
  set(s, SPAN, a, b < a and a or b, 1)
end
function Duration:Reset() set(self_(self, "self:Reset()"), EMPTY, 0, 0, 1) end
function Duration:SetToDefaults() set(self_(self, "self:SetToDefaults()"), EMPTY, 0, 0, 1) end
function Duration:Assign(other)
  local usage = "self:Assign(other)"
  local s = self_(self, usage)
  if not isDuration(other) then usageError(2, usage) end
  local o = spanOf[other]
  set(s, o.form, o.a, o.b, o.rate)
end
local function query(usage, answer)
  return function(self, modifier)
    local s = self_(self, usage)
    return answer(s, modifierArg(modifier, 2, usage), nowMs())
  end
end
Duration.GetStartTime = query("local startTime = self:GetStartTime([modifier])",
  function(s, m) return startOf(s, m) * 0.001 end)
Duration.GetEndTime = query("local endTime = self:GetEndTime([modifier])",
  function(s, m) return endOf(s, m) * 0.001 end)
Duration.GetTotalDuration = query("local totalDuration = self:GetTotalDuration([modifier])",
  function(s, m) return totalOf(s, m) * 0.001 end)
Duration.GetElapsedDuration = query("local elapsedDuration = self:GetElapsedDuration([modifier])",
  function(s, m, now) return elapsedOf(s, m, now) * 0.001 end)
Duration.GetRemainingDuration = query("local remainingDuration = self:GetRemainingDuration([modifier])",
  function(s, m, now) return remainingOf(s, m, now) * 0.001 end)
Duration.GetElapsedPercent = query("local elapsedPercent = self:GetElapsedPercent([modifier])", elapsedPct)
Duration.GetRemainingPercent = query("local remainingPercent = self:GetRemainingPercent([modifier])", remainingPct)
Duration.HasStarted = query("local hasStarted = self:HasStarted([modifier])",
  function(s, m, now) return startOf(s, m) <= now end)
Duration.HasExpired = query("local hasExpired = self:HasExpired([modifier])",
  function(s, m, now) return endOf(s, m) <= now end)
Duration.IsActive = query("local isActive = self:IsActive([modifier])",
  function(s, m, now) return startOf(s, m) <= now and now < endOf(s, m) end)
function Duration:IsZero() return totalOf(self_(self, "local isZero = self:IsZero()"), 0) == 0 end
-- The stored rate of a span with a duration, else 1.
function Duration:GetModRate()
  local s = self_(self, "local modRate = self:GetModRate()")
  if s.form == FROM_START or s.form == FROM_END then return s.rate end
  return 1
end
function Duration:Copy()
  local s = self_(self, "local copy = self:Copy()")
  local copy = newSpan()
  set(copy, s.form, s.a, s.b, s.rate)
  return wrap(copy)
end
function Duration:GetClockTime() self_(self, "local clockTime = self:GetClockTime()"); return nowMs() * 0.001 end
function Duration:GetClock() self_(self, "local clock = self:GetClock()"); return nil end
function Duration:HasSecretValues() self_(self, "local hasSecretValues = self:HasSecretValues()"); return false end

-- A property's value, as the text bindings and the Format* methods read it.
local Property = Enum.DurationTextBindingProperty
local function sample(s, property, m)
  local now = nowMs()
  if property == Property.RemainingDuration then return remainingOf(s, m, now) * 0.001 end
  if property == Property.RemainingPercent then return remainingPct(s, m, now) end
  if property == Property.ElapsedDuration then return elapsedOf(s, m, now) * 0.001 end
  if property == Property.ElapsedPercent then return elapsedPct(s, m, now) end
  if property == Property.TotalDuration then return totalOf(s, m) * 0.001 end
  if property == Property.StartTime then return startOf(s, m) * 0.001 end
  return endOf(s, m) * 0.001
end

local function formatWith(method, property)
  local usage = "local formatted = self:" .. method .. "(formatter [, modifier])"
  Duration[method] = function(self, formatter, modifier)
    local s = self_(self, usage)
    if not isFormatter(formatter) then usageError(2, usage) end
    local m = modifierArg(modifier, 3, usage)
    local ok, text = formatValue(breakpointsOf[formatter], sample(s, property, m))
    if not ok then error("LuaDurationObject:" .. method .. "(): " .. tostring(text), 0) end
    return text
  end
end
formatWith("FormatElapsedDuration", Property.ElapsedDuration)
formatWith("FormatRemainingDuration", Property.RemainingDuration)
formatWith("FormatTotalDuration", Property.TotalDuration)

C_DurationUtil = C_DurationUtil or {}
function C_DurationUtil.CreateDuration() return wrap(newSpan()) end

-- A cast's or channel's span by start and end, from the millisecond times C_Spell gives, with no
-- mod rate; nothing without one. Each call is a new object holding the span of its call.
local function castDuration(info, unit)
  local name, _, _, startMs, endMs = info(unit)
  if not name or not startMs or not endMs then return end
  local a, b = u32(trunc(startMs)), u32(trunc(endMs))
  local s = newSpan()
  set(s, SPAN, a, b < a and a or b, 1)
  return wrap(s)
end
function UnitCastingDuration(unit) return castDuration(C_Spell.UnitCastingInfo, unit) end
function UnitChannelDuration(unit) return castDuration(C_Spell.UnitChannelInfo, unit) end
-- The slot's active totem from its spawn for its full duration, unrounded (the slot's own
-- milliseconds, not GetTotemInfo's whole seconds); nothing for an empty slot or one out of range.
function GetTotemDuration(slot)
  local n = tonumber(slot)
  if not n then error("Usage: local duration = GetTotemDuration(slot)", 0) end
  if not (n - 1 >= 0 and n - 1 < 4) then return end
  local startTime, duration = engine.totem_span(trunc(n))
  if not startTime then return end
  local s = newSpan()
  set(s, FROM_START, u32(trunc(startTime * 1000)), u32(trunc(duration * 1000)), 1)
  return wrap(s)
end
---------------------------------------------------------------------------------------------------
-- Text bindings
---------------------------------------------------------------------------------------------------
-- Follows ClassicAPI's `duration/TextBinding.cpp` (3.80.2's DurationTextBinding): a format whose
-- "{}" placeholders each take one {property, formatter} component, SetFormatter being "{}" with
-- the remaining duration. The text is the zero text (or "") with no or a zero duration, the
-- expired text (or "") once it expired, else the format, the percents 0 to 100. It writes only
-- with a font string, a duration and a format, only a text that differs, at every setter (also
-- while disabled), and enabled at each frame or once `interval` seconds of frame time added up.
-- The binding keeps the duration object, not a copy. Enabling takes no reference: a binding Lua
-- no longer holds stops when it is collected.
-- Deviation: the bindings write after the frame's OnUpdate walk, beside C_Timer's pass; the DLL
-- writes them at the head of the frame, before OnUpdate. A text set from OnUpdate shows a frame
-- later, nothing else differs.
local bindingOf = setmetatable({}, { __mode = "k" })
local enabledBindings = setmetatable({}, { __mode = "k" })
local Binding = {}
local BindingMeta = { __index = Binding, __newindex = strict("duration text binding"), __metatable = false }
BindingMeta.__tostring = function(self) return "DurationTextBinding: " .. (addressOf[self] or "?") end
local function clear(b)
  b.fontString, b.duration, b.textFormat, b.components = nil, nil, "", {}
  b.expiredText, b.zeroText, b.interval, b.modifier, b.accumulated = nil, nil, 0, 0, 0
end
local function newBinding()
  local object = setmetatable({}, BindingMeta)
  local b = { enabled = false }
  clear(b)
  bindingOf[object] = b
  addressOf[object] = string.sub(tostring({}), 8)
  return object
end
local function bself(self, usage)
  local b = type(self) == "table" and bindingOf[self]
  if not b then usageError(1, usage) end
  return b
end
local function isFontString(value)
  return type(value) == "table" and type(value.IsObjectType) == "function"
    and pcall(value.IsObjectType, value, "FontString") and value:IsObjectType("FontString")
end
local function canFormat(b) return b.duration ~= nil and b.textFormat ~= "" end
local function canUpdate(b) return canFormat(b) and b.fontString ~= nil end
local function isPercent(p) return p == Property.RemainingPercent or p == Property.ElapsedPercent end
-- The binding's text, or false and the format error.
local function formatted(b)
  local d = b.duration and spanOf[b.duration]
  if not d or totalOf(d, 0) == 0 then return true, b.zeroText or "" end
  if endOf(d, b.modifier) <= nowMs() then return true, b.expiredText or "" end
  local out, next, i, len = {}, 1, 1, string.len(b.textFormat)
  while i <= len do
    local c = b.components[next]
    if c and string.sub(b.textFormat, i, i + 1) == "{}" then
      local value = sample(d, c.property, b.modifier)
      if isPercent(c.property) then value = value * 100 end
      local ok, text = formatValue(breakpointsOf[c.formatter], value)
      if not ok then return false, text end
      table.insert(out, text)
      next, i = next + 1, i + 2
    else
      table.insert(out, string.sub(b.textFormat, i, i))
      i = i + 1
    end
  end
  return true, table.concat(out)
end
-- Writes the text when it differs; a format error writes nothing.
local function update(b)
  if not canUpdate(b) then return end
  local ok, text = formatted(b)
  if not ok or b.fontString:GetText() == text then return end
  pcall(b.fontString.SetText, b.fontString, text)
end
-- Enable, Disable and SetEnabled each start the interval over.
local function setEnabled(self, b, enabled)
  b.accumulated = 0
  if not enabled then
    b.enabled = false
    enabledBindings[self] = nil
    return
  end
  if b.enabled then return end
  b.enabled = true
  enabledBindings[self] = b
  update(b)
end
local function readOptionalText(text, usage)
  if text == nil then return nil end
  if type(text) ~= "string" and type(text) ~= "number" then usageError(2, usage) end
  return tostring(text)
end

function Binding:SetFontString(fontString)
  local usage = "self:SetFontString(fontString)"
  local b = bself(self, usage)
  if not isFontString(fontString) then usageError(2, usage) end
  b.fontString = fontString
  update(b)
end
function Binding:GetFontString() return bself(self, "local fontString = self:GetFontString()").fontString end
function Binding:SetDuration(duration)
  local usage = "self:SetDuration(duration)"
  local b = bself(self, usage)
  if not isDuration(duration) then usageError(2, usage) end
  b.duration = wrap(spanOf[duration])
  update(b)
end
-- A new Lua object on the binding's span.
function Binding:GetDuration()
  local b = bself(self, "local duration = self:GetDuration()")
  return b.duration and wrap(spanOf[b.duration]) or nil
end
function Binding:SetFormatter(formatter)
  local usage = "self:SetFormatter(formatter)"
  local b = bself(self, usage)
  if not isFormatter(formatter) then usageError(2, usage) end
  b.textFormat, b.components = "{}", { { property = Property.RemainingDuration, formatter = formatter } }
  update(b)
end
-- One component for each "{}" in order; a count that differs keeps the old format.
function Binding:SetTextFormat(formatString, components)
  local usage = "self:SetTextFormat(formatString, components)"
  local b = bself(self, usage)
  if type(formatString) ~= "string" and type(formatString) ~= "number" then usageError(2, usage) end
  if type(components) ~= "table" then usageError(3, usage) end
  local list, i = {}, 1
  while true do
    local c = rawget(components, i)
    if c == nil then break end
    local property = type(c) == "table" and rawget(c, "property")
    if type(property) ~= "number" then property = nil end
    local byte
    if property and property > -2147483649 and property < 2147483648 then
      byte = u32(trunc(property)) - 256 * math.floor(u32(trunc(property)) / 256)
    end
    local formatter = type(c) == "table" and rawget(c, "formatter")
    if not byte or byte > Property.EndTime or not isFormatter(formatter) then usageError(3, usage) end
    list[i] = { property = byte, formatter = formatter }
    i = i + 1
  end
  local format = tostring(formatString)
  local placeholders, from = 0, 1
  while true do
    local at = string.find(format, "{}", from, true)
    if not at then break end
    placeholders, from = placeholders + 1, at + 2
  end
  if placeholders ~= table.getn(list) then
    error("DurationTextBinding:SetTextFormat(): expected " .. placeholders .. " format components for "
      .. table.getn(list) .. " placeholders", 0)
  end
  b.textFormat, b.components = format, list
  update(b)
end
function Binding:SetExpiredText(text)
  local usage = "self:SetExpiredText([text])"
  local b = bself(self, usage)
  b.expiredText = readOptionalText(text, usage)
  update(b)
end
function Binding:GetExpiredText() return bself(self, "local text = self:GetExpiredText()").expiredText end
function Binding:SetZeroDurationText(text)
  local usage = "self:SetZeroDurationText([text])"
  local b = bself(self, usage)
  b.zeroText = readOptionalText(text, usage)
  update(b)
end
function Binding:GetZeroDurationText() return bself(self, "local text = self:GetZeroDurationText()").zeroText end
-- A negative interval is 0.
function Binding:SetUpdateInterval(seconds)
  local usage = "self:SetUpdateInterval(updateInterval)"
  local b = bself(self, usage)
  if not finite(seconds) then usageError(2, usage) end
  b.interval, b.accumulated = seconds > 0 and seconds or 0, 0
end
function Binding:GetUpdateInterval() return bself(self, "local updateInterval = self:GetUpdateInterval()").interval end
function Binding:SetTimeModifier(modifier)
  local usage = "self:SetTimeModifier(modifier)"
  local b = bself(self, usage)
  if modifier == nil then usageError(2, usage) end
  b.modifier = modifierArg(modifier, 2, usage)
  update(b)
end
function Binding:GetTimeModifier() return bself(self, "local modifier = self:GetTimeModifier()").modifier end
function Binding:SetEnabled(enabled)
  setEnabled(self, bself(self, "self:SetEnabled(enabled)"), enabled ~= nil and enabled ~= false)
end
function Binding:Enable() setEnabled(self, bself(self, "self:Enable()"), true) end
function Binding:Disable() setEnabled(self, bself(self, "self:Disable()"), false) end
function Binding:IsEnabled() return bself(self, "local enabled = self:IsEnabled()").enabled end
function Binding:GetFormattedText()
  local ok, text = formatted(bself(self, "local text = self:GetFormattedText()"))
  if not ok then error("DurationTextBinding:GetFormattedText(): " .. tostring(text), 0) end
  return text
end
function Binding:UpdateFontString() update(bself(self, "self:UpdateFontString()")) end
function Binding:CanFormatText() return canFormat(bself(self, "local canFormatText = self:CanFormatText()")) end
function Binding:CanUpdateFontString()
  return canUpdate(bself(self, "local canUpdateText = self:CanUpdateFontString()"))
end
-- `to` keeps its enabled state.
local function copySettings(to, from)
  if to == from then return end
  local components = {}
  for i, c in ipairs(from.components) do components[i] = c end
  to.fontString, to.duration, to.textFormat, to.components = from.fontString, from.duration, from.textFormat, components
  to.expiredText, to.zeroText, to.modifier, to.interval = from.expiredText, from.zeroText, from.modifier, from.interval
  to.accumulated = 0
end
function Binding:Copy()
  local b = bself(self, "local copy = self:Copy()")
  local copy = newBinding()
  copySettings(bindingOf[copy], b)
  return copy
end
function Binding:Assign(other)
  local usage = "self:Assign(other)"
  local b = bself(self, usage)
  if not (type(other) == "table" and bindingOf[other]) then usageError(2, usage) end
  copySettings(b, bindingOf[other])
  update(b)
end
-- Clears everything and disables the binding.
function Binding:SetToDefaults()
  local b = bself(self, "self:SetToDefaults()")
  setEnabled(self, b, false)
  clear(b)
end
function Binding:HasSecretValues() bself(self, "local hasSecretValues = self:HasSecretValues()"); return false end

function C_DurationUtil.CreateDurationTextBinding() return newBinding() end

---------------------------------------------------------------------------------------------------
-- Status bars: timers and eased fills
---------------------------------------------------------------------------------------------------
-- Follows ClassicAPI's `statusbar/Display.cpp` (3.80.2's CSimpleStatusBar): a timer fills by its
-- duration's elapsed or remaining share each frame, a zero duration empty; the bar keeps the
-- duration object, its value and range read 0 and SetValue changes nothing; SetMinMaxValues ends
-- the timer. An ease steps the fill fraction by shown = target - exp(-18 * elapsed) * gap and lands
-- on a frame whose gap before the step is under 0.001. A hidden bar neither moves nor eases.
-- Deviation: ending a timer leaves the bar's value at its minimum through the bar's own SetValue,
-- which runs OnValueChanged when the value held before the timer differed; the DLL writes it raw.
local native = {
  SetValue = statusbar.SetValue, GetValue = statusbar.GetValue,
  SetMinMaxValues = statusbar.SetMinMaxValues, GetMinMaxValues = statusbar.GetMinMaxValues,
}
local barState = {}  -- bar -> { timer = span, direction, easing, shown, valueSet }
local Interpolation, Direction = Enum.StatusBarInterpolation, Enum.StatusBarTimerDirection

local function valueFraction(bar)
  local min, max = native.GetMinMaxValues(bar)
  local value = native.GetValue(bar)
  if not (min and max and value) or max - min <= 0 then return 0 end
  local f = (value - min) / (max - min)
  if f < 0 then return 0 elseif f > 1 then return 1 end
  return f
end
-- A zero duration draws empty either way.
local function timerShare(state)
  local d = state.timer
  if totalOf(d, 0) == 0 then return 0 end
  if state.direction == Direction.RemainingTime then return remainingPct(d, 0, nowMs()) end
  return elapsedPct(d, 0, nowMs())
end
local function target(bar, state)
  if state.timer then return timerShare(state) end
  return valueFraction(bar)
end
local function drawn(bar)
  local state = barState[bar]
  if state then return state.shown end
  return valueFraction(bar)
end
local function eraseIfIdle(bar)
  local state = barState[bar]
  if state and not state.timer and not state.easing then
    barState[bar] = nil
    engine.set_display(bar, nil)
  end
end
-- Starts an ease from `from`, the fraction drawn before the change, or stops one and shows the
-- target at once.
local function setEase(bar, interpolation, from)
  if interpolation == Interpolation.ExponentialEaseOut then
    local state = barState[bar] or {}
    barState[bar] = state
    state.easing, state.shown = true, from
    engine.set_display(bar, from)
  else
    local state = barState[bar]
    if state then
      state.easing = false
      state.shown = target(bar, state)
      engine.set_display(bar, state.shown)
      eraseIfIdle(bar)
    end
  end
end
-- Only a number equal to ExponentialEaseOut eases; anything else is Immediate, never an error:
-- stock code passes stray arguments to these methods.
local function interpolationArg(x)
  if type(x) == "number" and x == Interpolation.ExponentialEaseOut then return x end
  return Interpolation.Immediate
end
local function enumByte(x, max)
  if x == nil then return 0 end
  if type(x) ~= "number" or not (x > -2147483649 and x < 2147483648) then return nil end
  local byte = u32(trunc(x)) - 256 * math.floor(u32(trunc(x)) / 256)
  if byte > max then return nil end
  return byte
end

function statusbar:SetTimerDuration(duration, interpolation, direction)
  local i, d = enumByte(interpolation, Interpolation.ExponentialEaseOut), enumByte(direction, Direction.RemainingTime)
  if not isDuration(duration) or not i or not d then
    error("Usage: " .. (self:GetName() or tostring(self)) .. ":SetTimerDuration(duration [, interpolation [, direction]])", 0)
  end
  local from = drawn(self)
  local state = barState[self] or {}
  barState[self] = state
  state.timer, state.direction = spanOf[duration], d
  state.shown = timerShare(state)
  setEase(self, i, from)
end
-- A new Lua object on the bar's span, nil with no timer.
function statusbar:GetTimerDuration()
  local state = barState[self]
  if state and state.timer then return wrap(state.timer) end
  return nil
end
function statusbar:GetValue()
  local state = barState[self]
  if state and state.timer then return 0 end
  return native.GetValue(self)
end
function statusbar:GetMinMaxValues()
  local state = barState[self]
  if state and state.timer then return 0, 0 end
  return native.GetMinMaxValues(self)
end
-- On a timer bar it changes nothing.
function statusbar:SetValue(value, interpolation)
  local state = barState[self]
  if state and state.timer then
    if tonumber(value) == nil then native.SetValue(self, value) end
    return
  end
  if state then state.valueSet = true end
  local from = drawn(self)
  native.SetValue(self, value)
  setEase(self, interpolationArg(interpolation), from)
end
-- The interpolation applies only when the range changed and the bar keeps a value. A timer ends
-- here and leaves no value, unless OnMinMaxChanged set one.
function statusbar:SetMinMaxValues(min, max, interpolation)
  local state = barState[self]
  if state and state.timer then
    state.timer, state.valueSet = nil, false
    native.SetMinMaxValues(self, min, max)
    if not state.valueSet then
      local low = native.GetMinMaxValues(self)
      if native.GetValue(self) ~= low then native.SetValue(self, low) end
    end
    state.valueSet = nil
    state.easing = false
    eraseIfIdle(self)
    if barState[self] then engine.set_display(self, target(self, state)) end
    return
  end
  local from = drawn(self)
  local oldMin, oldMax = native.GetMinMaxValues(self)
  native.SetMinMaxValues(self, min, max)
  local newMin, newMax = native.GetMinMaxValues(self)
  if (newMin ~= oldMin or newMax ~= oldMax) and native.GetValue(self) ~= nil then
    setEase(self, interpolationArg(interpolation), from)
  end
end
-- The shown fraction across the range while easing, else the stored value.
function statusbar:GetInterpolatedValue()
  local state = barState[self]
  local min, max = self:GetMinMaxValues()
  if state and state.easing then return min + state.shown * (max - min) end
  return self:GetValue()
end
function statusbar:IsInterpolating()
  local state = barState[self]
  return state ~= nil and state.easing == true
end
function statusbar:SetToTargetValue()
  local state = barState[self]
  if state and state.easing then setEase(self, Interpolation.Immediate, 0) end
end

-- Shown bars only, with the frame's elapsed time.
local lastBars
local function moveBars(now)
  local elapsed = lastBars and now - lastBars or 0
  lastBars = now
  for bar, state in pairs(barState) do
    if bar:IsVisible() then
      local goal = target(bar, state)
      local shown = goal
      if state.easing then
        local gap = goal - state.shown
        if math.abs(gap) < 0.001 then
          state.easing = false
        else
          shown = goal - math.exp(-18 * elapsed) * gap
        end
      end
      state.shown = shown
      engine.set_display(bar, shown)
      eraseIfIdle(bar)
    end
  end
end

local lastFrame
local function writeBindings(now)
  local elapsed = lastFrame and now - lastFrame or 0
  lastFrame = now
  local active = {}
  for _, b in pairs(enabledBindings) do table.insert(active, b) end
  for _, b in ipairs(active) do
    if b.enabled then
      local due = true
      if b.interval > 0 then
        b.accumulated = b.accumulated + elapsed
        due = b.accumulated >= b.interval
        if due then b.accumulated = 0 end
      end
      if due then update(b) end
    end
  end
end

return function()
  local now = GetTime()
  moveBars(now)
  writeBindings(now)
end
