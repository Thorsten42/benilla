-- ClassicAPI's functions that it registers in both Lua states, the game's and the glue screens':
-- `table.count`, `table.create`, `table.maxn`, `table.contains`, `C_TableUtil.FindIndexedMismatch`,
-- `math.clamp`, `math.round`, the C_StringUtil text functions, the 5.1 operator helpers `__len` and
-- `__mod`, `GetTickTime` and `GetCursorDelta`. Their argument errors are the DLL's generated readers' (`lua/Arg.cpp`): "bad argument #<n> to '?'
-- (<what> - <usage>)", 199 characters at most, raised with no position; the curves read theirs
-- through the same two, left in the private table. The `#` they measure is the layer's own 5.1 `#`,
-- a border of the table (`table/Border.h`).
-- Follows ClassicAPI's `table/Count.cpp`, `table/Create.cpp`, `table/Maxn.cpp`,
-- `table/Contains.cpp`, `table/FindIndexedMismatch.cpp`, `baselib/MathLib.cpp`, `text/StringUtil.cpp`, `luasyntax/Transpile.cpp`,
-- `time/TickTime.cpp` and `input/CursorDelta.cpp`.
local bridge = ...
local strfind, strsub, strlen, strbyte, strchar = string.find, string.sub, string.len, string.byte, string.char
local floor = math.floor

local function argError(slot, usage, what, field)
  if what then usage = what .. " - " .. usage end
  if field then usage = "Current Field: [" .. field .. "], " .. usage end
  error(strsub("bad argument #" .. slot .. " to '?' (" .. usage .. ")", 1, 199), 0)
end
local function isText(v) return type(v) == "string" or type(v) == "number" end
-- `Arg::StringView`: a string, or a number as its text, NULs kept; missing or another type is
-- the usage error. Optional: nothing for a missing value.
local function stringView(v, slot, usage, optional)
  if v == nil then
    if optional then return nil end
    argError(slot, usage)
  end
  if not isText(v) then argError(slot, usage) end
  return tostring(v)
end
-- `Arg::String`: a string view cut at its first NUL.
local function cString(v, slot, usage, optional)
  local s = stringView(v, slot, usage, optional)
  if s == nil then return nil end
  local nul = strfind(s, "%z")
  if nul then return strsub(s, 1, nul - 1) end
  return s
end
local function finite(n) return n == n and n ~= math.huge and n ~= -math.huge end
-- `Arg::FiniteNumber`, and `Arg::FiniteFloat`, which holds single precision.
local function finiteNumber(v, slot, usage, field)
  if v == nil then argError(slot, usage, nil, field) end
  local n = tonumber(v)
  if n == nil or not finite(n) then argError(slot, usage, "must be a finite number", field) end
  return n
end
local function finiteFloat(v, slot, usage, field)
  local n = finiteNumber(v, slot, usage, field)
  if n < -3.4028234663852886e38 or n > 3.4028234663852886e38 then
    argError(slot, usage, "outside of expected range -3.402823e+38 to 3.402823e+38", field)
  end
  return bridge.single(n)
end
-- `Arg::UInt32`.
local function uint32(v, slot, usage)
  if v == nil then argError(slot, usage) end
  local n = tonumber(v)
  if not (n and n >= 0 and n <= 4294967295) then
    argError(slot, usage, "outside of expected range 0 to 4294967295")
  end
  return n - math.mod(n, 1)
end
-- `Arg::Int32`, cut toward zero; 0 for an optional one that is missing.
local function int32(v, slot, usage, optional)
  if v == nil then
    if optional then return 0 end
    argError(slot, usage)
  end
  local n = tonumber(v)
  if not (n and n >= -2147483648 and n <= 2147483647) then
    argError(slot, usage, "outside of expected range -2147483648 to 2147483647")
  end
  return n < 0 and math.ceil(n) or floor(n)
end
-- `Arg::Bool`, optional: false when missing.
local function flag(v) return v ~= nil and v ~= false end
bridge.argError, bridge.finiteFloat = argError, finiteFloat

---------------------------------------------------------------------------------------------------
-- table
---------------------------------------------------------------------------------------------------

-- `table.count(t)`: every pair, the whole-number keys from 1 to that count, the largest positive
-- whole-number key (0 for none).
function table.count(t)
  if type(t) ~= "table" then error("Usage: table.count(table)", 0) end
  local total, maxKey, whole = 0, 0, {}
  for k in pairs(t) do
    total = total + 1
    if type(k) == "number" and k == floor(k) then
      table.insert(whole, k)
      if k >= 1 and k > maxKey then maxKey = k end
    end
  end
  local numArray = 0
  for _, k in ipairs(whole) do
    if k >= 1 and k <= total then numArray = numArray + 1 end
  end
  return total, numArray, maxKey
end

-- `table.create(arraySizeHint [, nodeSizeHint])`: a new table; the hints are int32 arguments,
-- clamped to 0..0x100000, and only size what the table reserves.
local createUsage = "Usage: local table = table.create(arraySizeHint [, nodeSizeHint])"
function table.create(arraySize, nodeSize)
  int32(arraySize, 1, createUsage)
  int32(nodeSize, 2, createUsage, true)
  return {}
end

-- `table.maxn(t)`: the largest positive number key, past nil holes; 0 for none.
function table.maxn(t)
  if type(t) ~= "table" then error("bad argument #1 to 'maxn' (table expected)", 0) end
  local max = 0
  for k in pairs(t) do
    if type(k) == "number" and k > max then max = k end
  end
  return max
end

-- `table.contains(table [, value])`: whether a value of the table equals it (`__eq` runs), false
-- for no value.
function table.contains(t, value)
  if type(t) ~= "table" then
    argError(1, "Usage: local containsValue = table.contains(table [, value])")
  end
  if value == nil then return false end
  for _, held in next, t do
    if held == value then return true end
  end
  return false
end

---------------------------------------------------------------------------------------------------
-- math: 1.60.1's two, which read a number and no numeric string
---------------------------------------------------------------------------------------------------

local function numberOnly(v, slot, usage)
  if type(v) ~= "number" then argError(slot, usage) end
  return v
end

-- `math.clamp(value, minimum, maximum)`: the maximum when it is below the minimum, the minimum
-- for a value that is no number.
local clampUsage = "Usage: local clampedValue = math.clamp(value, minimum, maximum)"
function math.clamp(value, minimum, maximum)
  numberOnly(value, 1, clampUsage)
  numberOnly(minimum, 2, clampUsage)
  numberOnly(maximum, 3, clampUsage)
  if not (minimum <= maximum) then return maximum end
  if not (minimum <= value) then return minimum end
  return value <= maximum and value or maximum
end

-- `math.round(value [, decimalPlaces])`: a half away from zero, never -0; 0 where the places round
-- a million away.
local roundUsage = "Usage: local roundedValue = math.round(value [, decimalPlaces])"
local pow, ceil = math.pow, math.ceil
function math.round(value, decimalPlaces)
  numberOnly(value, 1, roundUsage)
  local scale = pow(10, int32(decimalPlaces, 2, roundUsage, true))
  if scale < 1e-6 then return 0 end
  local scaled = scale * value
  if 0 <= scaled then return floor(scaled + 0.5) / scale end
  return (ceil(scaled - 0.5) + 0) / scale
end

---------------------------------------------------------------------------------------------------
-- more of table
---------------------------------------------------------------------------------------------------

-- The border 5.1's `#` gives a table, which `__len` and FindIndexedMismatch read.
local border = bridge.border

-- `C_TableUtil.FindIndexedMismatch(t1, t2)`: the first index from 1 to the longer border where
-- the two hold values `==` calls unequal (`__eq` runs), else nil.
C_TableUtil = C_TableUtil or {}
function C_TableUtil.FindIndexedMismatch(a, b)
  if type(a) ~= "table" then error("bad argument #1 to `FindIndexedMismatch' (table expected, got " .. type(a) .. ")", 0) end
  if type(b) ~= "table" then error("bad argument #2 to `FindIndexedMismatch' (table expected, got " .. type(b) .. ")", 0) end
  local n = border(b)
  local n1 = border(a)
  if n1 > n then n = n1 end
  for i = 1, n do
    if not (rawget(a, i) == rawget(b, i)) then return i end
  end
  return nil
end

---------------------------------------------------------------------------------------------------
-- 5.1's operators as functions
---------------------------------------------------------------------------------------------------

-- `__len(v)`: a string's length or a table's border.
function __len(v)
  if type(v) == "string" then return strlen(v) end
  if type(v) == "table" then return border(v) end
  error("attempt to get length of a non-table, non-string value", 0)
end
-- `__mod(a, b)`: 5.1's `%`, a - floor(a / b) * b, the sign of b.
function __mod(a, b)
  local x, y = tonumber(a), tonumber(b)
  if x == nil or y == nil then error("attempt to perform arithmetic (modulo) on a non-number value", 0) end
  return x - floor(x / y) * y
end

---------------------------------------------------------------------------------------------------
-- C_StringUtil
---------------------------------------------------------------------------------------------------
C_StringUtil = C_StringUtil or {}
local TWO63 = 9223372036854775808

-- A double cut to int64 as the x64 client's cvttsd2si: toward zero, INT64_MIN when it does not
-- fit.
local function trunc64(d)
  if d >= -TWO63 and d < TWO63 then
    if d >= 0 then return floor(d) end
    return -floor(-d)
  end
  return -TWO63
end
-- "%lli" of a whole number held in a double.
local function formatInteger(v)
  if v == 0 then return "0" end
  return string.format("%.0f", v)
end
-- The x64 client's double -> uint64: past 2^63 the excess converts and the top bit comes back.
local function truncUnsigned64(d)
  local high = 0
  if d >= TWO63 then
    d = d - TWO63
    if d < TWO63 then high = TWO63 end
  end
  local t = trunc64(d)
  if t < 0 then t = t + 2 * TWO63 end
  return t + high
end
-- A uint64 held in a double, read as int64.
local function signed64(u)
  if u >= TWO63 then return u - 2 * TWO63 end
  return u
end

-- `FloorToNearestString(number)`: the number cut toward zero, so -1.5 is "-1".
function C_StringUtil.FloorToNearestString(v)
  v = finiteNumber(v, 1, "Usage: local text = C_StringUtil.FloorToNearestString(number)")
  return formatInteger(trunc64(v))
end
-- `RoundToNearestString(number)`: half away from zero, through the unsigned conversion.
function C_StringUtil.RoundToNearestString(v)
  v = finiteNumber(v, 1, "Usage: local text = C_StringUtil.RoundToNearestString(number)")
  if v > 0 then return formatInteger(signed64(truncUnsigned64(v + 0.5))) end
  local m = truncUnsigned64(0.5 - v)
  if m == 0 then return "0" end
  if m <= TWO63 then return formatInteger(-m) end
  return formatInteger(2 * TWO63 - m)
end
-- `TruncateWhenZero(number)`: "" when |number| < 1e-6, else the number cut toward zero.
function C_StringUtil.TruncateWhenZero(v)
  v = finiteNumber(v, 1, "Usage: local text = C_StringUtil.TruncateWhenZero(number)")
  if math.abs(v) >= 1e-6 then return formatInteger(trunc64(v)) end
  return ""
end

-- The client's UTF-8 decoder over `s` at byte `i`: the code point and the bytes it read. A NUL
-- (or the end) is NUL with 0 bytes; a bad sequence (a stray or unknown lead, a byte that is no
-- continuation, 5 or 6 bytes, overlong, a surrogate or past U+10FFFF) is BAD with the bytes read
-- before it failed.
local NUL, BAD = -1, -2
local function decodeUtf8(s, i)
  local lead = strbyte(s, i) or 0
  if lead == 0 then return NUL, 0 end
  local len, cp, extra = 1, lead, 0
  if lead >= 0xFC and lead <= 0xFD then cp, extra = math.mod(lead, 2), 5
  elseif lead >= 0xF8 and lead <= 0xFB then cp, extra = math.mod(lead, 4), 4
  elseif lead >= 0xF0 and lead <= 0xF7 then cp, extra = math.mod(lead, 8), 3
  elseif lead >= 0xE0 and lead <= 0xEF then cp, extra = math.mod(lead, 16), 2
  elseif lead >= 0xC0 and lead <= 0xDF then cp, extra = math.mod(lead, 32), 1
  elseif lead >= 0x80 then return BAD, len
  end
  for k = 1, extra do
    local c = strbyte(s, i + k) or 0
    if c < 0x80 or c >= 0xC0 then return BAD, len end
    len = len + 1
    cp = cp * 64 + math.mod(c, 64)
  end
  if cp < 0x110000 and len < 5 and (cp < 0xD800 or cp > 0xDFFF) then
    if cp > 0xFFFF then return cp, len end
    local shortest = cp < 0x80 and 1 or (cp < 0x800 and 2 or 3)
    if len <= shortest then return cp, len end
  end
  return BAD, len
end
-- The control characters the escape writes as "\DDD": 0 to 8, 11, 12 and 14 to 31.
local function escapedControl(cp)
  return cp < 9 or cp == 11 or cp == 12 or (cp >= 14 and cp < 32)
end

-- `EscapeDecimalNonPrintables(text)`: each byte of a control character other than tab, line
-- feed and carriage return, of a NUL and of a bad UTF-8 sequence becomes "\DDD".
function C_StringUtil.EscapeDecimalNonPrintables(text)
  text = stringView(text, 1, "Usage: local escapedText = C_StringUtil.EscapeDecimalNonPrintables(text)")
  local out, i, n = {}, 1, strlen(text)
  while i <= n do
    local cp, len = decodeUtf8(text, i)
    if cp == NUL then len = 1 end
    local escape = cp == NUL or cp == BAD or escapedControl(cp)
    for k = 0, len - 1 do
      local b = strbyte(text, i + k)
      if escape then
        table.insert(out, string.format("\\%03d", b))
      else
        table.insert(out, strchar(b))
      end
    end
    i = i + len
  end
  return table.concat(out)
end

local function replaceAll(text, find, with)
  local out = string.gsub(text, find, with)
  return out
end
-- `EscapeLuaFormatString(text)`: every '%' doubled.
function C_StringUtil.EscapeLuaFormatString(text)
  text = cString(text, 1, "Usage: local escapedText = C_StringUtil.EscapeLuaFormatString(text)")
  return replaceAll(text, "%%", "%%%%")
end
-- `EscapeQuotedCodes(text)`: every '|' doubled.
function C_StringUtil.EscapeQuotedCodes(text)
  text = cString(text, 1, "Usage: local escaped = C_StringUtil.EscapeQuotedCodes(text)")
  return replaceAll(text, "|", "||")
end
-- `EscapeLuaPatterns(text)`: '%' before each of % ( ) * + - . ? [ ], before '^' only as the first
-- character and '$' only as the last.
local magic = { ["%"] = true, ["("] = true, [")"] = true, ["*"] = true, ["+"] = true, ["-"] = true,
  ["."] = true, ["?"] = true, ["["] = true, ["]"] = true }
function C_StringUtil.EscapeLuaPatterns(text)
  text = stringView(text, 1, "Usage: local escapedText = C_StringUtil.EscapeLuaPatterns(text)")
  local out, n = {}, strlen(text)
  for i = 1, n do
    local c = strsub(text, i, i)
    local escape = magic[c]
    if c == "^" then escape = i == 1 elseif c == "$" then escape = i == n end
    if escape then table.insert(out, "%") end
    table.insert(out, c)
  end
  return table.concat(out)
end

-- `RemoveContiguousSpaces(text, maxAllowedSpaces)`: a run of ' ' keeps its first
-- maxAllowedSpaces.
function C_StringUtil.RemoveContiguousSpaces(text, maxSpaces)
  local usage = "Usage: local trimmedText = C_StringUtil.RemoveContiguousSpaces(text, maxAllowedSpaces)"
  text = stringView(text, 1, usage)
  maxSpaces = uint32(maxSpaces, 2, usage)
  local out, run = {}, 0
  for i = 1, strlen(text) do
    local c = strsub(text, i, i)
    if c ~= " " then
      table.insert(out, c)
      run = 0
    elseif run < maxSpaces then
      table.insert(out, " ")
      run = run + 1
    end
  end
  return table.concat(out)
end

-- `WrapString(infix [, prefix, suffix])`: prefix .. infix .. suffix, or "" when infix is empty.
function C_StringUtil.WrapString(infix, prefix, suffix)
  local usage = "Usage: local text = C_StringUtil.WrapString(infix [, prefix, suffix])"
  infix = stringView(infix, 1, usage)
  prefix = stringView(prefix, 2, usage, true) or ""
  suffix = stringView(suffix, 3, usage, true) or ""
  if infix == "" then return "" end
  return prefix .. infix .. suffix
end

-- Past the `|<close>` that ends a block whose code letter is at `p`, or at the end.
local function skipBlock(s, p, close)
  local n = strlen(s)
  while p <= n do
    if strsub(s, p, p) == "|" and strsub(s, p + 1, p + 1) == close then return p + 2 end
    p = p + 1
  end
  return n + 1
end
-- The client's strip: link, texture, atlas and colour codes out, each as its option says.
local function stripHyperlinks(s, o)
  local n = strlen(s)
  local out, size, linkText, p = {}, 0, false, 1
  local function put(text)
    table.insert(out, text)
    size = size + strlen(text)
  end
  while p <= n and size < n do
    local c = strsub(s, p, p)
    if c ~= "|" then
      if not linkText or (c ~= "[" and c ~= "]") then put(c) end
      p = p + 1
    else
      local code, keep = strsub(s, p + 1, p + 1), false
      if code == "A" then
        keep = o.maintainAtlases
        if not keep then p = skipBlock(s, p + 1, "a") end
      elseif code == "T" then
        keep = o.maintainTextures
        if not keep then p = skipBlock(s, p + 1, "t") end
      elseif code == "W" then
        p = skipBlock(s, p + 1, "w")
      elseif code == "H" then
        p = skipBlock(s, p + 1, "h")
        linkText = not o.maintainBrackets
      elseif code == "h" then
        p = p + 2
        linkText = false
      elseif code == "C" or code == "c" then
        keep = o.maintainColor
        if not keep then
          p = p + 2
          local at = strsub(s, p, p)
          if at == "n" or at == "N" then
            local colon = strfind(s, ":", p, true)
            if colon then p = colon + 1 end
          else
            local k = 0
            while k < 8 and p <= n do p = p + 1; k = k + 1 end
          end
        end
      elseif code == "n" then
        keep = not o.stripNewlines
        if not keep then p = p + 2 end
      elseif code == "r" then
        keep = o.maintainColor
        if not keep then p = p + 2 end
      elseif code == "|" then
        put("||")
        p = p + 2
      else
        keep = true
      end
      if keep then
        put("|")
        p = p + 1
      end
    end
  end
  return table.concat(out)
end
-- `StripHyperlinks(text [, maintainColor, maintainBrackets, stripNewlines, maintainAtlases,
-- maintainTextures])`.
function C_StringUtil.StripHyperlinks(text, color, brackets, newlines, atlases, textures)
  text = cString(text, 1, "Usage: local stripped = C_StringUtil.StripHyperlinks(text, options)")
  return stripHyperlinks(text, {
    maintainColor = flag(color), maintainBrackets = flag(brackets), stripNewlines = flag(newlines),
    maintainAtlases = flag(atlases), maintainTextures = flag(textures),
  })
end

-- Whether a |T texture stays: a path that starts with a nonzero integer is a file ID, kept when it
-- is not negative; any other path stays unless it opens as a loose file.
local looseTexture = bridge.loose_texture
local function keepTexture(path)
  local _, _, sign, digits = strfind(path, "^[ \t\n\v\f\r]*([+-]?)(%d*)")
  if digits and digits ~= "" then
    local value = tonumber(digits)
    if sign == "-" then
      if value > 2147483648 then value = 2147483648 end
      value = -value
    elseif value > 2147483647 then
      value = 2147483647
    end
    if value ~= 0 then return value >= 0 end
  end
  return not looseTexture(path)
end
-- The client's strip of the |T...|t textures whose file (the part before the first ':') is a
-- loose file. A |T with no |t after it copies the text before its '|' a second time.
local function stripLooseTextures(s)
  local n = strlen(s)
  local out, start = {}, 1
  while true do
    local bar = strfind(s, "|", start, true)
    if not bar or bar + 1 > n then break end
    table.insert(out, strsub(s, start, bar - 1))
    if strsub(s, bar + 1, bar + 1) ~= "T" then
      table.insert(out, "|")
      start = bar + 1
    else
      local close = strfind(s, "|t", bar + 2, true)
      if not close then break end
      local contents = strsub(s, bar + 2, close - 1)
      local colon = strfind(contents, ":", 1, true)
      if keepTexture(colon and strsub(contents, 1, colon - 1) or contents) then
        table.insert(out, strsub(s, bar, close + 1))
      end
      start = close + 2
      if start > n then return table.concat(out) end
    end
  end
  if start <= n then table.insert(out, strsub(s, start)) end
  return table.concat(out)
end
-- `StripTextureMarkupForLooseFiles(text)`.
function C_StringUtil.StripTextureMarkupForLooseFiles(text)
  text = cString(text, 1, "Usage: local stripped = C_StringUtil.StripTextureMarkupForLooseFiles(text)")
  return stripLooseTextures(text)
end

-- The time the current frame advanced: what this frame's OnUpdate scripts receive as elapsed,
-- the host's tick delta (`time/TickTime.cpp` reads the engine's frame-pass delta).
local tickElapsed = bridge.tick_elapsed
function GetTickTime() return tickElapsed() end

-- `GetCursorDelta()`: how far the cursor moved since the last frame, in `GetCursorPosition`'s
-- units, 0, 0 when it did not. The frame pass records the position after the frame's OnUpdate
-- walk, so every OnUpdate of the next frame reads the same delta.
local lastX, lastY
function GetCursorDelta()
  local x, y = GetCursorPosition()
  if not lastX or not x then return 0, 0 end
  return x - lastX, y - lastY
end
function bridge.cursor_pass()
  lastX, lastY = GetCursorPosition()
end
