-- ClassicAPI's C_CurveUtil.CreateCurve (curve/Curve.cpp, as the 3.80.2 client has it): a scalar
-- curve of at most 256 points kept sorted by x, a new point going before the points of the same
-- x. Evaluate: no points 0, one point its value; below the first point or past the last the end
-- point's value (no extrapolation). Linear interpolates, Step takes the last point at or before
-- x, Cosine eases by (1 - cos(t pi)) / 2, Cubic is a uniform Catmull-Rom over the points from the
-- second to the one before last (the ends only steer it, flat outside them), Cosine with fewer
-- than four points. A point read back is a copy of Vector2DMixin's keys with x and y (ClassicAPI's
-- MixinTable::Push: no metatable, an error when the mixin is missing). A colour curve holds a
-- colour of 8 bits a channel per point (an argument channel clamped to 0..1, rounded half up) and
-- runs the same arithmetic per channel, packing the result by rounding half to even into the low
-- byte, unclamped (a Cubic overshoot wraps); its points read back as `{ x, y = ColorMixin copy }`.
-- No secret values; this client has no game curves, so `EvaluateGameCurve` answers 0. The chunk
-- takes the layer's private table and leaves `isCurve` and `evaluateCurve` there, for the seconds
-- formatter's curve settings (`Curve::ToScalar`).
-- Follows ClassicAPI's `curve/Curve.cpp`.
local shared = ...

local LINEAR, STEP, COSINE, CUBIC = 0, 1, 2, 3
local MAX_POINTS = 256

local Curve = {}
local CurveMeta = { __index = Curve, __metatable = false }
local scalars = setmetatable({}, { __mode = "k" })
local function newCurve(kind)
  local curve = setmetatable({ points = {}, type = kind }, CurveMeta)
  scalars[curve] = true
  return curve
end

local function number(value, method, slot)
  local n = tonumber(value)
  if not n then error("Usage: LuaCurveObject:" .. method .. "(): bad argument #" .. slot, 0) end
  return n
end

local function point(p)
  local mixin = rawget(getfenv(0), "Vector2DMixin")
  if type(mixin) ~= "table" then error("unable to find mixin or metatable (Vector2DMixin)", 0) end
  local out = {}
  for k, v in pairs(mixin) do out[k] = v end
  out.x, out.y = p.x, p.y
  return out
end
local function tooMany(method, count, class)
  error(shared.pendingError(class or "LuaCurveObject", method,
    "attempted to assign too many points to a curve (expected no more than " .. count .. " points)"), 0)
end

function Curve:GetType() return self.type end
function Curve:SetType(kind)
  local t = math.floor(number(kind, "SetType", 1))
  if t < LINEAR or t > CUBIC then error("LuaCurveObject:SetType(): invalid curve type", 0) end
  self.type = t
end
function Curve:HasSecretValues() return false end
function Curve:SetToDefaults() self.points = {}; self.type = LINEAR end
function Curve:ClearPoints() self.points = {} end
function Curve:GetPointCount() return table.getn(self.points) end
function Curve:AddPoint(x, y)
  x, y = number(x, "AddPoint", 1), number(y, "AddPoint", 2)
  local points = self.points
  if table.getn(points) >= MAX_POINTS then tooMany("AddPoint", table.getn(points)) end
  -- Before the first point of the same or a larger x.
  local at = table.getn(points) + 1
  for i, p in ipairs(points) do
    if p.x >= x then at = i; break end
  end
  table.insert(points, at, { x = x, y = y })
end
function Curve:GetPoint(index)
  local p = self.points[tonumber(index) or 0]
  if p then return point(p) end
end
function Curve:GetPoints()
  local out = {}
  for i, p in ipairs(self.points) do out[i] = point(p) end
  return out
end
function Curve:RemovePoint(index)
  index = tonumber(index)
  if not index or not self.points[index] then
    error(shared.pendingError("LuaCurveObject", "RemovePoint", "attempted to remove an invalid curve point (index "
      .. string.format("%u", math.max((index or 1) - 1, 0)) .. " out of range)"), 0)
  end
  table.remove(self.points, index)
end
function Curve:SetPoints(list)
  local points = {}
  for i, p in ipairs(list or {}) do
    points[i] = { x = number(p.x, "SetPoints", 1), y = number(p.y, "SetPoints", 1) }
  end
  if table.getn(points) > MAX_POINTS then tooMany("SetPoints", table.getn(points)) end
  table.sort(points, function(a, b) return a.x < b.x end)
  self.points = points
end
function Curve:Copy()
  local copy = newCurve(self.type)
  for i, p in ipairs(self.points) do copy.points[i] = { x = p.x, y = p.y } end
  return copy
end

-- The first point in first..last past x (std::upper_bound).
local function upper(points, first, last, x)
  for i = first, last do
    if x < points[i].x then return i end
  end
  return last + 1
end
local function linear(a, b, x)
  local dx = b.x - a.x
  if dx <= 0 then return b.y end
  return (x - a.x) / dx * (b.y - a.y) + a.y
end
local function cosine(a, b, x)
  local dx = b.x - a.x
  if dx <= 0 then return b.y end
  return (1 - math.cos((x - a.x) / dx * math.pi)) * 0.5 * (b.y - a.y) + a.y
end
local function catmullRom(v0, p1, p2, v3, x)
  local dx = p2.x - p1.x
  if dx <= 0 then return p1.y end
  local t, v1, v2 = (x - p1.x) / dx, p1.y, p2.y
  return ((1.5 * v1 - 0.5 * v0 - 1.5 * v2 + 0.5 * v3) * t + (v0 - 2.5 * v1 + 2 * v2 - 0.5 * v3)) * t * t
    + (0.5 * v2 - 0.5 * v0) * t + v1
end

-- The curve's value at x by `value(point)`, or nothing and the point whose stored value stands
-- (an end, or a Step).
local function interpolate(points, kind, x, value)
  local n = table.getn(points)
  local function at(i) return { x = points[i].x, y = value(points[i]) } end
  if kind == CUBIC and n >= 4 then
    local it = upper(points, 2, n - 1, x)
    if it == 2 then return nil, points[2] end
    if it == n then return nil, points[n - 1] end
    return catmullRom(value(points[it - 2]), at(it - 1), at(it), value(points[it + 1]), x)
  end
  local it = upper(points, 1, n, x)
  if it == 1 then return nil, points[1] end
  if it == n + 1 then return nil, points[n] end
  if kind == STEP then return nil, points[it - 1] end
  if kind == LINEAR then return linear(at(it - 1), at(it), x) end
  return cosine(at(it - 1), at(it), x)
end
local function y(p) return p.y end

function Curve:Evaluate(x)
  x = number(x, "Evaluate", 1)
  local points = self.points
  local n = table.getn(points)
  if n == 0 then return 0 end
  if n == 1 then return points[1].y end
  local v, stored = interpolate(points, self.type, x, y)
  if stored then return stored.y end
  return v
end

-- Colour curves (`LuaColorCurveObject`): the base methods, and points of a colour.
local CLASS = "LuaColorCurveObject"
local ColorCurve = {}
local ColorCurveMeta = { __index = ColorCurve, __metatable = false }
for _, name in ipairs({ "GetType", "HasSecretValues", "SetToDefaults", "ClearPoints", "GetPointCount" }) do
  ColorCurve[name] = Curve[name]
end
local function colorNumber(value, method, slot)
  local n = tonumber(value)
  if not n then error("Usage: " .. CLASS .. ":" .. method .. "(): bad argument #" .. slot, 0) end
  return n
end
function ColorCurve:SetType(kind)
  local t = math.floor(colorNumber(kind, "SetType", 1))
  if t < LINEAR or t > CUBIC then error(CLASS .. ":SetType(): invalid curve type", 0) end
  self.type = t
end

local function finite(v) return type(v) == "number" and v == v and v > -3.4028234663852886e38 and v < 3.4028234663852886e38 end
-- An argument channel: clamped to 0..1, then rounded half up to a byte.
local function packArgument(c)
  if c < 0 then c = 0 elseif c > 1 then c = 1 end
  return math.floor(c * 255 + 0.5)
end
-- A colour argument: a table with r, g, b and a, each a finite number; else the usage error.
local function readColor(color, usage)
  if type(color) ~= "table" then error(usage, 0) end
  local out = {}
  for i, key in ipairs({ "r", "g", "b", "a" }) do
    local v = color[key]
    if not finite(v) then error(usage, 0) end
    out[i] = packArgument(v)
  end
  return out
end
local function mixinCopy(name, fields)
  local mixin = rawget(getfenv(0), name)
  if type(mixin) ~= "table" then error("unable to find mixin or metatable (" .. name .. ")", 0) end
  local out = {}
  for k, v in pairs(mixin) do out[k] = v end
  for k, v in pairs(fields) do out[k] = v end
  return out
end
local function pushColor(bytes)
  return mixinCopy("ColorMixin", { r = bytes[1] / 255, g = bytes[2] / 255, b = bytes[3] / 255, a = bytes[4] / 255 })
end
local function colorPoint(p) return { x = p.x, y = pushColor(p.c) } end
-- The evaluated channel packed: rounded half to even, the low byte.
local function packEvaluated(c)
  local v = c * 255
  local f = math.floor(v)
  local d = v - f
  if d > 0.5 or (d == 0.5 and f - math.floor(f / 2) * 2 == 1) then f = f + 1 end
  return f - math.floor(f / 256) * 256
end

function ColorCurve:AddPoint(x, color)
  local usage = "Usage: self:AddPoint(point)"
  if not finite(tonumber(x)) then error(usage, 0) end
  local c = readColor(color, usage)
  x = tonumber(x)
  local points = self.points
  if table.getn(points) >= MAX_POINTS then tooMany("AddPoint", table.getn(points), CLASS) end
  local at = table.getn(points) + 1
  for i, p in ipairs(points) do
    if p.x >= x then at = i; break end
  end
  table.insert(points, at, { x = x, c = c })
end
function ColorCurve:GetPoint(index)
  local p = self.points[tonumber(index) or 0]
  if p then return colorPoint(p) end
end
function ColorCurve:GetPoints()
  local out = {}
  for i, p in ipairs(self.points) do out[i] = colorPoint(p) end
  return out
end
function ColorCurve:RemovePoint(index)
  index = tonumber(index)
  if not index or not self.points[index] then
    error(shared.pendingError(CLASS, "RemovePoint", "attempted to remove an invalid curve point (index "
      .. string.format("%u", math.max((index or 1) - 1, 0)) .. " out of range)"), 0)
  end
  table.remove(self.points, index)
end
function ColorCurve:SetPoints(list)
  local usage = "Usage: self:SetPoints(points)"
  local points = {}
  for i, p in ipairs(list or {}) do
    if type(p) ~= "table" or not finite(p.x) then error(usage, 0) end
    points[i] = { x = p.x, c = readColor(p.y, usage) }
  end
  if table.getn(points) > MAX_POINTS then tooMany("SetPoints", table.getn(points), CLASS) end
  table.sort(points, function(a, b) return a.x < b.x end)
  self.points = points
end
function ColorCurve:Copy()
  local copy = setmetatable({ points = {}, type = self.type }, ColorCurveMeta)
  for i, p in ipairs(self.points) do copy.points[i] = { x = p.x, c = p.c } end
  return copy
end
-- The colour at x as four bytes.
local function evaluateColor(self, x)
  local points = self.points
  local n = table.getn(points)
  if n == 0 then return { 0, 0, 0, 0 } end
  if n == 1 then return points[1].c end
  local bytes = {}
  for i = 1, 4 do
    local v, stored = interpolate(points, self.type, x, function(p) return p.c[i] / 255 end)
    if stored then return stored.c end
    bytes[i] = packEvaluated(v)
  end
  return bytes
end
function ColorCurve:Evaluate(x)
  return pushColor(evaluateColor(self, colorNumber(x, "Evaluate", 1)))
end
function ColorCurve:EvaluateUnpacked(x)
  local c = evaluateColor(self, colorNumber(x, "EvaluateUnpacked", 1))
  return c[1] / 255, c[2] / 255, c[3] / 255, c[4] / 255
end

C_CurveUtil = C_CurveUtil or {}
function C_CurveUtil.CreateCurve() return newCurve(LINEAR) end
function C_CurveUtil.CreateColorCurve()
  return setmetatable({ points = {}, type = LINEAR }, ColorCurveMeta)
end
function C_CurveUtil.EvaluateColorFromBoolean(which, ifTrue, ifFalse)
  local usage = "Usage: local value = C_CurveUtil.EvaluateColorFromBoolean(boolean, valueIfTrue, valueIfFalse)"
  if type(which) ~= "boolean" then error(usage, 2) end
  local a, b = readColor(ifTrue, usage), readColor(ifFalse, usage)
  return pushColor(which and a or b)
end
-- A single colour value: a number, clamped to 0..1 (NaN is 0), as a byte / 255.
local function colorValue(v, usage)
  if type(v) ~= "number" then error(usage, 2) end
  if not (v > 0) then v = 0 elseif v > 1 then v = 1 end
  return math.floor(v * 255 + 0.5) / 255
end
function C_CurveUtil.EvaluateColorValueFromBoolean(which, ifTrue, ifFalse)
  local usage = "Usage: local value = C_CurveUtil.EvaluateColorValueFromBoolean(boolean, valueIfTrue, valueIfFalse)"
  if type(which) ~= "boolean" then error(usage, 2) end
  local a, b = colorValue(ifTrue, usage), colorValue(ifFalse, usage)
  if which then return a end
  return b
end
-- This client has no game curves: every curve ID answers 0, as one outside the table does.
function C_CurveUtil.EvaluateGameCurve(id, x)
  local usage = "Usage: local y = C_CurveUtil.EvaluateGameCurve(curveID, x)"
  if id == nil then error(usage, 2) end
  local n = tonumber(id)
  if not finite(n) then error("bad argument #1 to 'EvaluateGameCurve' (must be a finite number)", 2) end
  if n < -2147483648 or n > 2147483647 then
    error("bad argument #1 to 'EvaluateGameCurve' (outside of expected range -2147483648 to 2147483647)", 2)
  end
  if not finite(tonumber(x)) then error(usage, 2) end
  return 0
end

shared.isCurve = function(value) return scalars[value] == true end
shared.evaluateCurve = function(curve, x) return Curve.Evaluate(curve, x) end
