-- Animation groups, animations and a path's control points, as ClassicAPI gives regions
-- `region:CreateAnimationGroup()`: the group's order lists, its loop states and pending finish,
-- each animation's delays, throttle and smoothing, the state a region gets back once in each update
-- walk before its groups apply, and the frame-wide `SetMaxAnimFramerate`. Follows ClassicAPI's `animation/Group.cpp`,
-- `animation/Anim.cpp`, `animation/Path.cpp`, `animation/Object.cpp`, `animation/Region.cpp`,
-- `animation/Framerate.cpp` and, for what an XML attribute sets, `animation/Xml.cpp`.
local tables, shapeEngine = ...
local error, type, tostring, tonumber, pairs, ipairs = error, type, tostring, tonumber, pairs, ipairs
local getn, tinsert, tremove = table.getn, table.insert, table.remove
local strlower, strupper, strsub, strlen, strfind = string.lower, string.upper, string.sub,
  string.len, string.find
local floor, abs, cos, huge = math.floor, math.abs, math.cos, math.huge
local G = getfenv(0)

-- Arguments --------------------------------------------------------------------------------------

-- A number counts as a string and a numeric string as a number, as lua_isstring and
-- lua_isnumber take them.
local function isString(v) return type(v) == 'string' or type(v) == 'number' end
local function truncate(n) if n >= 0 then return floor(n) end return -floor(-n) end
local FLT_MAX = 3.4028234663852886e38

-- The argument error a method raises (`luaL_argerror` on a method call counts from the first
-- argument after self).
local function fail(slot, method, usage, detail)
  if detail then usage = detail .. ' - ' .. usage end
  error('bad argument #' .. (slot - 1) .. ' to `' .. method .. "' (" .. usage .. ')', 0)
end
local function number(v, slot, method, usage)
  local n = tonumber(v)
  if not n then fail(slot, method, usage) end
  if n ~= n or n == huge or n == -huge then fail(slot, method, usage, 'must be a finite number') end
  if n < -FLT_MAX or n > FLT_MAX then
    fail(slot, method, usage, 'outside of expected range -3.402823e+38 to 3.402823e+38')
  end
  return n
end
local function rawNumber(v, slot, method, usage)
  local n = tonumber(v)
  if not n then fail(slot, method, usage) end
  return n
end
local function integer(v, slot, method, usage)
  local n = tonumber(v)
  if not n then fail(slot, method, usage) end
  if not (n >= -2147483648 and n <= 2147483647) then
    fail(slot, method, usage, 'outside of expected range -2147483648 to 2147483647')
  end
  return truncate(n)
end
local function bool(v, slot, method, usage)
  if v == nil then fail(slot, method, usage) end
  return v and true or false
end
local function optBool(v, fallback)
  if v == nil then return fallback end
  return v and true or false
end
local function str(v, slot, method, usage)
  if not isString(v) then fail(slot, method, usage) end
  return tostring(v)
end
local function optStr(v, slot, method, usage)
  if v == nil then return nil end
  return str(v, slot, method, usage)
end

-- Objects ----------------------------------------------------------------------------------------

-- Each object's state, out of its table, keyed by the table.
local S = setmetatable({}, { __mode = 'k' })
local classOf = setmetatable({}, { __mode = 'k' })

-- A class: its type name, base, script names (lower case) and methods. The methods table an
-- object reads holds its class's and every base's.
local function class(typeName, base, scripts)
  local c = { typeName = typeName, base = base, scripts = scripts, own = {} }
  c.methods = {}
  c.meta = { __index = c.methods }
  return c
end
local function finish(c)
  local chain = {}
  local k = c
  while k do tinsert(chain, 1, k); k = k.base end
  for _, k in ipairs(chain) do
    for name, fn in pairs(k.own) do c.methods[name] = fn end
  end
end
local function isA(object, c)
  local k = classOf[object]
  while k do
    if k == c then return true end
    k = k.base
  end
  return false
end
local function isOurs(object) return type(object) == 'table' and classOf[object] ~= nil end

local function displayName(object) return S[object].name or '<unnamed>' end
local function regionName(region)
  return type(region) == 'table' and region.GetName and region:GetName() or '<unnamed>'
end

-- The object a script object hangs from: ours keep it, a region answers GetParent.
local function parentOf(object)
  if isOurs(object) then return S[object].parent end
  if type(object) == 'table' and object.GetParent then return object:GetParent() end
end
local function nameOf(object)
  if isOurs(object) then return S[object].name end
  if type(object) == 'table' and object.GetName then return object:GetName() end
end

-- "$parent" at the start of a name is the nearest named ancestor's name, "Top" when none.
local function createName(source, parent)
  if strlen(source) < 7 or strlower(strsub(source, 1, 7)) ~= '$parent' then return source end
  local name = 'Top'
  local p = parent
  while p ~= nil do
    local n = nameOf(p)
    if n and n ~= '' then name = n; break end
    p = parentOf(p)
  end
  return name .. strsub(source, 8)
end

-- A new object of class `c` hanging from `parent`; a name is also a global, as the engine's
-- script-object lock makes it.
local function newObject(c, parent, name, fields)
  local object = setmetatable({}, c.meta)
  classOf[object] = c
  fields.parent = parent
  fields.scripts = {}
  fields.runOwner = tables.runner.owner()
  if name and name ~= '' then
    fields.name = createName(name, parent)
    G[fields.name] = object
  end
  S[object] = fields
  return object
end

-- The script slot a class resolves `name` to (any case): the base object's OnEvent first, then
-- the one class in the chain that declares scripts.
local function scriptSlot(object, name)
  name = strlower(name)
  if name == 'onevent' then return name end
  local k = classOf[object]
  while k do
    if k.scripts then
      for _, s in ipairs(k.scripts) do if s == name then return s end end
      return nil
    end
    k = k.base
  end
end

-- Runs a script with the `nargs` values the engine passes, as a frame's (`pfui_host::runner`).
local runner = tables.runner
local function run(object, script, nargs, v1, v2, v3)
  local s = S[object]
  local handler = s.scripts[script]
  if not handler then return end
  if nargs == 0 then
    runner.script(s.runOwner, object, handler)
  elseif nargs == 1 then
    runner.script(s.runOwner, object, handler, v1)
  else
    runner.script(s.runOwner, object, handler, v1, v2, v3)
  end
end
local function hasScript(object, script) return S[object].scripts[script] ~= nil end

-- The key the parent's table holds the object under: an upper-case key over a lower-case one.
local function startsUpper(key) return strfind(key, '^[A-Z]') ~= nil end
local function findKey(object)
  local parent = parentOf(object)
  if type(parent) ~= 'table' then return nil end
  local found
  for key, value in pairs(parent) do
    if type(key) == 'string' and value == object then
      if not found or (startsUpper(key) and not startsUpper(found)) then found = key end
    end
  end
  return found
end
local function clearKeys(object)
  local parent = parentOf(object)
  if type(parent) ~= 'table' then return end
  local key = findKey(object)
  while key do
    parent[key] = nil
    key = findKey(object)
  end
end

-- The debug name: the global name, else the parent's and the key (or the table's address).
local function address(object) return (string.gsub(tostring(object), '^table: 0?x?', '')) end
local function debugName(object, preferKey)
  local name = nameOf(object)
  local parent = parentOf(object)
  if name and (not preferKey or parent == nil) then return name end
  local key = findKey(object)
  local hasKey = key ~= nil
  if not hasKey then key = address(object) end
  if parent == nil then return key end
  local parentName
  if isOurs(parent) then parentName = debugName(parent, preferKey)
  elseif parent.GetDebugName then parentName = parent:GetDebugName(preferKey)
  else parentName = nameOf(parent) or address(parent) end
  if parentName == '' then return '' end
  if not hasKey and name then return parentName .. ', ' .. name end
  return parentName .. '.' .. key
end

-- The methods every class has (CScriptObject's, and the script methods).
local Base = class('Object')
local B = Base.own
function B:GetObjectType() return classOf[self].typeName end
function B:IsObjectType(kind)
  if not isString(kind) then error('Usage: ' .. displayName(self) .. ':IsObjectType("TYPE")', 0) end
  kind = strlower(tostring(kind))
  if kind == 'object' then return 1 end
  local k = classOf[self]
  while k do
    if strlower(k.typeName) == kind then return 1 end
    k = k.base
  end
  return nil
end
function B:GetName() return S[self].name end
function B:GetParent() return S[self].parent end
function B:GetDebugName(preferKey) return debugName(self, preferKey and true or false) end
function B:GetParentKey() return findKey(self) end
function B:SetParentKey(key, clearOthers)
  if not isString(key) then error('Usage: self:SetParentKey(parentKey [, clearOtherKeys])', 0) end
  if clearOthers then clearKeys(self) end
  local parent = parentOf(self)
  key = tostring(key)
  if key == '' or type(parent) ~= 'table' then return end
  parent[key] = self
end
function B:ClearParentKey() clearKeys(self) end
-- HasScript answers 1 when the class has the script, else nil.
function B:HasScript(script)
  if not isString(script) then error('Usage: ' .. displayName(self) .. ':HasScript("type")', 0) end
  if scriptSlot(self, tostring(script)) then return 1 end
  return nil
end
-- A binding type other than the extrinsic one (1) names a binding these objects never have.
local function binding(v)
  local n = tonumber(v)
  if not n then return 1 end
  if not (n >= -2147483648 and n <= 2147483647) then return -1 end
  n = truncate(n)
  return n - floor(n / 256) * 256
end
function B:GetScript(script, bindingType)
  if not isString(script) then error('Usage: ' .. displayName(self) .. ':GetScript("type")', 0) end
  local slot = scriptSlot(self, tostring(script))
  if not slot then
    error(displayName(self) .. ' doesn\'t have a "' .. tostring(script) .. '" script', 0)
  end
  if binding(bindingType) ~= 1 then return nil end
  return S[self].scripts[slot]
end
function B:SetScript(script, handler)
  if not isString(script) or (handler ~= nil and type(handler) ~= 'function') then
    error('Usage: ' .. displayName(self) .. ':SetScript("type", function)', 0)
  end
  local slot = scriptSlot(self, tostring(script))
  if not slot then
    error(displayName(self) .. ' doesn\'t have a "' .. tostring(script) .. '" script', 0)
  end
  S[self].scripts[slot] = handler
end
-- No handler: the hook becomes the handler. Otherwise the old handler runs, then the hook with
-- the same arguments, its error to the error handler. True; false for another binding type.
function B:HookScript(script, hook, bindingType)
  if not isString(script) or type(hook) ~= 'function' then
    error(displayName(self) ..
      ':HookScript(): Usage: ("frameScriptTypeName", function[, bindingType])', 0)
  end
  script = tostring(script)
  local slot = scriptSlot(self, script)
  if not slot then
    error(displayName(self) .. ':HookScript(): Doesn\'t have a "' .. script .. '" script', 0)
  end
  if binding(bindingType) ~= 1 then return false end
  local old = S[self].scripts[slot]
  if type(old) ~= 'function' then
    S[self].scripts[slot] = hook
  else
    S[self].scripts[slot] = tables.hookWrap(old, hook)
  end
  return true
end
finish(Base)
-- The machinery a scene's actors share (`model/SceneActor.cpp`'s Actor is an Animation::Object).
tables.scriptObject = {
  class = class, finish = finish, newObject = newObject, isA = isA, isOurs = isOurs, S = S,
  Base = Base, scriptSlot = scriptSlot, displayName = displayName, run = run,
  hasScript = hasScript, fail = fail, number = number, integer = integer, bool = bool,
  -- The engine's errors for a method called on something else (`ResolveTypedObject`).
  wrongSelf = function(v)
    if type(v) ~= 'table' then
      error("Attempt to find 'this' in non-table object (used '.' instead of ':' ?)", 0)
    elseif not isOurs(v) and rawget(v, 0) == nil then
      error("Attempt to find 'this' in non-framescript object", 0)
    end
    error('Wrong object type for member function', 0)
  end,
}

-- Regions ----------------------------------------------------------------------------------------

local function isFrame(region) return type(region) == 'table' and region.GetChildren ~= nil end
local function objectType(region)
  return type(region) == 'table' and region.GetObjectType and region:GetObjectType()
end
local function isTexture(region)
  if isFrame(region) then return false end
  local kind = objectType(region)
  return kind == 'Texture' or kind == 'Line'
end
local function isFontString(region)
  return not isFrame(region) and objectType(region) == 'FontString'
end
local function isRegion(object)
  return type(object) == 'table' and not isOurs(object) and object.GetObjectType ~= nil
    and object.SetPoint ~= nil
end
-- A frame's child frames, then its regions.
local function forEachChild(frame, fn)
  for _, child in ipairs({ frame:GetChildren() }) do fn(child) end
  for _, region in ipairs({ frame:GetRegions() }) do fn(region) end
end

local regionStates = setmetatable({}, { __mode = 'k' }) -- {groups, playing}
local animData = setmetatable({}, { __mode = 'k' })
local playingObjects = {}
local dirty = {}
-- The update walk in hand, counted at its head.
local pass = 1

local function byte(alpha) return floor(alpha * 255 + 1e-6) end
local function ownAlpha(frame) return byte(frame:GetAlpha()) end
local function setOwnAlpha(frame, b) frame:SetAlpha(b / 255) end
local function vertexAlpha(region)
  if region.GetAlpha then return byte(region:GetAlpha()) end
  return 255
end
-- An unchanged alpha writes nothing, so a restore leaves a gradient alone.
local function setVertexAlpha(region, b)
  if region.SetAlpha and vertexAlpha(region) ~= b then region:SetAlpha(b / 255) end
end
local function dataOf(region)
  local data = animData[region]
  if not data then data = { alpha = 255 }; animData[region] = data end
  return data
end

-- A region's drawn rect, in its own units, and the anchors and size it had.
local function storePosition(region, data)
  local left, bottom, right, top = region:GetLeft(), region:GetBottom(), region:GetRight(),
    region:GetTop()
  if not (left and bottom and right and top) then return end
  local anchors = {}
  for i = 1, region:GetNumPoints() do anchors[i] = { region:GetPoint(i) } end
  data.anchors = anchors
  data.width, data.height = region:GetWidth(), region:GetHeight()
  data.base = { left, bottom, right, top }
  data.cur = { left, bottom, right, top }
  data.hasPosition = true
end
local function resetPosition(region, data)
  data.hasPosition = false
  dirty[region] = nil
  if not data.anchors then return end
  region:ClearAllPoints()
  for _, p in ipairs(data.anchors) do region:SetPoint(p[1], p[2], p[3], p[4], p[5]) end
  if data.width then region:SetWidth(data.width); region:SetHeight(data.height) end
  data.anchors, data.base, data.cur, data.written = nil, nil, nil, nil
end

-- Deviation: 1.12 draws a region from its anchors, with no drawn-corner transform, so a
-- position animation re-anchors the texture or font string it moves until the group ends (its
-- anchors and size come back then). Regions anchored to it follow it, and a layout change of
-- the region while it plays is not kept. A Rotation, and a Scale of a font string's glyphs,
-- draw nothing.
local function flush()
  for region, data in pairs(dirty) do
    dirty[region] = nil
    if data.hasPosition and data.cur then
      local c, b = data.cur, data.base
      local same = data.written and data.written[1] == c[1] and data.written[2] == c[2]
        and data.written[3] == c[3] and data.written[4] == c[4]
      if not same then
        data.written = { c[1], c[2], c[3], c[4] }
        local dx, dy = c[1] - b[1], c[2] - b[2]
        local sized = abs((c[3] - c[1]) - (b[3] - b[1])) > 1e-6
          or abs((c[4] - c[2]) - (b[4] - b[2])) > 1e-6
        region:ClearAllPoints()
        if not sized then
          for _, p in ipairs(data.anchors) do
            region:SetPoint(p[1], p[2], p[3], (p[4] or 0) + dx, (p[5] or 0) + dy)
          end
        else
          local parent = region:GetParent()
          local pl, pb = parent and parent:GetLeft(), parent and parent:GetBottom()
          if pl and pb then
            region:SetPoint('BOTTOMLEFT', parent, 'BOTTOMLEFT', c[1] - pl, c[2] - pb)
          else
            region:SetPoint('BOTTOMLEFT', UIParent, 'BOTTOMLEFT', c[1], c[2])
          end
          region:SetWidth(c[3] - c[1])
          region:SetHeight(c[4] - c[2])
        end
      end
    end
    if data.hasTexCoords and data.curCoords then
      local t = data.curCoords
      region:SetTexCoord(t[1], t[2], t[3], t[4], t[5], t[6], t[7], t[8])
    end
  end
end

-- An alpha animation's first write to a region stores what the region had, for each walk and for
-- the end to put back: its group's own region or its target, so a frame's fade leaves the vertex
-- alphas of the textures under it to SetVertexColor.
local function storeAlpha(region, frame)
  local data = dataOf(region)
  if data.hasAlpha then return end
  data.hasAlpha, data.pass = true, pass
  if frame then data.alpha = ownAlpha(region) else data.alpha = vertexAlpha(region) end
end

-- What a starting group's position and coordinate animations change, stored for the region and
-- everything below it.
local function animActivated(region, position, texCoords)
  local frame = isFrame(region)
  local data = dataOf(region)
  if (texCoords and isTexture(region)) or (position and not frame) then data.pass = pass end
  if texCoords and isTexture(region) and region.GetTexCoord then
    data.hasTexCoords = true
    data.texCoords = { region:GetTexCoord() }
    data.curCoords = { region:GetTexCoord() }
  end
  if position then
    if frame then data.hasPosition = true
    elseif isTexture(region) or isFontString(region) then storePosition(region, data) end
  end
  if frame then
    forEachChild(region, function(child) animActivated(child, position, texCoords) end)
  end
end

-- A playing group with that kind of animation on the region or an ancestor.
local hasAlphaAnim, hasPositionAnim, hasTexCoordAnim
local function hasActiveAnim(region, has)
  local r = region
  while r ~= nil do
    local state = regionStates[r]
    if state then
      for _, group in ipairs(state.playing) do if has(group) then return true end end
    end
    r = parentOf(r)
  end
  return false
end

-- A stored alpha goes back once no alpha group plays on that region or an ancestor.
local function animDeactivated(region, alpha, position, texCoords)
  local frame = isFrame(region)
  local data = animData[region]
  if texCoords and data and data.hasTexCoords then
    local t = data.texCoords
    region:SetTexCoord(t[1], t[2], t[3], t[4], t[5], t[6], t[7], t[8])
    data.hasTexCoords, data.texCoords, data.curCoords = false, nil, nil
  end
  if alpha and data and data.hasAlpha and not hasActiveAnim(region, hasAlphaAnim) then
    if not frame then setVertexAlpha(region, data.alpha)
    elseif data.alpha ~= ownAlpha(region) then setOwnAlpha(region, data.alpha) end
    data.hasAlpha, data.alpha = false, 255
  end
  if position and data then
    if frame then data.hasPosition = false else resetPosition(region, data) end
  end
  if frame then
    forEachChild(region, function(child) animDeactivated(child, alpha, position, texCoords) end)
  end
end

local Group, Anim

-- The frame a region's groups step after (`animation/Region.cpp`): a frame's own, a texture's or
-- font string's parent. The engine's update walk steps it right after that frame's OnUpdate, and
-- only while the frame is visible.
local stepFrames, stepById, stepOf = {}, {}, {}
local function watchStep(region)
  local frame = isFrame(region) and region or region:GetParent()
  if not frame then return end
  stepOf[region] = frame
  local entry = stepFrames[frame]
  if not entry then
    entry = { id = tables.anim_watch(frame, true), n = 0 }
    stepFrames[frame], stepById[entry.id] = entry, frame
  end
  entry.n = entry.n + 1
end
local function unwatchStep(region)
  local frame = stepOf[region]
  stepOf[region] = nil
  local entry = frame and stepFrames[frame]
  if not entry then return end
  entry.n = entry.n - 1
  if entry.n <= 0 then
    tables.anim_watch(frame, false)
    stepFrames[frame], stepById[entry.id] = nil, nil
  end
end

local function notifyBegin(region, group)
  local state = regionStates[region]
  if not state then state = { groups = {}, playing = {} }; regionStates[region] = state end
  local data = animData[region]
  local position = not (data and data.hasPosition) and hasPositionAnim(group)
  local texCoords = not (data and data.hasTexCoords) and hasTexCoordAnim(group)
  animActivated(region, position, texCoords)
  if getn(state.playing) == 0 then
    tinsert(playingObjects, region)
    watchStep(region)
  end
  tinsert(state.playing, group)
end

local function removeValue(list, value)
  for i = getn(list), 1, -1 do if list[i] == value then tremove(list, i) end end
end

local function notifyEnd(region, group)
  local state = regionStates[region]
  if not state then return end
  local wasPlaying = getn(state.playing) > 0
  removeValue(state.playing, group)
  if wasPlaying and getn(state.playing) == 0 then
    removeValue(playingObjects, region)
    unwatchStep(region)
  end
  local data = animData[region]
  local position = data and data.hasPosition and not hasActiveAnim(region, hasPositionAnim)
  local texCoords = not hasActiveAnim(region, hasTexCoordAnim)
  animDeactivated(region, hasAlphaAnim(group), position, texCoords)
end

-- The region and everything below it get their stored state back once in each walk, by the first
-- group to update them: every group on a region applies on top of the others.
local function preOnAnimUpdate(region)
  local frame = isFrame(region)
  local data = animData[region]
  if data and data.pass ~= pass then
    data.pass = pass
    if data.hasAlpha then
      if not frame then setVertexAlpha(region, data.alpha)
      elseif data.alpha ~= ownAlpha(region) then setOwnAlpha(region, data.alpha) end
    end
    if data.hasTexCoords then
      local t = data.texCoords
      data.curCoords = { t[1], t[2], t[3], t[4], t[5], t[6], t[7], t[8] }
      dirty[region] = data
    end
    if data.hasPosition and data.base then
      local b = data.base
      data.cur = { b[1], b[2], b[3], b[4] }
      dirty[region] = data
    end
  end
  if frame then forEachChild(region, preOnAnimUpdate) end
end

-- Offsets are UI units on the screen; a region's rect is in its own scale's units.
local function scaleOf(region)
  local s = region.GetEffectiveScale and region:GetEffectiveScale()
  if not s or s <= 0 then return 1 end
  return s
end

local function addAnimTranslation(region, target, x, y)
  if isFrame(region) then
    if target == region then target = nil end
    forEachChild(region, function(child) addAnimTranslation(child, target, x, y) end)
    return
  end
  if target ~= nil and target ~= region then return end
  local data = animData[region]
  if not (data and data.hasPosition and data.cur) then return end
  local s = scaleOf(region)
  local c = data.cur
  c[1], c[3] = c[1] + x / s, c[3] + x / s
  c[2], c[4] = c[2] + y / s, c[4] + y / s
  dirty[region] = data
end

local function addAnimAlpha(region, target, change)
  if isFrame(region) then
    if target ~= nil and target ~= region then
      forEachChild(region, function(child) addAnimAlpha(child, target, change) end)
      return
    end
    storeAlpha(region, true)
    local own = ownAlpha(region)
    local parent = region:GetParent()
    local parentAlpha = 255
    if parent and parent.GetEffectiveAlpha then parentAlpha = byte(parent:GetEffectiveAlpha()) end
    local value = change + floor(own * parentAlpha / 255)
    if value > 255 then value = 255 elseif value < 0 then value = 0 end
    if value ~= own then setOwnAlpha(region, value) end
    return
  end
  if target ~= nil and target ~= region then return end
  storeAlpha(region, false)
  local value = change + vertexAlpha(region)
  if value > 255 then value = 255 elseif value < 0 then value = 0 end
  setVertexAlpha(region, value)
end

local function setAnimAlpha(region, target, alpha)
  if isFrame(region) then
    if target ~= nil and target ~= region then
      forEachChild(region, function(child) setAnimAlpha(child, target, alpha) end)
      return
    end
    storeAlpha(region, true)
    if alpha ~= ownAlpha(region) then setOwnAlpha(region, alpha) end
    return
  end
  if target ~= nil and target ~= region then return end
  storeAlpha(region, false)
  setVertexAlpha(region, alpha)
end

local function keepAnimAlpha(region, target)
  local shown = target or region
  local data = animData[shown]
  if data and data.hasAlpha then
    if isFrame(shown) then data.alpha = ownAlpha(shown) else data.alpha = vertexAlpha(shown) end
  end
end

-- The origin point on the rect, then the offset along its bottom edge (level here).
local POINTS = { TOPLEFT = true, TOP = true, TOPRIGHT = true, LEFT = true, CENTER = true,
  RIGHT = true, BOTTOMLEFT = true, BOTTOM = true, BOTTOMRIGHT = true }
local function originOf(origin, c, ox, oy)
  local l, b, r, t = c[1], c[2], c[3], c[4]
  local x, y
  if origin == 'TOPLEFT' then x, y = l, t
  elseif origin == 'TOP' then x, y = (r - l) * 0.5 + l, t
  elseif origin == 'TOPRIGHT' then x, y = r, t
  elseif origin == 'LEFT' then x, y = l, (b - t) * 0.5 + t
  elseif origin == 'CENTER' then x, y = (r - l) * 0.5 + l, (b - t) * 0.5 + t
  elseif origin == 'RIGHT' then x, y = r, (b - t) * 0.5 + t
  elseif origin == 'BOTTOMLEFT' then x, y = l, b
  elseif origin == 'BOTTOM' then x, y = (r - l) * 0.5 + l, b
  elseif origin == 'BOTTOMRIGHT' then x, y = r, b
  else x, y = 0, 0 end
  return x + ox, y + oy
end

local function addAnimScale(region, target, origin, ox, oy, kx, ky)
  if isFrame(region) then
    if target == region then target = nil end
    forEachChild(region, function(child) addAnimScale(child, target, origin, ox, oy, kx, ky) end)
    return
  end
  if target ~= nil and target ~= region then return end
  local data = animData[region]
  if not (data and data.hasPosition and data.cur) then return end
  if isFontString(region) then data.scale = 1 - kx; return end
  local s = scaleOf(region)
  local c = data.cur
  local cx, cy = originOf(origin, c, ox / s, oy / s)
  c[1] = (cx - c[1]) * kx + c[1]
  c[3] = (cx - c[3]) * kx + c[3]
  c[2] = (cy - c[2]) * ky + c[2]
  c[4] = (cy - c[4]) * ky + c[4]
  dirty[region] = data
end

local function setAnimVertexColor(region, target, color)
  local object = target or region
  if isFrame(object) then return end
  local r, g, b, a = color[1] / 255, color[2] / 255, color[3] / 255, color[4] / 255
  if object.SetVertexColor then object:SetVertexColor(r, g, b, a)
  elseif object.SetTextColor then object:SetTextColor(r, g, b, a) end
end

local function forEachRegionBelow(object, fn)
  if isFrame(object) then
    forEachChild(object, function(child) forEachRegionBelow(child, fn) end)
  else
    fn(object)
  end
end
local function addAnimTexCoord(region, target, u, v)
  forEachRegionBelow(target or region, function(texture)
    local data = animData[texture]
    if not (data and data.hasTexCoords and data.curCoords and isTexture(texture)) then return end
    local t = data.curCoords
    for i = 0, 3 do
      t[i * 2 + 1] = t[i * 2 + 1] + u
      t[i * 2 + 2] = t[i * 2 + 2] + v
    end
    dirty[texture] = data
  end)
end

-- A flip book's cell (`Region.cpp`'s `SetAnimFlipBookFrame`): frame `count x progress` of the
-- grid (all its cells when `frames` is 0), left to right then down, through the texture's own
-- coordinate setter, so it stays when the animation ends and an atlas maps it into its sprite. A
-- cell is a grid's share, or `frameWidth x frameHeight` pixels of the atlas or image when both
-- are set and the size is known. It also becomes what a coordinate animation starts from.
local function setAnimFlipBookFrame(region, target, a, p)
  local texture = target or region
  local rows, columns = a.flipRows, a.flipColumns
  if rows == 0 or columns == 0 or isFrame(texture) or not isTexture(texture) then return end
  local count = a.flipFrames ~= 0 and a.flipFrames or rows * columns
  local index = floor(count * p)
  if index > count - 1 then index = count - 1 end
  if index < 0 then index = 0 end
  local cellWidth, cellHeight = 1 / columns, 1 / rows
  if a.flipFrameWidth ~= 0 and a.flipFrameHeight ~= 0 then
    local width, height
    local atlasName = texture.GetAtlas and texture:GetAtlas()
    local info = atlasName and C_Texture and C_Texture.GetAtlasInfo(atlasName)
    if info then width, height = info.width, info.height
    else width, height = shapeEngine.imageSize(texture) end
    if width and height and width > 0 and height > 0 then
      cellWidth, cellHeight = a.flipFrameWidth / width, a.flipFrameHeight / height
    end
  end
  local left = math.mod(index, columns) * cellWidth
  local top = floor(index / columns) * cellHeight
  local right, bottom = left + cellWidth, top + cellHeight
  texture:SetTexCoord(left, top, left, bottom, right, top, right, bottom)
  local data = animData[texture]
  if data and data.hasTexCoords then data.texCoords = { texture:GetTexCoord() } end
end

-- A radial bar's percentage, on a texture that need not be one yet (`SetAnimRadialProgress`).
local function setAnimRadialProgress(region, target, percent)
  local texture = target or region
  if isFrame(texture) or not isTexture(texture) then return end
  shapeEngine.animateRadial(texture, percent)
end

-- A region by global name, or by a key path from an animation ("$parent" steps to the group,
-- then its region, then that region's parent).
local function findRegionByName(name)
  local object = rawget(G, name)
  if isRegion(object) then return object end
end
local function findRegionByKey(from, path)
  local current, p = from, path
  while current ~= nil and isOurs(current) do
    local _, _, part, rest = strfind(p, '^([^.]*)%.?(.*)$')
    if strlower(part) ~= '$parent' then return nil end
    current = S[current].parent
    p = rest
  end
  if current == nil then return nil end
  for part in string.gfind(p, '[^.]+') do
    if strlower(part) == '$parent' then
      current = current.GetParent and current:GetParent()
    else
      current = type(current) == 'table' and current[part] or nil
    end
    if current == nil then return nil end
  end
  if isRegion(current) then return current end
end

-- The frame-wide throttle: progress steps at most this often unless a group ignores it.
local frameInterval = 1 / 30
function SetMaxAnimFramerate(fps)
  if tonumber(fps) == nil then error('Usage: SetMaxFramerate(framesPerSec)', 0) end
  frameInterval = 1 / tonumber(fps)
end
function GetMaxAnimFramerate() return 1 / frameInterval end

-- Groups -----------------------------------------------------------------------------------------

local LOOP_NONE, LOOP_REPEAT, LOOP_BOUNCE = 0, 1, 2
local STATE_NONE, STATE_FORWARD, STATE_REVERSE = 0, 1, 2
local LOOP_TYPES = { NONE = LOOP_NONE, REPEAT = LOOP_REPEAT, BOUNCE = LOOP_BOUNCE }
local LOOP_TYPE_NAMES = { [0] = 'NONE', 'REPEAT', 'BOUNCE' }
local LOOP_STATE_NAMES = { [0] = 'NONE', 'FORWARD', 'REVERSE' }
local PENDING_FINISH, PAUSED, STOPPING, IGNORE_THROTTLE = 2, 4, 8, 16
local function has(flags, bit) return math.mod(floor(flags / bit), 2) == 1 end
local function set(flags, bit) if has(flags, bit) then return flags end return flags + bit end
local function clear(flags, bit) if has(flags, bit) then return flags - bit end return flags end
local function lowClear(flags) return flags - math.mod(flags, 16) end

local GroupClass = class('AnimationGroup', Base,
  { 'onload', 'onplay', 'onpause', 'onstop', 'onfinished', 'onupdate', 'onloop' })
local AnimClass = class('Animation', Base,
  { 'onload', 'onplay', 'onpause', 'onstop', 'onfinished', 'onupdate' })
local KINDS = {}
for _, name in ipairs({ 'Alpha', 'Translation', 'Scale', 'Rotation', 'Path', 'VertexColor',
  'FlipBook', 'TextureCoordTranslation', 'RadialProgress' }) do
  KINDS[name] = class(name, AnimClass)
end
KINDS.LineTranslation = class('LineTranslation', KINDS.Translation)
KINDS.LineScale = class('LineScale', KINDS.Scale)
local PointClass = class('ControlPoint', Base)

Group = GroupClass.own
Anim = AnimClass.own

local function kindOf(typeName)
  if typeName == nil or typeName == '' then return AnimClass end
  local lower = strlower(typeName)
  if lower == 'texturecoord' then return KINDS.TextureCoordTranslation end
  for name, c in pairs(KINDS) do
    if strlower(name) == lower and name ~= 'TextureCoordTranslation' then return c end
  end
  return AnimClass
end

local function kind(anim) return classOf[anim].typeName end

function hasAlphaAnim(group)
  for _, anim in ipairs(S[group].animations) do if kind(anim) == 'Alpha' then return true end end
  return false
end
local POSITION = { Translation = true, Scale = true, Rotation = true, Path = true,
  LineTranslation = true, LineScale = true }
function hasPositionAnim(group)
  for _, anim in ipairs(S[group].animations) do if POSITION[kind(anim)] then return true end end
  return false
end
function hasTexCoordAnim(group)
  for _, anim in ipairs(S[group].animations) do
    if kind(anim) == 'TextureCoordTranslation' then return true end
  end
  return false
end

local function isDone(g)
  if g.duration <= 0.0001 then return true end
  if g.loopType == LOOP_REPEAT or g.loopType == LOOP_BOUNCE then return false end
  if g.loopState == STATE_FORWARD or g.loopState == STATE_REVERSE then return false end
  return g.progress >= 1
end

local function registerAnimList(g, order)
  if order == -1 then return nil end
  local count = getn(g.animLists)
  if count == 0 then
    local list = {}
    tinsert(g.animLists, list)
    return list
  end
  local index = count + 1
  for i = 1, count do
    local list = g.animLists[i]
    if getn(list) == 0 then return list end
    local listOrder = S[list[1]].order
    if order == listOrder then return list end
    if order < listOrder then index = i; break end
  end
  local list = {}
  tinsert(g.animLists, index, list)
  return list
end

local function computeDuration(g)
  g.duration = 0
  for _, list in ipairs(g.animLists) do
    local span = 0
    for _, anim in ipairs(list) do
      local a = S[anim]
      local total = a.duration + a.endDelay + a.startDelay
      if total > span then span = total end
    end
    for _, anim in ipairs(list) do
      local a = S[anim]
      a.orderPadding = span - (a.duration + a.endDelay + a.startDelay)
    end
    g.duration = g.duration + span
  end
end

local stopGroup, sortAnimations

-- The list is found by the animation's order as it stands, so a caller changing the order removes
-- first and writes after. A list left empty goes; a playing group whose current order is now past
-- the last list stops.
local function removeAnimListNode(group, anim)
  local g, order = S[group], S[anim].order
  for i, list in ipairs(g.animLists) do
    if list[1] and S[list[1]].order == order then
      for j, a in ipairs(list) do
        if a == anim then
          tremove(list, j)
          if getn(list) == 0 then
            tremove(g.animLists, i)
            if g.loopState ~= STATE_NONE and g.currentOrder >= getn(g.animLists) then
              stopGroup(group, false)
            end
          end
          return true
        end
      end
    end
  end
  return false
end

local function notifyAnimAdded(group, anim)
  local g = S[group]
  removeValue(g.animations, anim)
  tinsert(g.animations, anim)
  local list = registerAnimList(g, S[anim].order)
  if list then tinsert(list, anim); computeDuration(g) end
end

local function clampOrder(value) return value < 0 and 0 or (value > 99 and 99 or value) end
local function setAnimOrder(group, anim, value)
  local a = S[anim]
  if a.order == value then return end
  removeAnimListNode(group, anim)
  a.order = clampOrder(value)
  tinsert(registerAnimList(S[group], a.order), anim)
  computeDuration(S[group])
end

local function notifyAnimRemoved(group, anim)
  local g = S[group]
  removeValue(g.animations, anim)
  if removeAnimListNode(group, anim) then computeDuration(g) end
end

function sortAnimations(group)
  local g = S[group]
  if g.loopState == STATE_NONE or has(g.flags, PAUSED) then
    g.loopState = STATE_NONE
    g.flags = lowClear(g.flags)
    g.currentOrder, g.elapsed, g.progress = -1, 0, 0
  else
    stopGroup(group, false)
  end
  if getn(g.animations) == 0 then g.animLists = {}; return end
  for _, list in ipairs(g.animLists) do
    for i = getn(list), 1, -1 do tremove(list, i) end
  end
  for _, anim in ipairs(g.animations) do
    local list = registerAnimList(g, S[anim].order)
    if list then tinsert(list, anim) end
  end
  while getn(g.animLists) > 0 and getn(g.animLists[getn(g.animLists)]) == 0 do
    tremove(g.animLists)
  end
end

local function resetAnims(g)
  for _, anim in ipairs(g.animations) do
    local a = S[anim]
    if g.loopState > 0 and g.loopState <= 2 then a.loopState = g.loopState else a.loopState = 0 end
    a.playState, a.elapsed, a.progressWithDelay, a.progress = 0, 0, 0, 0
  end
end

local function copy(list)
  local out = {}
  for i, v in ipairs(list or {}) do out[i] = v end
  return out
end

-- Animations -------------------------------------------------------------------------------------

local function regionParent(anim)
  local group = S[anim].parent
  return group and S[group].parent
end

local function resolveTarget(anim)
  local a = S[anim]
  if a.targetKey then a.target = findRegionByKey(anim, a.targetKey)
  elseif a.targetName then a.target = findRegionByName(a.targetName) end
end

local function animPlay(anim)
  resolveTarget(anim)
  local a = S[anim]
  if a.playState ~= 1 then
    a.playState = 1
    run(anim, 'onplay', 0)
  end
  return true
end

local pauseGroup
local function animPause(anim)
  local a = S[anim]
  if a.parent then pauseGroup(a.parent) end
  if a.playState == 1 then
    a.playState = 2
    run(anim, 'onpause', 0)
  end
end

local function animStop(anim, requested)
  local a = S[anim]
  if a.playState == 0 then return end
  a.loopState, a.playState, a.elapsed, a.progressWithDelay, a.progress =
    STATE_NONE, 0, 0, 0, 0
  if hasScript(anim, 'onstop') then run(anim, 'onstop', 1, requested) end
end

local function isDelaying(a)
  if a.progressWithDelay <= 0 or a.progressWithDelay >= 1 then return false end
  local total = a.endDelay + a.duration + a.startDelay
  if abs(total) < 0.00000023841858 then return false end
  if a.loopState == STATE_REVERSE then
    if a.endDelay > a.elapsed then return true end
    if a.endDelay + a.duration > a.elapsed then return false end
  else
    if a.startDelay > a.elapsed then return true end
    if a.duration + a.startDelay > a.elapsed then return false end
  end
  return total > a.elapsed
end

local function inStartDelay(a)
  if a.playState == 0 or a.startDelay <= 0 then return false end
  if a.loopState == STATE_REVERSE then
    return a.elapsed > a.orderPadding + a.endDelay + a.duration
  end
  return a.elapsed < a.startDelay
end

-- The S-curve smoother: cosine halves for IN or OUT, the full cosine for both.
local function smooth(a, p)
  if a.hasSmoother then
    local i, o = abs(a.smoothIn) >= 0.001, abs(a.smoothOut) >= 0.001
    if i and o then p = 0.5 - cos(p * 3.1415927) * 0.5
    elseif i then p = 1 - cos(p * 1.5707964)
    elseif o then p = cos((p + 1) * 1.5707964) * -1 end
  end
  return p
end

local function updateProgress(anim, elapsedSec)
  local a = S[anim]
  local prev = a.elapsed
  a.elapsed = a.elapsed + elapsedSec
  local total = a.orderPadding + a.startDelay + a.endDelay + a.duration
  local now
  if total > a.elapsed then
    now = a.elapsed
    a.progressWithDelay = now / total
    if a.progressWithDelay > 1 then a.progressWithDelay = 1 end
    if abs(a.duration) < 0.00000023841858 then
      a.progress = 1
    else
      a.frameElapsed = a.frameElapsed + elapsedSec
      local g = S[a.parent]
      if has(g.flags, IGNORE_THROTTLE) or a.frameElapsed >= frameInterval or elapsedSec < 0 then
        local delay = a.startDelay
        if a.loopState == STATE_REVERSE then delay = a.orderPadding + a.endDelay end
        a.progress = (now - delay) / a.duration
        if a.progress < 0 then a.progress = 0 elseif a.progress >= 1 then a.progress = 1 end
        a.frameElapsed = 0
      end
    end
  else
    now = total
    a.progressWithDelay, a.progress = 1, 1
  end
  local p = a.progress
  if a.loopState == STATE_REVERSE then p = 1 - p end
  a.smoothProgress = smooth(a, p)
  return now - prev
end

local applyPath

local function apply(anim, p)
  local a = S[anim]
  local region = regionParent(anim)
  if region == nil then return end
  local k = kind(anim)
  if k == 'Alpha' then
    -- A waiting alpha leaves the region to the animations before it in the list.
    if inStartDelay(a) then return end
    if a.alphaRelative then
      addAnimAlpha(region, a.target, truncate(a.change * p))
    else
      setAnimAlpha(region, a.target, math.mod(truncate(a.fromAlpha + (a.toAlpha - a.fromAlpha) * p), 256))
    end
  elseif k == 'Translation' then
    addAnimTranslation(region, a.target, a.offsetX * p, a.offsetY * p)
  elseif k == 'Scale' then
    local x = a.scaleFromX + (a.scaleToX - a.scaleFromX) * p
    local y = a.scaleFromY + (a.scaleToY - a.scaleFromY) * p
    addAnimScale(region, a.target, a.originPoint, a.originX, a.originY, 1 - x, 1 - y)
  elseif k == 'Path' then
    applyPath(anim, p)
  elseif k == 'VertexColor' then
    local t = math.mod(truncate(p * 255), 256)
    if t < 0 then t = t + 256 end
    local color
    if t == 0 then color = a.startColor
    elseif t == 255 then color = a.endColor
    else
      color = {}
      for i = 1, 4 do
        local x, y = a.startColor[i], a.endColor[i]
        color[i] = math.mod(x + floor((y - x) * t / 256), 256)
      end
    end
    setAnimVertexColor(region, a.target, color)
  elseif k == 'TextureCoordTranslation' then
    addAnimTexCoord(region, a.target, a.texOffsetU * p, a.texOffsetV * p)
  elseif k == 'FlipBook' then
    if not inStartDelay(a) then setAnimFlipBookFrame(region, a.target, a, p) end
  elseif k == 'RadialProgress' then
    setAnimRadialProgress(region, a.target, a.fromPercent + (a.toPercent - a.fromPercent) * p)
  end
end

local function animOnUpdate(anim, elapsedSec, rawSec)
  local a = S[anim]
  if a.progressWithDelay >= 1 then apply(anim, a.smoothProgress); return true, 0 end
  if a.playState == 0 then return true, 0 end
  if a.playState == 2 then apply(anim, a.smoothProgress); return false, 0 end
  local consumed = updateProgress(anim, elapsedSec)
  if hasScript(anim, 'onupdate') then run(anim, 'onupdate', 1, rawSec) end
  apply(anim, a.smoothProgress)
  if a.progressWithDelay < 1 then return false, consumed end
  run(anim, 'onfinished', 0)
  return true, consumed
end

local function mirror(a)
  local total = a.orderPadding + a.startDelay + a.endDelay + a.duration
  a.elapsed = total - a.elapsed
  if a.elapsed < 0 then a.elapsed = 0 end
  a.progressWithDelay = 1 - a.progressWithDelay
  a.progress = 1 - a.progress
end

-- Group playback ---------------------------------------------------------------------------------

function pauseGroup(group)
  local g = S[group]
  if g.loopState == STATE_NONE or has(g.flags, PAUSED) then return end
  g.flags = set(g.flags, PAUSED)
  for _, anim in ipairs(copy(g.animLists[g.currentOrder + 1])) do animPause(anim) end
  run(group, 'onpause', 0)
end

function stopGroup(group, requested)
  local g = S[group]
  if g.loopState == STATE_NONE or has(g.flags, STOPPING) then return end
  g.flags = set(g.flags, STOPPING)
  -- Every order's playing animations: the current order's list may just have gone.
  local all = {}
  for _, list in ipairs(g.animLists) do
    for _, anim in ipairs(list) do tinsert(all, anim) end
  end
  for _, anim in ipairs(all) do animStop(anim, requested) end
  notifyEnd(g.parent, group)
  g.flags = lowClear(g.flags)
  g.loopState, g.currentOrder, g.elapsed, g.progress = STATE_NONE, -1, 0, 0
  if hasScript(group, 'onstop') then run(group, 'onstop', 1, requested) end
end

local function advanceLoopState(group)
  local g = S[group]
  local count = getn(g.animLists)
  local reverse = g.loopState == STATE_REVERSE
  local step, first, last = 1, 0, count
  if reverse then step, first, last = -1, count - 1, -1 end
  g.currentOrder = g.currentOrder + step
  if g.currentOrder == last then
    if g.loopType == LOOP_NONE or has(g.flags, PENDING_FINISH) then return true end
    if g.loopType == LOOP_BOUNCE then
      if reverse then g.loopState = STATE_FORWARD else g.loopState = STATE_REVERSE end
      g.startedReverse = not g.startedReverse
      g.currentOrder = g.currentOrder - step
    else
      g.currentOrder = first
    end
    g.elapsed, g.progress = 0, 0
    resetAnims(g)
    if hasScript(group, 'onloop') then
      run(group, 'onloop', 1, g.startedReverse and 'REVERSE' or 'FORWARD')
    end
    if g.loopState == STATE_NONE or has(g.flags, PAUSED) then return true end
  end
  for _, anim in ipairs(copy(g.animLists[g.currentOrder + 1])) do animPlay(anim) end
  return false
end

-- The frame's step is clamped to 0..60 s; each animation advances by it times the speed
-- multiplier, and the group's elapsed time adds the largest scaled step. The orders already played
-- apply once, before the loop: started forward, those before the current one at their end; started
-- in reverse, those after it at their start.
local function doGroupUpdateWork(group, elapsedSec)
  local g = S[group]
  if g.parent ~= nil then preOnAnimUpdate(g.parent) end
  if g.startedReverse then
    for i = getn(g.animLists), g.currentOrder + 2, -1 do
      for _, anim in ipairs(g.animLists[i]) do apply(anim, 0) end
    end
  else
    for i = 1, g.currentOrder do
      for _, anim in ipairs(g.animLists[i]) do apply(anim, 1) end
    end
  end
  local remaining = elapsedSec
  if remaining < 0 then remaining = 0 elseif remaining >= 60 then remaining = 60 end
  while true do
    local maxConsumed, finished = 0, true
    for _, anim in ipairs(copy(g.animLists[g.currentOrder + 1])) do
      local done, consumed = animOnUpdate(anim, remaining * g.speedMultiplier, remaining)
      finished = done and finished
      if consumed > maxConsumed then maxConsumed = consumed end
    end
    if not has(g.flags, PAUSED) and g.loopState ~= STATE_NONE then
      if g.speedMultiplier > 0 then
        remaining = remaining - maxConsumed / g.speedMultiplier
      else
        remaining = 0
      end
      g.elapsed = g.elapsed + maxConsumed
      if g.elapsed < g.duration then g.progress = g.elapsed / g.duration else g.progress = 1 end
      if finished and advanceLoopState(group) then return true end
    end
    if remaining <= 0.0001 or isDone(g) or g.loopState == STATE_NONE or has(g.flags, PAUSED) then
      return false
    end
  end
end

local function groupOnUpdate(group, elapsedSec)
  local g = S[group]
  if isDone(g) or g.loopState == STATE_NONE then return true end
  local done = doGroupUpdateWork(group, elapsedSec)
  if hasScript(group, 'onupdate') then run(group, 'onupdate', 1, elapsedSec) end
  if done then
    if g.setToFinalAlpha then
      for _, anim in ipairs(g.animations) do
        if kind(anim) == 'Alpha' then keepAnimAlpha(g.parent, S[anim].target) end
      end
    end
    notifyEnd(g.parent, group)
    local requested = has(g.flags, PENDING_FINISH)
    g.loopState = STATE_NONE
    g.flags = lowClear(g.flags)
    g.currentOrder, g.elapsed, g.progress = -1, 0, 0
    if hasScript(group, 'onfinished') then run(group, 'onfinished', 1, requested) end
  end
  return isDone(g)
end

local function flipDirection(g)
  local nextState = STATE_REVERSE
  if g.loopState == STATE_REVERSE then nextState = STATE_FORWARD end
  g.loopState = nextState
  g.elapsed = g.duration - g.elapsed
  if g.elapsed < 0 then g.elapsed = 0 end
  if g.duration > 0 and g.elapsed < g.duration then g.progress = g.elapsed / g.duration
  else g.progress = 1 end
  for i, list in ipairs(g.animLists) do
    for _, anim in ipairs(list) do
      local a = S[anim]
      a.loopState = nextState
      if i == g.currentOrder + 1 then
        mirror(a)
      else
        a.playState, a.elapsed, a.progressWithDelay, a.progress = 0, 0, 0, 0
      end
    end
  end
end

-- A paused group resumes where it is; a playing one going that way, or looping, is left alone;
-- a playing one going the other way turns around in place, with no OnPlay.
local function playGroup(group, reverse, offset)
  local g = S[group]
  if getn(g.animations) == 0 then return false end
  if has(g.flags, PAUSED) then
    g.flags = clear(g.flags, PAUSED)
  elseif g.loopState ~= STATE_NONE then
    if reverse ~= (g.loopState == STATE_REVERSE) and g.loopType == LOOP_NONE then flipDirection(g) end
    return true
  else
    g.flags = lowClear(g.flags)
    g.loopState = STATE_NONE
    if reverse then g.currentOrder = 32767 else g.currentOrder = -1 end
    g.elapsed, g.progress = 0, 0
    g.startedReverse = reverse
  end
  run(group, 'onplay', 0)
  local count = getn(g.animLists)
  if count > 0 then
    if g.currentOrder < 0 or g.currentOrder >= count then
      if g.currentOrder < 0 then
        g.loopState, g.currentOrder = STATE_FORWARD, 0
      else
        g.loopState, g.currentOrder = STATE_REVERSE, count - 1
      end
      resetAnims(g)
    end
    for _, anim in ipairs(copy(g.animLists[g.currentOrder + 1])) do animPlay(anim) end
    notifyBegin(g.parent, group)
  end
  if g.loopState ~= STATE_NONE and not has(g.flags, PAUSED) then groupOnUpdate(group, offset) end
  return true
end

local function release(anim)
  animStop(anim, false)
  S[anim].parent = nil
  S[anim].target = nil
end

local function removeAnimations(group)
  stopGroup(group, false)
  local g = S[group]
  local removed = g.animations
  g.animations, g.animLists = {}, {}
  computeDuration(g)
  for _, anim in ipairs(removed) do release(anim) end
end

-- Group methods ----------------------------------------------------------------------------------

local function playArgs(method, usage, reverse, offset)
  reverse = optBool(reverse, false)
  if offset == nil then return reverse, 0 end
  return reverse, number(offset, 3, method, usage)
end
function Group:Play(reverse, offset)
  reverse, offset = playArgs('Play', 'Usage: self:Play([reverse, offset])', reverse, offset)
  playGroup(self, reverse, offset)
  flush()
end
function Group:Restart(reverse, offset)
  reverse, offset = playArgs('Restart', 'Usage: self:Restart([reverse, offset])', reverse, offset)
  stopGroup(self, true)
  playGroup(self, reverse, offset)
  flush()
end
function Group:SetPlaying(play)
  if bool(play, 2, 'SetPlaying', 'Usage: self:SetPlaying(play)') then playGroup(self, false, 0)
  else stopGroup(self, true) end
  flush()
end
function Group:Pause() pauseGroup(self) end
function Group:Stop() stopGroup(self, true); flush() end
function Group:Finish()
  local g = S[self]
  if not isDone(g) and g.loopState ~= STATE_NONE then g.flags = set(g.flags, PENDING_FINISH) end
end
function Group:RemoveAnimations() removeAnimations(self); flush() end
-- No zero guard: a group with no duration gives NaN.
function Group:GetProgress() return S[self].elapsed / S[self].duration end
function Group:GetElapsed() return S[self].elapsed end
function Group:GetDuration() return S[self].duration end
function Group:GetAnimationSpeedMultiplier() return S[self].speedMultiplier end
function Group:IsDone() return isDone(S[self]) end
function Group:IsPlaying()
  local g = S[self]
  return g.loopState ~= STATE_NONE and not has(g.flags, PAUSED)
end
function Group:IsPaused() return has(S[self].flags, PAUSED) end
function Group:IsPendingFinish() return has(S[self].flags, PENDING_FINISH) end
function Group:IsReverse()
  local g = S[self]
  return g.loopState ~= STATE_NONE and g.startedReverse
end
function Group:IsSetToFinalAlpha() return S[self].setToFinalAlpha end
-- No range check: 0 and negative multipliers are accepted.
function Group:SetAnimationSpeedMultiplier(value)
  S[self].speedMultiplier = number(value, 2, 'SetAnimationSpeedMultiplier',
    'Usage: self:SetAnimationSpeedMultiplier(animationSpeedMultiplier)')
end
-- A string; a number is not one here.
function Group:SetLooping(loopType)
  local value = type(loopType) == 'string' and LOOP_TYPES[strupper(loopType)]
  if not value then fail(2, 'SetLooping', 'Usage: self:SetLooping(loopType)') end
  S[self].loopType = value
end
function Group:GetLooping() return LOOP_TYPE_NAMES[S[self].loopType] end
function Group:GetLoopState()
  local g = S[self]
  if g.loopState == STATE_NONE then return 'NONE' end
  return g.startedReverse and 'REVERSE' or 'FORWARD'
end
function Group:SetToFinalAlpha(keep)
  S[self].setToFinalAlpha = bool(keep, 2, 'SetToFinalAlpha',
    'Usage: self:SetToFinalAlpha(setToFinalAlpha)')
end
function Group:SetIgnoreFramerateThrottle(...)
  local g = S[self]
  if tables.flag(arg.n, arg[1], false) then g.flags = set(g.flags, IGNORE_THROTTLE) else g.flags = clear(g.flags, IGNORE_THROTTLE) end
end
function Group:GetIgnoreFramerateThrottle() return has(S[self].flags, IGNORE_THROTTLE) end
function Group:GetAnimations() return unpack(S[self].animations) end

-- The template a CreateAnimation or CreateControlPoint names, which has to be there before the
-- object is made.
local function checkTemplate(self, method, template)
  if template and not tables.animationXml.exists(template) then
    error(tables.pendingError(S[self].name, method,
      'Couldn\'t find inherited node "' .. template .. '"'), 0)
  end
end

-- CreateAnimation([animationType, name, templateName]): the type in any case, an unknown one a
-- plain Animation, at order 0.
function Group:CreateAnimation(typeName, name, template)
  local usage = 'Usage: local anim = self:CreateAnimation([animationType, name, templateName])'
  typeName = optStr(typeName, 2, 'CreateAnimation', usage)
  name = optStr(name, 3, 'CreateAnimation', usage)
  template = optStr(template, 4, 'CreateAnimation', usage)
  checkTemplate(self, 'CreateAnimation', template)
  local anim = tables.animationXml.make(self, kindOf(typeName or 'Animation'), name)
  if template then tables.animationXml.load('animation', anim, template) end
  notifyAnimAdded(self, anim)
  return anim
end
-- A new animation of class `c`, in its group's list and in no order's yet.
function tables.animationXml.make(group, c, name)
  local anim = newObject(c, group, name, {
    startDelay = 0, endDelay = 0, duration = 0, frameElapsed = 0, elapsed = 0,
    progressWithDelay = 0, progress = 0, smoothProgress = 0, orderPadding = 0, order = 0,
    playState = 0, loopState = STATE_NONE, hasSmoother = false, smoothIn = 0, smoothOut = 0,
    fromAlpha = 0, toAlpha = 0, alphaRelative = false, change = 0, offsetX = 0, offsetY = 0,
    scaleFromX = 1, scaleFromY = 1, scaleToX = 1, scaleToY = 1, scaleFromTo = false,
    radians = 0, originPoint = 'CENTER', originX = 0, originY = 0,
    startColor = { 255, 255, 255, 255 }, endColor = { 255, 255, 255, 255 },
    texOffsetU = 0, texOffsetV = 0, controlPoints = {}, sortedPoints = {}, curve = false,
    flipRows = 0, flipColumns = 0, flipFrames = 0, flipFrameWidth = 0, flipFrameHeight = 0,
    fromPercent = 0, toPercent = 0,
  })
  tinsert(S[group].animations, anim)
  return anim
end

-- Animation methods ------------------------------------------------------------------------------

function Anim:Play() animPlay(self) end
function Anim:Pause() animPause(self) end
function Anim:Stop() animStop(self, true) end
function Anim:Restart() animStop(self, true); animPlay(self) end
function Anim:SetPlaying(play)
  if bool(play, 2, 'SetPlaying', 'Usage: self:SetPlaying(play)') then animPlay(self)
  else animStop(self, true) end
end
function Anim:IsDone() return S[self].progressWithDelay >= 1 end
function Anim:IsPlaying() return S[self].playState == 1 end
function Anim:IsPaused() return S[self].playState == 2 end
function Anim:IsStopped() return S[self].playState == 0 end
function Anim:IsDelaying() return isDelaying(S[self]) end
function Anim:GetElapsed() return S[self].elapsed end
function Anim:GetStartDelay() return S[self].startDelay end
function Anim:GetEndDelay() return S[self].endDelay end
function Anim:GetDuration() return S[self].duration end
function Anim:GetSmoothProgress() return S[self].smoothProgress end
function Anim:GetProgress() return S[self].progress end
function Anim:GetOrder() return S[self].order end

-- SetStartDelay / SetEndDelay / SetDuration(sec [, recomputeGroupDuration]): a negative value
-- is 0; the group's duration is recomputed unless the second argument is false.
local function timing(field, method, usage)
  return function(self, value, recompute)
    value = number(value, 2, method, usage)
    local a = S[self]
    if value < 0 then value = 0 end
    a[field] = value
    if optBool(recompute, true) and a.parent then computeDuration(S[a.parent]) end
  end
end
Anim.SetStartDelay = timing('startDelay', 'SetStartDelay',
  'Usage: self:SetStartDelay(delaySec [, recomputeGroupDuration])')
Anim.SetEndDelay = timing('endDelay', 'SetEndDelay',
  'Usage: self:SetEndDelay(delaySec [, recomputeGroupDuration])')
Anim.SetDuration = timing('duration', 'SetDuration',
  'Usage: self:SetDuration(durationSec [, recomputeGroupDuration])')
function Anim:SetSmoothProgress(value)
  S[self].smoothProgress = number(value, 2, 'SetSmoothProgress',
    'Usage: self:SetSmoothProgress(durationSec)')
end

-- 0..99, and only while the animation has a group.
function Anim:SetOrder(order)
  order = integer(order, 2, 'SetOrder', 'Usage: self:SetOrder(newOrder)')
  if S[self].parent then setAnimOrder(S[self].parent, self, order) end
end

local SMOOTHING = { NONE = { 0, 0 }, IN = { 1, 0 }, OUT = { 0, 1 }, IN_OUT = { 1, 1 },
  OUT_IN = { 1, 1 } }
-- A weight pair that is all 0 ("NONE") leaves the smoothing as it is.
function Anim:SetSmoothing(weights)
  local usage = 'Usage: self:SetSmoothing(weights)'
  weights = str(weights, 2, 'SetSmoothing', usage)
  local w = SMOOTHING[strupper(weights)]
  if not w then fail(2, 'SetSmoothing', usage) end
  local i, o = w[1], w[2]
  if (i > 0 and i <= 1) or (o > 0 and o <= 1) then
    local a = S[self]
    a.hasSmoother, a.smoothIn, a.smoothOut = true, i, o
  end
end
function Anim:GetSmoothing()
  local a = S[self]
  local i, o = 0, 0
  if a.hasSmoother then i, o = a.smoothIn, a.smoothOut end
  for _, name in ipairs({ 'NONE', 'IN', 'OUT', 'IN_OUT' }) do
    local w = SMOOTHING[name]
    if abs(i - w[1]) < 0.001 and abs(o - w[2]) < 0.001 then return name end
  end
  return 'UNKNOWN'
end

-- SetParent(parent [, order]): a group or a group's global name.
function Anim:SetParent(parent, order)
  local name = S[self].name
  local function raise(message)
    error((name and (name .. ':') or '') .. 'SetParent(): ' .. message, 0)
  end
  if parent == nil then raise('Cannot set a \'nil\' parent') end
  local group
  if type(parent) == 'table' then
    if not isA(parent, GroupClass) then
      local shown = '<unnamed>'
      if isOurs(parent) then shown = displayName(parent) elseif parent.GetName then
        shown = regionName(parent) end
      error(tables.pendingError(name, 'SetParent',
        'Invalid object for SetParent() call. (' .. shown .. ')'), 0)
    end
    group = parent
  elseif isString(parent) then
    local object = rawget(G, tostring(parent))
    if isA(object, GroupClass) then group = object end
    if not group then raise('Couldn\'t find object named \'' .. tostring(parent) .. '\'') end
  else
    error(tables.pendingError(name, 'SetParent',
      'Invalid object for SetParent() call. (<unnamed>)'), 0)
  end
  local a = S[self]
  local value = a.order
  if order ~= nil then value = integer(order, 3, 'SetParent', 'Usage: self:SetParent(parent [, order])') end
  if a.parent == group then setAnimOrder(group, self, value); return end
  -- Out of the old group at the order it has, then into the new one at the one asked for.
  if a.parent then notifyAnimRemoved(a.parent, self) end
  a.parent, a.order = group, clampOrder(value)
  notifyAnimAdded(group, self)
end
function Anim:GetRegionParent() return regionParent(self) end

-- An animation with no target animates its group's region. Each setter replaces the others'
-- target; a name or key is looked up again on Play.
function Anim:SetTarget(target)
  local usage = 'Usage: local success = self:SetTarget(target)'
  if type(target) ~= 'table' then fail(2, 'SetTarget', usage) end
  if isOurs(target) or not isRegion(target) then
    local shown = isOurs(target) and displayName(target) or regionName(target)
    error(tables.pendingError(S[self].name, 'SetTarget', 'Error setting target ' .. shown), 0)
  end
  local a = S[self]
  a.targetName, a.targetKey, a.target = nil, nil, target
  return true
end
function Anim:SetTargetName(name)
  name = str(name, 2, 'SetTargetName', 'Usage: local success = self:SetTargetName(name)')
  local a = S[self]
  a.targetName, a.targetKey, a.target = createName(name, self), nil, nil
  resolveTarget(self)
  return true
end
function Anim:SetTargetKey(key)
  key = str(key, 2, 'SetTargetKey', 'Usage: local success = self:SetTargetKey(key)')
  local a = S[self]
  a.targetName, a.targetKey, a.target = nil, key, nil
  resolveTarget(self)
  return true
end
function Anim:SetChildKey(key)
  key = str(key, 2, 'SetChildKey', 'Usage: local success = self:SetChildKey(childKey)')
  local a = S[self]
  a.targetName, a.targetKey, a.target = nil, '$parent.$parent.' .. key, nil
  resolveTarget(self)
  return true
end
function Anim:SetTargetParent()
  local a = S[self]
  a.targetName, a.targetKey, a.target = nil, nil, regionParent(self)
  return true
end
function Anim:GetTarget()
  resolveTarget(self)
  return S[self].target or regionParent(self)
end

-- Alpha: 0..1, clamped without an error, kept as a byte (truncated): 0.5 reads back as 127/255.
do
local Alpha = KINDS.Alpha.own
local function alphaEnd(field, method)
  local usage = 'Usage: self:' .. method .. '(normalizedAlpha)'
  return function(self, value)
    value = number(value, 2, method, usage)
    if value < 0 then value = 0 elseif value > 1 then value = 1 end
    local a = S[self]
    a[field] = truncate(value * 255)
    a.alphaRelative = false
  end
end
Alpha.SetFromAlpha = alphaEnd('fromAlpha', 'SetFromAlpha')
Alpha.SetToAlpha = alphaEnd('toAlpha', 'SetToAlpha')
function Alpha:GetFromAlpha() return S[self].fromAlpha / 255 end
function Alpha:GetToAlpha() return S[self].toAlpha / 255 end
-- 4.3.4's relative change, -1..1; SetFromAlpha / SetToAlpha go back to the absolute alpha.
function Alpha:SetChange(change)
  change = number(change, 2, 'SetChange', 'Usage: self:SetChange(change)')
  if change < -1 then change = -1 elseif change >= 1 then change = 1 end
  local a = S[self]
  a.change = truncate(change * 255)
  a.alphaRelative = true
end
function Alpha:GetChange() return S[self].change / 255 end
end

-- Translation: UI units; a near-zero offset is zero.
local Translation = KINDS.Translation.own
function Translation:SetOffset(x, y)
  local usage = 'Usage: self:SetOffset(offsetX, offsetY)'
  x = rawNumber(x, 2, 'SetOffset', usage)
  y = rawNumber(y, 3, 'SetOffset', usage)
  local a = S[self]
  if x * x + y * y <= 0.00000023841858 then x, y = 0, 0 end
  a.offsetX, a.offsetY = x, y
end
function Translation:GetOffset() return S[self].offsetX, S[self].offsetY end

-- SetOrigin(point, x, y) on a Scale, LineScale or Rotation.
local function originMethods(own)
  function own:SetOrigin(point, x, y)
    local usage = 'Usage: self:SetOrigin(point, origin)'
    point = strupper(str(point, 2, 'SetOrigin', usage))
    if not POINTS[point] then fail(2, 'SetOrigin', usage) end
    x = rawNumber(x, 3, 'SetOrigin', usage)
    y = rawNumber(y, 4, 'SetOrigin', usage)
    local a = S[self]
    a.originPoint, a.originX, a.originY = point, x, y
  end
  function own:GetOrigin()
    local a = S[self]
    return a.originPoint, a.originX, a.originY
  end
end

-- Scale: each value at least 0.001. SetScale scales from 1 (from / to off); SetScaleFrom and
-- SetScaleTo turn from / to on. GetScale answers 0, 0 while from / to is on, GetScaleFrom 0, 0
-- while it is off.
do
local Scale = KINDS.Scale.own
originMethods(Scale)
local function scaleArgs(method, x, y)
  local usage = 'Usage: self:' .. method .. '(scale)'
  x = rawNumber(x, 2, method, usage)
  y = rawNumber(y, 3, method, usage)
  if not (x >= 0.001) then x = 0.001 end
  if not (y >= 0.001) then y = 0.001 end
  return x, y
end
function Scale:SetScale(x, y)
  x, y = scaleArgs('SetScale', x, y)
  local a = S[self]
  a.scaleFromTo, a.scaleFromX, a.scaleFromY, a.scaleToX, a.scaleToY = false, 1, 1, x, y
end
function Scale:SetScaleFrom(x, y)
  x, y = scaleArgs('SetScaleFrom', x, y)
  local a = S[self]
  a.scaleFromTo, a.scaleFromX, a.scaleFromY = true, x, y
end
function Scale:SetScaleTo(x, y)
  x, y = scaleArgs('SetScaleTo', x, y)
  local a = S[self]
  a.scaleFromTo, a.scaleToX, a.scaleToY = true, x, y
end
function Scale:GetScale()
  local a = S[self]
  if a.scaleFromTo then return 0, 0 end
  return a.scaleToX, a.scaleToY
end
function Scale:GetScaleFrom()
  local a = S[self]
  if not a.scaleFromTo then return 0, 0 end
  return a.scaleFromX, a.scaleFromY
end
function Scale:GetScaleTo() return S[self].scaleToX, S[self].scaleToY end
end

local Rotation = KINDS.Rotation.own
originMethods(Rotation)
function Rotation:SetDegrees(angle)
  S[self].radians = number(angle, 2, 'SetDegrees', 'Usage: self:SetDegrees(angle)') * 0.017453292
end
function Rotation:GetDegrees() return S[self].radians * 57.29578 end
function Rotation:SetRadians(angle)
  S[self].radians = number(angle, 2, 'SetRadians', 'Usage: self:SetRadians(angle)')
end
function Rotation:GetRadians() return S[self].radians end

-- VertexColor: a colour table with all four of r, g, b and a, each a finite number, clamped to
-- 0..1 and kept as bytes; the getters build a new ColorMixin from them.
do
local VertexColor = KINDS.VertexColor.own
local function colorArg(color, method)
  local usage = 'Usage: self:' .. method .. '(color)'
  if type(color) ~= 'table' then fail(2, method, usage) end
  local out = {}
  for i, key in ipairs({ 'r', 'g', 'b', 'a' }) do
    local v = color[key]
    if type(v) ~= 'number' or v ~= v or v == huge or v == -huge then fail(2, method, usage) end
    if v < 0 then v = 0 elseif v > 1 then v = 1 end
    out[i] = floor(v * 255 + 0.5)
  end
  return out
end
local function pushColor(bytes)
  local color = {}
  if type(ColorMixin) == 'table' and type(Mixin) == 'function' then Mixin(color, ColorMixin) end
  color.r, color.g, color.b, color.a = bytes[1] / 255, bytes[2] / 255, bytes[3] / 255, bytes[4] / 255
  return color
end
function VertexColor:SetStartColor(color) S[self].startColor = colorArg(color, 'SetStartColor') end
function VertexColor:SetEndColor(color) S[self].endColor = colorArg(color, 'SetEndColor') end
function VertexColor:GetStartColor() return pushColor(S[self].startColor) end
function VertexColor:GetEndColor() return pushColor(S[self].endColor) end
end

-- TextureCoordTranslation: what is added to the texture coordinates.
do
local TexCoord = KINDS.TextureCoordTranslation.own
function TexCoord:SetOffset(u, v)
  local usage = 'Usage: self:SetOffset(offsetU, offsetV)'
  u = number(u, 2, 'SetOffset', usage)
  v = number(v, 3, 'SetOffset', usage)
  if u * u + v * v <= 0.00000023841858 then u, v = 0, 0 end
  S[self].texOffsetU, S[self].texOffsetV = u, v
end
function TexCoord:GetOffset() return S[self].texOffsetU, S[self].texOffsetV end
end

-- FlipBook: the grid's rows and columns, its frame count and a frame's size in pixels, each a
-- number from 0 to 4294967295, truncated; 0 is accepted, and a grid with no rows or columns
-- draws nothing.
do
local FlipBook = KINDS.FlipBook.own
for _, field in ipairs({ { 'Rows', 'flipRows', 'rows' }, { 'Columns', 'flipColumns', 'columns' },
  { 'Frames', 'flipFrames', 'frames' }, { 'FrameWidth', 'flipFrameWidth', 'width' },
  { 'FrameHeight', 'flipFrameHeight', 'height' } }) do
  local suffix, key, argName = field[1], field[2], field[3]
  local method = 'SetFlipBook' .. suffix
  local usage = 'Usage: self:' .. method .. '(' .. argName .. ')'
  FlipBook[method] = function(self, value)
    local n = tonumber(value)
    if not n then fail(2, method, usage) end
    if not (n >= 0 and n <= 4294967295) then
      fail(2, method, usage, 'outside of expected range 0 to 4294967295')
    end
    S[self][key] = floor(n)
  end
  FlipBook['GetFlipBook' .. suffix] = function(self) return S[self][key] end
end
end

-- RadialProgress: the percentage of the texture's radial bar it moves from and to.
do
local Radial = KINDS.RadialProgress.own
for _, field in ipairs({ { 'FromPercent', 'fromPercent' }, { 'ToPercent', 'toPercent' } }) do
  local method, key = 'Set' .. field[1], field[2]
  local usage = 'Usage: self:' .. method .. '(percent)'
  Radial[method] = function(self, percent) S[self][key] = number(percent, 2, method, usage) end
  Radial['Get' .. field[1]] = function(self) return S[self][key] end
end
end

-- Paths ------------------------------------------------------------------------------------------
--
-- A Path moves the region through its control points: each an offset from where the region
-- is, spread evenly over the progress (point i of n at i / n), from offset 0. Between points a
-- straight line, or with the SMOOTH curve a Catmull-Rom spline.

local function updateControlPointPositions(a)
  local count = getn(a.sortedPoints)
  if count == 0 then return end
  local step = 1 / count
  for i, point in ipairs(a.sortedPoints) do
    local position = i * step
    if position < 0 then position = 0 elseif position >= 1 then position = 1 end
    S[point].position = position
  end
end

local function registerSplineControlPoint(a, point)
  local count = getn(a.sortedPoints)
  if count == 0 then tinsert(a.sortedPoints, point); return 1 end
  local index = count + 1
  for i = 1, count do
    local existing = a.sortedPoints[i]
    if existing == false then a.sortedPoints[i] = point; return i end
    if S[point].order == S[existing].order then return i end
    if S[point].order < S[existing].order then index = i; break end
  end
  tinsert(a.sortedPoints, index, point)
  return index
end

local function findControlPoint(a, value)
  if value == -1 then return nil end
  local low, high = 1, getn(a.sortedPoints)
  while low <= high do
    local middle = floor((low + high) / 2)
    local point = a.sortedPoints[middle]
    if not point then return nil end
    if S[point].order < value then low = middle + 1
    elseif S[point].order > value then high = middle - 1
    else return middle end
  end
end

local function buildSpline(path)
  animStop(path, false)
  local a = S[path]
  if getn(a.controlPoints) == 0 then a.sortedPoints = {}; return end
  for i = 1, getn(a.sortedPoints) do a.sortedPoints[i] = false end
  local nextOrder = 0
  for _, point in ipairs(a.controlPoints) do
    local p = S[point]
    local value = p.order
    if value == -1 or value < nextOrder then
      value = nextOrder
      nextOrder = nextOrder + 1
      if value < 0 then p.order = 0 else p.order = value end
    else
      nextOrder = value + 1
    end
    if nextOrder > 99 then nextOrder = 0 end
    registerSplineControlPoint(a, point)
  end
  while getn(a.sortedPoints) > 0 and a.sortedPoints[getn(a.sortedPoints)] == false do
    tremove(a.sortedPoints)
  end
end

local function insertBefore(list, value, before)
  removeValue(list, value)
  for i, v in ipairs(list) do
    if v == before then tinsert(list, i, value); return end
  end
  tinsert(list, value)
end

local function notifyControlPointAdded(path, point)
  local a = S[path]
  local index = findControlPoint(a, S[point].order)
  if not index then
    registerSplineControlPoint(a, point)
    updateControlPointPositions(a)
    return
  end
  -- The order is taken: the point goes before the one that has it and takes the order.
  insertBefore(a.controlPoints, point, a.sortedPoints[index])
  buildSpline(path)
  updateControlPointPositions(a)
end
local function notifyControlPointRemoved(path, point)
  local a = S[path]
  if findControlPoint(a, S[point].order) then
    buildSpline(path)
    updateControlPointPositions(a)
  end
end
local function notifyControlPointOrderChanged(path, point)
  local a = S[path]
  local index = findControlPoint(a, S[point].order)
  if index and a.sortedPoints[index] ~= point then
    insertBefore(a.controlPoints, point, a.sortedPoints[index])
  end
  buildSpline(path)
  updateControlPointPositions(a)
end

function applyPath(path, progress)
  local a = S[path]
  local count = getn(a.sortedPoints)
  if count == 0 then return end
  local region = regionParent(path)
  if region == nil then return end
  local t = abs(progress)
  -- The segment, rounded to 1/128 before it is truncated, as 4.3.4 converts it.
  local index = floor(floor(count * t * 128 + 0.5) / 128)
  local function offsetOf(i) local p = S[a.sortedPoints[i + 1]]; return p.offsetX, p.offsetY end
  local function positionOf(i) return S[a.sortedPoints[i + 1]].position end
  local x, y = 0, 0
  if index < 0 or index >= count then
    x, y = offsetOf(count - 1)
  elseif a.curve and count > 1 then
    local p0x, p0y, p1x, p1y, p2x, p2y, p3x, p3y, t0, t1 = 0, 0, 0, 0
    if index ~= 0 then
      p1x, p1y = offsetOf(index - 1)
      t0 = positionOf(index - 1)
      p2x, p2y = offsetOf(index)
      t1 = positionOf(index)
      if index ~= 1 then p0x, p0y = offsetOf(index - 2) end
      if index == count - 1 then
        p3x, p3y = p2x * 2 - p1x, p2y * 2 - p1y
      else
        p3x, p3y = offsetOf(index + 1)
      end
    else
      t0 = 0
      p2x, p2y = offsetOf(0)
      t1 = positionOf(0)
      p0x, p0y = -p2x, -p2y
      p3x, p3y = offsetOf(1)
    end
    local f = (t - t0) / (t1 - t0)
    local f2 = f * f
    local f3 = f2 * f
    local ax, ay = -p0x + p1x * 3 - p2x * 3 + p3x, -p0y + p1y * 3 - p2y * 3 + p3y
    local bx, by = p0x * 2 - p1x * 5 + p2x * 4 - p3x, p0y * 2 - p1y * 5 + p2y * 4 - p3y
    local cx, cy = -p0x + p2x, -p0y + p2y
    x = (cx * f + p1x * 2 + bx * f2 + ax * f3) * 0.5
    y = (cy * f + p1y * 2 + by * f2 + ay * f3) * 0.5
  else
    local ax, ay, t0 = 0, 0, 0
    if index ~= 0 then
      ax, ay = offsetOf(index - 1)
      t0 = positionOf(index - 1)
    end
    local bx, by = offsetOf(index)
    local t1 = positionOf(index)
    local f = (t - t0) / (t1 - t0)
    x = ax + (bx - ax) * f
    y = f * (by - ay) + ay
  end
  if progress >= 0 then addAnimTranslation(region, a.target, x, y)
  else addAnimTranslation(region, a.target, -x, -y) end
end

local Path = KINDS.Path.own
function Path:SetCurveType(curveType)
  local usage = 'Usage: self:SetCurveType(curveType)'
  curveType = strupper(str(curveType, 2, 'SetCurveType', usage))
  if curveType == 'NONE' then S[self].curve = false
  elseif curveType == 'SMOOTH' then S[self].curve = true
  else fail(2, 'SetCurveType', usage) end
end
function Path:GetCurveType() return S[self].curve and 'SMOOTH' or 'NONE' end
Path.SetCurve = Path.SetCurveType
Path.GetCurve = Path.GetCurveType
local function maxControlPointOrder(a)
  local n = getn(a.sortedPoints)
  if n == 0 then return -1 end
  return S[a.sortedPoints[n]].order
end
function Path:GetMaxControlPointOrder() return maxControlPointOrder(S[self]) end
function Path:GetControlPoints() return unpack(S[self].sortedPoints) end

local Point = PointClass.own
local function setPointOrder(point, value, notify, wrap)
  local p = S[point]
  local old = p.order
  if wrap then
    if value < 0 or value > 99 then p.order = 0 else p.order = value end
  else
    if value < 0 then p.order = 0 elseif value > 99 then p.order = 99 else p.order = value end
  end
  if p.parent and notify and old ~= p.order then notifyControlPointOrderChanged(p.parent, point) end
end

-- A new point, in its path's list and at no order yet.
function tables.animationXml.newPoint(path, name)
  local point = newObject(PointClass, path, name,
    { offsetX = 0, offsetY = 0, position = 0, order = -1 })
  tinsert(S[path].controlPoints, point)
  return point
end
-- CreateControlPoint([name, templateName, order]): a point made without an order goes one past
-- the last one.
function Path:CreateControlPoint(name, template, order)
  local usage = 'Usage: local point = self:CreateControlPoint([name, templateName, order])'
  name = optStr(name, 2, 'CreateControlPoint', usage)
  template = optStr(template, 3, 'CreateControlPoint', usage)
  local value = -1
  if order ~= nil then value = integer(order, 4, 'CreateControlPoint', usage) end
  checkTemplate(self, 'CreateControlPoint', template)
  local point = tables.animationXml.newPoint(self, name)
  if template then tables.animationXml.load('point', point, template) end
  if value ~= -1 then setPointOrder(point, value, false, false) end
  if S[point].order == -1 then
    setPointOrder(point, maxControlPointOrder(S[self]) + 1, false, true)
  end
  notifyControlPointAdded(self, point)
  return point
end

function Point:SetParent(parent, order)
  local name = S[self].name
  local function raise(message)
    error((name and (name .. ':') or '') .. 'SetParent(): ' .. message, 0)
  end
  if parent == nil then raise('Cannot set a \'nil\' parent') end
  local path
  if type(parent) == 'table' then
    if not isA(parent, KINDS.Path) then
      local shown = '<unnamed>'
      if isOurs(parent) then shown = displayName(parent) elseif parent.GetName then
        shown = regionName(parent) end
      error(tables.pendingError(name, 'SetParent',
        'Invalid object for SetParent() call. (' .. shown .. ')'), 0)
    end
    path = parent
  elseif isString(parent) then
    local object = rawget(G, tostring(parent))
    if isA(object, KINDS.Path) then path = object end
    if not path then raise('Couldn\'t find object named \'' .. tostring(parent) .. '\'') end
  else
    error(tables.pendingError(name, 'SetParent',
      'Invalid object for SetParent() call. (<unnamed>)'), 0)
  end
  local p = S[self]
  local old = p.order
  if order ~= nil then
    setPointOrder(self, integer(order, 3, 'SetParent', 'Usage: self:SetParent(parent [, order])'),
      false, false)
  else
    local value = p.order
    if value == -1 then value = maxControlPointOrder(S[path]) + 1 end
    setPointOrder(self, value, false, true)
  end
  local oldPath = p.parent
  if path ~= oldPath then
    if oldPath then removeValue(S[oldPath].controlPoints, self) end
    tinsert(S[path].controlPoints, self)
    if oldPath then notifyControlPointRemoved(oldPath, self) end
    p.parent = path
    notifyControlPointAdded(path, self)
  elseif old ~= p.order then
    notifyControlPointOrderChanged(path, self)
  end
end
-- UI units, two numbers; a near-zero offset is zero.
function Point:SetOffset(x, y)
  local usage = 'Usage: self:SetOffset(offsetX, offsetY)'
  x = rawNumber(x, 2, 'SetOffset', usage)
  y = rawNumber(y, 3, 'SetOffset', usage)
  if x * x + y * y <= 0.00000023841858 then x, y = 0, 0 end
  S[self].offsetX, S[self].offsetY = x, y
end
function Point:GetOffset() return S[self].offsetX, S[self].offsetY end
function Point:SetOrder(order)
  setPointOrder(self, integer(order, 2, 'SetOrder', 'Usage: self:SetOrder(order)'), true, false)
end
function Point:GetOrder() return S[self].order end

finish(GroupClass)
finish(AnimClass)
-- A LineTranslation and a LineScale take their base's methods.
for _, c in pairs(KINDS) do finish(c) end
finish(PointClass)

-- XML --------------------------------------------------------------------------------------------
--
-- What a node's attributes set. The loader walks the nodes, their templates, scripts and key
-- values (`benilla-ui/src/loader/animations.rs`) and calls these with `t`: each attribute that is
-- given and not empty by its lower-case name, and in `t.numbers` the numbers, by their own names.
do
local X = tables.animationXml
local function warn(t, message) if not t.quiet then X.warn(message) end end
local function bindKey(parent, object, key)
  if key and type(parent) == 'table' then parent[key] = object end
end

function X.group(group, t)
  local g = S[group]
  bindKey(g.parent, group, t.parentkey)
  if t.parentarray then
    local list = rawget(g.parent, t.parentarray)
    if type(list) ~= 'table' then list = {}; g.parent[t.parentarray] = list end
    tinsert(list, group)
  end
  if t.looping then
    local loopType = LOOP_TYPES[strupper(t.looping)]
    if loopType then g.loopType = loopType
    else warn(t, 'AnimationGroup ' .. displayName(group) .. ': Invalid looping value: ' .. t.looping) end
  end
  if t.finalAlpha ~= nil then g.setToFinalAlpha = t.finalAlpha end
end

-- An element's animation, by the element names: CreateAnimation knows "TextureCoordTranslation"
-- as "TextureCoord".
function X.newAnimation(group, tag, name)
  local c = kindOf(tag)
  if strlower(tag) == 'texturecoordtranslation' then c = KINDS.TextureCoordTranslation end
  return X.make(group, c, name)
end
function X.isPath(anim) return kind(anim) == 'Path' end

-- A pair the class reads whole: 0 for the one not given, and a near-zero pair 0.
local function pair(x, y)
  x, y = x or 0, y or 0
  if x * x + y * y <= 0.00000023841858 then return 0, 0 end
  return x, y
end
local function readScale(anim, t, axis)
  local value = t.numbers['scale' .. axis] or 1
  if value >= 0.001 then return value end
  warn(t, displayName(anim) .. ': Invalid scale' .. axis .. ' value: ' ..
    t['scale' .. strlower(axis)] .. '. Value must be at least 0.001.')
  return 0.001
end
local READ = {}
function READ.Translation(a, n) a.offsetX, a.offsetY = pair(n.offsetX, n.offsetY) end
READ.LineTranslation = READ.Translation
function READ.Rotation(a, n)
  if n.degrees then a.radians = n.degrees * 0.017453292 end
  if n.radians then a.radians = n.radians end
end
function READ.TextureCoordTranslation(a, n)
  a.texOffsetU, a.texOffsetV = pair(n.offsetU, n.offsetV)
end
-- A grid of no rows or columns is reported and not stored.
function READ.FlipBook(a, n, anim, t)
  for _, suffix in ipairs({ 'Rows', 'Columns', 'Frames', 'FrameWidth', 'FrameHeight' }) do
    local value = n['flipBook' .. suffix]
    if value == 0 and (suffix == 'Rows' or suffix == 'Columns') then
      warn(t, displayName(anim) .. ': Invalid flipBook' .. suffix ..
        ' value: 0. Value must be greater than 0.')
    elseif value then
      a['flip' .. suffix] = value
    end
  end
end
function READ.RadialProgress(a, n)
  a.fromPercent, a.toPercent = n.fromPercent or a.fromPercent, n.toPercent or a.toPercent
end
-- scaleX and scaleY, 1 when not given; then any of the from and to scales turns from / to on.
function READ.Scale(a, n, anim, t)
  a.scaleToX, a.scaleToY = readScale(anim, t, 'X'), readScale(anim, t, 'Y')
  for attribute, field in pairs({ fromScaleX = 'scaleFromX', fromScaleY = 'scaleFromY',
    toScaleX = 'scaleToX', toScaleY = 'scaleToY' }) do
    if n[attribute] then a[field] = n[attribute]; a.scaleFromTo = true end
  end
end
READ.LineScale = READ.Scale
function X.classValues(anim, t)
  local read = READ[kind(anim)]
  if read then read(S[anim], t.numbers, anim, t) end
end

function X.animation(anim, t)
  local a, n = S[anim], t.numbers
  bindKey(a.parent, anim, t.parentkey)
  if t.target then
    local name = createName(t.target, anim)
    if strlen(name) + 1 > 128 then
      warn(t, 'target key too long: ' .. name)
      name = strsub(name, 1, 127)
    end
    a.targetName, a.targetKey = name, nil
  end
  if t.targetkey then a.targetName, a.targetKey = nil, t.targetkey end
  if t.childkey then a.targetName, a.targetKey = nil, '$parent.$parent.' .. t.childkey end
  if n.startDelay then a.startDelay = n.startDelay < 0 and 0 or n.startDelay end
  if n.endDelay then a.endDelay = n.endDelay < 0 and 0 or n.endDelay end
  if n.duration then a.duration = n.duration end
  if t.smoothing then
    local w = SMOOTHING[strupper(t.smoothing)]
    if not w then
      warn(t, displayName(anim) .. ': Invalid smoothing value: ' .. t.smoothing)
    elseif w[1] > 0 or w[2] > 0 then
      a.hasSmoother, a.smoothIn, a.smoothOut = true, w[1], w[2]
    end
  end
  -- 0..99; the message names 1 and 100, as the client's does.
  if n.order then
    if n.order < 0 or n.order > 99 then
      warn(t, displayName(anim) .. ': Invalid order value: ' .. n.order ..
        '. Order must be between 1 and 100.')
    end
    a.order = clampOrder(n.order)
  end
end

local ORIGIN = { Scale = true, LineScale = true, Rotation = true }
function X.classEnds(anim, t)
  local a, n = S[anim], t.numbers
  local k = kind(anim)
  if k == 'Alpha' then
    for _, field in ipairs({ 'fromAlpha', 'toAlpha' }) do
      local value = n[field]
      if value then
        if value < 0 or value > 1 then
          warn(t, string.format('%s: Invalid %s value: %f. Value must be between 0 and 1, inclusive.',
            displayName(anim), field, value))
          value = value < 0 and 0 or 1
        end
        a[field], a.alphaRelative = truncate(value * 255), false
      end
    end
  elseif ORIGIN[k] and t.origin then
    -- A point that is none leaves the centre and no offset.
    local point = t.origin.point and strupper(t.origin.point)
    if point and POINTS[point] then
      a.originPoint, a.originX, a.originY = point, t.origin.x or 0, t.origin.y or 0
    else
      a.originPoint, a.originX, a.originY = 'CENTER', 0, 0
    end
  elseif k == 'VertexColor' then
    a.startColor, a.endColor = t.startColor or a.startColor, t.endColor or a.endColor
  elseif k == 'Path' and t.curve then
    local curve = strupper(t.curve)
    if curve == 'NONE' then a.curve = false
    elseif curve == 'SMOOTH' then a.curve = true
    else warn(t, 'Path ' .. displayName(anim) .. ': Invalid curve value: ' .. t.curve) end
  end
end

function X.point(point, t)
  bindKey(S[point].parent, point, t.parentkey)
  S[point].offsetX, S[point].offsetY = pair(t.numbers.offsetX, t.numbers.offsetY)
end

-- The end of a load: a path's points get their orders and places, then `OnLoad`. A group's
-- animations go first, and its order lists and duration before its own.
function X.loadedAnimation(anim)
  if kind(anim) == 'Path' then
    buildSpline(anim)
    updateControlPointPositions(S[anim])
  end
  run(anim, 'onload', 0)
end
function X.loadedGroup(group)
  local g = S[group]
  for _, anim in ipairs(copy(g.animations)) do X.loadedAnimation(anim) end
  sortAnimations(group)
  computeDuration(g)
  run(group, 'onload', 0)
end
end

-- The regions' side ------------------------------------------------------------------------------

-- A watched frame's turn in the update walk, right after its OnUpdate: the groups of every
-- playing region that steps after it.
-- Called with no frame at the walk's head, where a new pass begins.
tables.anim_step(function(id, elapsed)
  if id == nil then pass = pass + 1; return end
  local frame = stepById[id]
  if not frame then return end
  for _, region in ipairs(copy(playingObjects)) do
    local state = regionStates[region]
    if state and stepOf[region] == frame then
      for _, group in ipairs(copy(state.groups)) do groupOnUpdate(group, elapsed) end
    end
  end
  flush()
end)

-- A new group on a region.
function tables.animationXml.newGroup(self, name)
  local group = newObject(GroupClass, self, name, {
    animations = {}, animLists = {}, loopType = LOOP_NONE, duration = 0, speedMultiplier = 1,
    startedReverse = false, loopState = STATE_NONE, flags = 0, currentOrder = -1, elapsed = 0,
    progress = 0, setToFinalAlpha = false,
  })
  local state = regionStates[self]
  if not state then state = { groups = {}, playing = {} }; regionStates[self] = state end
  tinsert(state.groups, group)
  return group
end
-- CreateAnimationGroup([name, templateName]): a name that is not a string is ignored, and so is
-- a template that is not one.
local function create(self, name, template)
  if not isString(name) then name = nil else name = tostring(name) end
  local X = tables.animationXml
  if type(template) == 'string' and not X.exists(template) then
    error(regionName(self) .. ':CreateAnimationGroup(): Couldn\'t find inherited node "' ..
      template .. '"', 0)
  end
  local group = X.newGroup(self, name)
  if type(template) == 'string' then X.load('group', group, template) end
  return group
end
local function groups(self)
  local state = regionStates[self]
  if not state then return end
  return unpack(state.groups)
end
-- Every playing group of the region and, for a frame, of everything inside it.
local function stopAnimating(region)
  local state = regionStates[region]
  if state then
    for _, group in ipairs(copy(state.playing)) do stopGroup(group, true) end
  end
  if isFrame(region) then forEachChild(region, stopAnimating) end
end
for _, methods in ipairs({ tables.frame, tables.texture, tables.fontstring }) do
  methods.CreateAnimationGroup = create
  methods.GetAnimationGroups = groups
  methods.StopAnimating = function(self) stopAnimating(self); flush() end
end
