-- The functions the ClassicAPI DLL registers from its engine half, which its own Lua addon
-- (!!!ClassicAPI, loaded from AddOns) and pfUI build on. Each one stands alone: it never calls a
-- Lua global that addon redefines, or the two would call each other.
-- Follows ClassicAPI's `baselib/StringLib.cpp` (the split), `classes/Info.cpp`,
-- `frame/SourceLocation.cpp` (the exclude list), `ui/Color.cpp`, `item/Quality.cpp` (the
-- constants), `screen/Info.cpp`, `cvar/Set.cpp`, `cvar/Info.cpp`, `cvar/Bool.cpp`,
-- `bindings/ModifiedClick.cpp`, `texture/Atlas.cpp`, `texture/ColorTexture.cpp`,
-- `spell/Info.cpp` (`IsPlayerSpell`) and `classes/ColorWatch.cpp` (the rule; `color_watch.rs` arms
-- the interpreter's hook).
local bridge = ...
local error, type, xpcall, unpack, rawget = error, type, xpcall, unpack, rawget
local strfind, strsub, strlen, gsub = string.find, string.sub, string.len, string.gsub
local floor = math.floor

-- Addon code is never secure here, and this is a release client.
function issecure() return nil end
function IsPublicBuild() return true end

-- `baselib/StringLib.cpp`'s split, 3.3.5's: on any character of `sep`, the rest of the string
-- (separators and all) the last piece. `pieces` is the C cast of a numeric argument: 0 (or none)
-- is unlimited, above 1 caps the count, and 1 or a negative count gives the whole string. Both
-- strings are C strings, so each ends at its first NUL.
local function cstring(value)
  if type(value) == "number" then value = tostring(value) end
  if type(value) ~= "string" then return nil end
  local nul = strfind(value, "\0", 1, true)
  return nul and strsub(value, 1, nul - 1) or value
end

local function split(name, sep, str, pieces)
  sep, str = cstring(sep), cstring(str)
  if not sep or not str then error("Usage: " .. name .. "(\"separators\", str [, pieces])", 0) end
  pieces = tonumber(pieces) or 0
  pieces = pieces < 0 and -floor(-pieces) or floor(pieces)
  local out, n, start = {}, 0, 1
  if sep ~= "" and (pieces == 0 or pieces > 1) then
    local class = "[" .. gsub(sep, "(%W)", "%%%1") .. "]"
    while true do
      local at = strfind(str, class, start)
      if not at then break end
      n = n + 1
      out[n] = strsub(str, start, at - 1)
      start = at + 1
      if n == pieces - 1 then break end
    end
  end
  n = n + 1
  out[n] = strsub(str, start, strlen(str))
  return out, n
end

-- `strsplit` is `string.split` itself, one function under two names.
function string.split(sep, str, pieces)
  local out, n = split("strsplit", sep, str, pieces)
  return unpack(out, 1, n)
end
strsplit = string.split

function strsplittable(sep, str, pieces)
  return (split("strsplittable", sep, str, pieces))
end


-- `GetMouseFoci()` is the engine's (`pfui_host::motion_focus`).

-- The class names of ChrClasses.dbc, by token; `isFemale` is accepted and ignored, as the 1.12
-- table has one name per class.
function FillLocalizedClassList(tbl, isFemale)
  if type(tbl) ~= "table" then error("Usage: FillLocalizedClassList(table [, isFemale])", 0) end
  for token, name in pairs(bridge.class_names()) do tbl[token] = name end
  return tbl
end

-- The script files `GetSourceLocation` steps over (`frame/SourceLocation.cpp`), each name once,
-- compared without case; a number is a name too.
local sourceExcludes = {}
bridge.source_excludes = sourceExcludes
function AddSourceLocationExclude(fileName)
  if type(fileName) ~= "string" and type(fileName) ~= "number" then
    error("Usage: AddSourceLocationExclude(fileName)", 0)
  end
  local key = string.lower(fileName)
  if sourceExcludes[key] then return end
  sourceExcludes[key] = true
  tinsert(sourceExcludes, tostring(fileName))
end

-- The UI colours (`ui/Color.cpp`): `{baseTag, color}` rows, each colour a copy of the caller's
-- ColorMixin (`lua/MixinTable.cpp`: its keys copied raw, no metatable, an error without
-- position when it is missing) with r, g, b, a set. A channel is the float `byte * (1.0f /
-- 255.0f)`: the product is exact in a double and rounded here to single precision.
local frexp, ldexp = math.frexp, math.ldexp
local function single(x)
  if x == 0 then return 0 end
  local m, e = frexp(x)
  return ldexp(floor(m * 16777216 + 0.5) / 16777216, e)
end
local inv255 = single(1 / 255)
local function channel(hex, at) return single(tonumber(strsub(hex, at, at + 1), 16) * inv255) end
C_UIColor = {}
function C_UIColor.GetColors()
  local ok, env = pcall(getfenv, 2)
  if not ok or type(env) ~= "table" then env = getfenv(0) end
  local rows = {}
  for i, row in ipairs(bridge.ui_colors) do
    local mixin = rawget(env, "ColorMixin")
    if type(mixin) ~= "table" then error("unable to find mixin or metatable (ColorMixin)", 0) end
    local color = {}
    for key, value in pairs(mixin) do rawset(color, key, value) end
    local hex = row[2]
    color.r, color.g, color.b, color.a = channel(hex, 3), channel(hex, 5), channel(hex, 7), channel(hex, 1)
    rows[i] = {baseTag = row[1], color = color}
  end
  return rows
end

-- The colour globals stay ColorMixin objects, whoever writes to them (`classes/ColorWatch.cpp`):
-- an assignment to a standard colour, ITEM_QUALITY_COLORS or RAID_CLASS_COLORS, or into the table
-- one of those two holds now, is followed inside the assignment by the addon's
-- CAPI_RepairColorGlobal(name), once the addon has defined it.
do
  local G = getfenv(0)
  local names = {ITEM_QUALITY_COLORS = true, RAID_CLASS_COLORS = true}
  for _, row in ipairs(bridge.ui_colors) do names[row[1]] = true end
  -- The table each of the two holds now: compared, never followed, and not kept alive.
  local held = setmetatable({}, {__mode = "v"})
  local function hold(name)
    local now = rawget(G, name)
    if type(now) == "table" then
      held[name] = now
      bridge.watch_table(now)
    else
      held[name] = nil
    end
  end
  local function repair(name)
    local fix = rawget(G, "CAPI_RepairColorGlobal")
    if type(fix) == "function" then fix(name) end
  end
  bridge.watch_stores(names, function(written, key)
    if written == held.ITEM_QUALITY_COLORS then return repair("ITEM_QUALITY_COLORS") end
    if written == held.RAID_CLASS_COLORS then return repair("RAID_CLASS_COLORS") end
    if written ~= G then return end
    if key == "ITEM_QUALITY_COLORS" or key == "RAID_CLASS_COLORS" then hold(key) end
    repair(key)
  end)
  hold("ITEM_QUALITY_COLORS")
  hold("RAID_CLASS_COLORS")
end

-- Item qualities as globals, Enum.ItemQuality's values.
LE_ITEM_QUALITY_POOR, LE_ITEM_QUALITY_COMMON, LE_ITEM_QUALITY_UNCOMMON = 0, 1, 2
LE_ITEM_QUALITY_RARE, LE_ITEM_QUALITY_EPIC, LE_ITEM_QUALITY_LEGENDARY = 3, 4, 5
LE_ITEM_QUALITY_ARTIFACT, LE_ITEM_QUALITY_HEIRLOOM, LE_ITEM_QUALITY_WOWTOKEN = 6, 7, 8

-- The game window's size in device pixels.
function GetPhysicalScreenSize()
  local pixels = bridge.display.windowPixels and bridge.display.windowPixels()
  local _, _, width, height = strfind(pixels or GetCVar("gxResolution") or "", "^(%d+)x(%d+)")
  if width then return tonumber(width), tonumber(height) end
  return 1024, 768
end

-- ClassicAPI's `C_CVar` getters and setter (`cvar/Set.cpp`, `cvar/Info.cpp`, `cvar/Bool.cpp`),
-- each reading the registry itself. A number is a name too.
local cvar, setCVar, cvarDefault = bridge.cvar, SetCVar, GetCVarDefault
local function isString(value) return type(value) == "string" or type(value) == "number" end
C_CVar = {}
-- The addon's `Compat.lua` sets these two to the globals; the layer standing alone does the same.
C_CVar.GetCVar, C_CVar.GetCVarDefault = GetCVar, GetCVarDefault
-- True once written, false for a read-only CVar, nothing for an unknown name. A missing value is
-- "0"; a value that is neither string nor number is an argument error.
local setUsage = "Usage: local success = C_CVar.SetCVar(name [, value])"
function C_CVar.SetCVar(name, value)
  if not isString(name) then error("bad argument #1 to `SetCVar' (" .. setUsage .. ")", 0) end
  if value == nil then
    value = "0"
  elseif not isString(value) then
    error("bad argument #2 to `SetCVar' (" .. setUsage .. ")", 0)
  end
  local _, readOnly = cvar(tostring(name))
  if readOnly == nil then return end
  if readOnly then return false end
  setCVar(tostring(name), tostring(value))
  return true
end
function C_CVar.DoesCVarExist(name)
  if not isString(name) then return false end
  return (select(2, cvar(tostring(name)))) ~= nil
end
local isCharacterCVar = bridge.character_cvar
-- `GetCVarInfo(name)`: value, default, isStoredServerAccount (never), isStoredServerCharacter,
-- isLockedFromUser and isSecure (never), isReadOnly; nil for no such CVar (`cvar/Info.cpp`).
function C_CVar.GetCVarInfo(name)
  if not isString(name) then error("Usage: C_CVar.GetCVarInfo(\"cvar\")", 0) end
  name = tostring(name)
  local value, readOnly = cvar(name)
  if readOnly == nil then return nil end
  local default = cvarDefault(name)
  return value or "", type(default) == "string" and default or "", false,
    isCharacterCVar(name), false, false, readOnly and true or false
end
-- `AreCVarsLoaded()`: the registry is up before any Lua state exists.
function C_CVar.AreCVarsLoaded() return true end
-- nil for an unknown name; true for "true" in any case, or text whose leading integer (after
-- one optional sign) is not zero; false otherwise.
function C_CVar.GetCVarBool(name)
  if not isString(name) then error("Usage: C_CVar.GetCVarBool(\"cvar\")", 0) end
  local value = cvar(tostring(name))
  if value == nil then return nil end
  if string.lower(value) == "true" then return true end
  local _, _, digits = strfind(value, "^[-+]?(%d+)")
  return digits ~= nil and strfind(digits, "[1-9]") ~= nil
end

-- Modified clicks (`bindings/ModifiedClick.cpp`, 4.3.4's MODIFIEDCLICK): an action bound to a
-- set of modifier keys and/or a mouse button. The actions are the DLL's Bindings.xml, in its
-- order; a binding is held as the modifier bits (LSHIFT 1, RSHIFT 2, LCTRL 4, RCTRL 8, LALT 16,
-- RALT 32, both sides for a bare name) and a button 1-9, and read back in normal form.
-- Deviation: one binding set, the current one, kept for the session: the four sets, their
-- load, save and copy, the bindings file's `modifiedclick` lines and an addon Bindings.xml's
-- `<ModifiedClick>` nodes are bindings work (FINAL.md D4).
local keyDown = {
  IsLeftShiftKeyDown, IsRightShiftKeyDown, IsLeftControlKeyDown, IsRightControlKeyDown,
  IsLeftAltKeyDown, IsRightAltKeyDown,
}
local keyBits = { 1, 2, 4, 8, 16, 32 }
local function held(key) return keyDown[key + 1]() ~= nil end
local mouseButtonClicked = GetMouseButtonClicked
local buttonNames = {
  "LeftButton", "RightButton", "MiddleButton", "Button4", "Button5", "Button6", "Button7",
  "Button8", "Button9",
}
local modifierNames = {
  { "LSHIFT", 1 }, { "RSHIFT", 2 }, { "SHIFT", 3 }, { "LCTRL", 4 }, { "RCTRL", 8 },
  { "CTRL", 12 }, { "LALT", 16 }, { "RALT", 32 }, { "ALT", 48 },
}
-- `Input::Modifier::ParseModifiers`: the modifier names at the front, each with an optional
-- '-', and the rest of the text.
local function parseModifiers(text)
  local bits, at, len = 0, 1, strlen(text)
  while at <= len do
    local matched = false
    for _, entry in ipairs(modifierNames) do
      local name = entry[1]
      if string.upper(strsub(text, at, at + strlen(name) - 1)) == name then
        bits = bit.bor(bits, entry[2])
        at = at + strlen(name)
        matched = true
        break
      end
    end
    if not matched then break end
    if strsub(text, at, at) == "-" then at = at + 1 end
  end
  return bits, strsub(text, at)
end

local clicks = {}
local function findClick(action)
  local wanted = string.lower(action)
  for _, click in ipairs(clicks) do
    if string.lower(click.action) == wanted then return click end
  end
end
-- `MODIFIEDCLICK::SetBinding`: "" and "NONE" clear it; "BUTTON" takes the number after it
-- (`atoi`) and one character; anything left over refuses the binding.
local function setBinding(click, binding)
  local bits, button = 0, nil
  if binding ~= nil and binding ~= "" and string.upper(binding) ~= "NONE" then
    local rest
    bits, rest = parseModifiers(binding)
    if string.upper(strsub(rest, 1, 6)) == "BUTTON" then
      rest = strsub(rest, 7)
      local _, _, number = strfind(rest, "^%s*([-+]?%d+)")
      button = number and buttonNames[tonumber(number)] or nil
      rest = strsub(rest, 2)
    end
    if rest ~= "" then return false end
  end
  click.bits, click.button = bits, button
  return true
end
-- `MODIFIEDCLICK::GetBinding`: ALT, CTRL, SHIFT, each both sides or one, then the button.
local function getBinding(click)
  local bits = click.bits
  if bits == 0 and not click.button then return "NONE" end
  local out = ""
  for _, side in ipairs({ { 16, 32, "ALT-" }, { 4, 8, "CTRL-" }, { 1, 2, "SHIFT-" } }) do
    local left, right = bit.band(bits, side[1]) ~= 0, bit.band(bits, side[2]) ~= 0
    if left and right then
      out = out .. side[3]
    elseif left then
      out = out .. "L" .. side[3]
    elseif right then
      out = out .. "R" .. side[3]
    end
  end
  if not click.button then return strsub(out, 1, strlen(out) - 1) end
  for index, name in ipairs(buttonNames) do
    if string.lower(name) == string.lower(click.button) then return out .. "BUTTON" .. index end
  end
end
-- `MODIFIEDCLICK::IsActive`: any one of its keys held, and its button the one clicking, if a
-- click is running.
local function isActive(click)
  if click.bits ~= 0 then
    local down = false
    for key = 0, 5 do
      if bit.band(click.bits, keyBits[key + 1]) ~= 0 and held(key) then down = true break end
    end
    if not down then return false end
    if not click.button then return true end
  elseif not click.button then
    return false
  end
  local current = mouseButtonClicked()
  return current == nil or current == click.button
end
-- One side pair of a modifier text: the named side, or either side for a bare name.
local function sideHeld(bits, left, right, leftKey, rightKey)
  local mine = bit.band(bits, left + right)
  if mine == left then return held(leftKey) end
  if mine == right or (mine == left + right and not held(leftKey)) then return held(rightKey) end
  return true
end

for _, row in ipairs({
  { "SELFCAST", "ALT" }, { "FOCUSCAST", "NONE" }, { "MOUSEOVERCAST", "NONE" },
  { "AUTOLOOTTOGGLE", "SHIFT" }, { "MAILAUTOLOOTTOGGLE", "SHIFT" }, { "STICKYCAMERA", "CTRL" },
  { "CHATLINK", "SHIFT-BUTTON1" }, { "DRESSUP", "CTRL-BUTTON1" }, { "SOCKETITEM", "SHIFT-BUTTON2" },
  { "SPLITSTACK", "SHIFT" }, { "PICKUPACTION", "SHIFT" }, { "PICKUPITEM", "SHIFT" },
  { "COMPAREITEMS", "SHIFT" }, { "OPENALLBAGS", "SHIFT" }, { "QUESTWATCHTOGGLE", "SHIFT" },
  { "TOKENWATCHTOGGLE", "SHIFT" }, { "SHOWITEMFLYOUT", "ALT" }, { "SHOWMULTICASTFLYOUT", "ALT" },
  { "TRADESEARCHADD", "SHIFT" },
}) do
  local click = { action = row[1] }
  setBinding(click, row[2])
  tinsert(clicks, click)
end

local function stringArg(value)
  if type(value) == "number" then return tostring(value) end
  if type(value) == "string" then return value end
end

-- A modifier text ("SHIFT", "LALT-CTRL") asks for those keys; any other text names an action.
-- With none, any modifier key held or any action active.
function IsModifiedClick(action)
  action = stringArg(action)
  if action then
    local bits = parseModifiers(action)
    if bits == 0 then
      local click = findClick(action)
      return click and isActive(click) and 1 or nil
    end
    return (sideHeld(bits, 1, 2, 0, 1) and sideHeld(bits, 4, 8, 2, 3)
      and sideHeld(bits, 16, 32, 4, 5)) and 1 or nil
  end
  for key = 0, 5 do
    if held(key) then return 1 end
  end
  for _, click in ipairs(clicks) do
    if isActive(click) then return 1 end
  end
  return nil
end
function GetModifiedClick(action)
  action = stringArg(action)
  if not action then error("Usage: GetModifiedClick(\"action\")", 0) end
  local click = findClick(action)
  return click and getBinding(click) or nil
end
function SetModifiedClick(action, binding)
  action = stringArg(action)
  if not action then error("Usage: SetModifiedClick(\"action\", \"binding\")", 0) end
  binding = stringArg(binding)
  local click = findClick(action)
  if not click or not setBinding(click, binding) then
    error("SetModifiedClick(): Unknown action (" .. action .. ") or binding ("
      .. (binding or "(null)") .. ")", 0)
  end
end
function GetNumModifiedClickActions() return table.getn(clicks) end
function GetModifiedClickAction(index)
  index = tonumber(index)
  if not index then error("Usage: GetModifiedClickAction(index)", 0) end
  local click = clicks[(index < 0 and -floor(-index) or floor(index))]
  return click and click.action or nil
end

-- Atlases (`texture/Atlas.cpp`): a name for a rectangle of a texture file, kept by its name in
-- lower case. Built-in rows (atlases.lua, ClassicAPI's table) can be transposed, the sprite's x
-- running down the file's rect, and carry nine-slice margins; an addon's own (`RegisterAtlas`)
-- take ids counting down from -1, kept when the name is registered again.
-- While a texture shows an atlas its coordinates address the sprite: `SetTexCoord` records the
-- caller's corners and draws them composed into the rect, `GetTexCoord` reads them back, and
-- pointing the texture at a file or a colour drops the atlas and draws the caller's corners again.
-- `SetAtlas` with a name no atlas has leaves the texture as it was (retail clears it).
local atlases, applied = {}, setmetatable({}, {__mode = "k"})
local nextSyntheticID = -1
C_Texture = {}
local function define(entry)
  atlases[string.lower(entry.elementName)] = entry
  -- `|A…|a` text escapes draw from the host's copy, which takes only a complete atlas.
  pcall(bridge.atlas_registered, entry.elementName, entry.filename, entry.width, entry.height,
    entry.leftTexCoord, entry.rightTexCoord, entry.topTexCoord, entry.bottomTexCoord)
end
-- A built-in row: name, file, width, height, left, right, top, bottom, atlas id, element id,
-- tiles horizontally, tiles vertically, transposed, and the slice {left, top, right, bottom,
-- mode} or nil.
function bridge.define_atlas(name, file, width, height, left, right, top, bottom, atlasID,
    elementID, tilesH, tilesV, transposed, slice)
  local sliced = slice and (slice[1] ~= 0 or slice[2] ~= 0 or slice[3] ~= 0 or slice[4] ~= 0)
  define({
    elementName = name, filename = file, width = width, height = height,
    leftTexCoord = single(left), rightTexCoord = single(right), topTexCoord = single(top),
    bottomTexCoord = single(bottom), tilesHorizontally = tilesH and true or false,
    tilesVertically = tilesV and true or false, atlasID = atlasID, elementID = elementID,
    transposed = transposed and true or false,
    sliceData = sliced and { marginLeft = slice[1], marginTop = slice[2], marginRight = slice[3],
      marginBottom = slice[4], sliceMode = slice[5] } or nil,
  })
end
-- An addon's own sprite under an atlas name, ClassicAPI's extension. The four coordinates
-- default to the whole file.
function C_Texture.RegisterAtlas(name, file, width, height, left, right, top, bottom, tilesH, tilesV)
  name, file = stringArg(name), stringArg(file)
  if not name or not file then
    error("Usage: C_Texture.RegisterAtlas(name, file, width, height, left, right, top, bottom [, tilesH, tilesV])", 0)
  end
  local key = string.lower(name)
  local old = atlases[key]
  local id = old and old.atlasID
  if not id then
    id = nextSyntheticID
    nextSyntheticID = nextSyntheticID - 1
  end
  local function coord(value, default) return tonumber(value) and single(tonumber(value)) or default end
  define({
    elementName = name, filename = file, width = single(tonumber(width) or 0),
    height = single(tonumber(height) or 0), leftTexCoord = coord(left, 0),
    rightTexCoord = coord(right, 1), topTexCoord = coord(top, 0), bottomTexCoord = coord(bottom, 1),
    tilesHorizontally = tilesH and true or false, tilesVertically = tilesV and true or false,
    atlasID = id, elementID = old and old.elementID or id, transposed = false,
  })
  return true
end
local function atlas(name)
  name = stringArg(name)
  return name and name ~= "" and atlases[string.lower(name)] or nil
end
function C_Texture.GetAtlasInfo(name)
  local info = atlas(name)
  if not info then return end
  local copy = {
    elementName = info.elementName, width = info.width, height = info.height,
    leftTexCoord = info.leftTexCoord, rightTexCoord = info.rightTexCoord,
    topTexCoord = info.topTexCoord, bottomTexCoord = info.bottomTexCoord,
    tilesHorizontally = info.tilesHorizontally, tilesVertically = info.tilesVertically,
  }
  if info.sliceData then
    local slice = {}
    for key, value in pairs(info.sliceData) do slice[key] = value end
    copy.sliceData = slice
  end
  copy.filename = info.filename
  return copy
end
function C_Texture.GetAtlasExists(name) return atlas(name) ~= nil end
function C_Texture.GetAtlasID(name)
  local info = atlas(name)
  if info then return info.atlasID end
end
function C_Texture.GetAtlasElementID(name)
  local info = atlas(name)
  if info then return info.elementID end
end
-- Every atlas's name, in the order of the names in lower case.
function C_Texture.GetAtlasElements()
  local keys = {}
  for key in pairs(atlases) do tinsert(keys, key) end
  table.sort(keys)
  local names = {}
  for i, key in ipairs(keys) do names[i] = atlases[key].elementName end
  return names
end

-- The sprite's corners (UL, LL, UR, LR, each x then y) on the atlas's rect in its file.
local identity = { 0, 0, 0, 1, 1, 0, 1, 1 }
local function compose(info, user)
  local width = single(info.rightTexCoord - info.leftTexCoord)
  local height = single(info.bottomTexCoord - info.topTexCoord)
  local out = {}
  for i = 0, 3 do
    local x, y = user[i * 2 + 1], user[i * 2 + 2]
    if info.transposed then x, y = y, x end
    out[i * 2 + 1] = single(info.leftTexCoord + single(x * width))
    out[i * 2 + 2] = single(info.topTexCoord + single(y * height))
  end
  return out
end
-- Whether the atlas repeats on an axis: it tiles there and fills its file on that axis.
local function repeats(info, horizontal)
  if info.transposed then return false end
  if horizontal then
    return info.tilesHorizontally and info.leftTexCoord == 0 and info.rightTexCoord == 1
  end
  return info.tilesVertically and info.topTexCoord == 0 and info.bottomTexCoord == 1
end

local textures = bridge.textures
local setTexture, setTexCoord, getTexCoord = textures.SetTexture, textures.SetTexCoord, textures.GetTexCoord
local function writeCorners(self, c)
  setTexCoord(self, c[1], c[2], c[3], c[4], c[5], c[6], c[7], c[8])
end
-- The file a texture shows, whatever its case, slashes and extension.
local getTexture = textures.GetTexture
local function fileOf(self)
  local file = getTexture(self)
  if not file then return nil end
  file = string.gsub(string.lower(file), '/', '\\')
  return (string.gsub(file, '%.[^%.\\]*$', ''))
end
-- The atlas on show (`LiveEntry`): an image that reached the texture another way (an XML `file`, a
-- button's setter) has dropped it, the corners staying as they are.
local function live(self)
  local entry = applied[self]
  if entry and fileOf(self) ~= entry.file then
    applied[self] = nil
    return nil
  end
  return entry
end
-- Pointing a texture at a file or a colour drops its atlas and draws the caller's corners.
local function dropAtlas(self)
  local entry = live(self)
  if entry then
    applied[self] = nil
    writeCorners(self, entry.user)
  end
end
-- `SetTexture(file [, wrapModeHorizontal, wrapModeVertical])` (`texture/Wrap.cpp`): the engine
-- half reads the modes (`pfui_host::tiling`).
textures.SetTexture = function(self, ...)
  dropAtlas(self)
  return setTexture(self, unpack(arg, 1, arg.n))
end
-- `SetColorTexture(r, g, b [, a])` is a second name on the engine's SetTexture.
textures.SetColorTexture = function(self, ...)
  dropAtlas(self)
  return setTexture(self, unpack(arg, 1, arg.n))
end
-- The four-number (left, right, top, bottom) or eight-number corner form, as corners; nil for
-- any other, which the engine's own setter judges.
local function cornerArgs(args)
  if args.n ~= 4 and args.n ~= 8 then return nil end
  local a = {}
  for i = 1, args.n do
    local n = tonumber(args[i])
    if not n then return nil end
    a[i] = single(n)
  end
  if args.n == 8 then return a end
  return { a[1], a[3], a[1], a[4], a[2], a[3], a[2], a[4] }
end
textures.SetTexCoord = function(self, ...)
  local entry = live(self)
  local user = entry and cornerArgs(arg)
  if not user then return setTexCoord(self, unpack(arg, 1, arg.n)) end
  entry.user = user
  writeCorners(self, compose(entry.info, user))
end
textures.GetTexCoord = function(self)
  local entry = live(self)
  if not entry then return getTexCoord(self) end
  return unpack(entry.user, 1, 8)
end
-- The coordinates SetAtlas keeps: the atlas's record, else the texture's own, where a tiled
-- axis's repeat count reads as 1.
local function keptCoords(self)
  local entry = live(self)
  if entry then return { unpack(entry.user, 1, 8) } end
  local c = { getTexCoord(self) }
  local tileH = self.GetHorizTile and self:GetHorizTile()
  local tileV = self.GetVertTile and self:GetVertTile()
  for i = 1, 8 do
    c[i] = c[i] or identity[i]
    local horizontal = math.mod(i, 2) == 1
    if c[i] ~= 0 and (horizontal and tileH or not horizontal and tileV) then c[i] = 1 end
  end
  return c
end
-- `SetAtlas(atlas [, useAtlasSize, filterMode, resetTexCoords, wrapH, wrapV])`: the caller's
-- corners are kept unless `resetTexCoords`; the atlas's tiling replaces the texture's where it
-- can repeat. A missing name drops the atlas and leaves the texture.
-- Deviation: a missing name draws the caller's corners again, as a SetTexture does; ClassicAPI
-- drops the record alone, so the texture keeps the composed rect and the next SetAtlas reads it
-- as the caller's and composes it a second time.
textures.SetAtlas = function(self, name, useAtlasSize, filterMode, resetTexCoords)
  name = stringArg(name)
  local info = name and atlas(name)
  if not info then
    dropAtlas(self)
    return
  end
  local user = resetTexCoords and { unpack(identity) } or keptCoords(self)
  local tileH, tileV = repeats(info, true), repeats(info, false)
  if (tileH or tileV or (self.GetHorizTile and (self:GetHorizTile() or self:GetVertTile())))
      and self.SetHorizTile then
    self:SetHorizTile(tileH)
    self:SetVertTile(tileV)
  end
  textures.SetTexture(self, info.filename)
  applied[self] = { name = info.elementName, info = info, user = user, file = fileOf(self) }
  writeCorners(self, compose(info, user))
  -- An atlas with slice data sets the texture's margins and mode; any other frees the block.
  local slice = info.sliceData
  if slice and self.SetTextureSliceMargins then
    self:SetTextureSliceMargins(slice.marginLeft, slice.marginTop, slice.marginRight,
      slice.marginBottom)
    self:SetTextureSliceMode(slice.sliceMode or 0)
  elseif self.ClearTextureSlice then
    self:ClearTextureSlice()
  end
  if useAtlasSize and info.width > 0 and info.height > 0 then
    self:SetWidth(info.width)
    self:SetHeight(info.height)
  end
end
textures.GetAtlas = function(self)
  local entry = live(self)
  if entry then return entry.name end
end
-- The size the atlas on show repeats at, 0 on an axis where it cannot; nothing without one.
bridge.tiles.atlasRepeat = function(self)
  local entry = live(self)
  if not entry then return end
  local info = entry.info
  return repeats(info, true) and info.width or 0, repeats(info, false) and info.height or 0
end
-- The whole sprite again, the atlas kept; the whole file for a texture with none.
textures.ResetTexCoord = function(self)
  local entry = live(self)
  if entry then
    entry.user = { unpack(identity) }
    writeCorners(self, compose(entry.info, entry.user))
  else
    writeCorners(self, identity)
  end
end

-- Whether the player knows a spell (`spell/Info.cpp`): any spell learned, talent passives and
-- recipes included, not only the spellbook's entries.
local knowsSpell = bridge.knows_spell
function IsPlayerSpell(spellID)
  spellID = tonumber(spellID)
  if not spellID then error("Usage: IsPlayerSpell(spellID)", 0) end
  -- NaN, an infinity or a number past the ID's 32 bits names no spell.
  if not (math.abs(spellID) <= 4294967295) then return false end
  return knowsSpell(spellID < 0 and -floor(-spellID) or floor(spellID))
end

