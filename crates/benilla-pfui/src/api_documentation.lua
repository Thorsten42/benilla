-- `C_APIDocumentation.GetSystems()` and `GetSystem(name)`: the extension's registrations as
-- Blizzard `APIDocumentation` system tables, which ClassicAPI's `/classicapi` browser reads. A
-- namespace `C_Foo` is the system `Foo`, another table its own name; a widget method belongs to
-- its widget's system (`SimpleFrameAPI` and the rest, of type `ScriptObject`); an enumeration
-- lists its live values. One system's tables are built per call.
--
-- Deviation: ClassicAPI documents each registration with a descriptor (a summary, the arguments
-- and returns, the system a global or an event belongs to); this client has none, so every
-- function lists by name with a note that its shape is not listed, and a global, an event or an
-- enumeration belongs to a system named after its module's folder (`ProfileGlobals`, `Profile`).
-- Every system's environment is the game's, as the layer installs in the in-game state only.
-- Follows ClassicAPI's `api/Documentation.cpp`.
local rows = ...

local UNDOCUMENTED = "This client does not list its arguments and return values."
local WIDGETS = {
  GAMETOOLTIP = "GameTooltipAPI", REGION = "SimpleScriptRegionAPI", FRAME = "SimpleFrameAPI",
  TEXTURE = "SimpleTextureAPI", FONTSTRING = "SimpleFontStringAPI", FONT = "SimpleFontAPI",
  EDITBOX = "SimpleEditBoxAPI", MODEL = "SimpleModelAPI", BUTTON = "SimpleButtonAPI",
  SLIDER = "SimpleSliderAPI", STATUSBAR = "SimpleStatusBarAPI",
  MESSAGEFRAME = "SimpleMessageFrameAPI", SIMPLEHTML = "SimpleHTMLAPI",
  SCROLLINGMESSAGEFRAME = "SimpleScrollingMessageFrameAPI",
  PLAYERMODEL = "SimplePlayerModelAPI", DRESSUPMODEL = "SimpleDressUpModelAPI",
}

-- "profile/Cpu.cpp" -> "Profile"; "group/x/Y.cpp" -> "Group".
local function folder(file)
  local _, _, first = string.find(file or "", "^([^/]+)/")
  if not first then return "ClassicAPI" end
  return string.upper(string.sub(first, 1, 1)) .. string.sub(first, 2)
end

-- "ADDONS_UNLOADING" -> "AddonsUnloading".
local function camel(literal)
  local out = ""
  for word in string.gfind(literal, "[^_]+") do
    out = out .. string.upper(string.sub(word, 1, 1)) .. string.lower(string.sub(word, 2))
  end
  return out
end

-- name -> { Name, Type, Namespace, functions = {}, events = {}, enums = {} }
local systems, order = {}, {}
local function system(name, kind, namespace)
  local key = string.lower(name)
  local s = systems[key]
  if not s then
    s = { Name = name, Type = kind, Namespace = namespace, functions = {}, events = {}, enums = {} }
    systems[key] = s
    table.insert(order, s)
  end
  return s
end

for _, row in ipairs(rows) do
  local kind, name, file = row[1], row[2], row[3]
  if string.sub(name, 1, 1) ~= "_" then
    if kind == "table" then
      local _, _, namespace, key = string.find(name, "^([^.]+)%.(.+)$")
      if namespace then
        local _, _, stripped = string.find(namespace, "^C_(.+)$")
        table.insert(system(stripped or namespace, "System", namespace).functions, key)
      end
    elseif kind == "global" then
      table.insert(system(folder(file) .. "Globals", "System").functions, name)
    elseif kind == "method" then
      local _, _, owners, method = string.find(name, "^([^:]+):(.+)$")
      if owners then
        for owner in string.gfind(owners, "[^/]+") do
          if owner ~= "-" then
            local widget = WIDGETS[owner]
              or ("Simple" .. string.upper(string.sub(owner, 1, 1))
                .. string.lower(string.sub(owner, 2)) .. "API")
            table.insert(system(widget, "ScriptObject").functions, method)
          end
        end
      end
    elseif kind == "event" then
      table.insert(system(folder(file), "System").events, name)
    elseif kind == "enum" then
      table.insert(system(folder(file), "System").enums, name)
    end
  end
end

local function functionRecord(name)
  return { Name = name, Type = "Function", Documentation = { UNDOCUMENTED } }
end

-- A `Constants.X` table's numbers, by name.
local function constantsRecord(short)
  local values = {}
  local source = Constants and Constants[short]
  if type(source) == "table" then
    for key, value in pairs(source) do
      if type(key) == "string" and type(value) == "number" then
        table.insert(values, { Name = key, Type = "number", Value = value })
      end
    end
  end
  table.sort(values, function(a, b) return a.Name < b.Name end)
  return { Name = short, Type = "Constants", Values = values }
end

-- An `Enum.X` table's values, lowest first; a `Constants.X` table's numbers.
local function enumerationRecord(name)
  local _, _, constants = string.find(name, "^Constants%.(.+)$")
  if constants then return constantsRecord(constants) end
  local _, _, short = string.find(name, "^Enum%.(.+)$")
  short = short or name
  local values = Enum and Enum[short]
  local fields, low, high = {}, 0, 0
  if type(values) == "table" then
    for key, value in pairs(values) do
      if type(key) == "string" and type(value) == "number" then
        table.insert(fields, { Name = key, Type = short, EnumValue = value })
      end
    end
  end
  table.sort(fields, function(a, b)
    if a.EnumValue ~= b.EnumValue then return a.EnumValue < b.EnumValue end
    return a.Name < b.Name
  end)
  for i, f in ipairs(fields) do
    if i == 1 or f.EnumValue < low then low = f.EnumValue end
    if i == 1 or f.EnumValue > high then high = f.EnumValue end
  end
  return {
    Name = short, Type = "Enumeration", NumValues = table.getn(fields), MinValue = low,
    MaxValue = high, Fields = fields,
  }
end

C_APIDocumentation = C_APIDocumentation or {}

function C_APIDocumentation.GetSystems()
  local names = {}
  for _, s in ipairs(order) do table.insert(names, s.Name) end
  table.sort(names, function(a, b) return string.lower(a) < string.lower(b) end)
  return names
end

function C_APIDocumentation.GetSystem(name)
  if type(name) ~= "string" and type(name) ~= "number" then
    error("Usage: C_APIDocumentation.GetSystem(name)", 0)
  end
  local s = systems[string.lower(tostring(name))]
  if not s then return end
  local out = {
    Name = s.Name, Type = s.Type, Namespace = s.Namespace, Environment = "Game",
    Functions = {}, Events = {}, Tables = {},
  }
  for i, f in ipairs(s.functions) do out.Functions[i] = functionRecord(f) end
  for i, e in ipairs(s.events) do
    out.Events[i] = { Name = camel(e), Type = "Event", LiteralName = e }
  end
  for i, e in ipairs(s.enums) do out.Tables[i] = enumerationRecord(e) end
  return out
end
