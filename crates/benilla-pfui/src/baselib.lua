-- ClassicAPI 1.20's base-library additions over Lua 5.0, as its API reference specifies them:
-- the error height an error handler reads, `scrub`, `difftime`, `table.removemulti`, a byte range
-- from `string.byte` and table replacements in `string.gsub`.
-- Follows ClassicAPI's `baselib/{ErrorCallstack,DebugLocals,DebugStack,Scrub,DiffTime,StringGsub,
-- StringLib}.cpp` and `table/RemoveMulti.cpp`.

-- The handler runs at the raise, inside the failing script (the engine's error function), so the
-- height at its entry, less itself and the error function, is the failing code's. The addon's
-- function stays what geterrorhandler returns.
local nativeSet, nativeGet = seterrorhandler, geterrorhandler
local chosen, setHeight, errorHeight, inHandler
local function dispatch(message)
  local outer, outerIn = errorHeight, inHandler
  errorHeight, inHandler = GetCallstackHeight() - 2, true
  local ok, result = pcall(chosen, message)
  errorHeight, inHandler = outer, outerIn
  if not ok then error(result, 0) end
  return result
end
function seterrorhandler(handler)
  if type(handler) ~= "function" then return nativeSet(handler) end
  chosen = handler
  return nativeSet(dispatch)
end
function geterrorhandler()
  local held = nativeGet()
  if held == dispatch then return chosen end
  return held
end
-- A height set with SetErrorCallstackHeight wins over a raised error's, and only
-- SetErrorCallstackHeight(nil) clears it (`baselib/ErrorCallstack.cpp`).
function GetErrorCallstackHeight() return setHeight or errorHeight end
function SetErrorCallstackHeight(height)
  if height == nil then setHeight = nil; return end
  local n = tonumber(height)
  if not n or n ~= n or n < -2147483648 or n > 2147483647 then
    error("bad argument #1 to `SetErrorCallstackHeight' (outside of expected range -2147483648 to 2147483647 - "
      .. "Usage: SetErrorCallstackHeight([height]))", 0)
  end
  setHeight = n >= 0 and math.floor(n) or math.ceil(n)
end
-- `debuglocals([level [, skipFunctionsAndUserdata]])` (ClassicAPI's `baselib/DebugLocals.cpp`):
-- a level's locals, then its upvalues, one `name=value` line each, at any time. Level 1 is the
-- caller; below 1 or not a number is 1; a level that does not exist gives "". A whole number
-- prints as an integer, any other with six decimals, an infinity or NaN as `Infinite`; a string is
-- quoted and ends at its first newline; a table's header is its ToDebugString result, else a
-- frame's name or object type, else `<table>`, and at the top level its fields follow one space in
-- between `{` and `}`; a function prints where it is defined. The second argument leaves out
-- function and userdata values. The text stops at 4095 bytes.
local frameVariables, functionSource, threadStack, nativeOver = ...
local function collect(...) return arg end
local function skipped(value, skip)
  local kind = type(value)
  return skip and (kind == "function" or kind == "userdata")
end
local function number(v)
  if v ~= v or v == 1/0 or v == -1/0 then return "Infinite" end
  if math.floor(v) == v then
    if v >= 9223372036854775808 or v < -9223372036854775808 then return "-9223372036854775808" end
    return string.format("%.0f", v)
  end
  return string.format("%.6f", v)
end
local function header(t)
  local method = t.ToDebugString
  if type(method) == "function" then
    local text = method(t)
    if type(text) == "string" then return text end
    return ""
  end
  if type(rawget(t, 0)) == "userdata" then
    local ok, name = pcall(t.GetName, t)
    if ok and type(name) == "string" then return name end
    local ok2, kind = pcall(t.GetObjectType, t)
    if ok2 and type(kind) == "string" then return kind end
  end
  return "<table>"
end
local value
local function contents(t, skip)
  local any = false
  for _, field in next, t do
    if not skipped(field, skip) then any = true; break end
  end
  if not any then return "" end
  local lines = { "{\n" }
  for key, field in next, t do
    if not skipped(field, skip) then
      local k
      if tonumber(key) then k = number(tonumber(key))
      elseif type(key) == "string" then k = key
      else k = type(key) end
      table.insert(lines, " " .. k .. "=" .. value(field, false, skip) .. "\n")
    end
  end
  table.insert(lines, "}")
  return table.concat(lines)
end
function value(v, top, skip)
  local kind = type(v)
  if kind == "nil" then return "nil" end
  if kind == "boolean" then return v and "true" or "false" end
  if kind == "userdata" then return "<userdata>" end
  if kind == "number" then return number(v) end
  if kind == "string" then
    local cut = string.find(v, "[\n%z]")
    return "\"" .. (cut and string.sub(v, 1, cut - 1) or v) .. "\""
  end
  if kind == "table" then return header(v) .. (top and contents(v, skip) or "") end
  if kind == "function" then
    local source, line = functionSource(v)
    return "<function> defined " .. source .. ":" .. tostring(line)
  end
  return "<" .. kind .. ">"
end
debuglocals = nativeOver(function(level, skip)
  level = tonumber(level) or 0
  level = level >= 0 and math.floor(level) or math.ceil(level)
  if level <= 0 then level = 1 end
  -- Two levels further out: this function and the native over it.
  local values = collect(frameVariables(level + 2))
  if not values[1] then return "" end
  local lines = {}
  for i = 1, values[1] + values[2] do
    local name, v = values[1 + 2 * i], values[2 + 2 * i]
    if not skipped(v, skip) then table.insert(lines, name .. "=" .. value(v, true, skip) .. "\n") end
  end
  local text = table.concat(lines)
  if string.len(text) > 4095 then text = string.sub(text, 1, 4095) end
  return text
end)
-- The engine's text, two levels further out: this function and the native over it, whose own level
-- is 0. With a coroutine first, its levels are read instead and `start` defaults to 0, its
-- innermost level: the arguments after it as the DLL leaves them, a 0 put first unless a number is.
local engineStack = debugstack
debugstack = nativeOver(function(first, ...)
  if type(first) == "thread" then
    local running = first == coroutine.running()
    -- Another coroutine's levels start right past the engine's own frame.
    local up = running and 2 or 1
    local function levels(...)
      if type(arg[1]) ~= "number" then return up, unpack(arg) end
      arg[1] = arg[1] + up
      return unpack(arg)
    end
    if running then return engineStack(levels(unpack(arg))) end
    return threadStack(first, engineStack, levels(unpack(arg)))
  end
  if first == nil then return engineStack(3) end
  if type(first) ~= "number" then return engineStack(3, first, unpack(arg)) end
  return engineStack(first + 2, unpack(arg))
end)

function scrub(...)
  local out = {}
  for i = 1, arg.n do
    local t = type(arg[i])
    if t == "boolean" or t == "number" or t == "string" then out[i] = arg[i] end
  end
  return unpack(out, 1, arg.n)
end

-- C difftime over the two arguments as time_t, so each is truncated first (`DiffTime.cpp`).
local function whole(v) return v >= 0 and math.floor(v) or math.ceil(v) end
function difftime(time2, time1)
  local t2 = tonumber(time2)
  if not t2 then
    error("bad argument #1 to `difftime' (number expected, got " .. (time2 == nil and "no value" or type(time2)) .. ")", 0)
  end
  local t1 = time1 == nil and 0 or tonumber(time1)
  if not t1 then error("bad argument #2 to `difftime' (number expected, got " .. type(time1) .. ")", 0) end
  return whole(t2) - whole(t1)
end

function table.removemulti(t, pos, count)
  local n = table.getn(t)
  if n == 0 then return end
  pos, count = pos or n, count or 1
  if pos < 1 or count < 0 or pos + count - 1 > n then error("parameters out of bounds", 0) end
  local removed = {}
  for i = 1, count do removed[i] = t[pos + i - 1] end
  for i = pos, n - count do t[i] = t[i + count] end
  for i = n - count + 1, n do t[i] = nil end
  table.setn(t, n - count)
  return unpack(removed, 1, count)
end

-- `string.byte(s [, i [, j]])`: each byte from i to j, negative positions from the end.
local nativeByte = string.byte
function string.byte(s, i, j)
  if j == nil then return nativeByte(s, i) end
  s = tostring(s)
  local len = string.len(s)
  i = tonumber(i) or 1
  j = tonumber(j) or i
  if i < 0 then i = len + i + 1 end
  if j < 0 then j = len + j + 1 end
  if i < 1 then i = 1 end
  if j > len then j = len end
  if i > j then return end
  if j - i >= 2000 then error("stack overflow (string slice too long)", 0) end
  local out = {}
  for k = i, j do out[k - i + 1] = nativeByte(s, k) end
  return unpack(out, 1, j - i + 1)
end
strbyte = string.byte

-- `string.gsub` with 5.1's replacements (`baselib/StringGsub.cpp`): a table looks up the first
-- capture, or the whole match, and a nil or false value keeps the match, any other value that is
-- not a string or number is an error; a string replacement reads `%0` as the whole match and `%1`
-- as the whole match when the pattern has no captures. A function stays the engine's (5.0: nil or
-- false deletes the match), as does a string with neither escape. The loop is 5.0's str_gsub over
-- `string.find`, which anchors and matches as its match loop does.
local nativeGsub, nativeFind, strsub, strlen, tinsert = string.gsub, string.find, string.sub, string.len, table.insert
local function found(...) return arg end
local function expand(repl, whole, r, ncaps)
  local out, i, len = {}, 1, strlen(repl)
  while i <= len do
    local c = strsub(repl, i, i)
    if c ~= "%" then
      tinsert(out, c)
    else
      i = i + 1
      local d = strsub(repl, i, i)
      if nativeFind(d, "^%d$") then
        local k = tonumber(d)
        if k == 0 or (k == 1 and ncaps == 0) then tinsert(out, whole)
        elseif k <= ncaps then tinsert(out, tostring(r[k + 2]))
        else error("invalid capture index", 0) end
      else
        tinsert(out, d)
      end
    end
    i = i + 1
  end
  return table.concat(out)
end
function string.gsub(s, pattern, repl, max)
  local kind = type(repl)
  if kind == "function" or kind == "number" or (kind == "string" and not nativeFind(repl, "%%[01]")) then
    return nativeGsub(s, pattern, repl, max)
  end
  if kind ~= "string" and kind ~= "table" then
    error("bad argument #3 to `gsub' (string/function/table expected)", 0)
  end
  s, pattern = tostring(s), tostring(pattern)
  local len = strlen(s)
  local anchor = strsub(pattern, 1, 1) == "^"
  max = tonumber(max) or len + 1
  local pos, n, out = 1, 0, {}
  while n < max do
    local r = found(nativeFind(s, pattern, pos))
    if not r[1] then break end
    local st, en = r[1], r[2]
    tinsert(out, strsub(s, pos, st - 1))
    n = n + 1
    local whole, ncaps = strsub(s, st, en), r.n - 2
    if kind == "string" then
      tinsert(out, expand(repl, whole, r, ncaps))
    else
      local value = repl[ncaps > 0 and r[3] or whole]
      local t = type(value)
      if value == nil or value == false then tinsert(out, whole)
      elseif t == "string" or t == "number" then tinsert(out, tostring(value))
      else error("invalid replacement value (a " .. t .. ")", 0) end
    end
    if en >= st then
      pos = en + 1
    else
      if st <= len then tinsert(out, strsub(s, st, st)) end
      pos = st + 1
    end
    if anchor or pos > len + 1 then break end
  end
  if pos <= len then tinsert(out, strsub(s, pos)) end
  return table.concat(out), n
end
gsub = string.gsub
