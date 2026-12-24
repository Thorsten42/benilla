-- ClassicAPI's secure-call and hook functions, which it registers in both Lua states:
-- `securecall`, `securecallfunction`, `securecallmethod`, `secureexecuterange`, `hooksecurefunc`
-- and `setsecurehookforbidden`. The chunk returns the hook wrapper, which `HookScript` shares, and
-- the call that adds the layer's own forbidden names once its install is done. `forwards` notes
-- what a wrapper calls, for the script arguments (`pfui_host::script_args`).
-- Follows ClassicAPI's `baselib/SecureCall.cpp` and `HookSecureFunc.cpp`.
local forwards = ...
local error, type, xpcall, unpack, rawget, select = error, type, xpcall, unpack, rawget, select
local function isString(v) return type(v) == 'string' or type(v) == 'number' end

local function pack(...) return arg end

-- An error goes to the error handler and the call returns nothing (`baselib/SecureCall.cpp`'s
-- `CallProtected`: a `pcall` with the client's handler). Nothing is checked first: calling a
-- value that is no function is an error like any other, reported the same way.
local function report(message)
  local handler = geterrorhandler()
  if handler then handler(message) end
  return message
end

local function protected(func, args)
  local results = pack(xpcall(function() return func(unpack(args, 1, args.n)) end, report))
  if results[1] then return unpack(results, 2, results.n) end
end

-- A string names a global, read through the globals table's metamethods.
function securecall(func, ...)
  if type(func) == "string" then func = getfenv(0)[func] end
  return protected(func, arg)
end

function securecallfunction(func, ...)
  return protected(func, arg)
end

-- `object[method](object, ...)`, the method read raw; a non-table object calls nil.
function securecallmethod(object, method, ...)
  local func = type(object) == "table" and rawget(object, method) or nil
  local args = { n = arg.n + 1, object }
  for i = 1, arg.n do args[i + 1] = arg[i] end
  return protected(func, args)
end

-- `func(key, value, ...)` for each entry; a non-table does nothing, and each error is reported
-- on its own.
function secureexecuterange(tbl, func, ...)
  if type(tbl) ~= "table" then return end
  for key, value in pairs(tbl) do
    local args = {key, value, n = arg.n + 2}
    for i = 1, arg.n do args[i + 2] = arg[i] end
    protected(func, args)
  end
end

-- The hook runs under the script error handler: a broken hook is reported, not raised.
local function runHook(hook, ...)
  local n, args = select('#', ...), { ... }
  local handler = geterrorhandler and geterrorhandler()
  if type(handler) ~= 'function' then handler = function() end end
  xpcall(function() hook(unpack(args, 1, n)) end, handler)
end

local function capture(...) return { n = select('#', ...), ... } end

-- The wrapper over (original, hook): the original first, its error the caller's, then the hook
-- with the same arguments; the original's results are returned.
local function wrap(original, hook)
  local function wrapper(...)
    local results = capture(original(...))
    runHook(hook, ...)
    return unpack(results, 1, results.n)
  end
  forwards[wrapper] = { original, hook }
  return wrapper
end

-- The functions hooksecurefunc refuses, by value: every function the client's state holds once
-- its libraries and compat chunk ran (the base array, `string`, `table`, `math`, `bit` and the
-- compat names), less the two profiling calls; the layer's own forbidden names join at the end
-- of its install.
local forbidden = setmetatable({}, { __mode = 'k' })
local function forbid(value) if type(value) == 'function' then forbidden[value] = true end end
local G = getfenv(0)
for _, name in ipairs({ 'setglobal', 'getglobal', 'debugload', 'debuginfo', 'debugprint',
  'debugdump', 'debugbreak', 'debugtimestamp', 'seterrorhandler', 'geterrorhandler', 'error',
  'getmetatable', 'setmetatable', 'getfenv', 'setfenv', 'next', 'ipairs', 'pairs', 'type',
  'tonumber', 'tostring', 'unpack', 'rawequal', 'rawget', 'rawset', 'assert', 'gcinfo',
  'collectgarbage', 'loadstring', 'pcall', 'xpcall', 'date', 'time', 'debugstack',
  'foreach', 'foreachi', 'getn', 'tinsert', 'tremove', 'sort', 'abs', 'acos', 'asin', 'atan',
  'atan2', 'ceil', 'cos', 'deg', 'exp', 'floor', 'frexp', 'ldexp', 'log', 'log10', 'max', 'min',
  'mod', 'rad', 'random', 'randomseed', 'sin', 'sqrt', 'tan', 'strbyte', 'strchar', 'strfind',
  'format', 'gsub', 'strlen', 'strlower', 'strrep', 'strsub', 'strupper' }) do
  forbid(rawget(G, name))
end
for _, library in ipairs({ 'string', 'table', 'math', 'bit' }) do
  local t = rawget(G, library)
  if type(t) == 'table' then for _, value in pairs(t) do forbid(value) end end
end

-- The names ClassicAPI's modules register as forbidden, read once the layer is installed.
local function forbidLayer()
  for _, name in ipairs({ 'hooksecurefunc', 'setsecurehookforbidden', 'newproxy', 'Mixin',
    'CreateFromMixins', 'unpack', 'difftime', 'xpcall', 'collectgarbage', 'debuglocals',
    'strlenutf8', 'strcmputf8i', 'strsplittable', 'scrub', 'securecall', 'securecallfunction',
    'securecallmethod', 'secureexecuterange', 'mapvalues', 'debugstack', 'select',
    'RegisterEventCallback', 'UnregisterEventCallback', 'RegisterUnitEventCallback',
    'UnregisterUnitEventCallback' }) do
    forbid(rawget(G, name))
  end
  for library, names in pairs({
    string = { 'match', 'gmatch', 'reverse', 'byte', 'split', 'join', 'concat' },
    math = { 'fmod', 'modf', 'cosh', 'sinh', 'tanh' },
    coroutine = { 'create', 'resume', 'running', 'status', 'wrap', 'yield' },
    table = { 'maxn', 'wipe', 'removemulti', 'insert' },
  }) do
    local t = rawget(G, library)
    if type(t) == 'table' then
      for _, name in ipairs(names) do forbid(rawget(t, name)) end
    end
  end
end

-- `hooksecurefunc([table,] "function", hookfunc)`: a non-table first argument means the globals.
-- The original is read through `__index`, the wrapper written raw.
function hooksecurefunc(target, name, hook, ...)
  if type(target) ~= 'table' then target, name, hook = G, target, name end
  if not isString(name) or type(hook) ~= 'function' then
    error('Usage: hooksecurefunc([table,] "function", hookfunc)', 0)
  end
  name = tostring(name)
  local original = target[name]
  if type(original) == 'function' and forbidden[original] then
    error('hooksecurefunc(): ' .. name .. ' is forbidden for hooking', 0)
  end
  if type(original) ~= 'function' then
    error('hooksecurefunc(): ' .. name .. ' is not a function', 0)
  end
  rawset(target, name, wrap(original, hook))
end

-- Deviation: there is no taint, so the "cannot call from a tainted context" refusal never
-- applies.
function setsecurehookforbidden(fn)
  if type(fn) ~= 'function' then error('Usage: setsecurehookforbidden(function)', 0) end
  forbidden[fn] = true
end

return { wrap = wrap, forbidLayer = forbidLayer }
