-- ClassicAPI's name completion (`C_AutoComplete`): the players this client knows, from the group,
-- the guild roster, the friends list, the account's characters, the players in view of the
-- player's faction group and this session's whispers, matched against an edit box's text. Nothing
-- is drawn; an addon lists the names. Follows ClassicAPI's `autocomplete/Names.cpp`.
local hostLists = ...
C_AutoComplete = C_AutoComplete or {}
local Flag, Priority = Enum.AutoCompleteEntryFlag, Enum.AutoCompletePriority

-- autoCompleteResortNamesOnRecency, autoCompleteWhenEditingFromCenter and autoCompleteUseContext
-- are ClassicAPI's CVars (classicapi_cvars.lua), at 1.
local function setting(name) return (tonumber(GetCVar(name) or 1) or 1) ~= 0 end

local function hasBit(flags, bit)
  return math.floor(flags / bit) - math.floor(flags / bit / 2) * 2 == 1
end
local function anyBit(flags, mask)
  local bit = 1
  while bit <= mask do
    if hasBit(mask, bit) and hasBit(flags, bit) then return true end
    bit = bit * 2
  end
  return false
end

-- Whispered players, most recent first, for this session.
local whispered = {}
local whisperFrame = CreateFrame("Frame")
whisperFrame:RegisterEvent("CHAT_MSG_WHISPER")
whisperFrame:RegisterEvent("CHAT_MSG_WHISPER_INFORM")
whisperFrame:SetScript("OnEvent", function()
  local who = arg2
  if type(who) ~= "string" or who == "" then return end
  local key = string.lower(who)
  for i = table.getn(whispered), 1, -1 do
    if string.lower(whispered[i]) == key then table.remove(whispered, i) end
  end
  table.insert(whispered, 1, who)
end)

-- Every known name once, with the bits of each list it is on; the player is never one. The
-- account's other characters are never Online (the account plays this one); a player in view is.
local function known()
  local entries, order = {}, {}
  local me = UnitName("player")
  local function add(name, flag, online)
    if type(name) ~= "string" or name == "" or name == me then return end
    local key = string.lower(name)
    local entry = entries[key]
    if not entry then
      entry = { name = name, flags = 0 }
      entries[key] = entry
      table.insert(order, entry)
    end
    if not hasBit(entry.flags, flag) then entry.flags = entry.flags + flag end
    if online and not hasBit(entry.flags, Flag.Online) then entry.flags = entry.flags + Flag.Online end
  end
  local raid = GetNumRaidMembers and GetNumRaidMembers() or 0
  if raid > 0 then
    for i = 1, raid do
      local name, _, _, _, _, _, _, online = GetRaidRosterInfo(i)
      add(name, Flag.InGroup, online)
    end
  else
    for i = 1, GetNumPartyMembers() do
      local unit = "party" .. i
      add(UnitName(unit), Flag.InGroup, UnitIsConnected(unit))
    end
  end
  if IsInGuild() then
    for i = 1, GetNumGuildMembers(true) do
      local name, _, _, _, _, _, _, _, online = GetGuildRosterInfo(i)
      add(name, Flag.InGuild, online)
    end
  end
  for i = 1, GetNumFriends() do
    local name, _, _, _, connected = GetFriendInfo(i)
    add(name, Flag.Friend, connected)
  end
  local account, inView = hostLists()
  for _, name in ipairs(account) do add(name, Flag.AccountCharacter, false) end
  for _, name in ipairs(inView) do add(name, Flag.InAOI, true) end
  for _, name in ipairs(whispered) do
    local entry = entries[string.lower(name)]
    add(name, Flag.InteractedWith, not entry)
  end
  return entries, order
end

local function priority(flags)
  if hasBit(flags, Flag.AccountCharacter) then return Priority.AccountCharacterSameRealm end
  if hasBit(flags, Flag.Friend) then return Priority.Friend end
  if hasBit(flags, Flag.InGuild) then return Priority.Guild end
  if hasBit(flags, Flag.InGroup) then return Priority.InGroup end
  if hasBit(flags, Flag.InteractedWith) then return Priority.Interacted end
  return Priority.Other
end

-- A flag mask: bit.bor results above 0x7FFFFFFF arrive negative.
local function mask(value)
  local n = tonumber(value) or 0
  n = n >= 0 and math.floor(n) or math.ceil(n)
  if n < 0 then n = n + 4294967296 end
  return n
end
-- At least one include bit and no exclude bit (`Merge`): an include mask of 0 keeps nothing.
local function passes(entry, include, exclude)
  return anyBit(entry.flags, include) and not anyBit(entry.flags, exclude)
end

-- The text's characters, so a cursor position counts UTF-8 characters, not bytes.
local function characters(text)
  local list = {}
  for c in (string.gmatch or string.gfind)(text, "[%z\1-\127\194-\244][\128-\191]*") do table.insert(list, c) end
  return list
end

local function isNumber(v) return tonumber(v) ~= nil end

-- Matching, order and cut as ClassicAPI's `autocomplete/Names.cpp` (3.80.2's): a cursorPosition
-- below 0 or past the end is the end of the text, 0 the caret before the first character; with
-- autoCompleteWhenEditingFromCenter the text before the cursor starts the name and the text after
-- it follows somewhere later. Results go by recency (with autoCompleteResortNamesOnRecency), then
-- priority, highest first, then name; a name equal to the text moves to the front; numResults 0
-- gives none, a negative number every match.
function C_AutoComplete.GetAutoCompleteResults(name, numResults, cursorPosition, allowFullMatch, includeFlags, excludeFlags)
  if type(name) ~= "string" and type(name) ~= "number" or not isNumber(numResults) or not isNumber(cursorPosition)
    or not isNumber(includeFlags) or not isNumber(excludeFlags) then
    error("Usage: C_AutoComplete.GetAutoCompleteResults(name, numResults, cursorPosition, allowFullMatch, includeFlags, excludeFlags)", 0)
  end
  name = tostring(name)
  local chars = characters(name)
  local length = table.getn(chars)
  local cursor = tonumber(cursorPosition)
  if cursor >= 0 and cursor <= length then cursor = math.floor(cursor) else cursor = length end
  local whole = string.lower(name)
  local head, tail = {}, {}
  for i, c in ipairs(chars) do table.insert(i <= cursor and head or tail, c) end
  local before, after = string.lower(table.concat(head)), string.lower(table.concat(tail))
  local center = setting("autoCompleteWhenEditingFromCenter") and cursor < length
  local _, order = known()
  local matches = {}
  local include, exclude, filter = mask(includeFlags), mask(excludeFlags), setting("autoCompleteUseContext")
  for _, entry in ipairs(order) do
    local lower = string.lower(entry.name)
    local ok
    if not center then
      ok = string.sub(lower, 1, string.len(whole)) == whole
    else
      ok = string.sub(lower, 1, string.len(before)) == before and table.getn(characters(entry.name)) >= length
        and string.find(lower, after, string.len(before) + 1, true) ~= nil
    end
    if ok and not allowFullMatch and lower == whole then ok = false end
    if ok and (not filter or passes(entry, include, exclude)) then table.insert(matches, entry) end
  end
  local rank = {}
  if setting("autoCompleteResortNamesOnRecency") then
    local n = table.getn(whispered)
    for i, who in ipairs(whispered) do rank[string.lower(who)] = n - i + 1 end
  end
  table.sort(matches, function(a, b)
    local ra, rb = rank[string.lower(a.name)] or 0, rank[string.lower(b.name)] or 0
    if ra ~= rb then return ra > rb end
    local pa, pb = priority(a.flags), priority(b.flags)
    if pa ~= pb then return pa > pb end
    return string.lower(a.name) < string.lower(b.name)
  end)
  local exact, rest = {}, {}
  for _, entry in ipairs(matches) do
    table.insert(string.lower(entry.name) == whole and exact or rest, entry)
  end
  for _, entry in ipairs(rest) do table.insert(exact, entry) end
  local limit = tonumber(numResults)
  limit = limit >= 0 and math.floor(limit) or nil
  local results = {}
  for i, entry in ipairs(exact) do
    if limit and i > limit then break end
    results[i] = { name = entry.name, priority = priority(entry.flags), bnetID = 0 }
  end
  return results
end

-- The masks apply whatever autoCompleteUseContext says (3.80.2's).
function C_AutoComplete.IsRecognizedName(name, includeFlags, excludeFlags)
  if type(name) ~= "string" and type(name) ~= "number" or not isNumber(includeFlags) or not isNumber(excludeFlags) then
    error("Usage: C_AutoComplete.IsRecognizedName(name, includeFlags, excludeFlags)", 0)
  end
  local entries = known()
  local entry = entries[string.lower(tostring(name))]
  return entry ~= nil and passes(entry, mask(includeFlags), mask(excludeFlags))
end
