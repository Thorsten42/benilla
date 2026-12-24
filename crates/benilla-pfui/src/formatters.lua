-- ClassicAPI's number formatters, which it registers in both Lua states: the numeric rule
-- formatter (`C_StringUtil.CreateNumericRuleFormatter`), the abbreviated number formatter and the
-- seconds formatter, with the enums they read. The chunk takes the layer's private table and
-- leaves `isFormatter` and `format` in it for the duration objects, which format through any of
-- the three, `formatterOf` and `baseFormatter` for the cooldowns' countdowns, and reads
-- `isCurve`/`evaluateCurve` there, which `curves.lua` leaves, and `ruleText`, a breakpoint's text
-- (`rule_format.rs`).
-- Follows ClassicAPI's `text/NumericFormatter.cpp`, `text/AbbreviatedNumberFormatter.cpp` and
-- `text/SecondsFormatter.cpp`.
local shared = ...

Enum = Enum or {}
Enum.NumericRuleFormatRounding = Enum.NumericRuleFormatRounding or { Nearest = 0, Up = 1, Down = 2 }
Enum.SecondsFormatterAbbreviation = Enum.SecondsFormatterAbbreviation or { None = 0, Truncate = 1, OneLetter = 2 }
Enum.SecondsFormatterInterval = Enum.SecondsFormatterInterval or { Seconds = 0, Minutes = 1, Hours = 2, Days = 3 }
Enum.SecondsFormatterIntervalWhitespace = Enum.SecondsFormatterIntervalWhitespace
  or { Preserve = 0, Strip = 1, StripIgnoreLocale = 2 }
C_StringUtil = C_StringUtil or {}

local function finite(n) return type(n) == "number" and n == n and n ~= math.huge and n ~= -math.huge end
-- The remainder with the sign of the dividend: C's fmod.
local fmod = math.mod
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
local ruleText = shared.ruleText
local breakpointsOf = setmetatable({}, { __mode = "k" })
local addressOf = setmetatable({}, { __mode = "k" })
-- Which class a formatter is: "rule", "abbreviated", "seconds" or "base"; each answers
-- FormatNumber.
local kindOf = setmetatable({}, { __mode = "k" })
-- The formatter behind each object of the base class.
local formatterOfBase = setmetatable({}, { __mode = "k" })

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
  kindOf[formatter] = "rule"
  return formatter
end
local function own(self, usage)
  if kindOf[self] ~= "rule" then usageError(1, usage) end
  return breakpointsOf[self]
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
  if not chosen then return true, ruleText("%.14g", n) end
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
    local text, message = ruleText(chosen.format, unpack(values))
    return text ~= nil, text or message
  end
  local text, message = ruleText(chosen.format, value)
  return text ~= nil, text or message
end
local formatAbbreviated, formatSeconds
-- Any formatter's text for a finite value, or false and the format error (`Format`: the class's
-- own FormatValue).
local function formatAny(formatter, n)
  formatter = formatterOfBase[formatter] or formatter
  local kind = kindOf[formatter]
  if kind == "abbreviated" then return true, formatAbbreviated(breakpointsOf[formatter], n) end
  if kind == "seconds" then return true, formatSeconds(formatter, n) end
  return formatValue(breakpointsOf[formatter], n)
end
function Formatter:FormatNumber(number)
  local usage = "local formatted = self:FormatNumber(number)"
  if not kindOf[self] then usageError(1, usage) end
  if number == nil then usageError(2, usage) end
  local n = tonumber(number)
  if not finite(n) then error("bad argument #2 to '?' (must be a finite number - Usage: " .. usage .. ")", 0) end
  local ok, text = formatAny(self, n)
  if not ok then error("NumericFormatter:FormatNumber(): " .. tostring(text), 0) end
  return text
end

C_StringUtil = C_StringUtil or {}
function C_StringUtil.CreateNumericRuleFormatter() return newFormatter() end

-- The base class: FormatNumber alone, over a formatter of any other (`PushBase`). A new object
-- each time, equal to the others of the same formatter.
local Base = { FormatNumber = Formatter.FormatNumber }
local BaseMeta = {
  __index = Base,
  __newindex = function(self, key, value)
    if Base[key] ~= nil then error("Attempted to assign to read-only key " .. tostring(key), 0) end
    rawset(self, key, value)
  end,
  __eq = function(a, b) return formatterOfBase[a] == formatterOfBase[b] end,
  __tostring = function(self) return "NumericFormatter: " .. (addressOf[self] or "?") end,
  __metatable = false,
}
local function newBase(formatter)
  formatter = formatterOfBase[formatter] or formatter
  local base = setmetatable({}, BaseMeta)
  formatterOfBase[base] = formatter
  addressOf[base] = addressOf[formatter]
  kindOf[base] = "base"
  return base
end

-- The abbreviated number formatter (`text/AbbreviatedNumberFormatter.cpp`, 3.80.2's): breakpoints
-- of `breakpoint, abbreviation, significandDivisor, fractionDivisor, abbreviationIsGlobal`, kept
-- largest first, the client's defaults at creation and reset. The first breakpoint the value
-- reaches: value / significandDivisor floored, / fractionDivisor, "%.14g", then the abbreviation
-- (the global string it names unless abbreviationIsGlobal is false); below every one "%.14g".
local Abbreviated = { FormatNumber = Formatter.FormatNumber }
local AbbreviatedMeta = {
  __index = Abbreviated,
  __newindex = function(self, key, value)
    if Abbreviated[key] ~= nil then error("Attempted to assign to read-only key " .. tostring(key), 0) end
    rawset(self, key, value)
  end,
  __tostring = function(self) return "AbbreviatedNumberFormatter: " .. (addressOf[self] or "?") end,
  __metatable = false,
}
local function defaultAbbreviations()
  local list = {}
  for i, b in ipairs(shared.defaultAbbreviations()) do list[i] = b end
  return list
end
local function newAbbreviated(list)
  local formatter = {}
  local _, _, address = string.find(tostring(formatter), "^table: (.*)$")
  setmetatable(formatter, AbbreviatedMeta)
  breakpointsOf[formatter] = list
  addressOf[formatter] = address
  kindOf[formatter] = "abbreviated"
  return formatter
end
local function ownAbbreviated(self, usage)
  if kindOf[self] ~= "abbreviated" then usageError(1, usage) end
  return breakpointsOf[self]
end
-- One breakpoint table: each field read from the stack slot it is pushed to (`slot`), the four
-- first required, the numbers finite, abbreviationIsGlobal a flag that is true when absent.
local function readAbbreviation(t, slot, usage)
  local bp = {}
  for _, key in ipairs({ "breakpoint", "abbreviation", "significandDivisor", "fractionDivisor" }) do
    local v = t[key]
    if v == nil then fieldError(slot, key, usage) end
    if key == "abbreviation" then
      if type(v) ~= "string" and type(v) ~= "number" then fieldError(slot, key, usage) end
      v = tostring(v)
      local nul = string.find(v, "%z")
      if nul then v = string.sub(v, 1, nul - 1) end
    else
      local n = tonumber(v)
      if not n or not finite(n) then fieldError(slot, key, usage, true) end
      v = n
    end
    bp[key] = v
  end
  local isGlobal = t.abbreviationIsGlobal
  if isGlobal == nil then bp.abbreviationIsGlobal = true else bp.abbreviationIsGlobal = isGlobal and true or false end
  return bp
end
local function checkAbbreviation(bp, method)
  local message
  if not (bp.breakpoint > 0) then
    message = "Invalid Breakpoint - must be greater than zero and finite"
  elseif not (bp.significandDivisor > 0) then
    message = "Invalid Significand Divisor - must be greater than zero and finite"
  elseif not (bp.fractionDivisor > 0) then
    message = "Invalid Fraction Divisor - must be greater than zero and finite"
  end
  if message then error(shared.pendingError("AbbreviatedNumberFormatter", method, message), 0) end
end
function Abbreviated:AddBreakpoint(bp)
  local usage = "self:AddBreakpoint(breakpoint)"
  local list = ownAbbreviated(self, usage)
  if type(bp) ~= "table" then usageError(2, usage) end
  local read = readAbbreviation(bp, 3, usage)
  checkAbbreviation(read, "AddBreakpoint")
  local at = table.getn(list) + 1
  for i, other in ipairs(list) do
    if other.breakpoint < read.breakpoint then at = i; break end
  end
  table.insert(list, at, read)
end
function Abbreviated:SetBreakpoints(bps)
  local usage = "self:SetBreakpoints(breakpoints)"
  local list = ownAbbreviated(self, usage)
  if type(bps) ~= "table" then usageError(2, usage) end
  local new, i = {}, 1
  while rawget(bps, i) ~= nil do
    local entry = rawget(bps, i)
    if type(entry) ~= "table" then usageError(3, usage) end
    new[i] = readAbbreviation(entry, 4, usage)
    i = i + 1
  end
  for _, bp in ipairs(new) do checkAbbreviation(bp, "SetBreakpoints") end
  table.sort(new, function(a, b) return a.breakpoint > b.breakpoint end)
  for k = table.getn(list), 1, -1 do table.remove(list, k) end
  for _, bp in ipairs(new) do table.insert(list, bp) end
end
function Abbreviated:ClearBreakpoints()
  local list = ownAbbreviated(self, "self:ClearBreakpoints()")
  for i = table.getn(list), 1, -1 do table.remove(list, i) end
end
function Abbreviated:ResetBreakpoints()
  local list = ownAbbreviated(self, "self:ResetBreakpoints()")
  for i = table.getn(list), 1, -1 do table.remove(list, i) end
  for _, bp in ipairs(defaultAbbreviations()) do table.insert(list, bp) end
end
function Abbreviated:GetBreakpoints()
  local out = {}
  for i, bp in ipairs(ownAbbreviated(self, "local breakpoints = self:GetBreakpoints()")) do
    out[i] = { breakpoint = bp.breakpoint, abbreviation = bp.abbreviation,
      significandDivisor = bp.significandDivisor, fractionDivisor = bp.fractionDivisor,
      abbreviationIsGlobal = bp.abbreviationIsGlobal }
  end
  return out
end
function Abbreviated:Copy()
  local list = {}
  for i, bp in ipairs(ownAbbreviated(self, "local copy = self:Copy()")) do list[i] = bp end
  return newAbbreviated(list)
end
formatAbbreviated = function(list, value)
  for _, bp in ipairs(list) do
    if bp.breakpoint <= value then
      local q = value / bp.significandDivisor
      if q >= -9223372036854775808 and q < 9223372036854775808 then q = math.floor(q) end
      local label = bp.abbreviation
      if bp.abbreviationIsGlobal then
        label = getglobal(label)
        if type(label) ~= "string" then label = "" end
      end
      return ruleText("%.14g", q / bp.fractionDivisor) .. label
    end
  end
  return ruleText("%.14g", value)
end
function C_StringUtil.CreateAbbreviatedNumberFormatter() return newAbbreviated(defaultAbbreviations()) end
---------------------------------------------------------------------------------------------------
-- Seconds formatter
---------------------------------------------------------------------------------------------------
-- `text/SecondsFormatter.cpp` (3.80.2's 33 methods). Format: below the milliseconds threshold the
-- value as COOLDOWN_DURATION_TEN_SEC of its float; else the seconds rounded up once, and at 0 or
-- less the zero format (the min interval at 0, with 0); below approximationSeconds
-- LESS_THAN_OPERAND around one unit; else up to desiredUnitCount units from the larger of min and
-- max down to min, each floored (the last placed or the min unit rounded up with
-- CanRoundUpLastUnit), CanRoundUpIntervals promoting a count equal to its unit's seconds, joined
-- by TIME_UNIT_DELIMITER. A unit is its global string with the count, lowered (ASCII, Latin-1 and
-- Cyrillic) with ConvertToLower, its spaces removed by Strip (not in deDE and ruRU) or
-- StripIgnoreLocale. The min and max interval and the desired unit count each hold a value or a
-- curve, evaluated at the seconds' float and cut to an integer.
local ABBR_NONE, ABBR_ONE_LETTER = 0, 2
local SECONDS, MINUTES, DAYS = 0, 1, 3
local STRIP, STRIP_IGNORE_LOCALE = 1, 2
local UNITS = {
  [0] = { seconds = 1, names = { [0] = "D_SECONDS", "SECONDS_ABBR", "SECOND_ONELETTER_ABBR" } },
  { seconds = 60, names = { [0] = "D_MINUTES", "MINUTES_ABBR", "MINUTE_ONELETTER_ABBR" } },
  { seconds = 3600, names = { [0] = "D_HOURS", "HOURS_ABBR", "HOUR_ONELETTER_ABBR" } },
  { seconds = 86400, names = { [0] = "D_DAYS", "DAYS_ABBR", "DAY_ONELETTER_ABBR" } },
}
local FLT_MAX = 3.4028234663852886e38
local TWO31, TWO63 = 2147483648, 9223372036854775808

-- `x` rounded to single precision, to nearest even, past FLT_MAX infinite.
local function single(x)
  if x == 0 or x ~= x then return x end
  local m, e = math.frexp(x)
  local bits = 24
  if e < -125 then bits = 24 - (-125 - e) end
  if bits < 1 then return 0 end
  local scale = 2 ^ bits
  local s = m * scale
  local r = math.floor(s + 0.5)
  if r - s == 0.5 and r - math.floor(r / 2) * 2 ~= 0 then r = r - 1 end
  local out = math.ldexp(r / scale, e)
  if out > FLT_MAX then return math.huge end
  if out < -FLT_MAX then return -math.huge end
  return out
end
-- cvttss2si: toward zero, INT_MIN when it does not fit.
local function cutToInt(r)
  if r == r and r >= -TWO31 and r < TWO31 then
    if r >= 0 then return math.floor(r) end
    return math.ceil(r)
  end
  return -TWO31
end
local function lowByte(i) return i - math.floor(i / 256) * 256 end

local secondsOf = setmetatable({}, { __mode = "k" })
local Seconds = { FormatNumber = Formatter.FormatNumber }
local SecondsMeta = {
  __index = Seconds,
  __newindex = function(self, key, value)
    if Seconds[key] ~= nil then error("Attempted to assign to read-only key " .. tostring(key), 0) end
    rawset(self, key, value)
  end,
  __tostring = function(self) return "SecondsFormatter: " .. (addressOf[self] or "?") end,
  __metatable = false,
}
local function defaults(f)
  f.approximationSeconds, f.millisecondsThreshold = 0, 0
  f.defaultAbbreviation = ABBR_NONE
  f.canRoundUpIntervals, f.canRoundUpLastUnit, f.convertToLower = false, false, false
  f.stripWhitespace = 0
  f.maxInterval = { value = DAYS }
  f.minInterval = { value = SECONDS }
  f.desiredUnitCount = { value = 2 }
end
function C_StringUtil.CreateSecondsFormatter()
  local formatter = {}
  local _, _, address = string.find(tostring(formatter), "^table: (.*)$")
  setmetatable(formatter, SecondsMeta)
  local f = {}
  defaults(f)
  secondsOf[formatter], addressOf[formatter], kindOf[formatter] = f, address, "seconds"
  return formatter
end

local function raise(slot, what, usage)
  if what then usage = what .. " - " .. usage end
  error("bad argument #" .. slot .. " to '?' (" .. usage .. ")", 0)
end
local function self_(self, usage)
  local f = secondsOf[self]
  if not f then raise(1, nil, usage) end
  return f
end
-- `Arg::FiniteNumber`, required.
local function finiteArg(v, slot, usage)
  if v == nil then raise(slot, nil, usage) end
  local n = tonumber(v)
  if not finite(n) then raise(slot, "must be a finite number", usage) end
  return n
end
-- `Arg::Bool`, required: any value but nil, read as a condition.
local function boolArg(v, slot, usage)
  if v == nil then raise(slot, nil, usage) end
  return v and true or false
end
-- An enum argument: a number whose truncated low byte is at most `max`; nil keeps `default` when
-- optional.
local function enumArg(v, slot, max, usage, default, optional)
  if v == nil then
    if not optional then raise(slot, nil, usage) end
    return default
  end
  if type(v) ~= "number" or not (v > -2147483649 and v < TWO31) then raise(slot, nil, usage) end
  local byte = lowByte(cutToInt(v))
  if byte > max then raise(slot, nil, usage) end
  return byte
end
local function curveArg(v, slot, usage)
  if not shared.isCurve(v) then raise(slot, nil, usage) end
  return v
end

local function evaluate(setting, x)
  return cutToInt(single(shared.evaluateCurve(setting.curve, x)))
end
local function evaluateInterval(setting, x)
  if not setting.curve then return setting.value end
  local byte = lowByte(evaluate(setting, x))
  if byte <= DAYS then return byte end
  return SECONDS
end
local function evaluateCount(setting, x)
  if not setting.curve then return setting.value end
  return lowByte(evaluate(setting, x))
end

local function globalString(name)
  local s = rawget(getfenv(0), name)
  if type(s) == "string" then return s end
  return ""
end
-- `format` with one value, as the client's printf takes a global string: each conversion among
-- `kinds` gets the value, "%%" is "%", any other conversion stays as written.
local function formatOne(format, kinds, value)
  local out, i, len = {}, 1, string.len(format)
  while i <= len do
    local c = string.sub(format, i, i)
    if c ~= "%" then
      table.insert(out, c)
      i = i + 1
    elseif string.sub(format, i + 1, i + 1) == "%" then
      table.insert(out, "%")
      i = i + 2
    else
      local _, last = string.find(format, "^[-+ #0]*[0-9.]*", i + 1)
      local kind = string.sub(format, last + 1, last + 1)
      if kind == "" or not string.find(kinds, kind, 1, true) then
        table.insert(out, c)
        i = i + 1
      else
        local spec = string.sub(format, i, last)
        if kind == "i" or kind == "u" then kind = "d" end
        table.insert(out, string.format(spec .. kind, value))
        i = last + 2
      end
    end
  end
  return table.concat(out)
end
-- One UTF-8 character lowered: ASCII, Latin-1 and Cyrillic capitals.
local function lowerUtf8(s)
  local out, i, len = {}, 1, string.len(s)
  while i <= len do
    local c = string.byte(s, i)
    if c < 128 then
      if c >= 65 and c <= 90 then c = c + 32 end
      table.insert(out, string.char(c))
      i = i + 1
    else
      local d = string.byte(s, i + 1)
      if c >= 192 and c < 224 and d and d >= 128 and d < 192 then
        local cp = (c - 192) * 64 + (d - 128)
        if (cp >= 0xC0 and cp <= 0xDE and cp ~= 0xD7) or (cp >= 0x410 and cp <= 0x42F) then
          cp = cp + 0x20
        elseif cp >= 0x400 and cp <= 0x40F then
          cp = cp + 0x50
        end
        table.insert(out, string.char(192 + math.floor(cp / 64), 128 + cp - math.floor(cp / 64) * 64))
        i = i + 2
      else
        table.insert(out, string.char(c))
        i = i + 1
      end
    end
  end
  return table.concat(out)
end
local function unitText(f, count, unit, abbreviation)
  if unit > DAYS or abbreviation > ABBR_ONE_LETTER then return "" end
  local format = globalString(UNITS[unit].names[abbreviation])
  if f.convertToLower then format = lowerUtf8(format) end
  local locale = GetLocale and GetLocale() or ""
  if (f.stripWhitespace == STRIP and locale ~= "deDE" and locale ~= "ruRU") or f.stripWhitespace == STRIP_IGNORE_LOCALE then
    format = string.gsub(format, " ", "")
  end
  return formatOne(format, "diouxXc", count)
end
local function formatZero(f, abbreviation)
  return unitText(f, 0, evaluateInterval(f.minInterval, 0), abbreviation)
end
-- The seconds rounded up once: cut toward zero (INT64_MIN when it does not fit), plus one when
-- that cut a fraction.
local function ceilSeconds(s)
  local x
  if s >= -TWO63 and s < TWO63 then
    if s >= 0 then x = math.floor(s) else x = math.ceil(s) end
  else
    x = -TWO63
  end
  if x < s then x = x + 1 end
  return x
end
local function format(f, seconds, abbreviation)
  if not (seconds >= f.millisecondsThreshold) then
    return formatOne(globalString("COOLDOWN_DURATION_TEN_SEC"), "eEfgG", single(seconds))
  end
  local x = ceilSeconds(seconds)
  if x <= 0 then return formatZero(f, abbreviation) end
  local fx = single(x)
  local min = evaluateInterval(f.minInterval, fx)
  local max = evaluateInterval(f.maxInterval, fx)
  if min >= max then max = min end
  if x < f.approximationSeconds then
    local u = min > MINUTES and min or MINUTES
    while u ~= max and u < DAYS and UNITS[u + 1].seconds < x do u = u + 1 end
    local inner = unitText(f, math.ceil(x / UNITS[u].seconds), u, abbreviation)
    return formatOne(globalString("LESS_THAN_OPERAND"), "s", inner)
  end
  local n = evaluateCount(f.desiredUnitCount, fx)
  local counts = { [0] = 0, 0, 0, 0 }
  local placed, rem = 0, x
  if n ~= 0 then
    local u = max
    while true do
      local size = UNITS[u].seconds
      if rem >= size then
        placed = placed + 1
        local q = rem / size
        if f.canRoundUpLastUnit and (u == min or placed == n) then q = math.ceil(q) else q = math.floor(q) end
        counts[u] = q
        rem = fmod(rem, size)
      end
      if u == min or placed >= n then break end
      u = u - 1
    end
  end
  if f.canRoundUpIntervals then
    for i = 0, 2 do
      if counts[i] == UNITS[i].seconds then
        counts[i + 1] = counts[i + 1] + 1
        counts[i] = 0
      end
    end
  end
  local delimiter = globalString("TIME_UNIT_DELIMITER")
  local out = ""
  for u = DAYS, SECONDS, -1 do
    if counts[u] > 0 then
      if out ~= "" then out = out .. delimiter end
      out = out .. unitText(f, counts[u], u, abbreviation)
    end
  end
  if out == "" then return formatZero(f, abbreviation) end
  return out
end
formatSeconds = function(formatter, n)
  local f = secondsOf[formatter]
  return format(f, n, f.defaultAbbreviation)
end

function Seconds:Format(seconds, abbreviation)
  local usage = "Usage: local formattedSeconds = self:Format(seconds [, abbreviation])"
  local f = self_(self, usage)
  seconds = finiteArg(seconds, 2, usage)
  return format(f, seconds, enumArg(abbreviation, 3, ABBR_ONE_LETTER, usage, f.defaultAbbreviation, true))
end
function Seconds:FormatZero(abbreviation)
  local usage = "Usage: local formattedSeconds = self:FormatZero([abbreviation])"
  local f = self_(self, usage)
  return formatZero(f, enumArg(abbreviation, 2, ABBR_ONE_LETTER, usage, f.defaultAbbreviation, true))
end
function Seconds:CanApproximate(seconds)
  local usage = "Usage: local canApproximate = self:CanApproximate(seconds)"
  local f = self_(self, usage)
  seconds = finiteArg(seconds, 2, usage)
  return seconds > 0 and seconds < f.approximationSeconds
end
local function evaluator(method, name, field, evaluateSetting)
  local usage = "Usage: local " .. name .. " = self:" .. method .. "(seconds)"
  Seconds[method] = function(self, seconds)
    local f = self_(self, usage)
    return evaluateSetting(f[field], single(finiteArg(seconds, 2, usage)))
  end
end
evaluator("EvaluateDesiredUnitCount", "count", "desiredUnitCount", evaluateCount)
evaluator("EvaluateMaxInterval", "interval", "maxInterval", evaluateInterval)
evaluator("EvaluateMinInterval", "interval", "minInterval", evaluateInterval)
local function getter(method, name, field)
  local usage = "Usage: local " .. name .. " = self:" .. method .. "()"
  Seconds[method] = function(self) return self_(self, usage)[field] end
end
getter("GetApproximationSeconds", "approximationSeconds", "approximationSeconds")
getter("GetMillisecondsThreshold", "threshold", "millisecondsThreshold")
getter("GetConvertToLower", "convert", "convertToLower")
getter("CanRoundUpIntervals", "canRound", "canRoundUpIntervals")
getter("CanRoundUpLastUnit", "canRound", "canRoundUpLastUnit")
getter("GetDefaultAbbreviation", "abbreviation", "defaultAbbreviation")
getter("GetStripIntervalWhitespace", "strip", "stripWhitespace")
-- A setting's value, nil while a curve is set; its curve, nil while a value is.
-- Deviation: a curve getter gives the curve object that was set, where the DLL pushes a new
-- userdata over the same curve; both read and change the one curve.
local function settingGetters(name, field, what)
  local usage = "Usage: local " .. what .. " = self:Get" .. name .. "()"
  Seconds["Get" .. name] = function(self)
    local s = self_(self, usage)[field]
    if s.curve then return nil end
    return s.value
  end
  local curveUsage = "Usage: local curve = self:Get" .. name .. "Curve()"
  Seconds["Get" .. name .. "Curve"] = function(self) return self_(self, curveUsage)[field].curve end
  local setCurve = "Usage: self:Set" .. name .. "Curve(curve)"
  Seconds["Set" .. name .. "Curve"] = function(self, curve)
    local f = self_(self, setCurve)
    f[field] = { value = f[field].value, curve = curveArg(curve, 2, setCurve) }
  end
end
settingGetters("DesiredUnitCount", "desiredUnitCount", "count")
settingGetters("MaxInterval", "maxInterval", "interval")
settingGetters("MinInterval", "minInterval", "interval")
function Seconds:Reset() defaults(self_(self, "Usage: self:Reset()")) end
function Seconds:SetApproximationSeconds(seconds)
  local usage = "Usage: self:SetApproximationSeconds(seconds)"
  local f = self_(self, usage)
  f.approximationSeconds = finiteArg(seconds, 2, usage)
end
function Seconds:SetMillisecondsThreshold(threshold)
  local usage = "Usage: self:SetMillisecondsThreshold(threshold)"
  local f = self_(self, usage)
  f.millisecondsThreshold = finiteArg(threshold, 2, usage)
end
local function flagSetter(method, field, name)
  local usage = "Usage: self:" .. method .. "(" .. name .. ")"
  Seconds[method] = function(self, value)
    local f = self_(self, usage)
    f[field] = boolArg(value, 2, usage)
  end
end
flagSetter("SetCanRoundUpIntervals", "canRoundUpIntervals", "canRound")
flagSetter("SetCanRoundUpLastUnit", "canRoundUpLastUnit", "canRound")
flagSetter("SetConvertToLower", "convertToLower", "convert")
function Seconds:SetDefaultAbbreviation(abbreviation)
  local usage = "Usage: self:SetDefaultAbbreviation(abbreviation)"
  local f = self_(self, usage)
  f.defaultAbbreviation = enumArg(abbreviation, 2, ABBR_ONE_LETTER, usage)
end
function Seconds:SetStripIntervalWhitespace(strip)
  local usage = "Usage: self:SetStripIntervalWhitespace(strip)"
  local f = self_(self, usage)
  f.stripWhitespace = enumArg(strip, 2, STRIP_IGNORE_LOCALE, usage)
end
-- A finite number from 0 to 255, truncated.
function Seconds:SetDesiredUnitCount(count)
  local usage = "Usage: self:SetDesiredUnitCount(count)"
  local f = self_(self, usage)
  local v = finiteArg(count, 2, usage)
  if not (v >= 0 and v <= 255) then raise(2, "outside of expected range 0 to 255", usage) end
  f.desiredUnitCount = { value = math.floor(v) }
end
local function intervalSetter(method, field)
  local usage = "Usage: self:" .. method .. "(interval)"
  Seconds[method] = function(self, interval)
    local f = self_(self, usage)
    f[field] = { value = enumArg(interval, 2, DAYS, usage, 0) }
  end
end
intervalSetter("SetMaxInterval", "maxInterval")
intervalSetter("SetMinInterval", "minInterval")

shared.isFormatter = function(value) return kindOf[value] ~= nil end
shared.format = formatAny
-- The formatter behind an object of any class, or nil, and a new object of the base class.
shared.formatterOf = function(value) return formatterOfBase[value] or (kindOf[value] and value) or nil end
shared.baseFormatter = newBase
