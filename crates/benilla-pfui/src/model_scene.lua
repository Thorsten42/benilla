-- ClassicAPI's ModelScene frame type, its actors and C_ModelInfo: a frame showing many models in
-- one 3D scene, with its own camera, light, fog, clock and timers. The scene's state lives here;
-- each frame the scene's step (the update walk, after its OnUpdate) moves its clock, fires its
-- timers, updates its actors and publishes what its paint draws to the host, which the renderer
-- draws (`pfui_host::model_scene`). Scene coordinates: x forward, y left, z up, in yards.
-- Follows ClassicAPI's `model/Scene.cpp`, `model/SceneActor.cpp`, `model/ModelInfo.cpp` and
-- `mount/Journal.cpp`.
local tables, host, newQueue, DATA = ...
local SO = tables.scriptObject
local S, fail, number, integer, bool = SO.S, SO.fail, SO.number, SO.integer, SO.bool
local type, tonumber, tostring, pairs, ipairs, error = type, tonumber, tostring, pairs, ipairs, error
local getn, tinsert, tremove, tsort = table.getn, table.insert, table.remove, table.sort
local floor, sqrt, abs, sin, cos, acos, tan, mod = math.floor, math.sqrt, math.abs, math.sin, math.cos,
  math.acos, math.tan, math.mod
local strlower, strsub, strlen = string.lower, string.sub, string.len
local huge = math.huge

local function truncate(n) if n >= 0 then return floor(n) end return -floor(-n) end
local function isNumber(v) return tonumber(v) ~= nil end
local function isString(v) return type(v) == 'string' or type(v) == 'number' end
local function frameName(frame) return frame:GetName() or '<unnamed>' end
-- `RaiseClientMethodError`: "<object>:<Method>(): <message>".
local function methodError(name, method, message)
  error(name .. ':' .. method .. '(): ' .. message, 0)
end
-- `NumberArgs`: `count` numbers from stack slot `first` (self is slot 1), else the usage error.
local function numbers(method, usage, first, ...)
  local n = select('#', ...)
  for i = 1, n do
    if not isNumber((select(i, ...))) then fail(first + i - 1, method, usage) end
  end
end

---------------------------------------------------------------------------------------------------
-- The scene's state
---------------------------------------------------------------------------------------------------

-- Retail's camera, light and fog defaults (Scene.cpp's InitLight, InitFog).
local DEFAULT_FOV, DEFAULT_NEAR, DEFAULT_FAR = 0.9424778, 0.2, 100
local NO_FOG_NEAR, NO_FOG_FAR = 1.0e7, 1.0e8
local AXIS_EPSILON = 2.3841858e-7

local scenes = setmetatable({}, { __mode = 'k' })
local byId = {}

-- Deviation: the scene's clock starts at the scene's first method call, not when the frame is
-- made; a scene no script has touched draws nothing in either client.
local function scene(frame)
  local st = scenes[frame]
  if st then return st end
  st = {
    frame = frame, actors = {},
    position = { 0, 0, 0 }, forward = { 1, 0, 0 }, right = { 0, 1, 0 }, up = { 0, 0, 1 },
    fov = DEFAULT_FOV, near = DEFAULT_NEAR, far = DEFAULT_FAR, drawLayer = 'ARTWORK',
    lightType = 0, lightVisible = true, lightDirection = { 0, 1, 0 }, lightPosition = { 0, 0, 0 },
    ambient = { 178 / 255, 178 / 255, 178 / 255 }, diffuse = { 204 / 255, 204 / 255, 163 / 255 },
    fogColor = { 255, 255, 255 }, fogNear = NO_FOG_NEAR, fogFar = NO_FOG_FAR,
    overlapped = false, insets = { 0, 0, 0, 0 }, translation = { 0, 0 },
    groundTerrain = -1, playWorldModelSounds = false, timeOfDay = -1, clockMs = 0,
    props = {},
  }
  st.timers = newQueue(function() return st.clockMs end)
  st.id = host.watch(frame, true)
  byId[st.id] = frame
  scenes[frame] = st
  return st
end

-- 3.80.2's world scale F (Scene.cpp's WorldScale): the frame's scale times its effective scale,
-- times the DDC height 1/sqrt(a^2 + 1) of the screen's aspect and 5/3, at least 0.01. The clip
-- planes and the fog distances in scene units are what was set over F.
local function worldScale(frame)
  local w, h = GetScreenWidth(), GetScreenHeight()
  local a = (h and h > 0) and w / h or 4 / 3
  local f = frame:GetScale() * frame:GetEffectiveScale() / sqrt(a * a + 1) * (5 / 3)
  if f > 0.01 then return f end
  return 0.01
end

-- 3.80.2's colour reader byte: clamped to [0, 1], NaN to 0, then trunc(c * 255 + 0.5).
local function colorByte(c)
  c = tonumber(c) or 0
  if not (c > 0) then c = 0 elseif c > 1 then c = 1 end
  return floor(c * 255 + 0.5)
end

---------------------------------------------------------------------------------------------------
-- Actors
---------------------------------------------------------------------------------------------------

local Actor = SO.class('ModelSceneActor', SO.Base, { 'onload', 'onupdate', 'onmodelcleared',
  'onmodelloading', 'onmodelloaded', 'onanimfinished', 'onspellvisualimpact', 'onmovefinished' })
local A = Actor.own
local actorSerial = 0
local ANIMATION_END = 1866
local FADE_MS, FADE_RATE = 2000, 0.0005

local function isActor(v) return SO.isOurs(v) and SO.isA(v, Actor) end
local function sceneOf(actor) return S[actor].parent end

local function newActor(frame, name)
  actorSerial = actorSerial + 1
  return SO.newObject(Actor, frame, name, {
    id = actorSerial, position = { 0, 0, 0 }, yaw = 0, pitch = 0, roll = 0, scale = 1, alpha = 1,
    desaturation = 0, shown = true, useCenter = { false, false, false }, origin = { 0, 0, 0 },
    animation = 0, variation = -1, animSpeed = 1, animOffset = 0, blend = 1, paused = false,
    globalPaused = false, playMs = 0, preferCollision = false, spellVisualKit = 0,
    sheathed = false, autoDress = true, hideWeapons = false, displayScale = 1, gameObjectAnim = -1,
    gameObjectAnimStart = 0, creatureID = 0, attacking = false, moving = false,
    playAnimationSounds = false, shadowShown = false, highlightBits = 0, nameText = '',
    nameColor = { 255, 255, 255 }, selectionShown = false, selection = { 0, 0, 0, 0 },
    reticleShown = false, reticleRadius = 0, reticleValid = true, useTransmogSkin = false,
    useTransmogChoices = false, obeyHideInTransmogFlag = false, worn = {}, looks = {},
    pendingTryOns = {}, sheatheCategory = {}, rangedDrawn = false, movesFinished = 0,
    facings = { display = 0, body = 0, turning = false, stamp = 0, shuffle = 0 },
    kitAnimation = -1, kitAnimationLoops = false, kitLoopAnimation = -1, playSpeed = 1,
    queuedSwing = -1, spellVisualKitOneShot = false, kitEffects = {}, pendingKits = {}, auras = {},
    casts = {}, castsMade = {}, impacts = {}, releaseEvent = false, castAnimationEnded = false,
    areaRunning = false,
  })
end

local function frameAlpha(frame)
  if frame.GetEffectiveAlpha then return frame:GetEffectiveAlpha() end
  return frame:GetAlpha()
end

-- The alpha the actor's model shows (`Actor::ApplyAlpha`): its alpha times the frame's, through
-- the world's fade pass while it fades out: x = (1 - age / 2000) times that, held to 0..1, shown as
-- (3 - 2x) x^2.
local function shownAlpha(actor)
  local a = S[actor]
  -- A kit's alpha procedure is a plain store on the model, until the actor's alpha is applied again.
  if a.kitAlpha and not a.fadingOut then return a.kitAlpha end
  local alpha = a.alpha * frameAlpha(sceneOf(actor))
  if a.fadingOut then
    local x = (1 - (scene(sceneOf(actor)).clockMs - a.fadeStart) * FADE_RATE) * alpha
    if x <= 0 then x = 0 elseif x > 1 then x = 1 end
    alpha = (3 - (x + x)) * x * x
  end
  return alpha
end

-- The file sequence the actor's animation plays: the first sequence of its ID, or the variation's.
-- Deviation: retail and 1.12 pick a random variation by frequency when none is named, and fall
-- back along AnimationData's chain when the model lacks the animation; this plays the first
-- variation, and Stand (0) or the file's first sequence for a missing animation.
local function resolveSequence(facts, animation, variation)
  local sequences = facts.sequences
  local first, nth, n = nil, nil, 0
  for i = 1, getn(sequences) do
    if sequences[i].id == animation then
      if not first then first = i end
      if variation >= 0 and n == variation then nth = i end
      n = n + 1
    end
  end
  local index = nth or first
  if not index and animation ~= 0 then return resolveSequence(facts, 0, -1) end
  if not index and getn(sequences) > 0 then index = 1 end
  return index
end

-- The spell effects an actor shows (model/VisualKit.cpp, SceneAura.cpp and the unit's reactions),
-- filled in below.
local Fx = { step = 0 }

-- `Actor::PlayAnimation`: the animation starts again at its offset. An actor whose own animation
-- is a death drops a kit's animation that is none; the newest aura's kit animation is pinned on
-- an actor that neither moves nor swims, and an aura's animation speed holds the play at speed 0;
-- a spell kit's animation plays in place of the actor's own.
local function playAnimation(actor)
  local a = S[actor]
  if not a.model then return end
  if a.kitAnimation >= 0 and Fx.isDeath(a.animation) and not Fx.isDeath(a.kitAnimation) then
    a.kitAnimation, a.kitAnimationLoops, a.kitLoopAnimation = -1, false, -1
  end
  a.animFinished = false
  local pinned, frozen = 0, false
  if not Fx.isDeath(Fx.current(a)) then pinned, frozen = Fx.effect(actor, Fx.pinMoving(a)) end
  local hold = frozen and 0 or 1
  if pinned > 0 then
    a.playing, a.playingVariation, a.playMs, a.playSpeed = pinned, -1, 0, 1
  elseif a.kitAnimation >= 0 then
    a.playing, a.playingVariation, a.playMs, a.playSpeed = a.kitAnimation, -1, 0, hold
  else
    a.playing, a.playingVariation = a.animation, a.variation
    a.playMs, a.playSpeed = a.animOffset * 1000, a.animSpeed * hold
  end
  a.eventMs = a.playMs - 1
  a.playedStep = Fx.step
  a.sequence = a.facts and resolveSequence(a.facts, a.playing, a.playingVariation) or nil
end

local playGameObject, gameObjectFollowOn, repick, activeBox

-- The model's load: its file read (and a display's dress) before OnModelLoaded; the centre
-- useCenterForOrigin stands at is read once per load. Deviation: a display's or a unit copy's
-- OnModelLoaded runs once its file has loaded, not once its dress composite is done.
local function finishLoad(actor)
  local a = S[actor]
  if not a.model or a.loaded then return false end
  local facts = host.facts(a.model.facts)
  if not facts then return false end
  a.facts = facts
  a.loaded = true
  a.sequence = resolveSequence(facts, a.playing or a.animation, a.playingVariation or a.variation)
  Fx.onLoaded(actor)
  repick(actor)
  playGameObject(actor)
  Fx.sizeArea(actor)
  local box = activeBox(a)
  for i = 1, 3 do
    local centre = box and (box[i] + box[i + 3]) * 0.5 or 0
    a.origin[i] = abs(centre) < 3.4e38 and centre or 0
  end
  SO.run(actor, 'onmodelloaded', 0)
  return true
end

-- `Actor::Release`: the model goes; the pause was the model's.
local unseatAround

local function release(actor)
  local a = S[actor]
  if not a.model then return end
  Fx.onRelease(actor)
  unseatAround(actor)
  a.model, a.loaded, a.facts, a.sequence = nil, false, nil, nil
  a.paused, a.globalPaused = false, false
  a.displayScale, a.gameObjectAnim = 1, -1
  a.body, a.dressed, a.worn, a.looks, a.pendingTryOns, a.unitGuid = nil, false, {}, {}, {}, nil
  a.twist = nil
end

-- `Actor::SetModel`: OnModelLoaded inside the call for a model already loaded, then
-- OnModelLoading.
local function setModel(actor, model, displayScale, prepare)
  release(actor)
  S[actor].model = model
  S[actor].displayScale = displayScale or 1
  if prepare then prepare(S[actor]) end
  playAnimation(actor)
  finishLoad(actor)
  SO.run(actor, 'onmodelloading', 0)
end

local function clearModel(actor)
  release(actor)
  S[actor].auras = {}
  SO.run(actor, 'onmodelcleared', 0)
end

local function isWmo(path)
  return strlen(path) >= 4 and strlower(strsub(path, -4)) == '.wmo'
end

-- A creature display, dressed by its extra record; a display without a model leaves the old one.
local function showDisplay(actor, display)
  local path, scale = host.display(display)
  if not path then return false end
  setModel(actor, { kind = 'display', display = display, facts = path, path = path }, scale)
  return true
end

local function setShown(actor, shown)
  local a = S[actor]
  a.shown = shown
  if a.fadingOut then a.fadingOut = false end
end


---------------------------------------------------------------------------------------------------
-- The mover (SetMovementEnabled, a ClassicAPI extension)
---------------------------------------------------------------------------------------------------

-- An actor with the mover on is a body the movement manager steps (`pfui_host::scene_mover`, which
-- names what a scene without ground leaves out) and animates as the client's unit does from its
-- own mover (SceneLocomotion.cpp): the pick, the play at the mover's speed, and the picks a command,
-- a turn on the spot or a sequence's end makes. A substep's landing, fall and arrival
-- (Locomotion::OnStep) need the ground the scene lacks, so none is reported.
-- Deviation: the facing arithmetic runs in Lua's doubles where the DLL rounds to floats between
-- steps.

local Mover = {}
do
  local FLAG = { BACKWARD = 0x2, STRAFE_LEFT = 0x4, TURN_LEFT = 0x10, TURN_RIGHT = 0x20, WALK = 0x100,
    FALLING = 0x2000, FALLING_FAR = 0x4000, SWIMMING = 0x200000 }
  local PI, TWO_PI, HALF_PI, QUARTER_PI = 3.1415927, 6.2831855, 1.5707964, 0.7853982
  -- The facing epsilon, the sprint speed, and AnimationData's row count (no animation).
  local FACING_EPSILON, SPRINT_SPEED, NO_ANIMATION = 1.0e-5, 11, 208

  local function idSet(ids)
    local set = {}
    for _, id in ipairs(ids) do set[id] = true end
    return set
  end
  -- The animation classes the client tests (M2's IsMoveAnimation 0x005FEE80 and its kin).
  local MOVE_ANIMATIONS = idSet({ 4, 5, 11, 12, 13, 37, 38, 39, 42, 43, 44, 45, 135, 143, 187 })
  local EMOTE_ANIMATIONS = idSet({ 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 76, 77,
    78, 80, 81, 82, 83, 84, 113, 136, 137, 138, 178, 185, 186, 195 })
  local CAST_ANIMATIONS = idSet({ 2, 32, 33, 53, 54 })
  local RANGED_ANIMATIONS = idSet({ 107, 111, 112, 46, 105, 109, 49, 106, 110 })
  local DEATH_ANIMATIONS = idSet({ 1, 6, 131, 132 })
  local ANIM = { STAND = 0, DEATH = 1, WALK = 4, RUN = 5, DEAD = 6, SHUFFLE_LEFT = 11,
    SHUFFLE_RIGHT = 12, WALK_BACKWARDS = 13, JUMP_START = 37, JUMP = 38, JUMP_END = 39, FALL = 40,
    SWIM_IDLE = 41, SWIM = 42, SWIM_LEFT = 43, SWIM_RIGHT = 44, SWIM_BACKWARDS = 45, SPRINT = 143,
    JUMP_LAND_RUN = 187, DROWN = 131, DROWNED = 132 }

  local function band(a, b) return bit.band(a, b) end
  local function has(flags, mask) return bit.band(flags, mask) ~= 0 end
  local function clockOf(actor) return scene(sceneOf(actor)).clockMs end
  -- WrapAngleToPi (0x006084F0): into (-pi, pi].
  local function wrapPi(angle)
    local r = PI - angle
    return PI - (r - floor(r / TWO_PI) * TWO_PI)
  end
  local function copysign(x, sign)
    if sign < 0 then return -abs(x) end
    return abs(x)
  end
  local function bodyOf(a) return host.moverState(a.mover) end

  -- The first sequence of `animation` (variation 0) as GetSequenceInfo (0x00711A20) reads it: its
  -- length, its move speed times the drawn scale, its bounds; nil for one the file lacks.
  local function sequenceOf(a, animation)
    local sequences = a.facts.sequences
    for i = 1, getn(sequences) do
      if sequences[i].id == animation then return sequences[i], i end
    end
  end

  -- The chain runs for an actor with the mover and a loaded model that is not dead.
  local function active(a)
    return a.mover and a.model and a.loaded and not DEATH_ANIMATIONS[a.animation]
  end

  -- A fall the pick holds through (0x005FD8EE): falling far, or a fall whose start speed is not 0.
  local function airborne(b)
    if not has(b.flags, FLAG.FALLING) then return false end
    return has(b.flags, FLAG.FALLING_FAR) or b.fallSpeed < 0 or b.fallSpeed > 0
  end

  -- ResolveMoveAnimation (0x005FD100) for a body with a direction bit.
  local function moveAnimation(b)
    local f = b.flags
    if has(f, FLAG.SWIMMING) then
      if not has(f, 0x3C) then
        return has(f, FLAG.BACKWARD) and ANIM.SWIM_BACKWARDS or ANIM.SWIM
      end
      if has(f, 0x30) then return ANIM.SWIM_IDLE end
      return has(f, FLAG.STRAFE_LEFT) and ANIM.SWIM_LEFT or ANIM.SWIM_RIGHT
    end
    if has(f, FLAG.BACKWARD) then return ANIM.WALK_BACKWARDS end
    if SPRINT_SPEED <= b.speed then return ANIM.SPRINT end
    if b.walkSpeed + b.walkSpeed < b.speed then return ANIM.RUN end
    return ANIM.WALK
  end

  -- CanShuffle (0x005FCE30): turning or catching up, and not swimming, rooted or in an emote, a
  -- cast, a ranged animation or JumpEnd.
  local function canShuffle(a, b, lock)
    if not has(b.flags, 0x30) and a.facings.shuffle == 0 then return false end
    if has(b.flags, 0x40200800) then return false end
    local anim = a.animation
    if EMOTE_ANIMATIONS[anim] or CAST_ANIMATIONS[anim] or RANGED_ANIMATIONS[anim] then return false end
    return not lock
  end

  -- SelectBaseAnimation (0x005FD8B0), mask -1.
  local function select_(a, b, lock)
    if airborne(b) then return NO_ANIMATION end
    if has(b.flags, 0xF) then return moveAnimation(b) end
    if canShuffle(a, b, lock) then
      if not has(b.flags, FLAG.TURN_LEFT) and a.facings.shuffle <= 0 then return ANIM.SHUFFLE_RIGHT end
      return ANIM.SHUFFLE_LEFT
    end
    if lock then return NO_ANIMATION end
    return has(b.flags, FLAG.SWIMMING) and ANIM.SWIM_IDLE or ANIM.STAND
  end

  local function jumpEndLock(a) return a.animation == ANIM.JUMP_END end

  -- The variation the playing sequence is of its animation (GetAnimState's).
  local function playingVariation(a)
    local sequences, n = a.facts.sequences, 0
    local id = sequences[a.sequence].id
    for i = 1, a.sequence - 1 do
      if sequences[i].id == id then n = n + 1 end
    end
    return n
  end

  -- CGUnit_C::PlayAnimation (0x005FE2F0) of `anim`: a move animation at the mover's speed over the
  -- sequence's, from the phase of the sequence it replaces (32-bit, as the client's imul and two
  -- divs, 0x005FE606); nothing when it already plays, unless that sequence just ended.
  local function play(actor, anim, ended)
    local a = S[actor]
    if not ended and a.animation == anim then return end
    local rate, offsetMs = 1, 0
    local info = sequenceOf(a, anim)
    local speed = info and (info.speed or 0) * a.scale or 0
    if speed > 0 and MOVE_ANIMATIONS[anim] then
      rate = bodyOf(a).speed / speed
      local was = a.sequence and a.facts.sequences[a.sequence]
      if info.ms ~= 0 and was and (was.speed or 0) > 0 and was.ms ~= 0 then
        local product = mod(floor(a.playMs) * info.ms, 4294967296)
        offsetMs = mod(floor(product / was.ms), info.ms)
      end
    end
    a.animation, a.variation, a.animSpeed, a.animOffset = anim, -1, rate, offsetMs / 1000
    a.gameObjectAnim = -1
    playAnimation(actor)
  end

  -- UpdateBaseAnimation (0x005FD9E0), mask -1.
  local function pick(actor, lock, ended)
    local a = S[actor]
    local anim = select_(a, bodyOf(a), lock)
    if anim ~= NO_ANIMATION then play(actor, anim, ended) end
  end

  repick = function(actor)
    local a = S[actor]
    if active(a) then pick(actor, jumpEndLock(a), false) end
  end

  -- A movement message the client animates (AnimateMoveOpcode 0x0060E480).
  local PICKS_ON = idSet({ 'stop', 'stopStrafe', 'startTurnLeft', 'startTurnRight', 'stopTurn',
    'teleportAck', 'stopSwim' })
  local STARTS = idSet({ 'startForward', 'startBackward', 'startStrafeLeft', 'startStrafeRight',
    'startSwim' })
  local function onMove(actor, move)
    local a = S[actor]
    if not active(a) then return end
    if STARTS[move] then
      pick(actor, jumpEndLock(a), false)
    elseif move == 'jump' then
      play(actor, ANIM.JUMP_START, false)
    elseif move == 'knockBack' then
      play(actor, ANIM.FALL, false)
    elseif move == 'runMode' or move == 'walkMode' then
      if has(bodyOf(a).flags, 0xF) then pick(actor, jumpEndLock(a), false) end
    elseif PICKS_ON[move] then
      pick(actor, jumpEndLock(a), false)
    end
  end

  -- The body's turn on the spot (the tail of CGUnit_C::Update 0x00607ED0): the shuffle.
  local function onBodyTurn(actor, turn)
    local a = S[actor]
    local f = a.facings
    f.shuffle = 0
    if not active(a) then return end
    local b = bodyOf(a)
    if has(b.flags, 0xF) or has(b.flags, FLAG.FALLING) or has(b.flags, FLAG.SWIMMING) then return end
    if FACING_EPSILON < turn then
      f.shuffle = 1
    elseif turn < -FACING_EPSILON then
      f.shuffle = -1
    end
    local current, want = a.animation, nil
    if has(b.flags, FLAG.TURN_LEFT) or f.shuffle > 0 then
      want = ANIM.SHUFFLE_LEFT
    elseif has(b.flags, FLAG.TURN_RIGHT) or f.shuffle < 0 then
      want = ANIM.SHUFFLE_RIGHT
    elseif current == ANIM.SHUFFLE_LEFT or current == ANIM.SHUFFLE_RIGHT then
      want = ANIM.STAND
    else
      return
    end
    local lock = jumpEndLock(a)
    if current ~= want and canShuffle(a, b, lock) then pick(actor, lock, false) end
  end

  -- A sequence's end (PlayFollowOnAnimation 0x005FC3F0): a death holds its last pose, a jump goes on
  -- to Jump, a fall falls on, the rest pick again; false when the chain is not the actor's.
  local function locomotionFollowOn(actor)
    local a = S[actor]
    if a.mover and a.model and a.loaded then
      local hold
      if a.animation == ANIM.DEATH or a.animation == ANIM.DEAD then
        hold = ANIM.DEAD
      elseif a.animation == ANIM.DROWN or a.animation == ANIM.DROWNED then
        hold = ANIM.DROWNED
      end
      if hold then
        a.variation = a.sequence and playingVariation(a) or -1
        a.animation, a.animSpeed, a.animOffset = hold, 1, 0
        playAnimation(actor)
        return true
      end
    end
    if not active(a) then return false end
    if a.animation == ANIM.JUMP_START or a.animation == ANIM.JUMP then
      play(actor, ANIM.JUMP, true)
    elseif a.animation == ANIM.FALL then
      play(actor, ANIM.FALL, true)
    else
      local anim = select_(a, bodyOf(a), false)
      play(actor, anim == NO_ANIMATION and a.animation or anim, true)
    end
    return true
  end

  -- The movement manager's tick to the scene's clock, then the unit's step: the swim decision.
  -- A scene shows no liquid (D9's written deviation), so a swim ends at the first tick.
  local function advance(actor)
    local a = S[actor]
    if not host.mover(a.mover, 'tick', clockOf(actor)) then return end
    local swam = has(bodyOf(a).flags, FLAG.SWIMMING)
    host.mover(a.mover, 'swimState', 0, 0)
    local swims = has(bodyOf(a).flags, FLAG.SWIMMING)
    if swims ~= swam then onMove(actor, swims and 'startSwim' or 'stopSwim') end
  end

  -- The twist bones at rest (ClearTwist).
  local function clearTwist(a)
    if not a.twist then return end
    if a.twist.spineBone then a.twist.spine = 0 end
    if a.twist.headBone then a.twist.head = 0 end
  end

  -- The body pass (0x00608075 to 0x006083E6): the body facing follows the display facing, toward a
  -- side angle while strafing, at once while moving straight, else past a quarter turn or, standing
  -- still and not turning, at eight times the turn rate; the twist bones take the rest, the lower
  -- half of it and the upper what remains, an eighth of a turn each at most (a rider's lower bone is
  -- its mount's). Returns the turn it made.
  local function turnBody(actor, b)
    local a = S[actor]
    local f = a.facings
    local flags = b.flags
    if has(flags, FLAG.SWIMMING) then
      f.body = f.display
    elseif has(flags, 0xC) then
      local aside = has(flags, 0x3) and QUARTER_PI or HALF_PI
      if band(floor(flags / 2), 2) == band(flags, 2) then aside = -aside end
      local step = wrapPi(f.display - f.body + aside) * 0.25
      f.body = wrapPi(step + f.body)
    elseif has(flags, 0x2003) then
      f.body = f.display
    end
    local facts = a.loaded and a.facts
    if facts and not a.twist and (facts.spineBone or facts.headBone) then
      a.twist = { spineBone = facts.spineBone, spine = 0, headBone = facts.headBone, head = 0 }
    end
    local gap = wrapPi(f.display - f.body)
    local absGap = abs(gap)
    if absGap < FACING_EPSILON then
      clearTwist(a)
      return 0
    end
    local turn = 0
    if absGap > HALF_PI then turn = copysign(absGap - HALF_PI, gap) end
    if not has(flags, 0xC) and not f.turning then
      local catchUp = (clockOf(actor) - f.stamp) * 0.001 * b.turnRate * 8
      if catchUp > absGap then catchUp = absGap end
      turn = copysign(catchUp, gap) + turn
    end
    local body = wrapPi(turn + f.body)
    f.body = body
    local rest = abs(wrapPi(f.display - body))
    if not facts then return turn end
    if rest < FACING_EPSILON then
      clearTwist(a)
      return turn
    end
    local w, left = a.twist, rest
    if w and not a.seat and w.spineBone then
      local low = rest * 0.5
      if low > QUARTER_PI then low = QUARTER_PI end
      w.spine = copysign(low, gap)
      left = rest - low
    end
    if w and w.headBone then
      if not (left < QUARTER_PI) then left = QUARTER_PI end
      w.head = copysign(left, gap)
    end
    return turn
  end

  -- The display facing (0x00600CD0): the mover's own, and when it last stood still.
  local function faceDisplay(actor, b)
    local f = S[actor].facings
    f.display = b.facing
    if has(b.flags, 0x30) then
      f.turning = true
    else
      f.turning = false
      f.stamp = clockOf(actor)
    end
  end

  -- The facings of a body put down: both the mover's, standing still.
  local function resetFacings(actor)
    local a = S[actor]
    local facing = bodyOf(a).facing
    a.facings = { display = facing, body = facing, turning = false, stamp = clockOf(actor), shuffle = 0 }
  end

  -- The collision box the client gives a unit of the actor's display (UpdateCollisionSize
  -- 0x0060B270), the actor's scale standing in for the unit's; a model file keeps the body's own.
  local NO_BOX = 9.5367431640625e-7
  local function sizeMover(a)
    local display = a.model and a.model.kind == 'display' and a.model.display
    if not display then return end
    local width, height = host.displayCollision(display)
    if not width then return end
    local displayScale = a.displayScale
    local scale = a.scale < displayScale and displayScale or a.scale
    if abs(width) < NO_BOX or abs(height) < NO_BOX or abs(scale) < NO_BOX then return end
    host.moverSize(a.mover, width, height, scale, displayScale)
  end

  -- Puts the body down where the actor stands (a near teleport's reset 0x007C69A0, then the fall
  -- gate 0x007C61C0); as every move that is not the player's own, it ends a MoveTo first.
  local function putDown(actor)
    local a = S[actor]
    advance(actor)
    host.mover(a.mover, 'clearSpline')
    local p, s = a.position, a.scale
    host.mover(a.mover, 'reset', p[1] * s, p[2] * s, p[3] * s, a.yaw)
    host.mover(a.mover, 'fallGate')
    onMove(actor, 'teleportAck')
  end

  -- `Actor::Update`'s mover part: a paused actor holds its walk, the body steps, the actor stands
  -- where it is, then the body pass and the display facing.
  local function updateMover(actor)
    local a = S[actor]
    if a.model and (a.paused or a.globalPaused) then
      host.mover(a.mover, 'hold', clockOf(actor))
    end
    advance(actor)
    local b = bodyOf(a)
    a.position = { b.x / a.scale, b.y / a.scale, b.z / a.scale }
    a.yaw, a.pitch = b.facing, b.modelPitch
    onBodyTurn(actor, turnBody(actor, b))
    faceDisplay(actor, bodyOf(a))
  end

  Mover.FLAG = FLAG
  Mover.ANIM = ANIM
  Mover.PI = PI
  Mover.idSet = idSet
  Mover.has = has
  Mover.clockOf = clockOf
  Mover.bodyOf = bodyOf
  Mover.sequenceOf = sequenceOf
  Mover.onMove = onMove
  Mover.advance = advance
  Mover.sizeMover = sizeMover
  Mover.putDown = putDown
  Mover.resetFacings = resetFacings
  Mover.updateMover = updateMover
  Mover.locomotionFollowOn = locomotionFollowOn
end

-- `Actor::Update`: the mover, the load polled, the paused play head held, a finished animation
-- played again before OnAnimFinished, the fade's end, the finished moves, then OnUpdate.
local settleOutfit

local function updateActor(actor, elapsed, sceneMs)
  local a = S[actor]
  if a.mover then Mover.updateMover(actor) end
  if a.model and not a.loaded then finishLoad(actor) end
  if a.body or a.pendingTryOns[1] then settleOutfit(actor) end
  -- A play another actor's event started in this step (a victim's wound) moves from the next one.
  if a.model and a.loaded and a.sequence and not (a.paused or a.globalPaused)
    and a.playedStep ~= Fx.step then
    local sequence = a.sequence
    local row = a.facts.sequences[sequence]
    local from = a.eventMs or (a.playMs - 1)
    a.playMs = a.playMs + sceneMs * a.playSpeed
    a.eventMs = a.playMs
    -- The model's events the play head passed (the engine's event callback).
    if row.events then
      for _, e in ipairs(row.events) do
        if a.sequence ~= sequence then break end
        if e.ms > from and e.ms <= a.eventMs then Fx.onModelEvent(actor, e.tag, e.data) end
      end
    end
    if a.sequence == sequence and row.ms > 0 and a.playMs >= row.ms then
      a.animFinished = true
      Fx.animEnded(a)
    end
  end
  if a.model and a.animFinished then
    a.animFinished = false
    -- A swing over a swing waits for the body track's end.
    local queued = a.queuedSwing
    a.queuedSwing = -1
    if a.kitAnimation >= 0 then
      -- A kit's animation is the spell's, not the script's: no OnAnimFinished. A ranged load goes
      -- on to its hold; else a once-only one gives back the precast's loop, or the actor's own.
      local after = Fx.rangedAfter(actor, a.kitAnimation)
      if after >= 0 then
        a.kitAnimation = after
        if a.kitAnimationLoops then a.kitLoopAnimation = after end
      elseif not a.kitAnimationLoops then
        a.kitAnimation = a.kitLoopAnimation
        a.kitAnimationLoops = a.kitLoopAnimation >= 0
      end
      if not Fx.playQueuedSwing(actor, queued) then playAnimation(actor) end
    else
      if not Fx.playQueuedSwing(actor, queued) and not gameObjectFollowOn(actor)
        and not Mover.locomotionFollowOn(actor) then
        playAnimation(actor)
      end
      SO.run(actor, 'onanimfinished', 0)
    end
  end
  Fx.updateCasts(actor, sceneMs)
  Fx.updateArea(actor)
  Fx.updateAuras(actor)
  Fx.runImpacts(actor)
  if a.fadingOut and scene(sceneOf(actor)).clockMs - a.fadeStart > FADE_MS then
    a.fadingOut = false
    a.shown = false
  end
  -- The moves the mover reported done, counted first: a script may move the actor again.
  local finished = a.movesFinished
  a.movesFinished = 0
  for _ = 1, finished do SO.run(actor, 'onmovefinished', 0) end
  if SO.hasScript(actor, 'onupdate') then SO.run(actor, 'onupdate', 1, elapsed) end
end

-- The actor as the scene's paint places it (`Actor::Place`).
local outfitView, baseTranslation, namePosition

local function actorView(actor)
  local a = S[actor]
  local m = a.model
  local view = {
    id = a.id, kind = m.kind, path = m.path, display = m.display, guid = m.guid,
    outfit = outfitView(a),
    position = { a.position[1] * a.scale, a.position[2] * a.scale, a.position[3] * a.scale },
    yaw = a.mover and a.facings.body or a.yaw, pitch = a.pitch, roll = a.roll,
    scale = a.scale * (a.areaScale or 1),
    origin = { 0, 0, 0 }, alpha = shownAlpha(actor), desaturation = a.desaturation,
    sequence = a.sequence and (a.sequence - 1) or nil, playMs = floor(a.playMs),
    highlight = a.highlightBits ~= 0,
  }
  if a.seat then
    view.seatActor, view.seatAttachment = S[a.seat.actor].id, a.seat.attachment
  end
  -- What the paint draws at the model's feet and above its head.
  local bx, by, bz = baseTranslation(a)
  view.base = { bx, by, bz }
  if a.nameText ~= '' then
    local x, y, z = namePosition(actor)
    if x then view.name = { text = a.nameText, color = a.nameColor, at = { x, y, z } } end
  end
  if a.selectionShown then view.selection = a.selection end
  if a.reticleShown then view.reticle = { a.reticleRadius, a.reticleValid } end
  view.shadow = a.shadowShown
  if a.mover then view.twist = a.twist end
  if view.outfit then view.kind = 'outfit' end
  if a.portraits then Fx.refreshPortraits(a) end
  if a.loaded then
    for i = 1, 3 do
      if a.useCenter[i] then view.origin[i] = a.origin[i] end
    end
  end
  return view
end

-- What the scene's paint draws (`Scene::Paint`), handed to the host each step.
local function publish(frame, st)
  local scale = worldScale(frame)
  local actors = {}
  for _, actor in ipairs(st.actors) do
    local a = S[actor]
    if a.model and a.shown then tinsert(actors, actorView(actor)) end
  end
  Fx.views(st, actors)
  local c = st.fogColor
  host.publish(frame, {
    eye = st.position, forward = st.forward, up = st.up, fov = st.fov,
    near = st.near / scale, far = st.far / scale,
    insets = st.insets, translation = st.translation,
    lightOn = st.lightVisible, lightOmni = st.lightType == 1,
    lightVector = st.lightType == 1 and st.lightPosition or st.lightDirection,
    ambient = st.ambient, diffuse = st.diffuse,
    fogColor = 4278190080 + c[1] * 65536 + c[2] * 256 + c[3],
    fogNear = st.fogNear / scale, fogFar = st.fogFar / scale,
    overlapped = st.overlapped, drawLayer = st.drawLayer, clockMs = st.clockMs, actors = actors,
  })
end

-- The scene's turn after its OnUpdate (`Scene::OnFrameUpdate`): the clock moves, its timers fire,
-- then each actor updates, by index (a script may create another).
host.step(function(id, elapsed)
  local frame = byId[id]
  local st = frame and scenes[frame]
  if not st then return end
  -- A hidden scene (the frame's `Hide`): its update stops, so its loop sounds go silent.
  if elapsed < 0 then
    Fx.silence(st)
    return
  end
  local advanced = floor(elapsed * 1000 + 0.5)
  st.clockMs = st.clockMs + advanced
  st.timers.fire(st.clockMs)
  Fx.step = Fx.step + 1
  local i = 1
  while st.actors[i] do
    updateActor(st.actors[i], elapsed, advanced)
    i = i + 1
  end
  Fx.updateProps(st, advanced)
  publish(frame, st)
end)

---------------------------------------------------------------------------------------------------
-- Actor methods
---------------------------------------------------------------------------------------------------

-- The actor's state, or nil for anything but an actor (the method then does nothing).
local function state(actor) if isActor(actor) then return S[actor] end end

---------------------------------------------------------------------------------------------------
-- Spell effects and reactions (ClassicAPI extensions, for replays)
---------------------------------------------------------------------------------------------------

-- What a unit shows of a spell, on an actor: a spell visual kit's effect models, the auras'
-- state kits, the level-up glow, and the unit's reactions to a swing (wound, parry, dodge, block)
-- with the swing itself. An effect model is a prop: a model file of its own the scene draws,
-- hung on an attachment of the actor's model or planted where the actor stands, which plays its
-- sequence from the scene's clock.
-- Follows ClassicAPI's `model/VisualKit.cpp`, `model/SceneAura.cpp`, `model/SceneEvents.cpp` and
-- the reactions of `model/SceneActor.cpp`.
-- Deviation: the booth plays one animation track per model, so a request the unit's routing sends
-- to the upper-body key bone (a wound, parry or swing while moving, turning, attacking or mounted)
-- plays on the whole body, and an aura's speed hold has no key bone 4 to hold.
-- Deviation: a kit's tint procedure is not drawn; its alpha procedure is.
-- Deviation: a stopped effect goes at once, where the DLL hides it and lets the particles already
-- out finish; a kit's camera shake is not played.
-- Deviation: a scene's sounds are not placed: they play at full volume, where the DLL hears them
-- from the scene's camera.
do
  local idSet, has, bodyOf = Mover.idSet, Mover.has, Mover.bodyOf
  local ANIM_HOLD, ANIM_DECAY = 158, 159
  local ATTACH_BASE = 19
  -- The engine's animation classes: IsDeathAnimation (0x005FDA90), the swings with their parries,
  -- blocks and dodges (0x005FCC10), the ready stances (0x005FDE60), the upper-body set (0x005FED90),
  -- the mount's full-body set (0x005FEC80).
  local function range(set, from, to)
    for id = from, to do set[id] = true end
    return set
  end
  local DEATH = idSet({ 1, 6, 131, 132 })
  local SWING = range(range(range(idSet({ 10, 30, 36, 95, 117, 118 }), 16, 24), 57, 59), 85, 88)
  local READY = range({}, 25, 29)
  local UPPER_BODY = idSet({ 2, 117, 118, 133, 134, 185, 186, 195 })
  for _, r in ipairs({ { 8, 10 }, { 14, 36 }, { 46, 49 }, { 51, 74 }, { 76, 78 }, { 80, 90 },
    { 105, 113 }, { 122, 125 }, { 128, 130 }, { 136, 138 } }) do
    range(UPPER_BODY, r[1], r[2])
  end
  local FULL_BODY = idSet({ 0, 1, 119, 120, 127, 131, 132, 135, 143, 187 })
  for _, r in ipairs({ { 3, 6 }, { 8, 13 }, { 37, 45 }, { 92, 95 } }) do range(FULL_BODY, r[1], r[2]) end
  -- ApplyEffectAnimation's mask (the four directions, swimming), PlayWoundAnimation's (those and
  -- falling).
  local PIN_MOVING, WOUND_MOVING = 0x20000F, 0x20200F
  local CREATURE_NO_WOUND_ANIM = 8
  local ITEM_CLASS_WEAPON = 2
  local STOP_FADE_MS = 150

  local function isDeath(anim) return DEATH[anim] == true end
  local function current(a)
    if a.kitAnimation >= 0 then return a.kitAnimation end
    return a.animation
  end
  local function moverFlags(a) return a.mover and bodyOf(a).flags or 0 end
  local function pinMoving(a) return has(moverFlags(a), PIN_MOVING) end
  local function moving(a) return a.moving or has(moverFlags(a), WOUND_MOVING) end
  local function hasAnimation(facts, anim)
    for i = 1, getn(facts.sequences) do
      if facts.sequences[i].id == anim then return i end
    end
  end
  local function hasAttachment(a, id)
    return a.facts ~= nil and a.facts.attachments ~= nil and a.facts.attachments[id] == true
  end
  -- Where the actor's model stands in the scene (`Actor::Origin`), and the facing it shows.
  local function originOf(a)
    return { a.position[1] * a.scale, a.position[2] * a.scale, a.position[3] * a.scale }
  end
  local function shownYaw(a) return a.mover and a.facings.body or a.yaw end

  ---- Sounds (model/SceneSound.cpp) ----

  local function playSound(id)
    if not (id and id > 0) then return false end
    return C_Sound.PlaySound(id)
  end
  local function stopSound(handle, fadeMs)
    if handle then StopSound(handle, fadeMs) end
  end

  ---- Props ----

  -- A prop on `owner`: hung at `attachment` of its model, or planted at `position`.
  local function newProp(owner, path, oneShot)
    actorSerial = actorSerial + 1
    local prop = { id = actorSerial, owner = owner, path = path, oneShot = oneShot, playMs = 0 }
    tinsert(scene(sceneOf(owner)).props, prop)
    return prop
  end

  local function hang(owner, path, attachment, oneShot)
    if not hasAttachment(S[owner], attachment) then return end
    local prop = newProp(owner, path, oneShot)
    prop.attachment = attachment
    return prop
  end

  -- PlantEffect (0x0061FCF0): where the actor stands, turned by its facing and scaled by its
  -- scale, 1 for a scale at or below 0.
  local function plant(owner, path, oneShot)
    local a = S[owner]
    local prop = newProp(owner, path, oneShot)
    prop.position, prop.yaw = originOf(a), shownYaw(a)
    prop.scale = a.scale > 0 and a.scale or 1
    return prop
  end

  -- `VisualKit::Stop`, `Casts::Retire`: a loaded effect with Decay plays it and goes at its end;
  -- any other goes at once.
  local function stopProp(prop)
    if not prop or prop.gone then return end
    local decay = prop.facts and hasAnimation(prop.facts, ANIM_DECAY)
    if decay then
      prop.sequence, prop.playMs, prop.decaying, prop.eventMs = decay, 0, true, -1
    else
      prop.gone = true
    end
  end

  local function dropProp(prop)
    if prop then prop.gone = true end
  end

  -- The effect model's clock: its file read, then its sequence from the start. At a sequence's end
  -- a one-shot effect or a decay goes (EffectDoneCallback 0x005FBF50); a lasting one holds Hold
  -- (158) when its model has it (KitEffectHoldCallback 0x005FF170), else plays the ended sequence
  -- again (KitEffectLoopCallback 0x0060ED00).
  local function updateProp(prop, ms)
    if not prop.facts then
      prop.facts = host.facts(prop.path)
      if not prop.facts then return end
      prop.sequence = resolveSequence(prop.facts, 0, -1)
      prop.playMs, prop.eventMs = 0, -1
      return
    end
    local row = prop.sequence and prop.facts.sequences[prop.sequence]
    if not row then return end
    local from = prop.eventMs
    prop.playMs = prop.playMs + ms
    prop.eventMs = prop.playMs
    if prop.onEvent and row.events then
      for _, e in ipairs(row.events) do
        if e.ms > from and e.ms <= prop.eventMs then prop.onEvent(e.tag, e.data) end
      end
    end
    if row.ms > 0 and prop.playMs >= row.ms then
      if prop.oneShot or prop.decaying then
        prop.gone = true
      else
        -- A missile replays its sequence (VisualKit::LoopCallback).
        if not prop.loops then prop.sequence = hasAnimation(prop.facts, ANIM_HOLD) or prop.sequence end
        prop.playMs, prop.eventMs = 0, -1
      end
    end
  end

  function Fx.updateProps(st, ms)
    local props = st.props
    local i = 1
    while props[i] do
      local prop = props[i]
      if not prop.gone then updateProp(prop, ms) end
      if prop.gone then tremove(props, i) else i = i + 1 end
    end
  end

  -- The props the paint draws: those of a shown actor, an effect that follows its actor placed
  -- where it stands now (0x006205A5).
  function Fx.views(st, actors)
    for _, prop in ipairs(st.props) do
      local a = S[prop.owner]
      if not prop.gone and not prop.hidden and prop.facts and a.shown
        and (not prop.attachment or a.model) then
        if prop.follows then prop.position = originOf(a) end
        local view = {
          id = prop.id, kind = 'path', path = prop.path,
          position = prop.position or { 0, 0, 0 }, yaw = prop.yaw or 0, pitch = prop.pitch or 0,
          roll = 0, scale = prop.scale or 1, origin = { 0, 0, 0 }, alpha = prop.alpha or 1,
          desaturation = 0,
          sequence = prop.sequence and (prop.sequence - 1) or nil, playMs = floor(prop.playMs),
        }
        if prop.attachment then view.seatActor, view.seatAttachment = a.id, prop.attachment end
        tinsert(actors, view)
      end
    end
  end

  ---- Spell visual kits (model/VisualKit.cpp) ----

  -- The ghost kit's procedure step: the alpha procedure, clamped to 0..1.
  local function applyProcedures(a, kit)
    if kit.alpha then
      a.kitAlpha = kit.alpha < 0 and 0 or kit.alpha > 1 and 1 or kit.alpha
    end
  end

  -- `VisualKit::Apply`: each effect column's model on its attachment, when the model has it.
  local function applyEffects(owner, kit, oneShot, effects)
    for _, e in ipairs(kit.effects) do
      local prop = hang(owner, e.path, e.attachment, oneShot)
      if prop and effects then tinsert(effects, prop) end
    end
    applyProcedures(S[owner], kit)
  end

  -- `DropKitEffects`: the actor's kit's effects go and its alpha is the actor's again.
  local function dropKitEffects(a)
    for _, prop in ipairs(a.kitEffects) do dropProp(prop) end
    a.kitEffects = {}
    dropProp(a.kitWorld)
    a.kitWorld, a.kitAlpha = nil, nil
  end

  -- `ApplyKit`: the actor's one kit, once its model has loaded, with the kit's world effect
  -- planted where the actor stands; it stays there, as a kit given without a spell roots nothing.
  local function applyKit(owner)
    local a = S[owner]
    if not (a.model and a.loaded) or a.spellVisualKit == 0 then return end
    local kit = host.kit(a.spellVisualKit)
    if not kit then return end
    applyEffects(owner, kit, a.spellVisualKitOneShot, a.kitEffects)
    if kit.world then a.kitWorld = plant(owner, kit.world, a.spellVisualKitOneShot) end
  end

  function Fx.setKit(owner, kitID, oneShot)
    local a = S[owner]
    dropKitEffects(a)
    a.spellVisualKit, a.spellVisualKitOneShot = kitID, oneShot
    applyKit(owner)
  end

  local USAGE_APPLY_KIT = 'Usage: self:ApplySpellVisualKit(spellVisualKitID [, oneShot])'
  -- The kit joins the ones shown, its effects the model's own: they go with the model.
  function A:ApplySpellVisualKit(kitID, oneShot)
    local a = state(self)
    if not a then return end
    numbers('ApplySpellVisualKit', USAGE_APPLY_KIT, 2, kitID)
    local id = truncate(tonumber(kitID))
    -- A number past the ID's 32 bits (an infinity too) names no record.
    local kit = id >= 0 and id <= 4294967295 and host.kit(id)
    if not kit or not a.model then return end
    oneShot = oneShot and true or false
    if a.loaded then
      applyEffects(self, kit, oneShot)
    else
      tinsert(a.pendingKits, { id, oneShot })
    end
  end

  -- AddHardcodedEffect (0x0061FAE0) of kind 5, the unit's level-up glow: its model once on the
  -- base attachment, with the model's events (`Casts::OnEffectEvent`): a sound, and a `$HIT`
  -- that wounds the actor.
  function A:PlayLevelUpEffect()
    local a = state(self)
    if not a or not (a.model and a.loaded) then return end
    local path = host.levelUpEffect()
    local prop = path and hang(self, path, ATTACH_BASE, true)
    if not prop then return end
    local owner = self
    prop.onEvent = function(tag, data)
      if tag == '$SND' then
        playSound(data)
      elseif tag == '$HIT' then
        Fx.wound(owner, false)
      end
    end
  end

  -- PlaySound's `willPlay, soundHandle`, at the actor.
  function A:PlaySound(soundKitID)
    if not state(self) then return end
    numbers('PlaySound', 'Usage: self:PlaySound(soundKitID)', 2, soundKitID)
    local willPlay, handle = playSound(truncate(tonumber(soundKitID)))
    return willPlay and true or false, willPlay and handle or nil
  end

  ---- Aura visuals (model/SceneAura.cpp) ----

  -- The walk of the unit's effects, newest first: an aura's animation speed freezes every play;
  -- else the newest state kit with an animation is pinned on an actor that does not move.
  function Fx.effect(owner, isMoving)
    local auras = S[owner].auras
    for i = getn(auras), 1, -1 do
      local aura = auras[i]
      if aura.shown then
        if aura.setsSpeed then return 0, true end
        if not isMoving and aura.kit.animation > 0 then return aura.kit.animation, false end
      end
    end
    return 0, false
  end

  local function setsSpeed(a)
    for _, aura in ipairs(a.auras) do
      if aura.shown and aura.setsSpeed then return true end
    end
    return false
  end

  local function mountOf(a)
    local m = a.seat and S[a.seat.actor]
    if m and m.model and m.loaded then return m end
  end

  -- `ShowOne`: the state kit as a lasting kit, its speed hold, its sound once or looped until the
  -- aura's end, its world effect planted where the actor stands.
  local function showAura(owner, aura)
    local a = S[owner]
    if aura.shown or not (a.model and a.loaded) then return end
    aura.shown = true
    local kit = aura.kit
    applyEffects(owner, kit, false, aura.effects)
    -- AddAnimSpeedEffect (0x006201D0): the mount's and the body's speeds are kept and replaced.
    if kit.animSpeed then
      aura.setsSpeed = true
      local mount = mountOf(a)
      aura.savedMount = 1
      if mount then
        aura.savedMount = mount.playSpeed
        mount.playSpeed = kit.animSpeed
      end
      aura.savedBody = a.playSpeed
      a.playSpeed = kit.animSpeed
    end
    if host.soundLoops(kit.sound) then
      aura.loopSoundID = kit.sound
      local _, handle = playSound(kit.sound)
      aura.loopSound = handle
    elseif kit.sound > 0 then
      playSound(kit.sound)
    end
    if kit.world then
      aura.world = plant(owner, kit.world, false)
      aura.world.follows = aura.follows
    end
  end

  -- `HideOne`: the aura's effects stop as its end stops them, or go at once with the model; the
  -- aura's end gives back the nonzero speeds it replaced.
  local function hideAura(owner, aura, stop)
    local a = S[owner]
    stopSound(aura.loopSound, stop and STOP_FADE_MS or 0)
    aura.loopSound, aura.loopSoundID = nil, nil
    for _, prop in ipairs(aura.effects) do
      if stop then stopProp(prop) else dropProp(prop) end
    end
    aura.effects = {}
    if stop then stopProp(aura.world) else dropProp(aura.world) end
    aura.world, aura.shown = nil, false
    if stop and aura.setsSpeed and a.model and a.loaded then
      local mount = mountOf(a)
      if mount and aura.savedMount ~= 0 then mount.playSpeed = aura.savedMount end
      if aura.savedBody ~= 0 then a.playSpeed = aura.savedBody end
    end
    aura.setsSpeed = false
  end

  -- Each spell shows once; false for a spell whose visual has no state kit. A state kit with an
  -- animation picks the animation again unless the actor already plays it.
  function A:AddAuraVisual(spellID)
    local a = state(self)
    if not a then return end
    numbers('AddAuraVisual', 'Usage: self:AddAuraVisual(spellID)', 2, spellID)
    local id = truncate(tonumber(spellID))
    for _, aura in ipairs(a.auras) do
      if aura.spell == id then return true end
    end
    local visual = id >= 0 and id <= 4294967295 and host.spellVisual(id)
    local kit = visual and visual.state ~= 0 and host.kit(visual.state)
    if not kit then return false end
    local aura = { spell = id, kit = kit, follows = visual.roots, effects = {}, shown = false }
    tinsert(a.auras, aura)
    showAura(self, aura)
    if a.model and a.loaded then
      local pinned = Fx.effect(self, false)
      if pinned > 0 and a.playing ~= pinned then playAnimation(self) end
    end
    return true
  end

  -- The spell's aura ends, or every aura without a spell. An aura with an alpha gives the actor's
  -- own back, then the kits still on it apply theirs.
  function A:RemoveAuraVisual(spellID)
    local a = state(self)
    if not a then return end
    local id = type(spellID) == 'number' and truncate(spellID) or nil
    local colored = false
    local i = 1
    while a.auras[i] do
      local aura = a.auras[i]
      if id and id ~= 0 and aura.spell ~= id then
        i = i + 1
      else
        colored = colored or (aura.shown and (aura.kit.alpha ~= nil or aura.kit.tints))
        hideAura(self, aura, true)
        tremove(a.auras, i)
      end
    end
    if colored and a.model then
      a.kitAlpha = nil
      local kit = a.spellVisualKit ~= 0 and host.kit(a.spellVisualKit)
      if kit then applyProcedures(a, kit) end
      for _, aura in ipairs(a.auras) do
        if aura.shown then applyProcedures(a, aura.kit) end
      end
    end
  end

  -- `AuraVisuals::Update`: a paused actor silences its auras' loops, which start again when the
  -- pause ends.
  function Fx.updateAuras(owner)
    local a = S[owner]
    if not a.auras[1] then return end
    local held = a.paused or a.globalPaused
    for _, aura in ipairs(a.auras) do
      if aura.loopSoundID then
        if held and aura.loopSound then
          stopSound(aura.loopSound, 0)
          aura.loopSound = nil
        elseif not held and not aura.loopSound then
          local _, handle = playSound(aura.loopSoundID)
          aura.loopSound = handle
        end
      end
    end
  end

  -- `AuraVisuals::Silence`: a hidden scene's loops stop at once; they start again when it shows.
  function Fx.silence(st)
    for _, owner in ipairs(st.actors) do
      Fx.silenceCasts(S[owner])
      for _, aura in ipairs(S[owner].auras) do
        if aura.loopSound then
          stopSound(aura.loopSound, 0)
          aura.loopSound = nil
        end
      end
    end
  end

  -- `FinishLoad`'s kit steps: the actor's kit, its auras, then the kits that waited for the load.
  function Fx.onLoaded(owner)
    local a = S[owner]
    applyKit(owner)
    for _, aura in ipairs(a.auras) do showAura(owner, aura) end
    local pending = a.pendingKits
    a.pendingKits = {}
    for _, p in ipairs(pending) do
      local kit = host.kit(p[1])
      if kit then applyEffects(owner, kit, p[2]) end
    end
  end

  -- `ReleaseModel`: every effect on the model or planted for it goes with it, and the kit's
  -- animation and the swing with them.
  -- Deviation: the auras stay through a new model, as ClassicAPI's documentation says; its
  -- `Actor::SetModel` drops them with the old model.
  function Fx.onRelease(owner)
    local a = S[owner]
    dropKitEffects(a)
    Fx.dropCasts(owner)
    for _, aura in ipairs(a.auras) do hideAura(owner, aura, false) end
    for _, prop in ipairs(scene(sceneOf(owner)).props) do
      if prop.owner == owner then prop.gone = true end
    end
    a.pendingKits, a.pendingSwing, a.queuedSwing = {}, nil, -1
    a.kitAnimation, a.kitAnimationLoops, a.kitLoopAnimation = -1, false, -1
    a.playing, a.playingVariation, a.playSpeed = nil, nil, 1
  end

  ---- The unit's reactions ----

  -- The reactions' gates (PlayWoundAnimation 0x0060EA70, PlayParryAnimation 0x0060EC00): the
  -- model loaded, not dead, and the creature's record without the no-wound type flag; a creature
  -- not in the cache keeps nothing off.
  local function canReact(a)
    if not (a.model and a.loaded) or isDeath(current(a)) then return false end
    if a.creatureID == 0 then return true end
    local flags = host.creatureFlags(a.creatureID)
    return flags == nil or not has(flags, CREATURE_NO_WOUND_ANIM)
  end

  -- `Actor::PlayKitAnimation`.
  local function playKitAnimation(owner, anim, loops)
    local a = S[owner]
    if loops then a.kitLoopAnimation = anim end
    a.kitAnimation, a.kitAnimationLoops = anim, loops
    playAnimation(owner)
  end
  Fx.playKitAnimation = playKitAnimation

  -- The hand's item class and subclass off its record, nil for an empty hand or a record not
  -- cached.
  local function handItem(a, slot)
    local worn = a.worn[slot]
    if not worn or worn[1] == 0 then return end
    local display, _, class, subclass = host.itemLook(worn[1])
    if display == 'pending' or not display then return end
    return class, subclass
  end

  -- CGUnit_C::PlayAnimation (0x005FE2F0) for a one-shot request. A dead unit takes only a death; a
  -- swing over a swing doubles the playing one and waits for its end; a state kit's pin takes the
  -- request's place, and an aura's speed plays it at speed 0. A seated actor sends a full-body
  -- request to its mount and plays another upper-body one itself; an actor on foot plays the
  -- request as its kit animation unless its body already plays it.
  local function playUnitAnimation(owner, request)
    local a = S[owner]
    if not (a.model and a.loaded) then return end
    if isDeath(current(a)) and not isDeath(request) then return end
    local bodyID = a.sequence and a.playing or -1
    if SWING[bodyID] and SWING[request] then
      a.playSpeed = 2
      a.queuedSwing = request
      return
    end
    a.queuedSwing = -1
    local pinned, frozen = 0, false
    if not isDeath(request) then pinned, frozen = Fx.effect(owner, pinMoving(a)) end
    if pinned > 0 then
      if bodyID ~= pinned then playAnimation(owner) end
      return
    end
    if a.seat then
      local mount = mountOf(a)
      if FULL_BODY[request] then
        if mount then
          mount.playing, mount.playingVariation = request, -1
          mount.sequence = resolveSequence(mount.facts, request, -1)
          mount.playMs, mount.eventMs, mount.playSpeed = 0, -1, frozen and 0 or 1
          mount.animFinished, mount.playedStep = false, Fx.step
        end
        return
      elseif not UPPER_BODY[request] then
        return
      end
    end
    if bodyID ~= request then playKitAnimation(owner, request, false) end
  end
  Fx.playUnitAnimation = playUnitAnimation

  -- The pick's attacking leg at a body track's end (ResolveReadyAnimation 0x005FD360): an
  -- attacker on foot that stands still and plays no spell's animation plays the swing that waited.
  function Fx.playQueuedSwing(owner, queued)
    local a = S[owner]
    if queued < 0 or not a.attacking or a.seat or moving(a) or a.kitAnimation >= 0 then return false end
    playUnitAnimation(owner, queued)
    return true
  end

  -- CGUnit_C::PlayWoundAnimation (0x0060EA70): CombatCritical for a critical hit, CombatWound for
  -- an attacker, else StandWound; nothing on a model without the sequence or under an aura's speed
  -- hold.
  function Fx.wound(owner, critical)
    local a = S[owner]
    if not canReact(a) or setsSpeed(a) then return end
    local anim = critical and 10 or (a.attacking and 9 or 8)
    if not hasAnimation(a.facts, anim) then return end
    playKitAnimation(owner, anim, false)
  end

  -- PlayParryAnimation's subclass switch (0x0060EC48); a main hand that is no weapon, or a bow,
  -- gun, thrown weapon, crossbow, wand or fishing pole, parries nothing.
  local PARRY = { [0] = 21, [4] = 21, [7] = 21, [11] = 21, [14] = 21, [15] = 21, [1] = 22, [5] = 22,
    [8] = 22, [12] = 22, [6] = 23, [10] = 23, [17] = 23, [13] = 20 }
  function Fx.parry(owner)
    local a = S[owner]
    local class, subclass = handItem(a, 16)
    if not canReact(a) or class ~= ITEM_CLASS_WEAPON then return end
    local anim = PARRY[subclass]
    if anim then playUnitAnimation(owner, anim) end
  end

  -- PlaySwingAnimation's pick (0x006246A0): the off hand by its item, else the main hand's weapon
  -- subclass (the byte table at 0x006247AC).
  local MAIN_SWING = { [0] = 17, [4] = 17, [7] = 17, [11] = 17, [14] = 17, [1] = 18, [5] = 18,
    [8] = 18, [12] = 18, [6] = 19, [10] = 19, [17] = 19, [20] = 19, [15] = 85 }
  local function swingAnimation(a, offHand)
    if offHand then
      local class, subclass = handItem(a, 17)
      if class ~= ITEM_CLASS_WEAPON then return 117 end
      return subclass == 15 and 88 or 87
    end
    local class, subclass = handItem(a, 16)
    if class ~= ITEM_CLASS_WEAPON then return 16 end
    return MAIN_SWING[subclass] or 16
  end

  function A:PlayWoundAnimation(critical)
    if state(self) then Fx.wound(self, critical and true or false) end
  end
  function A:PlayParryAnimation()
    if state(self) then Fx.parry(self) end
  end

  local USAGE_SWING = 'Usage: self:PlaySwing(victim, result [, critical, offHand])'
  local SWING_RESULTS = idSet({ 'HIT', 'MISS', 'DODGE', 'PARRY', 'BLOCK', 'EVADE', 'IMMUNE', 'DEFLECT' })
  -- A melee swing: the result is the combat log's word, HIT or a missType, each the victim state
  -- the swing's events read; a word not listed reads as none of them. A victim of another scene
  -- is no victim.
  function A:PlaySwing(victim, result, critical, offHand)
    local a = state(self)
    if not a then return end
    if victim ~= nil then
      if not isActor(victim) then fail(2, 'PlaySwing', USAGE_SWING) end
      if sceneOf(victim) ~= sceneOf(self) then victim = nil end
    end
    if not isString(result) then fail(3, 'PlaySwing', USAGE_SWING) end
    result = tostring(result)
    a.pendingSwing = { victim = victim, result = SWING_RESULTS[result] and result or 'OTHER',
      critical = critical and true or false }
    if not (a.model and a.loaded) or isDeath(current(a)) then return end
    playUnitAnimation(self, swingAnimation(a, offHand and true or false))
  end

  -- OnCombatModelEvent (0x006247D0). `$CPP` presents the victim's pose for a parried, dodged,
  -- deflected or blocked swing, which stays pending; `$CAH` and `$AH0`..`$AH3` end the swing: a
  -- missed, dodged or evaded one slows the attacker to half speed for its follow-through, and a
  -- hit wounds the victim.
  -- Deviation: the model's sound events (`SetPlayAnimationSounds`) are not played.
  local HIT_EVENTS = idSet({ '$CAH', '$AH0', '$AH1', '$AH2', '$AH3' })
  function Fx.onModelEvent(owner, tag, data)
    if Fx.castEvent(owner, tag, data) then return end
    local a = S[owner]
    local swing = a.pendingSwing
    if not swing then return end
    local victim = swing.victim
    if victim and not S[victim] then victim = nil end
    if tag == '$CPP' then
      if not victim then return end
      if swing.result == 'PARRY' then
        Fx.parry(victim)
      elseif swing.result == 'DODGE' or swing.result == 'DEFLECT' then
        playUnitAnimation(victim, 30)
      elseif swing.result == 'BLOCK' then
        playUnitAnimation(victim, 24)
      end
    elseif HIT_EVENTS[tag] then
      a.pendingSwing = nil
      if (swing.result == 'MISS' or swing.result == 'DODGE' or swing.result == 'EVADE') and a.model then
        a.playSpeed = 0.5
      end
      if victim and swing.result == 'HIT' then Fx.wound(victim, swing.critical) end
    end
  end

  Fx.isDeath, Fx.current, Fx.pinMoving = isDeath, current, pinMoving
  Fx.applyEffects, Fx.newProp, Fx.dropProp, Fx.plant = applyEffects, newProp, dropProp, plant
  Fx.playSound, Fx.stopSound = playSound, stopSound
  Fx.hasAnimation, Fx.hasAttachment, Fx.originOf = hasAnimation, hasAttachment, originOf
end

-- Spell casts at actors and spell areas (`model/SceneSpell.cpp`, `model/SceneArea.cpp`): a cast's
-- precast loop, its cast kit, a missile in flight or an C.impact at once, then a channel; a spell
-- area's model sized to its radius, with its kit's sound.
-- Deviation: a cast's chains (SpellChainEffects beams) and its kits' camera shakes are not built.
-- Deviation: the ranged pose is not built: no ammo in hand or on the string, no bow pull, no
-- ranged weapon animations and no missile stuck in its target. An ammo missile (an item's model)
-- is timed and lands, but is not drawn.
-- Deviation: a missile's flight sound and an area's sound play through `C_Sound.PlaySound`: a
-- sound kit that is no loop plays once where the DLL loops it.
-- Deviation: an area's shard emitter (the kit's procedure 9) is not built.
do
  local C = {}
  local applyEffects, newProp, dropProp = Fx.applyEffects, Fx.newProp, Fx.dropProp
  local playSound, stopSound = Fx.playSound, Fx.stopSound
  local hasAnimation, hasAttachment, originOf = Fx.hasAnimation, Fx.hasAttachment, Fx.originOf
  local idSet = Mover.idSet
  local atan2 = math.atan2
  local ANIM_IN_FLIGHT, ANIM_HOLD = 144, 158
  local RELEASE_TIMEOUT_MS, MAX_SPEED, AIM_HEIGHT = 2000, 100, 0.75
  local STOP_FADE_MS, AREA_STOP_FADE_MS = 150, 3000
  local ERROR_CUBE = 'Spells\\ErrorCube.mdx'
  local RELEASE_EVENTS = { '$CSL', '$CSR', '$CST' }
  -- IsMissileReleaseAnimation (0x005FCCB0), IsBowAnimation (0x005FCFB0), IsRifleAnimation
  -- (0x005FCFD0), IsWoundAnimation.
  local MISSILE_RELEASE = idSet({ 2, 32, 33, 46, 49, 53, 54, 107 })
  local BOW, RIFLE = idSet({ 46, 105, 109 }), idSet({ 49, 106, 110 })
  local WOUND = idSet({ 8, 9, 10 })
  local ATTACH_HAND_RIGHT, ATTACH_HAND_LEFT = 1, 2
  local ATTACH_BOW_RELEASE, ATTACH_RIFLE_RELEASE = 35, 36
  local INVTYPE_THROWN = 25
  local SUBCLASS_BOW, SUBCLASS_GUN, SUBCLASS_CROSSBOW = 2, 3, 18
  local NPC_ARROW_DISPLAY, NPC_BULLET_DISPLAY = 5996, 5998
  local AREA_SPELL, FARSIGHT_FOCUS, MIN_SPHERE = 1, 2, 0.001
  local castSerial = 0

  function C.u32(n)
    if n < 0 then return n + 4294967296 end
    return n
  end

  -- A model and every model it hangs on loaded (`ChainLoaded`).
  function C.ready(actor)
    local m = actor
    while m do
      local s = S[m]
      if not (s and s.model and s.loaded) then return false end
      m = s.seat and s.seat.actor
    end
    return true
  end

  -- The ranged weapon held: its display, inventory type, item class and subclass (the last two
  -- off its record, nil for a piece given by display alone).
  function C.rangedHeld(a)
    local l = a.looks[18]
    if not l or l.display == 0 then return 0 end
    local class, subclass
    if l.item and l.item ~= 0 then
      local display, _, c, s = host.itemLook(l.item)
      if display ~= 'pending' then class, subclass = c, s end
    end
    return l.display, l.invType, class, subclass
  end

  -- `ShotAmmo`: a thrown weapon is its own ammo; a bow or crossbow shoots the NPC arrow, a gun
  -- the NPC bullet (no ammo is tried on here).
  function C.shotAmmo(a, visual)
    if not visual.ranged then return 0 end
    local display, invType, _, subclass = C.rangedHeld(a)
    if display == 0 then return 0 end
    if invType == INVTYPE_THROWN then return display end
    if subclass == SUBCLASS_BOW or subclass == SUBCLASS_CROSSBOW then return NPC_ARROW_DISPLAY end
    if subclass == SUBCLASS_GUN then return NPC_BULLET_DISPLAY end
    return 0
  end

  function C.newLoop() return { effects = {}, animation = -1 } end

  -- `PlayKit`: the kit's effects (one-shot unless the kit lasts), its animation (a wound plays as
  -- the unit's wound), its sound once, or looped by a lasting kit whose sound loops.
  function C.playKit(owner, kitID, loop)
    local a = S[owner]
    local kit = kitID ~= 0 and host.kit(kitID)
    if not kit or not a.model then return end
    local lasting = loop ~= nil
    applyEffects(owner, kit, not lasting, loop and loop.effects)
    local anim = kit.animation
    if WOUND[anim] then
      Fx.wound(owner, false)
    elseif anim >= 0 then
      Fx.playKitAnimation(owner, anim, lasting)
      if lasting then loop.animation = anim end
    end
    if lasting then loop.tinted = kit.alpha ~= nil or kit.tints end
    if lasting and host.soundLoops(kit.sound) then
      loop.soundID = kit.sound
      local _, handle = playSound(kit.sound)
      loop.sound = handle
    else
      playSound(kit.sound)
    end
  end

  -- `EndKitLoop`: the loop's sound fades, its effects go, the actor's alpha is its own again, and
  -- the precast's looping animation it still owns ends.
  function C.endKitLoop(owner, loop)
    local a = S[owner]
    stopSound(loop.sound, STOP_FADE_MS)
    loop.sound, loop.soundID = nil, nil
    local owned = loop.animation
    loop.animation = -1
    for _, prop in ipairs(loop.effects) do dropProp(prop) end
    loop.effects = {}
    if loop.tinted and a.model then a.kitAlpha = nil end
    loop.tinted = false
    if owned < 0 or a.kitLoopAnimation ~= owned then return end
    a.kitLoopAnimation = -1
    if a.kitAnimationLoops then
      a.kitAnimation, a.kitAnimationLoops = -1, false
      playAnimation(owner)
    end
  end

  -- `TargetAttachment`: the visual's attachment, else 15, else 19, else none.
  function C.targetAttachment(cast)
    local t = cast.target and S[cast.target]
    if not (t and t.model) then return -1 end
    for _, id in ipairs({ cast.visual.missileAttachment, 15, 19 }) do
      if hasAttachment(t, id) then return id end
    end
    return -1
  end

  -- `Aim`: the target's attachment point, else its origin raised by 0.75 of its box's top;
  -- unchanged while the target's model loads.
  -- Deviation: an attachment the scene has not drawn yet aims as one the model lacks.
  function C.aim(cast)
    local target = cast.target
    if not (target and C.ready(target)) then return end
    local t = S[target]
    local id = C.targetAttachment(cast)
    if id >= 0 then
      local x, y, z = host.attachmentPoint(sceneOf(target), t.id, id)
      if x then
        cast.destination = { x, y, z }
        return
      end
    end
    local o = originOf(t)
    cast.destination = { o[1], o[2], o[3] + t.facts.box[6] * t.scale * AIM_HEIGHT }
  end

  -- The point a release event stands for.
  -- Deviation: the model's events carry no point here: `$CSR` releases from the right hand
  -- (attachment 1), `$CSL` from the left (2), `$CST` from between them.
  function C.attachmentAt(owner, id)
    local a = S[owner]
    if hasAttachment(a, id) then return host.attachmentPoint(sceneOf(owner), a.id, id) end
  end
  function C.eventPoint(owner, tag)
    local x, y, z
    if tag == '$CSL' then
      x, y, z = C.attachmentAt(owner, ATTACH_HAND_LEFT)
    elseif tag == '$CST' then
      local x1, y1, z1 = C.attachmentAt(owner, ATTACH_HAND_RIGHT)
      local x2, y2, z2 = C.attachmentAt(owner, ATTACH_HAND_LEFT)
      if x1 and x2 then
        x, y, z = (x1 + x2) * 0.5, (y1 + y2) * 0.5, (z1 + z2) * 0.5
      else
        x, y, z = x1 or x2, y1 or y2, z1 or z2
      end
    else
      x, y, z = C.attachmentAt(owner, ATTACH_HAND_RIGHT)
    end
    if x then return { x, y, z } end
  end

  -- `$BWR`'s point (0x00600159): a bow animation releases from attachment 35, a rifle animation
  -- from 36, any other from the event's point.
  function C.bowReleasePoint(owner)
    local a = S[owner]
    local anim = Fx.current(a)
    local id = BOW[anim] and ATTACH_BOW_RELEASE or RIFLE[anim] and ATTACH_RIFLE_RELEASE
    local x, y, z
    if id then x, y, z = C.attachmentAt(owner, id) end
    if x then return { x, y, z } end
    return C.eventPoint(owner, '$CSR')
  end

  function C.hasEvent(a, tag)
    for _, row in ipairs(a.facts.sequences) do
      for _, e in ipairs(row.events or {}) do
        if e.tag == tag then return true end
      end
    end
    return false
  end

  -- `HandPoint`: the first release event the model has, else the caster's origin.
  function C.handPoint(owner)
    local a = S[owner]
    if C.ready(owner) then
      for _, tag in ipairs(RELEASE_EVENTS) do
        if C.hasEvent(a, tag) then
          local p = C.eventPoint(owner, tag)
          if p then return p end
          break
        end
      end
    end
    return originOf(a)
  end

  -- `MakeMissile`: the visual's missile model, else the ammo's, else the error cube; drawn at
  -- alpha 0 during a rifle animation. Hidden until it flies.
  function C.makeMissile(owner, cast)
    local v = cast.visual
    local path
    if v.missileEffect >= 1 then
      path = v.missileFile or ERROR_CUBE
    elseif cast.ammoDisplay == 0 then
      path = ERROR_CUBE
    end
    if not path then return { ammo = true } end
    local prop = newProp(owner, path, false)
    prop.hidden, prop.loops = true, true
    if RIFLE[Fx.current(S[owner])] then prop.alpha = 0 end
    return { prop = prop }
  end

  function C.stopMissileSound(cast)
    stopSound(cast.missileSound, STOP_FADE_MS)
    cast.missileSound = nil
  end

  function C.releaseMissile(cast)
    C.stopMissileSound(cast)
    if cast.missile then dropProp(cast.missile.prop) end
    cast.missile = nil
  end

  -- `Launch`: aims, fits the speed to the time spent waiting for the release, plays InFlight (Stand
  -- for no time left) and starts the flight sound; false while the missile's model loads.
  function C.launch(owner, cast, from)
    local prop = cast.missile.prop
    if prop and not prop.facts then return false end
    cast.position = { from[1], from[2], from[3] }
    C.aim(cast)
    local d = cast.destination
    local dx, dy, dz = d[1] - from[1], d[2] - from[2], d[3] - from[3]
    local distance = sqrt(dx * dx + dy * dy + dz * dz)
    local flightSec = distance / cast.speed - cast.queuedMs * 0.001
    if flightSec > 0 then
      cast.speed = distance / flightSec
      if cast.speed > MAX_SPEED then cast.speed = MAX_SPEED end
    else
      cast.speed = MAX_SPEED
    end
    if prop then
      prop.sequence = resolveSequence(prop.facts, flightSec > 0 and ANIM_IN_FLIGHT or 0, -1)
      prop.playMs, prop.eventMs = 0, -1
    end
    cast.missileSoundID = cast.visual.missileSound > 0 and cast.visual.missileSound or nil
    if cast.missileSoundID then
      local _, handle = playSound(cast.missileSoundID)
      cast.missileSound = handle
    end
    cast.phase = 'flight'
    return true
  end

  -- `LeaveImpactModel`: the C.impact model at the arrival point, unturned, at scale 1, once.
  -- Deviation: it goes at its sequence's end, not once its particles are gone.
  function C.leaveImpactModel(owner, cast)
    local path = cast.visual.impactFile
    if not path then return end
    local prop = newProp(owner, path, true)
    prop.position, prop.yaw, prop.scale = { cast.destination[1], cast.destination[2],
      cast.destination[3] }, 0, 1
  end

  -- `PlantEffect`: the C.impact model at the cast's point, turned by the caster's facing and scaled
  -- by its scale, once; its `$SND` plays and its `$HIT` wounds the caster.
  function C.plantEffect(owner, cast)
    local path = cast.visual.impactFile
    if not path then return end
    local prop = Fx.plant(owner, path, true)
    prop.position = { cast.destination[1], cast.destination[2], cast.destination[3] }
    prop.onEvent = function(tag, data)
      if tag == '$SND' then
        playSound(data)
      elseif tag == '$HIT' then
        Fx.wound(owner, false)
      end
    end
  end

  -- `Impact`: the caster's OnSpellVisualImpact queued, then the target's side: a missile's arrival
  -- wounds, then plays the C.impact kit; an instant C.impact plays the kit, then wounds for a harmful
  -- spell, and does neither without a kit.
  function C.impact(owner, cast, missileHit)
    tinsert(S[owner].impacts, { cast.id, cast.spell, cast.target })
    local target = cast.target
    local t = target and S[target]
    if not (t and t.model) then return end
    local kit = cast.visual.impact
    if missileHit then
      Fx.wound(target, false)
      C.playKit(target, kit)
    elseif kit ~= 0 and host.kit(kit) then
      C.playKit(target, kit)
      if cast.visual.harmful then Fx.wound(target, false) end
    end
  end

  -- `StartChannel`: the channel kit as a lasting kit.
  function C.startChannel(owner, cast, channelMs)
    cast.phase = 'channel'
    cast.endless = channelMs < 0
    cast.channelLeftMs = channelMs
    if cast.visual.channel ~= 0 then C.playKit(owner, cast.visual.channel, cast.channelLoop) end
  end

  function C.newCast(id, spell, visual, ammoDisplay)
    return { id = id, spell = spell, visual = visual, ammoDisplay = ammoDisplay, phase = 'cast',
      queuedMs = 0, speed = 0, channelMs = 0, others = {}, precastLoop = C.newLoop(),
      channelLoop = C.newLoop() }
  end

  -- `StartCast`: the precast ends, the cast kit plays once; a missile when the visual or the ammo
  -- has one, the spell has a speed and the target is not the caster; a point without a missile
  -- plants the C.impact model there; each other target its own missile or impact; without a
  -- missile the C.impact at once, then the channel.
  function C.startCast(owner, cast)
    C.endKitLoop(owner, cast.precastLoop)
    cast.phase = 'cast'
    local v = cast.visual
    C.playKit(owner, v.cast)
    cast.speed = v.speed
    if (v.missile or cast.ammoDisplay ~= 0) and cast.speed > 0 and cast.target ~= owner then
      cast.missile = C.makeMissile(owner, cast)
    end
    if cast.atPoint and not v.missile then C.plantEffect(owner, cast) end
    for _, other in ipairs(cast.others) do
      local hit = C.newCast(cast.id, cast.spell, v, cast.ammoDisplay)
      hit.target, hit.speed = other, cast.speed
      if not cast.missile then
        C.impact(owner, hit, false)
      else
        hit.missile = C.makeMissile(owner, hit)
        C.aim(hit)
        tinsert(S[owner].castsMade, hit)
      end
    end
    cast.others = {}
    if cast.missile then
      C.aim(cast)
      return
    end
    C.impact(owner, cast, false)
    if cast.channelMs ~= 0 then C.startChannel(owner, cast, cast.channelMs) end
  end

  -- `Step`: moves the cast on; true once it is over. A cast waiting for its release goes from the
  -- release event's point, or from the hand once the cast kit has no animation, the cast
  -- animation has ended or 2 s have passed.
  function C.step(owner, cast, ms)
    local a = S[owner]
    if cast.phase == 'precast' then
      cast.precastLeftMs = cast.precastLeftMs - ms
      if cast.precastLeftMs > 0 then return false end
      C.startCast(owner, cast)
      return cast.missile == nil and cast.phase ~= 'channel'
    elseif cast.phase == 'channel' then
      if cast.endless then return false end
      cast.channelLeftMs = cast.channelLeftMs - ms
      if cast.channelLeftMs > 0 then return false end
      C.endKitLoop(owner, cast.channelLoop)
      return true
    elseif cast.phase == 'cast' then
      cast.queuedMs = cast.queuedMs + ms
      local from
      if a.releaseEvent then
        from = a.releasePoint
      else
        local kit = cast.visual.cast ~= 0 and host.kit(cast.visual.cast)
        if not kit or kit.animation <= 0 or a.castAnimationEnded
          or cast.queuedMs >= RELEASE_TIMEOUT_MS then
          from = C.handPoint(owner)
        else
          return false
        end
      end
      C.launch(owner, cast, from)
      return false
    end
    C.aim(cast)
    local d, p = cast.destination, cast.position
    local dx, dy, dz = d[1] - p[1], d[2] - p[2], d[3] - p[3]
    local lengthSq = dx * dx + dy * dy + dz * dz
    local stride = ms * 0.001 * cast.speed
    if stride * stride > lengthSq then
      cast.position = { d[1], d[2], d[3] }
      C.stopMissileSound(cast)
      C.leaveImpactModel(owner, cast)
      C.impact(owner, cast, true)
      C.releaseMissile(cast)
      return true
    end
    local scale = stride / sqrt(lengthSq)
    p[1], p[2], p[3] = p[1] + dx * scale, p[2] + dy * scale, p[3] + dz * scale
    return false
  end

  function C.dropCast(owner, cast)
    if cast.phase == 'precast' then
      C.endKitLoop(owner, cast.precastLoop)
    elseif cast.phase == 'channel' then
      C.endKitLoop(owner, cast.channelLoop)
    end
    C.releaseMissile(cast)
  end

  -- `Stop`: the casts still preparing end, and the channels with `channels`; 0 names every cast.
  function C.stop(owner, channels, castID)
    local casts = S[owner].casts
    local i = 1
    while casts[i] do
      local cast = casts[i]
      if (castID ~= 0 and cast.id ~= castID)
        or (cast.phase ~= 'precast' and not (channels and cast.phase == 'channel')) then
        i = i + 1
      else
        C.dropCast(owner, cast)
        tremove(casts, i)
      end
    end
  end

  function C.addCastsMade(a)
    for _, made in ipairs(a.castsMade) do tinsert(a.casts, made) end
    a.castsMade = {}
  end

  -- `Begin`: the cast at the target and the others, else at the point, else on the caster. A new
  -- cast ends a precast still preparing; a ranged spell draws the ranged weapon; a channeled
  -- spell channels for the time given, else its duration (endless for −1, a frame for 0).
  function C.begin(owner, spellID, target, point, castMs, channelMs, others)
    local a = S[owner]
    if not a.model then return 0 end
    local visual = host.spellVisual(spellID, (C.rangedHeld(a)))
    if not visual then return 0 end
    C.stop(owner, false, 0)
    if castMs < 0 then castMs = visual.castMs end
    castSerial = castSerial + 1
    if castSerial > 4294967295 then castSerial = 1 end
    local cast = C.newCast(castSerial, spellID, visual, C.shotAmmo(a, visual))
    if visual.ranged or visual.autoRepeat then
      a.sheathed, a.rangedDrawn = false, true
      if a.body and a.worn[18] then a.dressed = true end
    end
    if point then
      cast.atPoint, cast.destination = true, point
    else
      cast.target, cast.others = target or owner, others
    end
    if visual.channeled then
      cast.channelMs = channelMs >= 0 and channelMs or visual.durationMs
      if cast.channelMs == 0 then cast.channelMs = 1 end
    end
    tinsert(a.casts, cast)
    if castMs > 0 and visual.precast ~= 0 and host.kit(visual.precast) then
      cast.phase, cast.precastLeftMs = 'precast', castMs
      C.playKit(owner, visual.precast, cast.precastLoop)
      return cast.id
    end
    C.startCast(owner, cast)
    if not cast.missile and cast.phase ~= 'channel' then tremove(a.casts) end
    C.addCastsMade(a)
    return cast.id
  end

  -- The missile faces its travel: yaw about the up axis, then pitch (`Casts::Place`).
  function C.placeMissile(cast)
    local prop = cast.missile and cast.missile.prop
    if not prop then return end
    local d, p = cast.destination, cast.position
    local dx, dy, dz = d[1] - p[1], d[2] - p[2], d[3] - p[3]
    prop.position = { p[1], p[2], p[3] }
    prop.yaw, prop.pitch = atan2(dy, dx), -atan2(dz, sqrt(dx * dx + dy * dy))
    prop.hidden = false
  end

  -- `Casts::Update`: a paused caster's casts hold still with their sounds silenced, which start
  -- again when the pause ends; the release flags last one update.
  function Fx.updateCasts(owner, ms)
    local a = S[owner]
    if not a.casts[1] then
      a.releaseEvent, a.castAnimationEnded = false, false
      return
    end
    local held = a.paused or a.globalPaused
    if held then ms = 0 end
    local i = 1
    while a.casts[i] do
      local cast = a.casts[i]
      if C.step(owner, cast, ms) then
        C.dropCast(owner, cast)
        tremove(a.casts, i)
      else
        i = i + 1
      end
    end
    C.addCastsMade(a)
    a.releaseEvent, a.castAnimationEnded = false, false
    for _, cast in ipairs(a.casts) do
      for _, loop in ipairs({ cast.precastLoop, cast.channelLoop }) do
        if loop.soundID then
          if held and loop.sound then
            stopSound(loop.sound, 0)
            loop.sound = nil
          elseif not held and not loop.sound then
            local _, handle = playSound(loop.soundID)
            loop.sound = handle
          end
        end
      end
      if cast.phase == 'flight' then
        if held and cast.missileSound then
          stopSound(cast.missileSound, 0)
          cast.missileSound = nil
        elseif not held and not cast.missileSound and cast.missileSoundID then
          local _, handle = playSound(cast.missileSoundID)
          cast.missileSound = handle
        end
        C.placeMissile(cast)
      end
    end
  end

  -- The casts that reached their target, with (spellID, target, castID): taken first, as a script
  -- may cast again.
  function Fx.runImpacts(owner)
    local a = S[owner]
    if not a.impacts[1] then return end
    local impacts = a.impacts
    a.impacts = {}
    for _, hit in ipairs(impacts) do
      if not SO.hasScript(owner, 'onspellvisualimpact') then break end
      SO.run(owner, 'onspellvisualimpact', 3, hit[2], hit[3], hit[1])
    end
  end

  -- The sequence-end handler's ranged cases (0x005FC3F0): a load goes on to its hold; a hold plays
  -- again while a ranged weapon is drawn and a spell still prepares.
  local LOADS = { [105] = 109, [106] = 110 }
  local HOLDS = idSet({ 109, 110, 111, 112 })
  function Fx.rangedAfter(owner, ended)
    if LOADS[ended] then return LOADS[ended] end
    if not HOLDS[ended] then return -1 end
    local a = S[owner]
    local preparing = false
    for _, cast in ipairs(a.casts) do
      if cast.phase == 'precast' then preparing = true end
    end
    if not (preparing and a.rangedDrawn and C.rangedHeld(a) ~= 0) then return -1 end
    return ended == 112 and 111 or ended
  end

  -- A body sequence's end: a missile release animation's lets a waiting missile go.
  function Fx.animEnded(a)
    if a.playing and MISSILE_RELEASE[a.playing] then a.castAnimationEnded = true end
  end

  -- The caster's release events (`$CSL`, `$CSR`, `$CST`, `$BWR`) and an area's `$SND`; true for an
  -- event taken here.
  -- Deviation: an area's `$SHK` shakes nothing, and `$BWP` (the bow pull) does nothing.
  function Fx.castEvent(owner, tag, data)
    local a = S[owner]
    if a.area then
      if tag == '$SND' then playSound(data) end
      return true
    end
    if tag == '$CSL' or tag == '$CSR' or tag == '$CST' or tag == '$BWR' then
      local p = tag == '$BWR' and C.bowReleasePoint(owner) or C.eventPoint(owner, tag)
      if p then a.releaseEvent, a.releasePoint = true, p end
      return true
    end
    return tag == '$BWP'
  end

  -- `Casts::Silence` and `Areas::Silence`: a hidden scene's loops C.stop at once.
  function Fx.silenceCasts(a)
    for _, cast in ipairs(a.casts) do
      stopSound(cast.missileSound, 0)
      cast.missileSound = nil
      for _, loop in ipairs({ cast.precastLoop, cast.channelLoop }) do
        stopSound(loop.sound, 0)
        loop.sound = nil
      end
    end
    stopSound(a.areaSound, 0)
    a.areaSound = nil
  end

  -- `Casts::Drop` and `Areas::Drop`, as the model goes.
  function Fx.dropCasts(owner)
    local a = S[owner]
    for _, cast in ipairs(a.casts) do C.dropCast(owner, cast) end
    a.casts, a.castsMade, a.releaseEvent = {}, {}, false
    stopSound(a.areaSound, AREA_STOP_FADE_MS)
    a.area, a.areaScale, a.areaRunning, a.areaSound, a.areaSoundID = nil, nil, false, nil, nil
  end

  ---- Spell areas (model/SceneArea.cpp) ----

  -- The dynamic object's loaded hook (0x005D52F0): the model scaled to the area's radius over its
  -- bounding sphere's, or over the effect's area size when it has no sphere; an area typed 1 or
  -- 2 keeps its size. A model with Hold and no Stand holds.
  function Fx.sizeArea(owner)
    local a = S[owner]
    local area = a.area
    if not area then return end
    if area.resize then
      local sphere = a.facts.sphere or 0
      if sphere > MIN_SPHERE then
        a.areaScale = area.radius / sphere
      elseif area.size > 0 then
        a.areaScale = area.radius / area.size
      end
    end
    if hasAnimation(a.facts, ANIM_HOLD) and not hasAnimation(a.facts, 0) then
      a.animation = ANIM_HOLD
      playAnimation(owner)
    end
  end

  -- `Areas::Update`: a shown area plays its kit's sound, silenced while paused; a hidden one stops
  -- it over 3 s.
  function Fx.updateArea(owner)
    local a = S[owner]
    if not (a.area or a.areaRunning) then return end
    local wanted = a.area ~= nil and a.shown
    if wanted and not a.areaRunning then
      a.areaRunning = true
      local kit = a.area.kit ~= 0 and host.kit(a.area.kit)
      a.areaSoundID = kit and kit.sound > 0 and kit.sound or nil
    elseif not wanted and a.areaRunning then
      stopSound(a.areaSound, AREA_STOP_FADE_MS)
      a.areaRunning, a.areaSound, a.areaSoundID = false, nil, nil
    end
    if not a.areaRunning then return end
    if a.paused or a.globalPaused then
      stopSound(a.areaSound, 0)
      a.areaSound = nil
    elseif a.areaSoundID and not a.areaSound then
      local _, handle = playSound(a.areaSoundID)
      a.areaSound = handle
    end
  end

  local USAGE_PLAY = 'Usage: self:PlaySpellVisual(spellID [, target [, castTimeMs [, channelTimeMs]]])'
  function C.isObject(v) return isActor(v) or SO.isOurs(v) or rawget(v, 0) ~= nil end
  -- The cast at the target, a list of actors (the first the target, the rest its other hits; one
  -- of another scene left out), or the caster; its cast ID, or nothing.
  function A:PlaySpellVisual(spellID, target, castTime, channelTime)
    local a = state(self)
    if not a then return end
    numbers('PlaySpellVisual', USAGE_PLAY, 2, spellID)
    local others = {}
    if type(target) == 'table' and not C.isObject(target) then
      local first
      local i = 1
      while true do
        local v = rawget(target, i)
        if v == nil then break end
        if not isActor(v) then fail(3, 'PlaySpellVisual', USAGE_PLAY) end
        if sceneOf(v) == sceneOf(self) then
          if not first then first = v else tinsert(others, v) end
        end
        i = i + 1
      end
      if not first then return end
      target = first
    elseif target ~= nil and not isActor(target) then
      fail(3, 'PlaySpellVisual', USAGE_PLAY)
    end
    if castTime ~= nil then numbers('PlaySpellVisual', USAGE_PLAY, 4, castTime) end
    if channelTime ~= nil then numbers('PlaySpellVisual', USAGE_PLAY, 5, channelTime) end
    local castMs = isNumber(castTime) and truncate(tonumber(castTime)) or -1
    local channelMs = isNumber(channelTime) and truncate(tonumber(channelTime)) or -1
    if target and sceneOf(target) ~= sceneOf(self) then return end
    local id = C.begin(self, C.u32(truncate(tonumber(spellID))), target, nil, castMs, channelMs, others)
    if id ~= 0 then return id end
  end

  local USAGE_POINT =
    'Usage: self:PlaySpellVisualAtPoint(spellID, x, y, z [, castTimeMs [, channelTimeMs]])'
  -- The cast from the actor at a point of the scene; its cast ID, or nothing.
  function A:PlaySpellVisualAtPoint(spellID, x, y, z, castTime, channelTime)
    if not state(self) then return end
    numbers('PlaySpellVisualAtPoint', USAGE_POINT, 2, spellID, x, y, z)
    if castTime ~= nil then numbers('PlaySpellVisualAtPoint', USAGE_POINT, 6, castTime) end
    if channelTime ~= nil then numbers('PlaySpellVisualAtPoint', USAGE_POINT, 7, channelTime) end
    local castMs = isNumber(castTime) and truncate(tonumber(castTime)) or -1
    local channelMs = isNumber(channelTime) and truncate(tonumber(channelTime)) or -1
    local id = C.begin(self, C.u32(truncate(tonumber(spellID))),
      nil, { tonumber(x), tonumber(y), tonumber(z) }, castMs, channelMs, {})
    if id ~= 0 then return id end
  end

  -- The precasts and channels end: the cast's, or every one.
  function A:StopSpellVisual(castID)
    if not state(self) then return end
    C.stop(self, true, isNumber(castID) and C.u32(truncate(tonumber(castID))) or 0)
  end

  local USAGE_AREA = 'Usage: local success = self:SetModelBySpellArea(spellID, radius [, areaType])'
  -- The spell's area model (its visual's C.impact model, when the visual has an area) as the actor's
  -- model, sized to the radius once loaded; false for a spell without one.
  function A:SetModelBySpellArea(spellID, radius, areaType)
    if not state(self) then return end
    if not isNumber(spellID) or not isNumber(radius) or not (tonumber(radius) > 0) then
      fail(isNumber(spellID) and 3 or 2, 'SetModelBySpellArea', USAGE_AREA)
    end
    local typed = areaType ~= nil
    if typed and not isNumber(areaType) then fail(4, 'SetModelBySpellArea', USAGE_AREA) end
    local kind = typed and mod(C.u32(truncate(tonumber(areaType))), 256) or 0
    local id = truncate(tonumber(spellID))
    local visual = id >= 0 and id <= 4294967295 and host.spellVisual(id)
    local path = visual and visual.area and visual.impactFile
    if not path then return false end
    local area = { radius = tonumber(radius), size = visual.areaSize, kit = visual.areaKit,
      resize = not typed or (kind ~= AREA_SPELL and kind ~= FARSIGHT_FOCUS) }
    setModel(self, { kind = 'path', path = path, facts = path }, 1, function(s) s.area = area end)
    return true
  end
end

local USAGE_DISPLAY = 'Usage: local success = self:SetModelByCreatureDisplayID(creatureDisplayID [, '
  .. 'useActivePlayerCustomizations])'
function A:SetModelByCreatureDisplayID(display)
  if not state(self) then return end
  local id = integer(display, 2, 'SetModelByCreatureDisplayID', USAGE_DISPLAY)
  if id < 0 then id = id + 4294967296 end
  return showDisplay(self, id)
end

-- A WMO is not an M2 (the scene shows one, SetWorldModel). Deviation: the DLL's CreateModel
-- refuses a path that makes no model; here any other path is taken, and a file that does not
-- exist never loads.
function A:SetModelByPath(path)
  if not state(self) then return end
  if not isString(path) then
    fail(2, 'SetModelByPath', 'Usage: local success = self:SetModelByPath(asset [, useMips])')
  end
  path = tostring(path)
  if path == '' or isWmo(path) then return false end
  setModel(self, { kind = 'path', path = path, facts = path })
  return true
end

local dressAsUnit
local USAGE_UNIT = 'Usage: local success = self:SetModelByUnit(unit [, sheatheWeapons, autoDress, '
  .. 'hideWeapons, usePlayerNativeForm, holdBowString, customRaceID])'
-- A copy of the unit with what it wears (`dressAsUnit`); a unit the client holds no model for
-- leaves the old one. A creature's copy shows the unit as it looks, its weapons included.
function A:SetModelByUnit(unit, sheathe, autoDress, hideWeapons)
  local a = state(self)
  if not a then return end
  if not isString(unit) then fail(2, 'SetModelByUnit', USAGE_UNIT) end
  a.sheathed = sheathe and true or false
  a.autoDress = autoDress == nil or autoDress ~= false
  a.hideWeapons = hideWeapons and true or false
  local guid = UnitGUID(tostring(unit))
  return dressAsUnit(self, guid)
end

function A:SetModelByUnitCreatureDisplayID(unit)
  if not state(self) then return end
  if not isString(unit) then
    fail(2, 'SetModelByUnitCreatureDisplayID',
      'Usage: local success = self:SetModelByUnitCreatureDisplayID(unit)')
  end
  local guid = UnitGUID(tostring(unit))
  local display = guid and host.unitDisplay(guid)
  if not display then return false end
  return showDisplay(self, display)
end

function A:GetModelUnitGUID()
  local a = state(self)
  if a and a.model and a.model.kind == 'unit' then return a.model.guid end
end

-- The scene exists only in the world, where no glue list is loaded: false.
function A:SetPlayerModelFromGlues(index, _, _, _, _, race)
  if not state(self) then return end
  local usage = 'Usage: local success = self:SetPlayerModelFromGlues([characterIndex, sheatheWeapons, '
    .. 'autoDress, hideWeapons, usePlayerNativeForm, customRaceID])'
  if index ~= nil then integer(index, 2, 'SetPlayerModelFromGlues', usage) end
  if race ~= nil then integer(race, 7, 'SetPlayerModelFromGlues', usage) end
  return false
end

function A:ClearModel() if state(self) then clearModel(self) end end
function A:IsLoaded()
  local a = state(self)
  if a then return a.loaded and true or false end
end
function A:GetModelPath()
  local a = state(self)
  if a then return a.model and a.model.path or '' end
end

function A:SetPosition(x, y, z)
  local a = state(self)
  if not a then return end
  numbers('SetPosition', 'Usage: self:SetPosition(position)', 2, x, y, z)
  a.position = { tonumber(x), tonumber(y), tonumber(z) }
  if a.mover then Mover.putDown(self) end
end
function A:GetPosition()
  local a = state(self)
  if a then return a.position[1], a.position[2], a.position[3] end
end

-- The one-number setters: a finite number.
local function floatSetter(field, method, clamp)
  local usage = 'Usage: self:' .. method .. '(' .. field .. ')'
  return function(actor, value)
    local a = state(actor)
    if not a then return end
    value = number(value, 2, method, usage)
    if clamp then value = clamp(value) end
    a[field] = value
  end
end
local function floatGetter(field)
  return function(actor)
    local a = state(actor)
    if a then return a[field] end
  end
end
-- With the mover, the facing a server sets (MSG_MOVE_SET_FACING, which ends a MoveTo).
function A:SetYaw(yaw)
  local a = state(self)
  if not a then return end
  a.yaw = number(yaw, 2, 'SetYaw', 'Usage: self:SetYaw(yaw)')
  if a.mover then
    Mover.advance(self)
    host.mover(a.mover, 'clearSpline')
    host.mover(a.mover, 'setFacing', a.yaw)
  end
end
A.GetYaw = floatGetter('yaw')
A.SetPitch = floatSetter('pitch', 'SetPitch')
A.GetPitch = floatGetter('pitch')
A.SetRoll = floatSetter('roll', 'SetRoll')
A.GetRoll = floatGetter('roll')
A.SetScale = floatSetter('scale', 'SetScale', function(v) if v > 0.01 then return v end return 0.01 end)
A.GetScale = floatGetter('scale')
A.GetAlpha = floatGetter('alpha')
A.GetDesaturation = floatGetter('desaturation')

local function unit(v) if v < 0 then return 0 elseif v > 1 then return 1 end return v end
function A:SetAlpha(alpha)
  local a = state(self)
  if not a then return end
  a.alpha = unit(number(alpha, 2, 'SetAlpha', 'Usage: self:SetAlpha(alpha)'))
  a.kitAlpha = nil
end
-- Deviation: the strength is kept and published; the renderer draws the model in full colour.
function A:SetDesaturation(strength)
  local a = state(self)
  if not a then return end
  a.desaturation = unit(number(strength, 2, 'SetDesaturation', 'Usage: self:SetDesaturation(strength)'))
end

function A:SetUseCenterForOrigin(x, y, z)
  local a = state(self)
  if a then a.useCenter = { x and true or false, y and true or false, z and true or false } end
end
function A:IsUsingCenterForOrigin()
  local a = state(self)
  if a then return a.useCenter[1], a.useCenter[2], a.useCenter[3] end
end

-- Six numbers, bottom then top, in the file's coordinates; six nils before the file has loaded or
-- for a box that is not valid (a bottom above its top).
local function validBox(b) return b[1] <= b[4] and b[2] <= b[5] and b[3] <= b[6] end
local function pushBox(b)
  if not (b and validBox(b)) then return nil, nil, nil, nil, nil, nil end
  return b[1], b[2], b[3], b[4], b[5], b[6]
end
-- The active box (0x14194AC40): the model's collision box while SetPreferModelCollisionBounds is
-- on and the model has one, else the bounds of the animation it plays.
-- Deviation: an animation the file lacks reads the bounds of the sequence it plays in its place
-- (resolveSequence's fallback), not AnimationData's chain.
activeBox = function(a)
  local facts = a.facts
  local c = facts.collision
  if a.preferCollision and c and validBox(c)
    and (c[1] ~= c[4] or c[2] ~= c[5] or c[3] ~= c[6]) then
    return c
  end
  local i = resolveSequence(facts, a.animation, a.variation < 0 and 0 or a.variation)
  local b = i and facts.sequences[i].box
  if b and validBox(b) then return b end
end
function A:GetActiveBoundingBox()
  local a = state(self)
  if not a then return end
  if not a.loaded then return pushBox(nil) end
  return pushBox(activeBox(a))
end
function A:GetMaxBoundingBox()
  local a = state(self)
  if not a then return end
  return pushBox(a.loaded and a.facts.box)
end
function A:SetPreferModelCollisionBounds(prefer)
  local a = state(self)
  if not a then return end
  a.preferCollision = bool(prefer, 2, 'SetPreferModelCollisionBounds',
    'Usage: self:SetPreferModelCollisionBounds(preferCollisionBounds)')
end
function A:IsPreferringModelCollisionBounds()
  local a = state(self)
  if a then return a.preferCollision end
end

---------------------------------------------------------------------------------------------------
-- The mover's methods (a ClassicAPI extension)
---------------------------------------------------------------------------------------------------

do
  local FLAG, ANIM, PI, idSet, has, clockOf, bodyOf, sequenceOf, onMove, advance, sizeMover, putDown, resetFacings =
    Mover.FLAG, Mover.ANIM, Mover.PI, Mover.idSet, Mover.has, Mover.clockOf, Mover.bodyOf, Mover.sequenceOf, Mover.onMove, Mover.advance, Mover.sizeMover, Mover.putDown, Mover.resetFacings
  -- SetMovementEnabled(true) makes the body where the actor stands, sized as its display's unit, put
  -- down, facing as the actor; false drops it, and the twist with it.
  function A:SetMovementEnabled(enabled)
    local a = state(self)
    if not a then return end
    if not enabled then
      if a.mover then
        host.moverFree(a.mover)
        a.mover, a.twist = nil, nil
      end
      return
    end
    if not a.mover then
      local p, s = a.position, a.scale
      a.mover = host.moverNew(p[1] * s, p[2] * s, p[3] * s, a.yaw, clockOf(self))
    end
    sizeMover(a)
    putDown(self)
    resetFacings(self)
  end
  function A:IsMovementEnabled()
    local a = state(self)
    if a then return a.mover ~= nil end
  end

  -- A movement command at the body's tick. The script stands in for the server, so a command is a
  -- move that is not the player's own: it ends a MoveTo first (ClearSpline in
  -- UpdatePlayerMovement 0x00615C30). Whether the mover took it; nothing without the mover.
  local function command(apply)
    return function(actor)
      local a = state(actor)
      if not a or not a.mover then return end
      advance(actor)
      host.mover(a.mover, 'clearSpline')
      local took, move = apply(a.mover)
      if move then onMove(actor, move) end
      return took and true or false
    end
  end
  -- A command whose message goes only when the mover took it.
  local function sent(verb, arg, move)
    return command(function(id)
      local took = host.mover(id, verb, arg)
      return took, took and move or nil
    end)
  end
  A.StartMovingForward = sent('startMove', 1, 'startForward')
  A.StartMovingBackward = sent('startMove', 0, 'startBackward')
  A.StopMoving = sent('stopMove', nil, 'stop')
  A.StartStrafingLeft = sent('startStrafe', 1, 'startStrafeLeft')
  A.StartStrafingRight = sent('startStrafe', 0, 'startStrafeRight')
  A.StopStrafing = sent('stopStrafe', nil, 'stopStrafe')
  A.Jump = sent('jump', nil, 'jump')
  -- The turns' messages go whatever the mover did.
  A.StartTurningLeft = command(function(id)
    host.mover(id, 'startTurn', 1)
    return true, 'startTurnLeft'
  end)
  A.StartTurningRight = command(function(id)
    host.mover(id, 'startTurn', 0)
    return true, 'startTurnRight'
  end)
  A.StopTurning = command(function(id) return host.mover(id, 'stopTurn'), 'stopTurn' end)
  -- The pitch commands act only while swimming, and animate nothing.
  local function pitch(up)
    return command(function(id)
      local swimming = has(host.moverState(id).flags, FLAG.SWIMMING)
      host.mover(id, 'startPitch', up)
      return swimming
    end)
  end
  A.StartPitchingUp = pitch(1)
  A.StartPitchingDown = pitch(0)
  A.StopPitching = command(function(id) return host.mover(id, 'stopPitch') end)

  -- The server's move (SMSG_MONSTER_MOVE, OnMonsterMove 0x006018F0): the mover's path, or its spline
  -- done at once, then the animation picked again (UpdateBaseAnimation 0x005FD9E0).
  function A:MoveTo(x, y, z, facing)
    local a = state(self)
    if not a then return end
    numbers('MoveTo', 'Usage: self:MoveTo(x, y, z [, facing])', 2, x, y, z)
    if not a.mover then return end
    advance(self)
    local faces = isNumber(facing)
    if not host.mover(a.mover, 'moveTo', tonumber(x), tonumber(y), tonumber(z),
      faces and tonumber(facing) or nil) then
      a.movesFinished = a.movesFinished + 1
    end
    repick(self)
  end

  -- A server's knockback (Unit::KnockBackFrom): away from the source, or the facing turned half a
  -- circle on it; the vertical speed negated into the client's down-positive fall speed; a MoveTo
  -- ends, then the launch (0x006179C0) and its Fall. False without the mover.
  function A:KnockBack(fromX, fromY, horizontal, vertical)
    local a = state(self)
    if not a then return end
    numbers('KnockBack', 'Usage: self:KnockBack(fromX, fromY, horizontalSpeed, verticalSpeed)', 2,
      fromX, fromY, horizontal, vertical)
    if not a.mover then return false end
    advance(self)
    local b = bodyOf(a)
    local dx, dy = b.x - tonumber(fromX), b.y - tonumber(fromY)
    local angle = (dx == 0 and dy == 0) and b.facing + PI or math.atan2(dy, dx)
    host.mover(a.mover, 'clearSpline')
    host.mover(a.mover, 'knockBack', cos(angle), sin(angle), tonumber(horizontal), -tonumber(vertical))
    onMove(self, 'knockBack')
    return true
  end

  -- MSG_MOVE_SET_WALK_MODE and MSG_MOVE_SET_RUN_MODE: the run mode, which a moving body animates.
  function A:SetWalking(walking)
    local a = state(self)
    if not a or not a.mover then return end
    advance(self)
    host.mover(a.mover, 'clearSpline')
    host.mover(a.mover, 'setRunMode', walking and 0 or 1)
    onMove(self, walking and 'walkMode' or 'runMode')
  end
  function A:IsWalking()
    local a = state(self)
    if a then return a.mover ~= nil and has(bodyOf(a).flags, FLAG.WALK) end
  end
  function A:IsSwimming()
    local a = state(self)
    if a then return a.mover ~= nil and has(bodyOf(a).flags, FLAG.SWIMMING) end
  end
  -- In the air: true and how fast it rises (negative falling); else false.
  function A:IsFalling()
    local a = state(self)
    if not a then return end
    local b = a.mover and bodyOf(a)
    if not b or not has(b.flags, FLAG.FALLING) then return false end
    return true, -b.fallSpeedNow
  end

  local SPEED_NAMES = idSet({ 'walk', 'run', 'runBack', 'swim', 'swimBack', 'turn' })
  local USAGE_SET_SPEED = 'Usage: self:SetMovementSpeed("walk", "run", "runBack", "swim", "swimBack" or '
    .. '"turn", speed)'
  local function speedName(v) return isString(v) and SPEED_NAMES[tostring(v)] and tostring(v) end
  -- A server's speed change (the spline forms of SMSG_SPLINE_SET_*_SPEED): the setter at once, then
  -- the animation picked again, so a moving body takes the new speed's animation and rate. A MoveTo
  -- keeps the speed it started with.
  function A:SetMovementSpeed(name, speed)
    local a = state(self)
    if not a then return end
    local which = speedName(name)
    if not which then fail(2, 'SetMovementSpeed', USAGE_SET_SPEED) end
    if not (isNumber(speed) and tonumber(speed) > 0) then fail(3, 'SetMovementSpeed', USAGE_SET_SPEED) end
    if not a.mover then return end
    advance(self)
    if host.moverSpeed(a.mover, which, tonumber(speed)) then repick(self) end
  end
  function A:GetMovementSpeed(name)
    local a = state(self)
    if not a then return end
    local which = speedName(name)
    if not which then
      fail(2, 'GetMovementSpeed', 'Usage: self:GetMovementSpeed("walk", "run", "runBack", "swim", '
        .. '"swimBack" or "turn")')
    end
    if a.mover then return host.moverSpeed(a.mover, which) end
  end

  -- The pivot height the world's follow camera eases to for its target (BuildPivotHeights
  -- 0x0050CA90): the mouth's height (attachment 17) plus 7/72 yard, or 0.9 of the collision box's
  -- height, times the scale; near lowered by how much lower the stand state's animation reaches than
  -- Stand, swimming by Swim's; the swimming one for a swimmer, else near under 1.8315 yards, else far
  -- (ArmPivotHeight 0x0050F880); each kept from 5/6 to 15 yards. The animation the actor plays stands
  -- in for a unit's stand state, which cameraHeightIgnoreStandState ignores.
  local STANCE_ANIMATIONS = idSet({ 97, 100, 102, 103, 104, ANIM.DEAD, 115 })
  local PIVOT = { lift = 7 / 72, min = 5 / 6, max = 15, nearDistance = 1.8315 }
  function A:GetCameraPivotHeight(distance)
    local a = state(self)
    if not a then return end
    numbers('GetCameraPivotHeight', 'Usage: self:GetCameraPivotHeight(distance)', 2, distance)
    if not (a.model and a.loaded) then return end
    local facts, scale = a.facts, a.scale
    local stance = STANCE_ANIMATIONS[a.animation] and a.animation or ANIM.STAND
    if (tonumber((GetCVar('cameraHeightIgnoreStandState'))) or 0) ~= 0 then stance = ANIM.STAND end
    local base
    if facts.mouth then
      base = (facts.mouth + PIVOT.lift) * scale
    else
      local c = facts.collision or { 0, 0, 0, 0, 0, 0 }
      base = (c[6] - c[3]) * scale * 0.9
    end
    local near, far, swim = base, base, base
    local function top(animation)
      local box = sequenceOf(a, animation).box
      return (box and box[6] or 0) * scale
    end
    if not sequenceOf(a, stance) then stance = ANIM.STAND end
    if sequenceOf(a, ANIM.STAND) then
      local standTop = top(ANIM.STAND)
      if sequenceOf(a, ANIM.SWIM) then swim = swim - (standTop - top(ANIM.SWIM)) end
      near = near - (standTop - top(stance))
    end
    local height
    if a.mover and has(bodyOf(a).flags, FLAG.SWIMMING) then
      height = swim
    elseif tonumber(distance) < PIVOT.nearDistance then
      height = near
    else
      height = far
    end
    if height < PIVOT.min then return PIVOT.min end
    if height < PIVOT.max then return height end
    return PIVOT.max
  end
end

function A:Show() if state(self) then setShown(self, true) end end
function A:Hide() if state(self) then setShown(self, false) end end
function A:SetShown(shown) if state(self) then setShown(self, shown and true or false) end end
function A:IsShown()
  local a = state(self)
  if a then return a.shown end
end
function A:IsVisible()
  local a = state(self)
  if a then return a.shown and sceneOf(self):IsVisible() and true or false end
end

-- A loaded model shown at an alpha of 0.01 or more fades over 2 seconds of the scene's clock;
-- any other hides at once.
function A:FadeOut()
  local a = state(self)
  if not a or not a.shown or a.fadingOut then return end
  if not a.loaded or a.alpha * frameAlpha(sceneOf(self)) < 0.01 then
    setShown(self, false)
    return
  end
  a.fadingOut = true
  a.fadeStart = scene(sceneOf(self)).clockMs
end
function A:IsFadingOut()
  local a = state(self)
  if a then return a.fadingOut and true or false end
end

-- An animation ID read as a uint16; one at or past 1866 changes nothing.
function A:SetAnimation(animation, variation, speed, offset)
  local a = state(self)
  if not a then return end
  if not isNumber(animation) then
    methodError(SO.displayName(self), 'SetAnimation', 'Invalid animation type used')
  end
  local usage = 'Usage: self:SetAnimation(animation [, variation, animSpeed, animOffsetSeconds])'
  if speed ~= nil and not isNumber(speed) then fail(4, 'SetAnimation', usage) end
  if offset ~= nil and not isNumber(offset) then fail(5, 'SetAnimation', usage) end
  local id = truncate(tonumber(animation))
  id = id - floor(id / 65536) * 65536
  if id >= ANIMATION_END then return end
  a.animation = id
  a.variation = isNumber(variation) and truncate(tonumber(variation)) or -1
  a.animSpeed = speed ~= nil and tonumber(speed) or 1
  a.animOffset = offset ~= nil and tonumber(offset) or 0
  a.gameObjectAnim = -1
  playAnimation(self)
end
function A:GetAnimation()
  local a = state(self)
  if a then return a.animation end
end
-- Retail pushes the variation unsigned: -1 reads 4294967295.
function A:GetAnimationVariation()
  local a = state(self)
  if not a then return end
  if a.variation < 0 then return a.variation + 4294967296 end
  return a.variation
end
-- Deviation: kept for the next animation; the renderer starts every animation at once.
function A:SetAnimationBlendOperation(blend)
  local a = state(self)
  if not a then return end
  local usage = 'Usage: self:SetAnimationBlendOperation(blendOp)'
  if not isNumber(blend) then fail(2, 'SetAnimationBlendOperation', usage) end
  local v = truncate(tonumber(blend))
  if not (v >= 0 and v <= 1) then fail(2, 'SetAnimationBlendOperation', usage) end
  a.blend = v
end
function A:GetAnimationBlendOperation()
  local a = state(self)
  if a then return a.blend end
end

-- The pause is the model's: an actor without one does not change.
function A:SetPaused(paused, affectsGlobalPause)
  local a = state(self)
  if not a then return end
  paused = bool(paused, 2, 'SetPaused', 'Usage: self:SetPaused(paused [, affectsGlobalPause])')
  if not a.model then return end
  a.paused = paused
  if affectsGlobalPause == nil or affectsGlobalPause then a.globalPaused = paused end
end
function A:GetPaused()
  local a = state(self)
  if not a then return end
  return a.model ~= nil and a.paused, a.model ~= nil and a.globalPaused
end

-- The actor's one kit: the old kit's effects go first, the new one's show once the model has
-- loaded.
function A:SetSpellVisualKit(kit, oneShot)
  local a = state(self)
  if not a then return end
  local id = 0
  if kit ~= nil then
    id = integer(kit, 2, 'SetSpellVisualKit', 'Usage: self:SetSpellVisualKit([spellVisualKitID, oneShot])')
  end
  if id < 0 then id = id + 4294967296 end
  Fx.setKit(self, id, oneShot and true or false)
end
function A:GetSpellVisualKit()
  local a = state(self)
  if a then return a.spellVisualKit end
end
-- 1.12 has no animation kits: the kit is read and nothing plays.
function A:PlayAnimationKit(kit)
  if not state(self) then return end
  integer(kit, 2, 'PlayAnimationKit', 'Usage: self:PlayAnimationKit(animationKit [, isLooping])')
end
function A:StopAnimationKit() state(self) end
-- 1.12 units have no sheathe categories: every hand takes its own sheath point.
function A:UseUnitSheatheCategory(use)
  local a = state(self)
  if not a then return end
  a.useUnitSheatheCategory = bool(use, 2, 'UseUnitSheatheCategory',
    'Usage: self:UseUnitSheatheCategory(useCategory)')
end
---------------------------------------------------------------------------------------------------
-- Game objects (`model/SceneGameObject.cpp`)
---------------------------------------------------------------------------------------------------

-- A family A handler's animation state (0..12) and the animation each plays: 1.12's table at
-- 0x8607e4 (Spawn, Closed, Open, Opened, Close, Destroy, Destroyed, Rebuild, ...).
local GO_STATE_ANIMS = { [0] = 145, 147, 148, 149, 146, 150, 151, 152, 153, 154, 155, 156, 157 }
local GO_CLOSED, GO_OPENING, GO_OPENED, GO_CLOSING = 1, 2, 3, 4
local GO_DESTROYING, GO_DESTROYED, GO_REBUILDING = 5, 6, 7
local ANIM_CLOSE, ANIM_CLOSED, ANIM_OPEN, ANIM_OPENED = 146, 147, 148, 149
local ANIM_DESTROY, ANIM_DESTROYED = 150, 151

-- The state a moving one leads to when it ends, else nil.
local GO_END_OF = { [GO_OPENING] = GO_OPENED, [GO_CLOSING] = GO_CLOSED, [GO_REBUILDING] = GO_CLOSED,
  [GO_DESTROYING] = GO_DESTROYED }

local function firstSequence(facts, animation)
  for i = 1, getn(facts.sequences) do
    if facts.sequences[i].id == animation then return facts.sequences[i] end
  end
end

-- The animation and speed the state plays: its table entry, or, on a loaded model without it,
-- the fallback 1.12's PlayAnimatedHandlerState (0x5f3930) takes, some held still at speed 0.
local function gameObjectAnimation(a)
  local anim = GO_STATE_ANIMS[a.gameObjectAnim]
  if not a.loaded or firstSequence(a.facts, anim) then return anim, 1 end
  local function has(id) return firstSequence(a.facts, id) ~= nil end
  if anim == ANIM_CLOSE then
    if not has(ANIM_OPEN) then return ANIM_CLOSED, 1 end
  elseif anim == ANIM_CLOSED then
    if not has(ANIM_CLOSE) then
      if has(ANIM_OPEN) then return ANIM_OPEN, 0 end
      return 0, 1
    end
  elseif anim == ANIM_OPEN then
    if not has(ANIM_CLOSE) then
      if has(ANIM_DESTROY) then return ANIM_DESTROY, 1 end
      return ANIM_OPENED, 1
    end
  elseif anim == ANIM_OPENED then
    if not has(ANIM_OPEN) then
      if has(ANIM_CLOSE) then return ANIM_CLOSE, 0 end
      return ANIM_DESTROYED, 1
    end
  end
  return anim, 1
end

-- `GameObjects::Play`: the state's animation from its start; a moving state that ended before
-- its model loaded is at its end now.
function playGameObject(actor)
  local a = S[actor]
  if not a.model or not GO_STATE_ANIMS[a.gameObjectAnim] then return end
  local anim, speed = gameObjectAnimation(a)
  local clock = scene(sceneOf(actor)).clockMs
  local offset = 0
  local finish = GO_END_OF[a.gameObjectAnim]
  if a.loaded and finish then
    offset = clock - a.gameObjectAnimStart
    local seq = firstSequence(a.facts, anim)
    local length = seq and seq.ms or 0
    if offset >= length then
      a.gameObjectAnim = finish
      a.gameObjectAnimStart = a.gameObjectAnimStart + length
      anim, speed = gameObjectAnimation(a)
      offset = 0
    end
  end
  a.animation, a.variation, a.animSpeed, a.animOffset = anim, -1, speed, offset / 1000
  playAnimation(actor)
end

-- `GameObjects::FollowOn`: a moving state whose animation ended goes on to its end state.
function gameObjectFollowOn(actor)
  local a = S[actor]
  local finish = a.gameObjectAnim >= 0 and GO_END_OF[a.gameObjectAnim]
  if not finish then return false end
  a.gameObjectAnim = finish
  a.gameObjectAnimStart = scene(sceneOf(actor)).clockMs
  playGameObject(actor)
  return true
end

-- A GameObjectDisplayInfo's model; a display without one, or a map object, leaves the old model.
function A:SetModelByGameObjectDisplayID(display)
  if not state(self) then return end
  numbers('SetModelByGameObjectDisplayID',
    'Usage: self:SetModelByGameObjectDisplayID(gameObjectDisplayID)', 2, display)
  local id = truncate(tonumber(display))
  if id < 0 then id = id + 4294967296 end
  local path = id > 0 and id <= 4294967295 and host.gameObjectModel(id)
  if not path or path == '' or isWmo(path) then return false end
  setModel(self, { kind = 'path', path = path, facts = path })
  return true
end

-- GAMEOBJECT_STATE's animation (`GameObjects::SetState`, 1.12's 0x5f3cb0): to 0 (open) from 1
-- opens first, to 1 (closed) from 0 closes and from 2 rebuilds first, to 2 (destroyed) from 1
-- is destroyed first; any other change goes straight to the end state.
function A:SetGameObjectState(goState, previous)
  local a = state(self)
  if not a then return end
  numbers('SetGameObjectState', 'Usage: self:SetGameObjectState(state [, previousState])', 2, goState)
  previous = isNumber(previous) and truncate(tonumber(previous)) or -1
  goState = truncate(tonumber(goState))
  local anim
  if goState == 0 then
    anim = previous == 1 and GO_OPENING or GO_OPENED
  elseif goState == 1 then
    anim = (previous == 0 and GO_CLOSING) or (previous == 2 and GO_REBUILDING) or GO_CLOSED
  elseif goState == 2 then
    anim = previous == 1 and GO_DESTROYING or GO_DESTROYED
  else
    return
  end
  a.gameObjectAnim = anim
  a.gameObjectAnimStart = scene(sceneOf(self)).clockMs
  playGameObject(self)
end

---------------------------------------------------------------------------------------------------
-- Stored state: the unit-ish flags, transmog and dress switches
---------------------------------------------------------------------------------------------------

-- A required boolean setter and its getter.
local function flag(field, method, usage)
  return function(actor, value)
    local a = state(actor)
    if a then a[field] = bool(value, 2, method, usage) end
  end, function(actor)
    local a = state(actor)
    if a then return a[field] end
  end
end
-- Deviation: kept and read back; the actor has no transmog appearances to choose among (1.12
-- has none), as in the DLL.
A.SetUseTransmogSkin, A.GetUseTransmogSkin = flag('useTransmogSkin', 'SetUseTransmogSkin',
  'Usage: self:SetUseTransmogSkin(use)')
A.SetUseTransmogChoices, A.GetUseTransmogChoices = flag('useTransmogChoices',
  'SetUseTransmogChoices', 'Usage: self:SetUseTransmogChoices(use)')
A.SetObeyHideInTransmogFlag, A.GetObeyHideInTransmogFlag = flag('obeyHideInTransmogFlag',
  'SetObeyHideInTransmogFlag', 'Usage: self:SetObeyHideInTransmogFlag(obey)')
A.SetAutoDress, A.GetAutoDress = flag('autoDress', 'SetAutoDress', 'Usage: self:SetAutoDress(autoDress)')
-- A try-on picks its hand each time: nothing to reset.
function A:ResetNextHandSlot() end

-- The creature whose record (type flag 0x8, no wound animation) the wound and parry
-- animations ask.
function A:SetCreatureID(creatureID)
  local a = state(self)
  if not a then return end
  numbers('SetCreatureID', 'Usage: self:SetCreatureID(creatureID)', 2, creatureID)
  local id = truncate(tonumber(creatureID))
  a.creatureID = id > 0 and id or 0
end
function A:SetAttacking(attacking)
  local a = state(self)
  if a then a.attacking = attacking and true or false end
end
function A:SetMoving(moving)
  local a = state(self)
  if a then a.moving = moving and true or false end
end
-- Deviation: kept and read back; the actor's model events play no sounds (off by default, and no
-- addon of ClassicAPI's or pfUI's switches it on).
function A:SetPlayAnimationSounds(enabled)
  local a = state(self)
  if a then a.playAnimationSounds = enabled and true or false end
end
function A:GetPlayAnimationSounds()
  local a = state(self)
  if a then return a.playAnimationSounds end
end

-- The mount's CreatureDisplayInfo scale (1 for a file); the rider is checked, not read.
function A:CalculateMountScale(rider)
  local a = state(self)
  if not a then return end
  if not isActor(rider) then
    fail(2, 'CalculateMountScale', 'Usage: local scale = self:CalculateMountScale(rider)')
  end
  return a.displayScale
end

---------------------------------------------------------------------------------------------------
-- Highlight, name, selection circle, ground reticle, shadow
---------------------------------------------------------------------------------------------------

local HIGHLIGHT_KINDS = { target = 1, mouseover = 2 }

-- The model's emissive is the scene light's ambient while any reason is set (the world's
-- SetHighlight 0x614550); the renderer adds it through the model shader's highlight bit.
function A:SetHighlight(kind, highlighted)
  local a = state(self)
  if not a then return end
  local bit = type(kind) == 'string' and HIGHLIGHT_KINDS[kind]
  if not bit then
    fail(2, 'SetHighlight', 'Usage: self:SetHighlight("target" or "mouseover", highlighted)')
  end
  local has = mod(floor(a.highlightBits / bit), 2) == 1
  if highlighted then
    if not has then a.highlightBits = a.highlightBits + bit end
  elseif has then
    a.highlightBits = a.highlightBits - bit
  end
end
function A:IsHighlighted(kind)
  local a = state(self)
  if not a then return end
  local bit = type(kind) == 'string' and HIGHLIGHT_KINDS[kind]
  if bit then return mod(floor(a.highlightBits / bit), 2) == 1 end
  return a.highlightBits ~= 0
end

-- 3.80.2's colour byte for the name and circle: clamped to [0, 1], NaN to 1.
local function nameByte(c)
  c = tonumber(c)
  if c ~= c then c = 1 elseif c < 0 then c = 0 elseif c > 1 then c = 1 end
  return floor(c * 255 + 0.5)
end

-- The name draws above the model in the world's unit name font, as the world's names
-- (`UpdatePlate`, 0x006C6E90).
-- Deviation: the name stands where the scene last drew its point, a frame behind the pose.
function A:SetNameText(text, r, g, b)
  local a = state(self)
  if not a then return end
  local usage = 'Usage: self:SetNameText(text [, colorR, colorG, colorB])'
  if not isString(text) then fail(2, 'SetNameText', usage) end
  local colored = isNumber(r)
  if colored then numbers('SetNameText', usage, 3, r, g, b) end
  text = tostring(text)
  if text == '' then
    a.nameText = ''
    return
  end
  a.nameText = text
  if colored then
    a.nameColor = { nameByte(r), nameByte(g), nameByte(b) }
  else
    a.nameColor = { 255, 255, 255 }
  end
end
function A:ClearNameText()
  local a = state(self)
  if a then a.nameText = '' end
end
function A:GetNameText()
  local a = state(self)
  if not a or a.nameText == '' then return end
  local c = a.nameColor
  return a.nameText, c[1] / 255, c[2] / 255, c[3] / 255
end

-- The circle lies at the feet, r = the unit's selection radius times the scale, added by its
-- alpha in UnitSelectTexture turned to the camera, as the world's (0x00608E00); not on a rider.
-- Deviation: a scene's ground is not drawn, so every mark (circle, reticle, shadow) lies flat at
-- the actor's feet as the DLL lays it in a scene without one; the circle's height ramp
-- (UnitSelectionRamp) is not applied.
function A:SetSelectionCircle(r, g, b, alpha)
  local a = state(self)
  if not a then return end
  numbers('SetSelectionCircle', 'Usage: self:SetSelectionCircle(colorR, colorG, colorB [, a])', 2,
    r, g, b)
  a.selection = { nameByte(r), nameByte(g), nameByte(b), isNumber(alpha) and nameByte(alpha) or 255 }
  a.selectionShown = true
end
function A:ClearSelectionCircle()
  local a = state(self)
  if a then a.selectionShown = false end
end
function A:GetSelectionCircle()
  local a = state(self)
  if not a or not a.selectionShown then return end
  local c = a.selection
  return c[1] / 255, c[2] / 255, c[3] / 255, c[4] / 255
end

-- The reticle's radius; 0 draws the world's default.
local RETICLE_RADIUS = 1.3888889
-- The reticle lies at the actor's position, the in-range or out-of-range spell shadow, as the
-- world's ground-target reticle (0x004837B0).
function A:SetGroundReticle(radius, valid)
  local a = state(self)
  if not a then return end
  local r = tonumber(radius)
  if not (r and r >= 0) then
    fail(2, 'SetGroundReticle', 'Usage: self:SetGroundReticle(radius [, valid])')
  end
  a.reticleRadius = r
  a.reticleValid = valid == nil or (valid and true or false)
  a.reticleShown = true
end
function A:ClearGroundReticle()
  local a = state(self)
  if a then a.reticleShown = false end
end
function A:GetGroundReticle()
  local a = state(self)
  if not a or not a.reticleShown then return end
  return a.reticleRadius > 0 and a.reticleRadius or RETICLE_RADIUS, a.reticleValid
end

-- The world's blob shadow (0x006D7920) under the Stand box, only while shadowLOD is 1; not on a
-- rider. The multiply is drawn as black at alpha 1 - texel, which leaves the same pixels.
function A:SetShadowShown(shown)
  local a = state(self)
  if a then a.shadowShown = shown and true or false end
end
function A:IsShadowShown()
  local a = state(self)
  if a then return a.shadowShown end
end
---------------------------------------------------------------------------------------------------
-- Attachments: a mount's seat (`Mount`, 0x00607A00) and ClassicAPI's attach on any point
---------------------------------------------------------------------------------------------------

-- `a.seat` names the actor a model hangs on and the attachment; the scene then places the actor
-- relative to that point, posed as the parent's model animates.
local ANIM_MOUNT = 91
local PLAYER_NAME, PLAYER_NAME_MOUNTED = 18, 29
local NAME_HEIGHT_FACTOR = 1.25

-- `M2::CanAttach`: both models exist and the parent is neither the child nor hangs below it.
local function canAttach(child, parent)
  if not (S[child].model and S[parent].model) then return false end
  local m = parent
  while m do
    if m == child then return false end
    local seat = S[m].seat
    m = seat and seat.actor
  end
  return true
end

-- An id as the engine's `uint32_t` cast reads it.
local function u32(n)
  n = mod(n, 4294967296)
  if n < 0 then n = n + 4294967296 end
  return n
end

local function seat(child, parent, attachment)
  S[child].seat = { actor = parent, attachment = attachment }
end

-- A model that goes leaves its seat, and the model's destructor detaches every child.
unseatAround = function(actor)
  S[actor].seat = nil
  for _, other in ipairs(scene(sceneOf(actor)).actors) do
    local s = S[other].seat
    if s and s.actor == actor then S[other].seat = nil end
  end
end

-- The rider, else the usage error.
local function riderArg(rider, method, usage)
  if not isActor(rider) then fail(2, method, usage) end
  return rider
end

-- 3.80.2's: the animation a number below 1866, 0 standing for Mount; the kit always set, 0
-- clearing the rider's. 1.12 seats only a rider of the same scene whose model the mount can hold.
local USAGE_MOUNT = 'Usage: local success = self:AttachToMount(rider, animation [, spellKitVisualID])'
function A:AttachToMount(rider, animation, kit)
  if not state(self) then return end
  riderArg(rider, 'AttachToMount', USAGE_MOUNT)
  numbers('AttachToMount', USAGE_MOUNT, 3, animation)
  local anim = truncate(tonumber(animation))
  if not (anim >= 0 and anim < ANIMATION_END) then fail(3, 'AttachToMount', USAGE_MOUNT) end
  local kitID = 0
  if kit ~= nil then kitID = integer(kit, 4, 'AttachToMount', USAGE_MOUNT) end
  local seated = sceneOf(rider) == sceneOf(self) and canAttach(rider, self)
  if seated then
    local r = S[rider]
    seat(rider, self, 0)
    r.animation = anim ~= 0 and anim or ANIM_MOUNT
    playAnimation(rider)
    if kitID < 0 then kitID = kitID + 4294967296 end
    Fx.setKit(rider, kitID, false)
  end
  return seated
end

-- The rider off whatever it sits on, true when the rider and both models exist.
function A:DetachFromMount(rider)
  local m = state(self)
  if not m then return end
  riderArg(rider, 'DetachFromMount', 'Usage: local success = self:DetachFromMount(rider)')
  local detached = m.model ~= nil and S[rider].model ~= nil
  if detached then S[rider].seat = nil end
  return detached
end

-- AttachToMount on any attachment, from the child's side, without a seat animation. An id the
-- parent's model lacks hangs the child at the parent's origin.
local USAGE_ATTACH = 'Usage: self:AttachToActor(parent, attachmentID)'
function A:AttachToActor(parent, attachment)
  if not state(self) then return end
  if not isActor(parent) then fail(2, 'AttachToActor', USAGE_ATTACH) end
  numbers('AttachToActor', USAGE_ATTACH, 3, attachment)
  local attached = sceneOf(parent) == sceneOf(self) and canAttach(self, parent)
  if attached then seat(self, parent, u32(truncate(tonumber(attachment)))) end
  return attached
end

function A:DetachFromActor()
  local a = state(self)
  if not a then return end
  local attached = a.model ~= nil and a.seat ~= nil
  if attached then a.seat = nil end
  return attached
end

-- The model and every parent it hangs on loaded.
local function chainLoaded(actor)
  local m = actor
  while m do
    if not (S[m].model and S[m].loaded) then return false end
    local s = S[m].seat
    m = s and s.actor
  end
  return true
end

-- The engine's GetAttachmentPosition: the point in scene units, off the bones of the frame the
-- scene last drew.
-- Deviation: the point answers once the scene has drawn the actor, a frame or more after its
-- file has loaded; nothing before.
function A:GetAttachmentPosition(id)
  local a = state(self)
  if not a then return end
  numbers('GetAttachmentPosition', 'Usage: self:GetAttachmentPosition(attachmentID)', 2, id)
  if not chainLoaded(self) then return end
  return host.attachmentPoint(sceneOf(self), a.id, u32(truncate(tonumber(id))))
end

-- The model's base matrix translation (`Actor::Place`): the origin, then the useCenterForOrigin
-- shift turned by yaw, pitch and roll at the drawn scale.
baseTranslation = function(b)
  local s = b.scale
  local x, y, z = 0, 0, 0
  if b.loaded then
    if b.useCenter[1] then x = -b.origin[1] end
    if b.useCenter[2] then y = -b.origin[2] end
    if b.useCenter[3] then z = -b.origin[3] end
  end
  local c, n = cos(b.roll), sin(b.roll)
  y, z = y * c - z * n, y * n + z * c
  c, n = cos(b.pitch), sin(b.pitch)
  x, z = x * c + z * n, z * c - x * n
  c, n = cos(b.yaw), sin(b.yaw)
  x, y = x * c - y * n, x * n + y * c
  return b.position[1] * s + x * s, b.position[2] * s + y * s, b.position[3] * s + z * s
end

-- GetNamePosition (0x00608640): a seated actor's name is its mount's PlayerNameMounted point,
-- else the model's PlayerName; without the point, 1.25 times the scaled box height above the
-- model's base.
-- Deviation: a point the scene has not drawn yet reads as missing.
namePosition = function(actor)
  local a = S[actor]
  if not a.model or not a.loaded then return end
  local body = a.seat and a.seat.actor or actor
  local b = S[body]
  local id = a.seat and PLAYER_NAME_MOUNTED or PLAYER_NAME
  if b.loaded then
    local x, y, z = host.attachmentPoint(sceneOf(actor), b.id, id)
    if x then return x, y, z end
  end
  if not (b.loaded and b.facts) then return end
  local box = b.facts.box
  local x, y, z = baseTranslation(b)
  return x, y, b.scale * (box[6] - box[3]) * NAME_HEIGHT_FACTOR + z
end
function A:GetNamePosition()
  if state(self) then return namePosition(self) end
end

function A:IsGeoReady()
  local a = state(self)
  if not a then return end
  return a.model ~= nil and host.geoReady(sceneOf(self), a.id) and true or false
end

---------------------------------------------------------------------------------------------------
-- Dressing (`model/Outfit.cpp`, `model/TryOn.cpp`)
---------------------------------------------------------------------------------------------------

-- The worn list is by inventory slot (1..19): `{ item, enchant }`; `looks` the drawn piece of each,
-- `{ item, display, invType }`, resolved off the item's record. A unit copy draws as the unit
-- until a verb changes what it wears; then, and for a `SetModelByCharacterAppearance` body, the
-- outfit is assembled as the dressing room's look.
-- Deviation: weapons are drawn in the hands, as the dressing room shows them: the sheathe state,
-- the sheathe categories and a sheathed ranged weapon's sheath point are kept, not drawn, and a
-- ranged weapon shows only while ranged-drawn (`SetSheatheState(2)`); item enchant glows are not
-- drawn on a dressed actor.
local ARMOR_SLOT_OF = { [1] = 1, [3] = 3, [4] = 4, [5] = 5, [20] = 5, [6] = 6, [7] = 7, [8] = 8,
  [9] = 9, [10] = 10, [16] = 15, [19] = 19 }
local ARMOR_SLOTS = { [1] = true, [3] = true, [4] = true, [5] = true, [6] = true, [7] = true,
  [8] = true, [9] = true, [10] = true, [15] = true, [19] = true }
local RANGED_TYPES = { [15] = true, [25] = true, [26] = true }
local OFF_HAND_TYPES = { [14] = true, [22] = true, [23] = true }
local MAIN_HAND_TYPES = { [13] = true, [17] = true, [21] = true }
local INVTYPE_AMMO = 24
local TRY_ON_SUCCESS, TRY_ON_NOT_EQUIPPABLE, TRY_ON_PENDING = 0, 2, 3
local NAMED_HANDS = { mainhandslot = 16, secondaryhandslot = 17 }

-- `Actor::Dresses`: a character body (a player's copy or an appearance).
local function dresses(a) return a.body ~= nil end

-- The outfit the renderer assembles; nil while the actor shows the unit's own look.
function outfitView(a)
  if not a.body or not a.dressed then return nil end
  local b = a.body
  local o = { display = b.display, race = b.race, sex = b.sex, skin = b.skin, face = b.face,
    hairStyle = b.hairStyle, hairColor = b.hairColor, facialHair = b.facialHair }
  for slot = 1, 19 do
    local l = a.looks[slot]
    local held = slot >= 16
    if l and l.display > 0 and not (held and a.hideWeapons) and not (slot == 18 and not a.rangedDrawn) then
      o[slot] = { l.display, l.invType }
    end
  end
  return o
end

-- A worn piece's look, off its record once cached.
local function resolveLook(a, slot)
  local w = a.worn[slot]
  if not w or w[1] == 0 then return end
  local l = a.looks[slot]
  if l and l.item == w[1] then return end
  local display, invType = host.itemLook(w[1])
  if display == 'pending' then return end
  a.looks[slot] = { item = w[1], display = display or 0, invType = invType or 0 }
end

local function notEquippable()
  host.uiError(type(ERR_NOT_EQUIPPABLE) == 'string' and ERR_NOT_EQUIPPABLE
    or "You can't equip that item.")
end

local function clearSlot(a, slot)
  a.worn[slot], a.looks[slot] = nil, nil
end

-- `0x504bc0(main, off, dualWield)`: a one-hand main hand holds a shield or holdable beside it,
-- and a one-hand off hand under dual wield.
local function handsCoexist(main, off, dual)
  return (main == 13 or main == 21) and (off == 14 or off == 23 or (dual and (off == 13 or off == 22)))
end

-- An actor without a unit may always dual wield; a unit copy only as the player who can.
local function canDualWield(a)
  if not a.unitGuid then return true end
  return a.body and a.body.me and CanDualWield ~= nil and CanDualWield() and true or false
end

-- `TryOnReason`: what the actor can show of an item of this type.
local function tryOnReason(a, invType)
  if not a.model or a.model.kind == 'path' then return TRY_ON_NOT_EQUIPPABLE end
  if invType == INVTYPE_AMMO then return TRY_ON_SUCCESS end
  if ARMOR_SLOT_OF[invType] then
    return dresses(a) and TRY_ON_SUCCESS or TRY_ON_NOT_EQUIPPABLE
  end
  if RANGED_TYPES[invType] or OFF_HAND_TYPES[invType] or MAIN_HAND_TYPES[invType] then
    return TRY_ON_SUCCESS
  end
  return TRY_ON_NOT_EQUIPPABLE
end

-- `PutOn`: the piece in its slot; a held piece in the named hand, else by its type, the other
-- hand emptied when both cannot be held.
local function putOn(a, item, enchant, hand, display, invType)
  if invType == INVTYPE_AMMO then
    a.ammoDisplay = display
    return
  end
  local slot = RANGED_TYPES[invType] and 18 or ARMOR_SLOT_OF[invType]
  if not slot then
    if hand then
      slot = hand
    elseif invType == 13 then
      local main = a.looks[16]
      slot = (main and (main.invType == 13 or main.invType == 21) and canDualWield(a)) and 17 or 16
    elseif OFF_HAND_TYPES[invType] then
      slot = 17
    else
      slot = 16
    end
    local other = slot == 16 and 17 or 16
    local o = a.looks[other]
    if o then
      local main, off = invType, o.invType
      if slot == 17 then main, off = o.invType, invType end
      if not handsCoexist(main, off, canDualWield(a)) then clearSlot(a, other) end
    end
  end
  a.worn[slot] = { item, enchant }
  a.looks[slot] = { item = item, display = display, invType = invType }
  a.dressed = true
end

-- `TryOnItem`: the record read (a pending one queued, 3), the gate, then the piece on now, or
-- once the model has loaded.
-- Deviation: a recipe is tried on as itself, not as the item it makes.
local function tryOnItem(actor, item, enchant, hand, quiet)
  local a = S[actor]
  if not a.model then
    if not quiet then notEquippable() end
    return TRY_ON_NOT_EQUIPPABLE
  end
  if not (item >= 0 and item <= 4294967295) then item = 0 end
  local display, invType = host.itemLook(item)
  if display == 'pending' then
    tinsert(a.pendingTryOns, { item = item, enchant = enchant, hand = hand, quiet = quiet })
    return TRY_ON_PENDING
  end
  local reason = display and tryOnReason(a, invType) or TRY_ON_NOT_EQUIPPABLE
  if reason ~= TRY_ON_SUCCESS then
    if not quiet then notEquippable() end
    return reason
  end
  if not a.loaded then
    tinsert(a.pendingTryOns, { item = item, enchant = enchant, hand = hand, quiet = quiet })
  else
    putOn(a, item, enchant, hand, display, invType)
  end
  return TRY_ON_SUCCESS
end

-- The looks still to resolve and the try-ons that waited on a record or the load.
function settleOutfit(actor)
  local a = S[actor]
  for slot = 1, 19 do resolveLook(a, slot) end
  if a.pendingTryOns[1] and a.loaded then
    local queue = a.pendingTryOns
    a.pendingTryOns = {}
    for _, t in ipairs(queue) do tryOnItem(actor, t.item, t.enchant, t.hand, true) end
  end
end

local function undress(a, weapons)
  for slot = 1, 19 do
    if weapons or slot < 16 or slot == 19 then clearSlot(a, slot) end
  end
  if weapons then a.rangedDrawn = false end
  a.dressed = true
end

-- A unit copy (`SetUnitModel`): a player's copy dresses as the unit, its appearance and visible
-- items; with autoDress off it is undressed; a creature's copy shows the unit as it looks.
function dressAsUnit(actor, guid)
  local look = guid and host.unitLook(guid)
  local path, scale
  if look then path, scale = host.display(look.display) end
  if not path then return false end
  setModel(actor, { kind = 'unit', guid = guid, facts = path, path = '' }, scale, function(a)
    a.unitGuid = guid
    if not look.player then return end
    a.body = { display = look.display, race = look.race, sex = look.sex, skin = look.skin,
      face = look.face, hairStyle = look.hairStyle, hairColor = look.hairColor,
      facialHair = look.facialHair, me = look.me }
    for slot = 1, 19 do
      local w = look.worn[slot]
      if w and w[1] ~= 0 then a.worn[slot] = { w[1], w[2] } end
    end
    if not a.autoDress then undress(a, true) end
    a.dressed = not a.autoDress or a.hideWeapons
  end)
  return true
end

local function itemFromLink(link)
  local _, _, id, enchant = string.find(link, 'item:(%d+):?(%d*)')
  if id then return tonumber(id), tonumber(enchant) or 0 end
end

-- An item the player carries, by name: worn, then the bags.
local function itemByName(name)
  local function match(link)
    if not link then return end
    local _, _, linked = string.find(link, '%[(.-)%]')
    if linked and strlower(linked) == strlower(name) then return (itemFromLink(link)) end
  end
  for slot = 1, 19 do
    local id = match(GetInventoryItemLink('player', slot))
    if id then return id end
  end
  for bag = 0, 4 do
    for slot = 1, GetContainerNumSlots(bag) do
      local id = match(GetContainerItemLink(bag, slot))
      if id then return id end
    end
  end
end

-- Deviation: an enchant link ("enchant:") tries on nothing (the item its trade spell makes is
-- not resolved); it reads as not equippable.
function A:TryOn(link, hand, enchant)
  if not state(self) then return end
  local item, ench = 0, 0
  if type(link) == 'number' then
    item = truncate(link)
  elseif type(link) == 'string' and not string.find(link, 'enchant:', 1, true) then
    local id, e = itemFromLink(link)
    if id then
      item, ench = id, e
    elseif tonumber(link) then
      item = truncate(tonumber(link))
    else
      item = itemByName(link) or 0
    end
  end
  hand = type(hand) == 'string' and NAMED_HANDS[strlower(hand)] or nil
  if type(enchant) == 'number' then ench = truncate(enchant) end
  if item <= 0 then
    notEquippable()
    return TRY_ON_NOT_EQUIPPABLE
  end
  return tryOnItem(self, item, ench, hand, false)
end

function A:SetItemTransmogInfo(info, slots)
  if not state(self) then return end
  if type(info) ~= 'table' then
    fail(2, 'SetItemTransmogInfo', 'Usage: local result = self:SetItemTransmogInfo(transmogInfo [, '
      .. 'inventorySlots, ignoreChildItems])')
  end
  local item = tonumber(info.appearanceID) or 0
  local enchant = tonumber(info.illusionID) or 0
  item = item > 0 and truncate(item) or 0
  enchant = enchant > 0 and truncate(enchant) or 0
  local hand = (slots == 16 or slots == 17) and slots or nil
  if item == 0 then return TRY_ON_NOT_EQUIPPABLE end
  local reason = tryOnItem(self, item, enchant, hand, true)
  if reason == TRY_ON_SUCCESS or reason == TRY_ON_PENDING then return 0 end
  return TRY_ON_NOT_EQUIPPABLE
end

-- An `ItemTransmogInfoMixin` object as the DLL builds one: the mixin's keys copied, no
-- metatable.
local function transmogInfo(item, enchant, secondary)
  local mixin = rawget(_G, 'ItemTransmogInfoMixin')
  if type(mixin) ~= 'table' then
    error('unable to find mixin or metatable (ItemTransmogInfoMixin)', 0)
  end
  local t = {}
  for k, v in pairs(mixin) do t[k] = v end
  t.appearanceID, t.secondaryAppearanceID, t.illusionID = item, secondary or 0, enchant
  return t
end

function A:GetItemTransmogInfo(slot)
  local a = state(self)
  if not a then return end
  slot = integer(slot, 2, 'GetItemTransmogInfo',
    'Usage: local itemTransmogInfo = self:GetItemTransmogInfo(inventorySlots)')
  if not a.model or slot < 1 or slot > 19 then return end
  local w = a.worn[slot]
  if not w or (w[1] == 0 and w[2] == 0) then return end
  return transmogInfo(w[1], w[2])
end

function A:GetItemTransmogInfoList()
  local a = state(self)
  if not a then return end
  local list = {}
  for slot = 1, 19 do
    local w = a.worn[slot] or { 0, 0 }
    list[slot] = transmogInfo(w[1], w[2], (slot == 16 and w[1] ~= 0) and -1 or 0)
  end
  return list
end

function A:Undress(weapons)
  local a = state(self)
  if not a or not a.model then return end
  undress(a, weapons == nil or (weapons and true or false))
end

function A:UndressSlot(slot)
  local a = state(self)
  if not a then return end
  numbers('UndressSlot', 'Usage: self:UndressSlot(inventorySlots)', 2, slot)
  slot = truncate(tonumber(slot))
  if slot == 18 or not a.model or not dresses(a) or slot < 1 or slot > 19 then return end
  clearSlot(a, slot)
  a.dressed = true
end

-- A unit copy dressed again as its unit; another player's loses hideWeapons.
function A:Dress()
  local a = state(self)
  if not a or not a.unitGuid then return end
  local guid, keep = a.unitGuid, a.autoDress
  if not (a.body and a.body.me) then a.hideWeapons = false end
  a.autoDress = true
  dressAsUnit(self, guid)
  a.autoDress = keep
end

-- The player's own piece of one slot, on the player's copy.
function A:DressPlayerSlot(slot)
  local a = state(self)
  if not a then return end
  numbers('DressPlayerSlot', 'Usage: self:DressPlayerSlot(invSlot)', 2, slot)
  slot = truncate(tonumber(slot))
  if not (a.body and a.body.me) or slot == 18 or slot < 1 or slot > 19 then return end
  local look = host.unitLook(a.unitGuid)
  local w = look and look.worn[slot]
  if w and w[1] ~= 0 then
    a.worn[slot] = { w[1], w[2] }
  else
    clearSlot(a, slot)
  end
  a.dressed = true
end

-- Armor slots show on a character body.
local function slotAllowed(method, usage)
  return function(actor, slot)
    local a = state(actor)
    if not a then return end
    numbers(method, usage, 2, slot)
    slot = truncate(tonumber(slot))
    return a.model ~= nil and ARMOR_SLOTS[slot] == true and dresses(a)
  end
end
A.IsSlotAllowed = slotAllowed('IsSlotAllowed', 'Usage: local allowed = self:IsSlotAllowed(inventorySlots)')
A.IsSlotVisible = slotAllowed('IsSlotVisible', 'Usage: local visible = self:IsSlotVisible(inventorySlots)')

-- A race's body with these appearance bytes, wearing nothing.
function A:SetModelByCharacterAppearance(appearance)
  if not state(self) then return end
  if type(appearance) ~= 'table' then
    fail(2, 'SetModelByCharacterAppearance',
      'Usage: local success = self:SetModelByCharacterAppearance(appearance)')
  end
  local function field(name)
    local v = tonumber(appearance[name]) or 0
    return v > 0 and truncate(v) or 0
  end
  local race, sex = field('raceID'), field('sex')
  local display = sex <= 1 and host.raceDisplay(race, sex)
  local path, scale
  if display then path, scale = host.display(display) end
  if not path then return false end
  setModel(self, { kind = 'outfit', display = display, facts = path, path = path }, scale, function(a)
    a.body = { display = display, race = race, sex = sex, skin = field('skin'), face = field('face'),
      hairStyle = field('hairStyle'), hairColor = field('hairColor'),
      facialHair = field('facialHair') }
    a.dressed = true
  end)
  return true
end

function A:SetSheathed(sheathed, hidden)
  local a = state(self)
  if not a then return end
  a.sheathed = bool(sheathed, 2, 'SetSheathed', 'Usage: self:SetSheathed(sheathed [, hidden])')
  a.hideWeapons = hidden ~= nil and (hidden and true or false) or false
  a.rangedDrawn = false
  if a.body and a.hideWeapons then a.dressed = true end
end
function A:GetSheathed()
  local a = state(self)
  if a then return a.sheathed end
end
-- 2 draws the ranged weapon; 1 sheathes, anything else draws the melee pair.
function A:SetSheatheState(sheatheState)
  local a = state(self)
  if not a then return end
  numbers('SetSheatheState', 'Usage: self:SetSheatheState(state)', 2, sheatheState)
  local v = truncate(tonumber(sheatheState))
  if v == 2 then
    a.sheathed, a.rangedDrawn = false, true
  else
    a.sheathed, a.rangedDrawn = v ~= 1, false
  end
  if a.body and a.worn[18] then a.dressed = true end
end
function A:SetSheathedCategory(slots, category)
  local a = state(self)
  if not a then return end
  local usage = 'Usage: self:SetSheathedCategory(inventorySlots, category)'
  numbers('SetSheathedCategory', usage, 2, slots, category)
  local c = truncate(tonumber(category))
  if c ~= tonumber(category) or c < 0 or c > 3 then fail(3, 'SetSheathedCategory', usage) end
  slots = truncate(tonumber(slots))
  if slots == 16 or slots == 17 then a.sheatheCategory[slots] = c end
end

-- A held piece by its display: main hand, off hand or ranged; display 0 empties the slot.
-- Deviation: drawn on a character body only.
function A:SetHeldItem(slot, display, _, _, invType)
  local a = state(self)
  if not a then return end
  numbers('SetHeldItem', 'Usage: self:SetHeldItem(inventorySlot [, itemDisplayID, itemClass, '
    .. 'itemSubclass, inventoryType, sheatheType])', 2, slot)
  slot = truncate(tonumber(slot))
  if not (slot >= 16 and slot <= 18) then return end
  display = isNumber(display) and truncate(tonumber(display)) or 0
  clearSlot(a, slot)
  if display > 0 then
    a.worn[slot] = { 0, 0 }
    a.looks[slot] = { item = 0, display = display,
      invType = isNumber(invType) and truncate(tonumber(invType)) or 0 }
  end
  a.dressed = true
end
-- `SetPortraitTexture(texture)` (`Script_SetPortraitTexture`): the texture shows the portrait of
-- the actor's model, baked again when the model changes (`portraitDirty` from `SetModel`); the
-- bake waits for the model to load and the actor to be drawn, as the paint is where a changed
-- model rebinds here. A region the script points elsewhere since keeps what it was given.
-- Deviation: the app bakes the subject the model shows (a creature display, or the unit a copy was
-- made of, as that unit looks), not the actor's own copy: a file model and a body built from
-- appearance bytes show no portrait, and a unit copy the script re-dressed shows the unit's look.
do
  local USAGE = 'Usage: self:SetPortraitTexture(texture)'
  local function token(a)
    local m = a.model
    if not m then return nil end
    return host.portraitToken(m.kind, m.display, m.guid)
  end
  local function isTexture(v)
    if type(v) ~= 'table' or type(v.GetObjectType) ~= 'function' then return false end
    local ok, kind = pcall(v.GetObjectType, v)
    return ok and kind == 'Texture'
  end
  function A:SetPortraitTexture(texture)
    local a = state(self)
    if not a then return end
    if not isTexture(texture) then fail(2, 'SetPortraitTexture', USAGE) end
    a.portraits = a.portraits or setmetatable({}, { __mode = 'k' })
    local t = token(a)
    host.bindPortrait(texture, t)
    a.portraits[texture] = t or false
  end
  -- Each bound region still showing the actor's last subject moves to the current one.
  function Fx.refreshPortraits(a)
    local t = token(a)
    for texture, was in pairs(a.portraits) do
      if (was or nil) ~= t then
        local ok, bound = pcall(host.bindPortrait, texture, t, was or nil)
        if ok and bound then a.portraits[texture] = t or false else a.portraits[texture] = nil end
      end
    end
  end
end

SO.finish(Actor)

---------------------------------------------------------------------------------------------------
-- Scene methods
---------------------------------------------------------------------------------------------------

-- A ClassicAPI client has the type itself; here the frame is built as a Frame with this mixin
-- (`pfui_host::extra_scripts::define_types`).
BenillaModelSceneMixin = {}
local M = BenillaModelSceneMixin
local function isScene(v) return type(v) == 'table' and v.CreateActor == M.CreateActor end

-- An `<Actor>` template: its chain's mixins and key values, then the named node's keys, attributes
-- and scripts (Actor::LoadXml). OnLoad runs before the actor joins the scene.
local function loadTemplate(frame, actor, name)
  local t = host.template(frame, actor, name)
  if t.problem then
    methodError(frameName(frame), 'CreateActor', t.problem .. ' "' .. name .. '"')
  end
  local a = S[actor]
  if t.file and not isWmo(t.file) then
    setModel(actor, { kind = 'path', path = t.file, facts = t.file })
  end
  if t.scale then a.scale = t.scale > 0.01 and t.scale or 0.01 end
  if t.alpha then a.alpha = unit(t.alpha) end
  if t.desaturation then a.desaturation = unit(t.desaturation) end
  host.templateScripts(actor, name)
  SO.run(actor, 'onload', 0)
end

function M:CreateActor(name, template)
  local st = scene(self)
  local actor = newActor(self, isString(name) and tostring(name) or nil)
  if type(template) == 'string' then loadTemplate(self, actor, template) end
  tinsert(st.actors, actor)
  return actor
end
function M:GetNumActors() return getn(scene(self).actors) end
function M:GetActorAtIndex(index)
  local st = scene(self)
  if not isNumber(index) then methodError(frameName(self), 'GetActorAtIndex', 'Invalid index passed') end
  local actor = st.actors[truncate(tonumber(index))]
  if actor then return actor end
end
-- An actor of another scene leaves its list for this one's, its model cleared (OnModelCleared).
function M:TakeActor(actor)
  local st = scene(self)
  if not isActor(actor) or sceneOf(actor) == self then return end
  local old = sceneOf(actor)
  clearModel(actor)
  local from = scene(old)
  for i, v in ipairs(from.actors) do
    if v == actor then tremove(from.actors, i) break end
  end
  if from.listener == actor then from.listener = nil end
  S[actor].parent = self
  tinsert(st.actors, actor)
end

-- The camera ----------------------------------------------------------------------------------

function M:SetCameraPosition(x, y, z)
  local st = scene(self)
  numbers('SetCameraPosition', 'Usage: self:SetCameraPosition(position)', 2, x, y, z)
  st.position = { tonumber(x), tonumber(y), tonumber(z) }
end
function M:GetCameraPosition()
  local p = scene(self).position
  return p[1], p[2], p[3]
end

local function dot(u, v) return u[1] * v[1] + u[2] * v[2] + u[3] * v[3] end
-- 3.80.2's orthonormal test: each squared length within 0.001 of 1, each pair's dot within
-- 2.38e-7 of 0.
local function orthonormal(a, b, c)
  for _, v in ipairs({ a, b, c }) do
    if not (abs(dot(v, v) - 1) < 0.001) then return false end
  end
  return abs(dot(a, b)) < AXIS_EPSILON and abs(dot(a, c)) < AXIS_EPSILON
    and abs(dot(b, c)) < AXIS_EPSILON
end
local function setAxes(frame, forward, right, up)
  if not orthonormal(forward, right, up) then
    methodError(frameName(frame), 'SetCameraOrientationByAxisVectors', 'Each vector must be orthonormal')
  end
  local st = scene(frame)
  st.forward, st.right, st.up = forward, right, up
end
-- forward = (cos p cos y, cos p sin y, -sin p), a positive pitch looking down; right (0, 1, 0)
-- and up (0, 0, 1) at rest, roll turning both about forward.
function M:SetCameraOrientationByYawPitchRoll(yaw, pitch, roll)
  scene(self)
  local usage = 'Usage: self:SetCameraOrientationByYawPitchRoll(yaw, pitch, roll)'
  yaw = number(yaw, 2, 'SetCameraOrientationByYawPitchRoll', usage)
  pitch = number(pitch, 3, 'SetCameraOrientationByYawPitchRoll', usage)
  roll = number(roll, 4, 'SetCameraOrientationByYawPitchRoll', usage)
  local cy, sy, cp, sp, cr, sr = cos(yaw), sin(yaw), cos(pitch), sin(pitch), cos(roll), sin(roll)
  local right0, up0 = { -sy, cy, 0 }, { sp * cy, sp * sy, cp }
  setAxes(self, { cp * cy, cp * sy, -sp },
    { cr * right0[1] + sr * up0[1], cr * right0[2] + sr * up0[2], cr * right0[3] + sr * up0[3] },
    { cr * up0[1] - sr * right0[1], cr * up0[2] - sr * right0[2], cr * up0[3] - sr * right0[3] })
end
function M:SetCameraOrientationByAxisVectors(fx, fy, fz, rx, ry, rz, ux, uy, uz)
  scene(self)
  numbers('SetCameraOrientationByAxisVectors',
    'Usage: self:SetCameraOrientationByAxisVectors(forward, right, up)', 2, fx, fy, fz, rx, ry, rz, ux, uy, uz)
  local n = tonumber
  setAxes(self, { n(fx), n(fy), n(fz) }, { n(rx), n(ry), n(rz) }, { n(ux), n(uy), n(uz) })
end
local function axisGetter(field)
  return function(frame)
    local v = scene(frame)[field]
    return v[1], v[2], v[3]
  end
end
M.GetCameraForward = axisGetter('forward')
M.GetCameraRight = axisGetter('right')
M.GetCameraUp = axisGetter('up')

-- The one-number camera setters: a finite number; the field of view held to [0, 2 pi], a clip at
-- or below 0 made 0.
local function cameraScalar(field, method, arg, clamp)
  local usage = 'Usage: self:' .. method .. '(' .. arg .. ')'
  return function(frame, value)
    local st = scene(frame)
    st[field] = clamp(number(value, 2, method, usage))
  end, function(frame) return scene(frame)[field] end
end
local function clampFov(v)
  if v > 0 then if v < 6.2831855 then return v end return 6.2831855 end
  return 0
end
local function clampClip(v) if v > 0 then return v end return 0 end
M.SetCameraFieldOfView, M.GetCameraFieldOfView = cameraScalar('fov', 'SetCameraFieldOfView', 'fov', clampFov)
M.SetCameraNearClip, M.GetCameraNearClip = cameraScalar('near', 'SetCameraNearClip', 'nearClip', clampClip)
M.SetCameraFarClip, M.GetCameraFarClip = cameraScalar('far', 'SetCameraFarClip', 'farClip', clampClip)

-- The view: insets and translation in the frame's units, y up.
function M:SetViewInsets(left, right, top, bottom)
  local st = scene(self)
  numbers('SetViewInsets', 'Usage: self:SetViewInsets(left, right, top, bottom)', 2, left, right, top, bottom)
  st.insets = { tonumber(left), tonumber(right), tonumber(top), tonumber(bottom) }
end
function M:GetViewInsets()
  local v = scene(self).insets
  return v[1], v[2], v[3], v[4]
end
function M:SetViewTranslation(x, y)
  local st = scene(self)
  numbers('SetViewTranslation', 'Usage: self:SetViewTranslation(translationX, translationY)', 2, x, y)
  st.translation = { tonumber(x), tonumber(y) }
end
function M:GetViewTranslation()
  local v = scene(self).translation
  return v[1], v[2]
end

-- A scene point through the camera the paint draws with, framed over the whole frame (the
-- insets and translation do not move it): x and y from the bottom-left in the frame's units
-- times its effective scale, depth 1 at the near clip and 0 at the far. 1.12's camera reads the
-- field of view across the rect's diagonal (0x5c3cc0): the vertical angle is fov / sqrt(a^2 + 1).
-- Nothing for a frame without a size or a point in the camera's plane (|w| under 0.001).
function M:Project3DPointTo2D(x, y, z)
  local st = scene(self)
  numbers('Project3DPointTo2D', 'Usage: self:Project3DPointTo2D(pointX, pointY, pointZ)', 2, x, y, z)
  local s = self:GetEffectiveScale()
  local w, h = (self:GetWidth() or 0) * s, (self:GetHeight() or 0) * s
  if not (w > 0 and h > 0) then return end
  local d = { tonumber(x) - st.position[1], tonumber(y) - st.position[2], tonumber(z) - st.position[3] }
  local depth = dot(d, st.forward)
  if not (abs(depth) >= 0.001) then return end
  local aspect = w / h
  local t = tan(st.fov / sqrt(aspect * aspect + 1) / 2)
  local ndcX = -dot(d, st.right) / (depth * t * aspect)
  local ndcY = dot(d, st.up) / (depth * t)
  local scale = worldScale(self)
  local near, far = st.near / scale, st.far / scale
  local z2 = 0
  if far ~= near then z2 = (far - depth) / (far - near) end
  return (ndcX + 1) * 0.5 * w, (ndcY + 1) * 0.5 * h, z2
end

-- Deviation: no pick on the scene's models: GetActorAtCursor finds none, so OnActorEnter and
-- OnActorLeave never run.
function M:GetActorAtCursor() scene(self) end
-- The ray through the cursor from the near clip to the far, in scene units, by the camera the paint
-- draws with, framed over the view (the frame less its insets, moved by the translation). Nothing
-- with the cursor off the frame, or the frame hidden or without a size.
function M:GetCursorRay()
  local st = scene(self)
  local s = self:GetEffectiveScale()
  local left, right, bottom, top = self:GetLeft(), self:GetRight(), self:GetBottom(), self:GetTop()
  if not (left and right and bottom and top) or not self:IsVisible() then return end
  local cx, cy = GetCursorPosition()
  local x, y = cx / s - left, cy / s - bottom
  local width, height = right - left, top - bottom
  if x < 0 or x > width or y < 0 or y > height then return end
  local insets, moved = st.insets, st.translation
  width, height = width - insets[1] - insets[2], height - insets[3] - insets[4]
  if not (width > 0 and height > 0) then return end
  local ndcX = (x - insets[1] - moved[1]) / width * 2 - 1
  local ndcY = (y - insets[4] - moved[2]) / height * 2 - 1
  local aspect = width / height
  local t = tan(st.fov / sqrt(aspect * aspect + 1) / 2)
  local f, r, u = st.forward, st.right, st.up
  local dir = {}
  for i = 1, 3 do dir[i] = f[i] - r[i] * ndcX * t * aspect + u[i] * ndcY * t end
  local scale = worldScale(self)
  local near, far = st.near / scale, st.far / scale
  local p = st.position
  return p[1] + dir[1] * near, p[2] + dir[2] * near, p[3] + dir[3] * near,
    p[1] + dir[1] * far, p[2] + dir[2] * far, p[3] + dir[3] * far
end

-- The nearest-unit collector on the actors: shown, with a model, within the radius of the point
-- (where its model stands), nearest first, ties in creation order.
function M:GetActorsInRadius(x, y, z, radius)
  local st = scene(self)
  numbers('GetActorsInRadius', 'Usage: self:GetActorsInRadius(pointX, pointY, pointZ, radius)', 2,
    x, y, z, radius)
  x, y, z, radius = tonumber(x), tonumber(y), tonumber(z), tonumber(radius)
  local hits = {}
  for i, actor in ipairs(st.actors) do
    local a = S[actor]
    if a.shown and a.model then
      local dx = a.position[1] * a.scale - x
      local dy = a.position[2] * a.scale - y
      local dz = a.position[3] * a.scale - z
      local d = dx * dx + dy * dy + dz * dz
      if d <= radius * radius then tinsert(hits, { d = d, i = i, actor = actor }) end
    end
  end
  tsort(hits, function(p, q) if p.d ~= q.d then return p.d < q.d end return p.i < q.i end)
  local out = {}
  for i, hit in ipairs(hits) do out[i] = hit.actor end
  return out
end

-- Deviation: the marker is kept and read back; it is not drawn.
function M:SetMoveMarker(x, y, z)
  local st = scene(self)
  numbers('SetMoveMarker', 'Usage: self:SetMoveMarker(pointX, pointY, pointZ)', 2, x, y, z)
  st.moveMarker = { tonumber(x), tonumber(y), tonumber(z) }
end
function M:ClearMoveMarker() scene(self).moveMarker = nil end
function M:GetMoveMarker()
  local m = scene(self).moveMarker
  if m then return m[1], m[2], m[3] end
end

-- The draw layers FrameXML names; the scene draws among its frame's render callbacks of that
-- layer.
local LAYERS = { BACKGROUND = true, BORDER = true, ARTWORK = true, OVERLAY = true, HIGHLIGHT = true }
function M:SetDrawLayer(layer)
  local st = scene(self)
  local name = type(layer) == 'string' and string.upper(layer)
  if not (name and LAYERS[name]) then fail(2, 'SetDrawLayer', 'Usage: self:SetDrawLayer(layer)') end
  st.drawLayer = name
end
function M:GetDrawLayer() return scene(self).drawLayer, 0 end

-- Each actor with a model at the call, as that actor's SetPaused; the scene keeps nothing.
function M:SetPaused(paused, affectsGlobalPause)
  local st = scene(self)
  paused = bool(paused, 2, 'SetPaused', 'Usage: self:SetPaused(paused [, affectsGlobalPause])')
  local global = affectsGlobalPause == nil or affectsGlobalPause and true or false
  for _, actor in ipairs(st.actors) do
    local a = S[actor]
    if a.model then
      a.paused = paused
      if global then a.globalPaused = paused end
    end
  end
end

-- The scene's clock (a ClassicAPI extension): stands still while the scene is hidden.
function M:GetSceneTime() return scene(self).clockMs / 1000 end
function M:After(seconds, callback)
  scene(self).timers.schedule('After', seconds, callback, nil, 'Usage: scene:After(seconds, callback)',
    'scene:After', 2)
end
function M:NewTimer(seconds, callback)
  return scene(self).timers.schedule('NewTimer', seconds, callback, nil,
    'Usage: local cbObject = scene:NewTimer(seconds, callback)', 'scene:NewTicker', 2)
end
function M:NewTicker(seconds, callback, iterations)
  return scene(self).timers.schedule('NewTicker', seconds, callback, iterations,
    'Usage: local cbObject = scene:NewTicker(seconds, callback [, iterations])', 'scene:NewTicker', 2)
end

-- Deviation: each scene draws into a target of its own, so scenes never share depth; the flag is
-- kept and read back.
function M:SetAllowOverlappedModels(allow)
  local st = scene(self)
  st.overlapped = bool(allow, 2, 'SetAllowOverlappedModels',
    'Usage: self:SetAllowOverlappedModels(allowOverlappedModels)')
end
function M:GetAllowOverlappedModels() return scene(self).overlapped end

-- Each actor the scene has now; the scene keeps no value.
function M:SetDesaturation(strength)
  local st = scene(self)
  strength = unit(number(strength, 2, 'SetDesaturation', 'Usage: self:SetDesaturation(strength)'))
  for _, actor in ipairs(st.actors) do S[actor].desaturation = strength end
end

-- The light ------------------------------------------------------------------------------------

function M:SetLightType(kind)
  local st = scene(self)
  local usage = 'Usage: self:SetLightType(lightType)'
  if not isNumber(kind) then fail(2, 'SetLightType', usage) end
  local v = truncate(tonumber(kind))
  if not (v >= 0 and v <= 1) then fail(2, 'SetLightType', usage) end
  st.lightType = v
end
function M:GetLightType() return scene(self).lightType end
function M:SetLightVisible(visible) scene(self).lightVisible = visible and true or false end
function M:IsLightVisible() return scene(self).lightVisible end
-- Stored normalized: a vector whose squared length is above 2.38e-7 is scaled to length 1.
function M:SetLightDirection(x, y, z)
  local st = scene(self)
  numbers('SetLightDirection', 'Usage: self:SetLightDirection(direction)', 2, x, y, z)
  local v = { tonumber(x), tonumber(y), tonumber(z) }
  local lengthSq = dot(v, v)
  if lengthSq > AXIS_EPSILON then
    local inverse = 1 / sqrt(lengthSq)
    v = { v[1] * inverse, v[2] * inverse, v[3] * inverse }
  end
  st.lightDirection = v
end
function M:GetLightDirection()
  local v = scene(self).lightDirection
  return v[1], v[2], v[3]
end
function M:SetLightPosition(x, y, z)
  local st = scene(self)
  numbers('SetLightPosition', 'Usage: self:SetLightPosition(position)', 2, x, y, z)
  st.lightPosition = { tonumber(x), tonumber(y), tonumber(z) }
end
function M:GetLightPosition()
  local v = scene(self).lightPosition
  return v[1], v[2], v[3]
end
-- The colour reader clamps and quantizes each channel to 1/255.
local function lightColor(field, method)
  local usage = 'Usage: self:' .. method .. '(color)'
  return function(frame, r, g, b)
    local st = scene(frame)
    numbers(method, usage, 2, r, g, b)
    st[field] = { colorByte(r) / 255, colorByte(g) / 255, colorByte(b) / 255 }
  end, function(frame)
    local c = scene(frame)[field]
    return c[1], c[2], c[3]
  end
end
M.SetLightAmbientColor, M.GetLightAmbientColor = lightColor('ambient', 'SetLightAmbientColor')
M.SetLightDiffuseColor, M.GetLightDiffuseColor = lightColor('diffuse', 'SetLightDiffuseColor')

-- The fog: always on, white with near 1e7 and far 1e8 until set.
function M:SetFogColor(r, g, b)
  local st = scene(self)
  numbers('SetFogColor', 'Usage: self:SetFogColor(color)', 2, r, g, b)
  st.fogColor = { colorByte(r), colorByte(g), colorByte(b) }
end
function M:GetFogColor()
  local c = scene(self).fogColor
  return c[1] / 255, c[2] / 255, c[3] / 255
end
function M:SetFogNear(near)
  local st = scene(self)
  st.fogNear = number(near, 2, 'SetFogNear', 'Usage: self:SetFogNear(near)')
end
function M:GetFogNear() return scene(self).fogNear end
function M:SetFogFar(far)
  local st = scene(self)
  st.fogFar = number(far, 2, 'SetFogFar', 'Usage: self:SetFogFar(far)')
end
function M:GetFogFar() return scene(self).fogFar end
function M:ClearFog()
  local st = scene(self)
  st.fogNear, st.fogFar = NO_FOG_NEAR, NO_FOG_FAR
end

-- The world around the actors --------------------------------------------------------------------

-- Deviation: a scene shows no WMO and no terrain (model/SceneWorld.cpp, model/SceneTerrain.cpp), and so
-- no liquid and none of its drift motes (model/SceneWater.cpp):
-- the setters read their arguments and answer false, so the scene has no ground, and
-- TraceSegment, GetLiquidAtPoint and SweepCollider answer as the DLL does without one.
local USAGE_WORLD = 'Usage: self:SetWorldModel(path [, x, y, z [, yaw [, doodadSet [, mapID]]]])'
function M:SetWorldModel(path, x, y, z, yaw, doodadSet, mapID)
  scene(self)
  if not isString(path) then fail(2, 'SetWorldModel', USAGE_WORLD) end
  if x ~= nil or y ~= nil or z ~= nil then numbers('SetWorldModel', USAGE_WORLD, 3, x, y, z) end
  if yaw ~= nil then numbers('SetWorldModel', USAGE_WORLD, 6, yaw) end
  if doodadSet ~= nil then numbers('SetWorldModel', USAGE_WORLD, 7, doodadSet) end
  if mapID ~= nil then numbers('SetWorldModel', USAGE_WORLD, 8, mapID) end
  return false
end
function M:SetWorldModelByMapID(mapID)
  scene(self)
  numbers('SetWorldModelByMapID', 'Usage: self:SetWorldModelByMapID(mapID)', 2, mapID)
  return false
end
function M:ClearWorldModel() scene(self) end
function M:SetWorldTerrain(mapID)
  scene(self)
  numbers('SetWorldTerrain', 'Usage: self:SetWorldTerrain(mapID)', 2, mapID)
  return false
end
function M:ClearWorldTerrain() scene(self) end
function M:TraceSegment(x1, y1, z1, x2, y2, z2)
  scene(self)
  numbers('TraceSegment', 'Usage: self:TraceSegment(startX, startY, startZ, endX, endY, endZ [, camera])', 2,
    x1, y1, z1, x2, y2, z2)
end
function M:GetLiquidAtPoint(x, y, z)
  scene(self)
  numbers('GetLiquidAtPoint', 'Usage: self:GetLiquidAtPoint(pointX, pointY, pointZ)', 2, x, y, z)
end
-- No ground: the collider moves the whole way and hits nothing.
function M:SweepCollider(fx, fy, fz, radius, height, mx, my, mz)
  scene(self)
  numbers('SweepCollider', 'Usage: self:SweepCollider(feetX, feetY, feetZ, radius, height, moveX, moveY, moveZ)', 2,
    fx, fy, fz, radius, height, mx, my, mz)
  return tonumber(fx) + tonumber(mx), tonumber(fy) + tonumber(my), tonumber(fz) + tonumber(mz)
end
function M:SetGroundTerrain(terrain)
  local st = scene(self)
  if terrain == nil then st.groundTerrain = -1 return end
  numbers('SetGroundTerrain', 'Usage: self:SetGroundTerrain([terrainTypeID])', 2, terrain)
  st.groundTerrain = truncate(tonumber(terrain))
end
function M:GetGroundTerrain()
  local t = scene(self).groundTerrain
  if t >= 0 then return t end
end
function M:SetPlayWorldModelSounds(on) scene(self).playWorldModelSounds = on and true or false end
function M:GetPlayWorldModelSounds() return scene(self).playWorldModelSounds end
function M:SetWorldTimeOfDay(t)
  local st = scene(self)
  numbers('SetWorldTimeOfDay', 'Usage: self:SetWorldTimeOfDay(timeOfDay)', 2, t)
  t = tonumber(t)
  local day = t - floor(t)
  st.timeOfDay = day < 1 and day or 0
end
function M:ClearWorldTimeOfDay() scene(self).timeOfDay = -1 end
function M:GetWorldTimeOfDay()
  local t = scene(self).timeOfDay
  if t >= 0 then return t end
end
-- Deviation: the listener is kept and read back, and changes nothing, because a scene's sounds are
-- not placed.
function M:SetSoundListenerActor(actor)
  local st = scene(self)
  if actor == nil then st.listener = nil return end
  if not isActor(actor) or sceneOf(actor) ~= self then
    fail(2, 'SetSoundListenerActor', 'Usage: self:SetSoundListenerActor([actor])')
  end
  st.listener = actor
end
function M:GetSoundListenerActor()
  local listener = scene(self).listener
  if listener then return listener end
end

-- What one `<ModelScene>` node sets (`LoadXML`), each of `node`'s fields the scene's own.
host.node(function(frame, node)
  local st = scene(frame)
  for field, value in pairs(node) do st[field] = value end
end)

---------------------------------------------------------------------------------------------------
-- C_ModelInfo
---------------------------------------------------------------------------------------------------

-- `Arg::UInt32`, raised as the function's wrapper raises it: under a protected call as
-- "bad argument #1 to '?'", or named with the caller's line.
local function idArg(v, usage, named)
  local what
  if v == nil then
    what = usage
  else
    local n = tonumber(v)
    if n and n >= 0 and n <= 4294967295 then return n - math.mod(n, 1) end
    what = 'outside of expected range 0 to 4294967295 - ' .. usage
  end
  if named then error('bad argument #1 to \'' .. named .. '\' (' .. what .. ')', 3) end
  error('bad argument #1 to \'?\' (' .. what .. ')', 0)
end
local function find(rows, id)
  for _, row in ipairs(rows) do if row[1] == id then return row end end
end
-- A Vector3DMixin table, as 3.80.2 builds its vector3 returns.
local function vector3(x, y, z)
  local v = {}
  if type(Vector3DMixin) == 'table' then for k, f in pairs(Vector3DMixin) do v[k] = f end end
  v.x, v.y, v.z = x, y, z
  return v
end
local function sceneIDs(rows, id)
  local out = {}
  for _, row in ipairs(rows) do if row[2] == id then tinsert(out, row[1]) end end
  return out
end

C_ModelInfo = C_ModelInfo or {}
-- "UI_MODEL_SCENE_INFO_UPDATED" is reserved and never fires: the scene rows never change, as in
-- ClassicAPI's model/ModelInfo.cpp.
function C_ModelInfo.GetModelSceneInfoByID(id)
  id = idArg(id, 'Usage: local modelSceneType, modelCameraIDs, modelActorsIDs, flags = '
    .. 'C_ModelInfo.GetModelSceneInfoByID(modelSceneID)')
  local row = find(DATA.scenes, id)
  if not row then return end
  return row[2], sceneIDs(DATA.cameras, id), sceneIDs(DATA.actors, id), row[3]
end
function C_ModelInfo.GetModelSceneCameraInfoByID(id)
  id = idArg(id, 'Usage: local modelSceneCameraInfo = C_ModelInfo.GetModelSceneCameraInfoByID(modelSceneCameraID)',
    'GetModelSceneCameraInfoByID')
  local r = find(DATA.cameras, id)
  if not r then return end
  return {
    modelSceneCameraID = r[1], scriptTag = r[3], cameraType = 'OrbitCamera',
    target = vector3(r[4], r[5], r[6]), yaw = r[7], pitch = r[8], roll = r[9],
    zoomDistance = r[10], minZoomDistance = r[11], maxZoomDistance = r[12],
    zoomedTargetOffset = vector3(r[13], r[14], r[15]), zoomedYawOffset = r[16],
    zoomedPitchOffset = r[17], zoomedRollOffset = r[18], flags = r[19],
  }
end
-- The flags split into the three useCenterForOrigin booleans; a normalized scale of 0 and a
-- display of 0 are nil.
function C_ModelInfo.GetModelSceneActorInfoByID(id)
  id = idArg(id, 'Usage: local actorInfo = C_ModelInfo.GetModelSceneActorInfoByID(modelActorID)')
  local r = find(DATA.actors, id)
  if not r then return end
  local flags = r[11]
  local function bit(b) return math.mod(floor(flags / b), 2) == 1 end
  return {
    modelActorID = r[1], scriptTag = r[3], position = vector3(r[4], r[5], r[6]),
    yaw = r[7], pitch = r[8], roll = r[9],
    normalizeScaleAggressiveness = r[10] > 0 and r[10] or nil,
    useCenterForOriginX = bit(2), useCenterForOriginY = bit(4), useCenterForOriginZ = bit(8),
    modelActorDisplayID = r[12] ~= 0 and r[12] or nil,
  }
end
function C_ModelInfo.GetModelSceneActorDisplayInfoByID(id)
  id = idArg(id, 'Usage: local actorDisplayInfo = '
    .. 'C_ModelInfo.GetModelSceneActorDisplayInfoByID(modelActorDisplayID)')
  local r = find(DATA.displays, id)
  if not r then return end
  return {
    animation = r[2], animationVariation = r[3], animSpeed = r[4],
    animationKitID = r[5] ~= 0 and r[5] or nil, spellVisualKitID = r[6] ~= 0 and r[6] or nil,
    alpha = r[7], scale = r[8],
  }
end
-- The active-scene functions check their arguments and do nothing else.
local function activeCheck(name, usage, isObject, object, id, withID)
  local what
  if not isObject(object) then
    what = usage
  elseif withID then
    local n = tonumber(id)
    if id == nil then what = usage
    elseif not (n and n >= 0 and n <= 4294967295) then
      what = 'outside of expected range 0 to 4294967295 - ' .. usage
    end
  end
  if what then error('bad argument #' .. ((isObject(object) and 2) or 1) .. ' to \'' .. name .. '\' ('
    .. what .. ')', 3) end
end
function C_ModelInfo.AddActiveModelScene(frame, id)
  activeCheck('AddActiveModelScene', 'Usage: C_ModelInfo.AddActiveModelScene(modelSceneFrame, modelSceneID)',
    isScene, frame, id, true)
end
function C_ModelInfo.AddActiveModelSceneActor(actor, id)
  activeCheck('AddActiveModelSceneActor',
    'Usage: C_ModelInfo.AddActiveModelSceneActor(modelSceneFrameActor, modelSceneActorID)', isActor, actor, id, true)
end
function C_ModelInfo.ClearActiveModelScene(frame)
  activeCheck('ClearActiveModelScene', 'Usage: C_ModelInfo.ClearActiveModelScene(modelSceneFrame)', isScene, frame)
end
function C_ModelInfo.ClearActiveModelSceneActor(actor)
  activeCheck('ClearActiveModelSceneActor', 'Usage: C_ModelInfo.ClearActiveModelSceneActor(modelSceneFrameActor)',
    isActor, actor)
end

-- ClassicAPI's C_MountJournal (mount/Journal.cpp): 1.12 has no Mount table, so a mount's ID is
-- its spell ID, and a spell is a mount when one of its effects applies SPELL_AURA_MOUNTED (78),
-- read from Spell.dbc whether known or not. The spell argument is an ID, a "spell:" link or a
-- spellbook name. An item is a mount when its use spell is one; on Turtle every mount item
-- teaches through 46499, which is not, so only the spell resolves.
-- Follows ClassicAPI's `mount/Journal.cpp`.
local SPELL_AURA_MOUNTED = 78
-- Retail Mount rows whose type or scene differs from the defaults (230, scene 4).
local retailRows = {
  [25863] = { 230, 44 }, [25953] = { 241, 44 }, [26054] = { 241, 44 }, [26055] = { 241, 44 },
  [26056] = { 241, 44 }, [26655] = { 230, 44 }, [30174] = { 231, 4 },
}
local function mountSpell(spell)
  if type(spell) ~= "number" and type(spell) ~= "string" then return nil end
  local info = C_Spell.GetSpellInfo(spell)
  local id = info and info.spellID
  local effects = id and C_Spell.GetSpellEffectInfo(id)
  if not effects then return nil end
  for _, effect in ipairs(effects) do
    if effect.auraName == SPELL_AURA_MOUNTED then return id end
  end
  return nil
end
local function int32(value, usage)
  local n = tonumber(value)
  if not n or n ~= n or n < -2147483648 or n > 2147483647 then error(usage, 0) end
  if n >= 0 then return math.floor(n) end
  return math.ceil(n)
end
C_MountJournal = C_MountJournal or {}
function C_MountJournal.GetMountFromSpell(spell)
  return mountSpell(spell)
end
-- An item not cached yet is not a mount until it is; the call starts its load.
function C_MountJournal.GetMountFromItem(itemID)
  local id = int32(itemID, "Usage: local mountID = C_MountJournal.GetMountFromItem(itemID)")
  if id <= 0 then return nil end
  local _, spellID = C_Item.GetItemSpell(id)
  return spellID and mountSpell(spellID) or nil
end
-- `MountDisplayID`: the display of the creature the mount aura names, from the creature cache; an
-- uncached creature starts its load (CREATURE_DATA_LOAD_RESULT) and reads nil, as does display 0.
local function mountDisplay(id)
  local creature
  for _, effect in ipairs(C_Spell.GetSpellEffectInfo(id) or {}) do
    if effect.auraName == SPELL_AURA_MOUNTED then creature = effect.miscValue break end
  end
  if not creature or creature <= 0 or not C_CreatureInfo then return nil end
  local info = C_CreatureInfo.GetCreatureInfoByID(creature)
  if not info then
    C_CreatureInfo.RequestLoadCreatureByID(creature)
    return nil
  end
  if info.displayID == 0 then return nil end
  return info.displayID
end
function C_MountJournal.GetMountInfoExtraByID(mountID)
  local id = int32(mountID, "Usage: local creatureDisplayInfoID, description, source, isSelfMount, "
    .. "mountTypeID, uiModelSceneID, animID, spellVisualKitID, disablePlayerMountPreview = "
    .. "C_MountJournal.GetMountInfoExtraByID(mountID)")
  if id <= 0 or not mountSpell(id) then return end
  local row = retailRows[id]
  return mountDisplay(id), C_Spell.GetSpellDescription(id) or "", "", false, row and row[1] or 230,
    row and row[2] or 4, 91, 0
end
