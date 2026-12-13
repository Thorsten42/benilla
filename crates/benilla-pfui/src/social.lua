-- C_FriendList's friend, note and /who calls, and the player name lookups.
-- Follows ClassicAPI's `friendlist/{GetFriendInfo,SetNotes,Notes,Who,WhoInfo,AddOrRemove,IsFriend,IsIgnored}.cpp` and
-- `player/{Info,NameCache}.cpp`.
local bridge = ...
local error, type, tonumber, tostring = error, type, tonumber, tostring
RegisterForSave('BenillaPfuiDB')
local function database()
  BenillaPfuiDB = BenillaPfuiDB or {}
  return BenillaPfuiDB
end
-- lua_isnumber, then the C cast's truncation toward zero.
local function int(value)
  local n = tonumber(value)
  if not n then return nil end
  return n < 0 and -math.floor(-n) or math.floor(n)
end
local function isString(value) return type(value) == 'string' or type(value) == 'number' end

-- Friend notes, kept per character and keyed by the friend's GUID.
-- Deviation: the DLL writes them to `ClassicAPI_FriendNotes.txt` in the character's WTF folder;
-- here they are kept in the saved variables, which the host writes.
local MAX_NOTE_LEN = 128
local function notes()
  local db = database()
  db.friendNotes = db.friendNotes or {}
  local realm, player = GetRealmName(), UnitName('player')
  if not realm or not player then return end
  local key = realm .. ':' .. player
  db.friendNotes[key] = db.friendNotes[key] or {}
  return db.friendNotes[key]
end
-- A note is one line: tabs and line ends become spaces, trailing spaces go, 128 bytes at most.
local function sanitizedNote(text)
  text = string.gsub(text, '[\r\n\t]', ' ')
  text = string.gsub(text, ' +$', '')
  if string.len(text) > MAX_NOTE_LEN then text = string.sub(text, 1, MAX_NOTE_LEN) end
  return text
end

local function classToken(localized)
  for token, name in pairs(LOCALIZED_CLASS_NAMES_MALE or {}) do
    if name == localized then return token end
  end
end
local function optional(text) return text ~= '' and text or nil end
local function friend(index)
  if index < 1 or index > GetNumFriends() then return end
  local name, level, class, area, online, status = GetFriendInfo(index)
  if not name then return end
  local connected = online ~= nil and online ~= 0
  local guid = bridge.guid(name)
  local saved = guid and notes()
  return { name = name, level = level or 0, className = optional(class),
    classFilename = classToken(class), area = optional(area), connected = connected,
    afk = connected and status == (CHAT_FLAG_AFK or '<AFK>'),
    dnd = connected and status == (CHAT_FLAG_DND or '<DND>'),
    guid = guid, notes = saved and saved[guid] and saved[guid].note,
    mobile = false, referAFriend = false, rafLinkType = 0 }
end
-- The friend whose name matches without case, or nil for an empty or non-string name.
local function friendIndex(name)
  if not isString(name) then return end
  name = string.lower(tostring(name))
  if name == '' then return end
  for index = 1, GetNumFriends() do
    local found = GetFriendInfo(index)
    if found and string.lower(found) == name then return index end
  end
end
C_FriendList = {}
function C_FriendList.GetNumFriends() return GetNumFriends() end
function C_FriendList.GetNumOnlineFriends()
  local count = 0
  for index = 1, GetNumFriends() do
    local _, _, _, _, online = GetFriendInfo(index)
    if online and online ~= 0 then count = count + 1 end
  end
  return count
end
function C_FriendList.GetFriendInfoByIndex(index)
  index = int(index)
  if index then return friend(index) end
end
function C_FriendList.GetFriendInfo(name)
  local index = friendIndex(name)
  if index then return friend(index) end
end
-- An empty, nil or non-string note clears it; FRIENDLIST_UPDATE fires only on a change.
local function applyNote(index, text)
  local info, saved = friend(index), notes()
  if not info or not info.guid or not saved then return end
  text = isString(text) and sanitizedNote(tostring(text)) or ''
  if text == '' then
    if not saved[info.guid] then return end
    saved[info.guid] = nil
  else
    saved[info.guid] = { name = info.name, note = text }
  end
  bridge.updated()
end
function C_FriendList.SetFriendNotesByIndex(index, text)
  index = int(index)
  if index and index >= 1 and index <= GetNumFriends() then applyNote(index, text) end
end
function C_FriendList.SetFriendNotes(name, text)
  local index = friendIndex(name)
  if index then applyNote(index, text) end
end
-- AddOrRemoveFriend(name[, notes]): remove the friend whose name matches without case, else add
-- `name`, its note kept until the friend list names the new slot. No usage error.
-- Follows ClassicAPI's `friendlist/AddOrRemove.cpp`.
-- Deviation: the note lands at the first FRIENDLIST_UPDATE whose list names the friend with a
-- GUID, from the layer's own handler, which runs ahead of every addon's; the DLL writes it as the
-- engine names the slot, just before that update.
local pendingNotes = {}
function AddOrRemoveFriend(name, note)
  if not isString(name) then return end
  name = tostring(name)
  local index = friendIndex(name)
  if index then
    RemoveFriend((GetFriendInfo(index)))
    return
  end
  if isString(note) and tostring(note) ~= '' then
    pendingNotes[string.lower(name)] = tostring(note)
  end
  AddFriend(name)
end
local noteFrame = CreateFrame('Frame')
noteFrame:RegisterEvent('FRIENDLIST_UPDATE')
noteFrame:SetScript('OnEvent', function()
  if not next(pendingNotes) then return end
  for key, note in pairs(pendingNotes) do
    local index, guid = friendIndex(key), bridge.guid(key)
    local saved = guid and notes()
    if index and saved then
      local text = sanitizedNote(note)
      if text ~= '' then saved[guid] = { name = (GetFriendInfo(index)), note = text } end
      pendingNotes[key] = nil
    end
  end
end)

-- C_FriendList.IsFriend(guid or name): a GUID string, else a character name, on the friend list.
-- Follows ClassicAPI's `friendlist/IsFriend.cpp`.
local function isFriendGuid(guid)
  if not guid then return false end
  for index = 1, GetNumFriends() do
    local found = GetFriendInfo(index)
    if found and bridge.guid(found) == guid then return true end
  end
  return false
end
function C_FriendList.IsFriend(arg)
  if not isString(arg) or tostring(arg) == '' then return false end
  arg = tostring(arg)
  return isFriendGuid(bridge.parseGuid(arg) or bridge.guid(arg))
end

-- C_FriendList.IsIgnored(guid or name) / IsIgnoredByGuid(guid): the ignore list's GUIDs, holes
-- skipped; a name matches an ignored player's cached name without case.
-- Follows ClassicAPI's `friendlist/IsIgnored.cpp`.
local function ignored(guid, name)
  if name then name = string.lower(name) end
  for _, row in ipairs(bridge.ignores()) do
    if guid and row[1] == guid then return true end
    if name and row[2] and string.lower(row[2]) == name then return true end
  end
  return false
end
function C_FriendList.IsIgnored(arg)
  if not isString(arg) or tostring(arg) == '' then return false end
  arg = tostring(arg)
  local guid = bridge.parseGuid(arg)
  if guid then return ignored(guid, (UnitNameFromGUID(guid))) end
  return ignored(nil, arg)
end
function C_FriendList.IsIgnoredByGuid(arg)
  local guid = type(arg) == 'string' and bridge.parseGuid(arg)
  if not guid then return false end
  return ignored(guid, nil)
end

function C_FriendList.GetNumWhoResults() return GetNumWhoResults() end
function C_FriendList.GetWhoInfo(index)
  index = int(index)
  if not index or index < 1 or index > GetNumWhoResults() then return end
  local name, guild, level, race, class, area = GetWhoInfo(index)
  if not name then return end
  return { fullName = name, fullGuildName = guild or '', level = level,
    raceStr = optional(race), classStr = optional(class), filename = classToken(class),
    area = optional(area) }
end

-- One query per 5 s, as the server takes them. A query stays pending until the server's
-- SMSG_WHO answer was handled (its WHO_LIST_UPDATE walk or its chat lines); one older than 10 s
-- is given up at the next send. `SetWhoToUI` is set for the layer's queries and put back once
-- every answer is in.
local lastSend, inFlight, savedFlag = nil, 0, nil
local function restoreFlag()
  if savedFlag ~= nil then SetWhoToUI(savedFlag and 1 or 0); savedFlag = nil end
end
bridge.afterWhoAnswer(function()
  if inFlight > 0 then
    inFlight = inFlight - 1
    if inFlight == 0 then restoreFlag() end
  end
end)
function C_FriendList.IsWhoQueryPending() return inFlight > 0 end
function C_FriendList.SendWhoQueryByName(name)
  if not isString(name) then error('Usage: C_FriendList.SendWhoQueryByName(name)', 0) end
  name = tostring(name)
  if name == '' then return false end
  if lastSend and GetTime() - lastSend < 5 then return false end
  if inFlight > 0 and lastSend and GetTime() - lastSend >= 10 then
    inFlight = 0
    restoreFlag()
  end
  -- No world yet: nothing to send to.
  if not UnitExists('player') then return false end
  if savedFlag == nil then savedFlag = bridge.whoToUI() end
  SetWhoToUI(1)
  SendWho('n-' .. string.sub(name, 1, 61))
  lastSend = GetTime()
  inFlight = inFlight + 1
  return true
end

-- The persistent name cache, off until `C_PlayerCache.SetEnabled(true)`, kept per realm.
-- Deviation: the DLL keeps the switch in the account's `ClassicAPI.txt` and the records in
-- `WTF\ClassicAPI\NameCache-<realm>@<realmList>.txt`, shared by every account on the server;
-- here both are in the account's saved variables.
local function cache()
  local db = database()
  db.playerCache = db.playerCache or {}
  local realm = GetRealmName()
  if not realm then return end
  db.playerCache[realm] = db.playerCache[realm] or { entries = {}, names = {} }
  return db.playerCache[realm]
end
C_PlayerCache = {}
function C_PlayerCache.IsEnabled() return database().playerCacheEnabled == true end
-- A number turns it on when it is not 0, anything else by its truth.
function C_PlayerCache.SetEnabled(value)
  local n = tonumber(value)
  if n then database().playerCacheEnabled = n ~= 0
  else database().playerCacheEnabled = value ~= nil and value ~= false end
end
-- A race by its token (`NightElf`, any case) or its name.
local function raceInfo(token)
  if not C_CreatureInfo or type(token) ~= 'string' then return end
  for id = 1, 255 do
    local info = C_CreatureInfo.GetRaceInfo(id)
    if info and (string.lower(info.clientFileString) == string.lower(token)
        or info.raceName == token) then
      return info
    end
  end
end
-- A stored name or realm drops tabs and line ends and is cut below 48 bytes, never inside a
-- UTF-8 character.
local function sanitized(name)
  name = string.gsub(name, '[\t\r\n]', '')
  if string.len(name) >= 48 then
    local cut = 47
    while cut > 0 do
      local byte = string.byte(name, cut + 1)
      if byte < 128 or byte >= 192 then break end
      cut = cut - 1
    end
    name = string.sub(name, 1, cut)
  end
  return name
end
-- `0x` and 8 or 16 hex digits, written back as `UnitGUID` writes it; nil for anything else and
-- for 0.
local function canonical(guid)
  if type(guid) ~= 'string' then return end
  local _, _, digits = string.find(guid, '^0[xX](%x+)$')
  if not digits or (string.len(digits) ~= 8 and string.len(digits) ~= 16)
      or string.find(digits, '^0+$') then
    return
  end
  return '0x' .. string.rep('0', 16 - string.len(digits)) .. string.upper(digits)
end
local function fullName(name, realm)
  if realm and realm ~= '' then return name .. '-' .. realm end
  return name
end
-- One record per full name: a new GUID under a known name drops the old one, a known GUID under
-- a new name moves. Class, race and sex of 0 or nil keep what is stored.
local function upsert(guid, name, realm, class, race, sex)
  local saved = cache()
  if not saved then return end
  local full = fullName(name, realm)
  local previous = saved.names[full]
  if previous and previous ~= guid then saved.entries[previous] = nil end
  local record = saved.entries[guid] or {}
  if record.name and fullName(record.name, record.realm) ~= full then
    saved.names[fullName(record.name, record.realm)] = nil
  end
  record.name, record.realm = name, realm ~= '' and realm or nil
  if class then record.class = class end
  if race then record.race = race end
  if sex and sex ~= 0 then record.sex = sex end
  saved.entries[guid], saved.names[full] = record, guid
end
-- ChrClasses.dbc's tokens; any other is no class.
local CLASSES = { WARRIOR = true, PALADIN = true, HUNTER = true, ROGUE = true, PRIEST = true,
  SHAMAN = true, MAGE = true, WARLOCK = true, DRUID = true }
local function classOf(token)
  if type(token) ~= 'string' then return end
  token = string.upper(token)
  if CLASSES[token] then return token end
end
-- `RememberPlayer(guid, name, classToken [, raceToken [, sex]])`: false when the cache is off or
-- the GUID or name is not valid; `name` is "Name" or "Name-Realm".
function C_PlayerCache.RememberPlayer(guid, name, class, race, sex)
  if not C_PlayerCache.IsEnabled() then return false end
  if not isString(guid) or not isString(name) or not isString(class) then
    error('Usage: C_PlayerCache.RememberPlayer(guid, name, classToken [, raceToken [, sex]])', 0)
  end
  local key = canonical(tostring(guid))
  if not key then return false end
  name = tostring(name)
  local _, _, bare, realm = string.find(name, '^([^-]*)%-?(.*)$')
  if bare == '' then return false end
  local info = isString(race) and raceInfo(tostring(race))
  local n = tonumber(sex)
  upsert(key, sanitized(bare), sanitized(realm), classOf(tostring(class)),
    info and info.clientFileString, n and n >= 0 and n <= 1 and math.floor(n) or 0)
  return true
end
-- Every name-query reply of this session: the engine's name cache. With the persistent cache on,
-- each reply is kept there too.
local seen = {}
function bridge.nameReply(guid, name, class, raceID, sex)
  local race = C_CreatureInfo and C_CreatureInfo.GetRaceInfo(raceID)
  local key = canonical(guid)
  if not key or type(name) ~= 'string' or name == '' then return false end
  class = classOf(class)
  local known = seen[key] or {}
  known.name = name
  if class then known.class = class end
  if race then known.race = race.clientFileString end
  if sex then known.sex = sex end
  seen[key] = known
  -- The engine's record holds what the server sent, a male's 0 too.
  if not C_PlayerCache.IsEnabled() then return false end
  upsert(key, sanitized(name), '', class, race and race.clientFileString, sex)
  local saved = cache()
  if saved and saved.entries[key] and sex == 0 then saved.entries[key].sex = 0 end
  return true
end
-- The engine's record first, then the persistent one.
local function record(key)
  if seen[key] then return seen[key] end
  if C_PlayerCache.IsEnabled() then
    local saved = cache()
    return saved and saved.entries[key]
  end
end
-- A visible unit answers first, then the friends list, then the name caches.
-- Deviation: a player the client does not know is not asked for (the DLL sends a name query on a
-- miss, so a later call finds it).
function UnitNameFromGUID(guid)
  if not isString(guid) then error('Usage: UnitNameFromGUID("0x...")', 0) end
  local key = canonical(tostring(guid))
  if not key then return end
  local name = UnitExists(key) and UnitName(key)
  if name and name ~= UNKNOWNOBJECT and name ~= 'Unknown Being' then return name, '' end
  for index = 1, GetNumFriends() do
    local friendName = GetFriendInfo(index)
    if friendName and bridge.guid(friendName) == key then return friendName, '' end
  end
  local known = record(key)
  if known then return known.name, known.realm or '' end
end
-- Class, race, sex (2 male, 3 female), name and realm from the name caches; a part no record
-- holds is "".
local function playerInfo(key)
  local known = record(key)
  if not known then
    if UnitExists(key) and UnitIsPlayer(key) then
      local class, token = UnitClass(key)
      local race, raceToken = UnitRace(key)
      return class or '', token or '', race or '', raceToken or '', UnitSex(key), UnitName(key), ''
    end
    return
  end
  local race = known.race and raceInfo(known.race)
  return (LOCALIZED_CLASS_NAMES_MALE or {})[known.class or ''] or '', known.class or '',
    race and race.raceName or '', known.race or '', (known.sex or 0) + 2, known.name,
    known.realm or ''
end
function GetPlayerInfoByGUID(guid)
  if not isString(guid) then error('Usage: GetPlayerInfoByGUID("0x...")', 0) end
  local key = canonical(tostring(guid))
  if key then return playerInfo(key) end
end
-- By name: the friends list, the session's names (without case), then the persistent cache (the
-- name as stored); the GUID comes eighth.
function C_PlayerCache.GetPlayerInfoByName(name)
  if not isString(name) then return end
  name = tostring(name)
  if name == '' then return end
  local lower, key = string.lower(name), nil
  if not string.find(name, '-', 1, true) then key = bridge.guid(name) end
  if not key then
    for guid, known in pairs(seen) do
      if string.lower(known.name) == lower then key = guid; break end
    end
  end
  if not key and C_PlayerCache.IsEnabled() then
    local saved = cache()
    key = saved and saved.names[name]
  end
  if not key then return end
  local a, b, c, d, e, f, g = playerInfo(key)
  if a then return a, b, c, d, e, f, g, key end
end
