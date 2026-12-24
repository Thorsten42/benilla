-- ClassicAPI's `C_Timer` (`time/Timer.cpp`, the 3.80.2 client's queue). The queue rides the world
-- tick (`0x66fd50`), which the world frame's render calls in the draw pass
-- (`CGWorldFrame::OnRender` `0x482ea0`): the host runs the pass this chunk returns there, after
-- every OnUpdate of the frame's walk, and none under the loading screen.
--
-- Deadlines are whole milliseconds on GetTime's clock: now + seconds * 1000, truncated. A 0 ms
-- timer waits until the clock has moved past the moment it was made, then fires; a 0 ms ticker
-- then fires every pass. Each pass fires the every-frame timers first, then the others by
-- deadline; timers made while it fires wait for a later pass. The callback is a Lua function or a
-- `C_FunctionContainers` container (a function gets a new one), and NewTimer / NewTicker return
-- that container: the same object every fire passes, whose Cancel stops the timer. A ticker that
-- used up its count is dropped without being cancelled. After's callback gets no arguments. A
-- callback runs under the script error handler, timed for the addon that made the timer
-- (`pfui_host::runner`).
-- A negative duration or one over 4294967.295 s makes no timer and raises.
-- `GetTimeCached()` is GetTime's clock as this pass sampled it, so it holds for a frame; before
-- the first pass (on the glue screens too) it reads the clock live.
-- Follows ClassicAPI's `time/Timer.cpp` and `time/Cached.cpp`.
local runner, containers = ...
local MAX_SECONDS = 4294967.295

-- Update passes run so far, and whether one is running: what RunNextFrame counts from.
local passes, updating = 0, false

local function clock() return math.floor(GetTime() * 1000 + 0.5) end

local function firstDue(t)
  if t.nextFrame then return 0 end
  if t.zero then return t.armed and 0 or t.deadline + 1 end
  return t.deadline
end

local function argError(slot, text) error("bad argument #" .. slot .. " to '?' (" .. text .. ")", 0) end

-- A queue on a clock of whole milliseconds: C_Timer's on GetTime's, a ModelScene's on its own
-- (`Time::Timer::Script`'s owner). `fire(now)` runs what is due; `schedule` reads its arguments
-- from stack slot `first` on, as the DLL's readers number them.
local function newQueue(now)
  local timers, nextId = {}, 1
  local q = {}
  function q.fire(at)
    if table.getn(timers) == 0 then return end
    local due = {}
    for _, t in ipairs(timers) do
      if not t.done and at >= firstDue(t) and passes >= (t.pass or 0) then table.insert(due, t) end
    end
    table.sort(due, function(a, b)
      local az, bz = a.zero or a.nextFrame, b.zero or b.nextFrame
      if az ~= bz then return az and true or false end
      if not az and a.deadline ~= b.deadline then return a.deadline < b.deadline end
      return a.id < b.id
    end)
    for _, t in ipairs(due) do
      if not t.done then
        if t.zero then t.armed = true end
        local func = containers.func(t.c)
        if func then
          if t.ticker then runner.call(t.owner, func, t.c) else runner.call(t.owner, func) end
        end
        if not t.ticker or containers.cancelled(t.c) or (t.counted and t.remaining == 0) then
          t.done = true
        else
          if t.counted then t.remaining = t.remaining - 1 end
          t.deadline = at + t.period
        end
      end
    end
    local keep = {}
    for _, t in ipairs(timers) do
      if not t.done and not containers.cancelled(t.c) then table.insert(keep, t) end
    end
    timers = keep
  end
  function q.schedule(kind, seconds, callback, iterations, usage, api, first)
    first = first or 1
    local s = tonumber(seconds)
    if not s or s ~= s or s == math.huge or s == -math.huge then
      argError(first, "must be a finite number - " .. usage)
    end
    if not containers.isCallback(callback) then argError(first + 1, usage) end
    local counted, count = kind == "NewTimer", 1
    if kind == "NewTicker" and iterations ~= nil then
      local n = tonumber(iterations)
      if not n or n < 0 or n > 4294967295 then
        argError(first + 2, "outside of expected range 0 to 4294967295 - " .. usage)
      end
      count, counted = math.floor(n), true
    end
    if s < 0 or s > MAX_SECONDS then
      error(kind .. "(): " .. api .. (s < 0 and " requires a non-negative duration" or " duration is too large"), 0)
    end
    local c = containers.of(callback)
    local ms = math.floor(s * 1000)
    local at = now()
    -- The count after the first fire: 0 iterations wraps to practically forever, as 3.80.2's.
    local remaining = count - 1
    if remaining < 0 then remaining = 4294967295 end
    local t = { id = nextId, c = c, deadline = at + ms, period = ms, zero = ms == 0,
      ticker = kind ~= "After", counted = counted, remaining = remaining, owner = runner.owner() }
    nextId = nextId + 1
    table.insert(timers, t)
    if kind ~= "After" then return c end
  end
  -- Not ClassicAPI's: the frame after this one (RunNextFrame).
  function q.nextFrame(callback)
    table.insert(timers, { id = nextId, c = containers.of(callback), nextFrame = true, deadline = 0,
      pass = passes + (updating and 1 or 2), owner = runner.owner() })
    nextId = nextId + 1
  end
  return q
end

local global = newQueue(clock)

-- The clock at the last world tick, for GetTimeCached.
local frameTime

local function update()
  passes = passes + 1
  frameTime = GetTime()
  updating = true
  global.fire(clock())
  updating = false
end

local function schedule(kind, seconds, callback, iterations, usage, api)
  return global.schedule(kind, seconds, callback, iterations, usage, api)
end

function GetTimeCached() return frameTime or GetTime() end

C_Timer = {}
function C_Timer.After(seconds, callback)
  schedule("After", seconds, callback, nil, "Usage: C_Timer.After(seconds, callback)", "C_Timer.After")
end
function C_Timer.NewTimer(seconds, callback)
  return schedule("NewTimer", seconds, callback, nil, "Usage: local cbObject = C_Timer.NewTimer(seconds, callback)",
    "C_Timer.NewTicker")
end
function C_Timer.NewTicker(seconds, callback, iterations)
  return schedule("NewTicker", seconds, callback, iterations,
    "Usage: local cbObject = C_Timer.NewTicker(seconds, callback [, iterations])", "C_Timer.NewTicker")
end
-- Not ClassicAPI's: the frame after this one. An event handler or an OnUpdate runs before its own
-- frame's pass, so that pass is skipped; a callback already inside a pass waits for the next.
function RunNextFrame(callback) global.nextFrame(callback) end
return update, newQueue
