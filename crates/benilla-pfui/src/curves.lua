-- ClassicAPI's C_CurveUtil and its curve objects, as the 3.80.2 client has them: a curve of numbers
-- and one of colours, at most 256 points kept sorted by x. A new point goes before the points of the
-- same x, and a list keeps the order it gave them. A colour holds 8 bits a channel. A point read
-- back is a new copy of the addon's `Vector2DMixin` with x and y, or a table of x and a copy of
-- `ColorMixin`; without the mixin that is an error.
--
-- An object is a table with its class's methods, whose names are read-only; it takes any other key.
-- Argument errors are the generated readers', a method's own error names the class and the method
-- with the taint line. The three `Evaluate*` of C_CurveUtil name themselves and their caller's line.
--
-- No secret values; this client has no game curves, so `EvaluateGameCurve` answers 0. The chunk
-- takes the layer's private table: the arithmetic is there (`curve_eval.rs`), and `isCurve` and
-- `evaluateCurve` stay there for the seconds formatter's curve settings.
-- Follows ClassicAPI's `curve/Curve.cpp` and `lua/MixinTable.cpp`.
local shared = ...
local single, packColor, unpackColor = shared.single, shared.packColor, shared.unpackColor
local argError, finiteFloat = shared.argError, shared.finiteFloat
local getn, floor, ceil = table.getn, math.floor, math.ceil

local LINEAR, CUBIC = 0, 3
local MAX_POINTS = 256
local SCALAR, COLOR = "LuaCurveObject", "LuaColorCurveObject"

-- Each object's class, its type, and its points as two lists: every x, and every value or colour.
local state = setmetatable({}, { __mode = "k" })
local create

-- The object's state; an object of another class, or none, is the usage error at `self`.
local function own(self, class, usage)
  local s = state[self]
  if not s or class and s.class ~= class then argError(1, usage) end
  return s
end
local function methodError(class, method, message)
  error(shared.pendingError(class, method, message), 0)
end
local function tooMany(s, method, count)
  methodError(s.class, method,
    "attempted to assign too many points to a curve (expected no more than " .. count .. " points)")
end

-- A new table of the mixin's keys.
local function mixinCopy(name)
  local mixin = rawget(getfenv(0), name)
  if type(mixin) ~= "table" then error("unable to find mixin or metatable (" .. name .. ")", 0) end
  local out = {}
  for k, v in pairs(mixin) do out[k] = v end
  return out
end
local function pushColor(color)
  local out = mixinCopy("ColorMixin")
  out.r, out.g, out.b, out.a = unpackColor(color)
  return out
end
local function pushPoint(s, i)
  if s.class == COLOR then return { x = s.xs[i], y = pushColor(s.values[i]) } end
  local out = mixinCopy("Vector2DMixin")
  out.x, out.y = s.xs[i], s.values[i]
  return out
end

-- A finite number field within single precision, or nil.
local function floatField(t, key)
  local n = tonumber(t[key])
  if n and n >= -3.4028234663852886e38 and n <= 3.4028234663852886e38 then return single(n) end
end
-- A colour argument packed: a table with r, g, b and a, each required; else nil.
local function readColor(color)
  if type(color) ~= "table" then return nil end
  local r, g = floatField(color, "r"), floatField(color, "g")
  local b, a = floatField(color, "b"), floatField(color, "a")
  if r and g and b and a then return packColor(r, g, b, a) end
end
-- `Arg::Index`: an index from 1, read as one from 0 that wraps below it.
local function indexArg(v, usage)
  local n = tonumber(v)
  if not (n and n >= 0 and n <= 4294967295) then
    argError(2, usage, "outside of expected range 0 to 4294967295")
  end
  n = n - 1
  if n < 0 then return n > -1 and 0 or 4294967295 end
  if n >= 2147483648 then return 2147483648 end
  return floor(n)
end

local function base(methods)
  function methods:GetType()
    return own(self, nil, "Usage: local curveType = self:GetType()").type
  end
  -- A number whose truncated low byte is one of the types.
  function methods:SetType(kind)
    local usage = "Usage: self:SetType(type)"
    local s = own(self, nil, usage)
    local n = tonumber(kind)
    if not n then argError(2, usage) end
    if not (n > -9223372036854775808 and n < 9223372036854775808) then n = 0 end
    n = n >= 0 and floor(n) or ceil(n)
    n = n - floor(n / 256) * 256
    if n > CUBIC then argError(2, usage) end
    s.type = n
  end
  function methods:HasSecretValues()
    own(self, nil, "Usage: local hasSecretValues = self:HasSecretValues()")
    return false
  end
end

-- The methods both classes have; `addPoint` and `element` read a point as the class does.
local function class(name, addPoint, element)
  local methods = {}
  base(methods)
  function methods:SetToDefaults()
    local s = own(self, name, "Usage: self:SetToDefaults()")
    s.xs, s.values, s.type = {}, {}, LINEAR
  end
  function methods:ClearPoints()
    local s = own(self, name, "Usage: self:ClearPoints()")
    s.xs, s.values = {}, {}
  end
  function methods:GetPointCount()
    return getn(own(self, name, "Usage: local count = self:GetPointCount()").xs)
  end
  function methods:Copy()
    local s = own(self, name, "Usage: local curve = self:Copy()")
    local xs, values = {}, {}
    for i, x in ipairs(s.xs) do xs[i], values[i] = x, s.values[i] end
    return create(name, xs, values, s.type)
  end
  function methods:AddPoint(x, value)
    local usage = "Usage: self:AddPoint(point)"
    local s = own(self, name, usage)
    x, value = addPoint(x, value, usage)
    local xs = s.xs
    local count = getn(xs)
    if count >= MAX_POINTS then tooMany(s, "AddPoint", count) end
    local at = count + 1
    for i = 1, count do
      if not (xs[i] < x) then at = i; break end
    end
    table.insert(xs, at, x)
    table.insert(s.values, at, value)
  end
  function methods:SetPoints(list)
    local usage = "Usage: self:SetPoints(point)"
    local s = own(self, name, usage)
    if type(list) ~= "table" then argError(2, usage) end
    local read, readValues = {}, {}
    for i, p in ipairs(list) do
      if type(p) ~= "table" then argError(3, usage) end
      read[i], readValues[i] = element(p, usage)
    end
    local count = getn(read)
    if count > MAX_POINTS then tooMany(s, "SetPoints", count) end
    for i = 2, count do
      local x, value, at = read[i], readValues[i], i
      while at > 1 and x < read[at - 1] do
        read[at], readValues[at] = read[at - 1], readValues[at - 1]
        at = at - 1
      end
      read[at], readValues[at] = x, value
    end
    s.xs, s.values = read, readValues
  end
  function methods:GetPoint(index)
    local usage = "Usage: local point = self:GetPoint(index)"
    local s = own(self, name, usage)
    local i = indexArg(index, usage) + 1
    if i > getn(s.xs) then return nil end
    return pushPoint(s, i)
  end
  function methods:GetPoints()
    local s = own(self, name, "Usage: local point = self:GetPoints()")
    local out = {}
    for i = 1, getn(s.xs) do out[i] = pushPoint(s, i) end
    return out
  end
  function methods:RemovePoint(index)
    local usage = "Usage: self:RemovePoint(index)"
    local s = own(self, name, usage)
    local i = indexArg(index, usage)
    if i >= getn(s.xs) then
      methodError(name, "RemovePoint", "attempted to remove an invalid curve point (index "
        .. string.format("%.0f", i) .. " out of range)")
    end
    table.remove(s.xs, i + 1)
    table.remove(s.values, i + 1)
  end
  return methods
end

local evaluators = { [SCALAR] = shared.curveNumber, [COLOR] = shared.curveColor }
local function evaluate(s, x) return evaluators[s.class](s.type, s.xs, s.values, x) end

-- Two numbers, with no check that they are finite.
local Scalar = class(SCALAR, function(x, y, usage)
  x, y = tonumber(x), tonumber(y)
  if not x or not y then argError(2, usage) end
  return single(x), single(y)
end, function(p, usage)
  local x, y = floatField(p, "x"), floatField(p, "y")
  if not x or not y then argError(3, usage) end
  return x, y
end)
function Scalar:Evaluate(x)
  local usage = "Usage: local y = self:Evaluate(x)"
  return evaluate(own(self, SCALAR, usage), finiteFloat(x, 2, usage))
end

local Color = class(COLOR, function(x, color, usage)
  x = finiteFloat(x, 2, usage)
  color = readColor(color)
  if not color then argError(3, usage) end
  return x, color
end, function(p, usage)
  local x = finiteFloat(p.x, 4, usage, "x")
  local color = readColor(p.y)
  if not color then argError(4, usage, nil, "y") end
  return x, color
end)
function Color:Evaluate(x)
  local usage = "Usage: local y = self:Evaluate(x)"
  return pushColor(evaluate(own(self, COLOR, usage), finiteFloat(x, 2, usage)))
end
function Color:EvaluateUnpacked(x)
  local usage = "Usage: local r, g, b, a = self:EvaluateUnpacked(x)"
  return unpackColor(evaluate(own(self, COLOR, usage), finiteFloat(x, 2, usage)))
end

local function meta(name, methods)
  return {
    __index = methods,
    __newindex = function(self, key, value)
      if methods[key] ~= nil then error("Attempted to assign to read-only key " .. tostring(key), 0) end
      rawset(self, key, value)
    end,
    __tostring = function(self) return name .. ": " .. state[self].address end,
    __metatable = false,
  }
end
local metas = { [SCALAR] = meta(SCALAR, Scalar), [COLOR] = meta(COLOR, Color) }
create = function(name, xs, values, kind)
  local curve = {}
  local _, _, address = string.find(tostring(curve), "^table: (.*)$")
  state[curve] = { class = name, xs = xs or {}, values = values or {}, type = kind or LINEAR, address = address or "?" }
  return setmetatable(curve, metas[name])
end

C_CurveUtil = C_CurveUtil or {}
function C_CurveUtil.CreateCurve() return create(SCALAR) end
function C_CurveUtil.CreateColorCurve() return create(COLOR) end

-- An argument error with the function's name and the line of its caller, called by it directly.
local function refuse(name, slot, usage, what)
  if what then usage = what .. " - " .. usage end
  error("bad argument #" .. slot .. " to '" .. name .. "' (" .. usage .. ")", 3)
end
-- Both colours are read, whichever is taken; the condition is any value but nil.
function C_CurveUtil.EvaluateColorFromBoolean(which, ifTrue, ifFalse)
  local name = "EvaluateColorFromBoolean"
  local usage = "Usage: local value = C_CurveUtil." .. name .. "(boolean, valueIfTrue, valueIfFalse)"
  if which == nil then refuse(name, 1, usage) end
  local a, b = readColor(ifTrue), readColor(ifFalse)
  if not a then refuse(name, 2, usage) end
  if not b then refuse(name, 3, usage) end
  return pushColor(which and a or b)
end
-- A channel: a number, clamped to 0..1 (NaN is 0), as the byte it rounds to.
local function colorValue(v)
  if type(v) ~= "number" then return nil end
  if not (v > 0) then v = 0 elseif v > 1 then v = 1 end
  return floor(v * 255 + 0.5)
end
function C_CurveUtil.EvaluateColorValueFromBoolean(which, ifTrue, ifFalse)
  local name = "EvaluateColorValueFromBoolean"
  local usage = "Usage: local value = C_CurveUtil." .. name .. "(boolean, valueIfTrue, valueIfFalse)"
  if which == nil then refuse(name, 1, usage) end
  local a, b = colorValue(ifTrue), colorValue(ifFalse)
  if not a then refuse(name, 2, usage) end
  if not b then refuse(name, 3, usage) end
  local value = unpackColor((which and a or b) * 65536)
  return value
end
-- Every curve ID is outside the table of game curves this client does not have.
function C_CurveUtil.EvaluateGameCurve(id, x)
  local name, usage = "EvaluateGameCurve", "Usage: local y = C_CurveUtil.EvaluateGameCurve(curveID, x)"
  if id == nil then refuse(name, 1, usage) end
  local n = tonumber(id)
  if not n or n ~= n or n == math.huge or n == -math.huge then
    refuse(name, 1, usage, "must be a finite number")
  end
  if n < -2147483648 or n > 2147483647 then
    refuse(name, 1, usage, "outside of expected range -2147483648 to 2147483647")
  end
  if x == nil then refuse(name, 2, usage) end
  n = tonumber(x)
  if not n or n ~= n or n == math.huge or n == -math.huge then
    refuse(name, 2, usage, "must be a finite number")
  end
  if n < -3.4028234663852886e38 or n > 3.4028234663852886e38 then
    refuse(name, 2, usage, "outside of expected range -3.402823e+38 to 3.402823e+38")
  end
  return 0
end

function shared.isCurve(value)
  local s = state[value]
  return s ~= nil and s.class == SCALAR
end
function shared.evaluateCurve(curve, x) return evaluate(state[curve], x) end
