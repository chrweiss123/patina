-- SPDX-License-Identifier: GPL-3.0-or-later
-- Runs once per call, in a fresh Lua state, before the plugin's script. `H` is the table of host
-- functions (Rust). Everything the script can see is built here into `E`, its global table; the
-- real globals (`io`, `os`, `load`, `print`, `collectgarbage`, ...) are not reachable from it.
-- Returns `E` and `entry`, the one function the host calls scripts through.
local H = ...

local G = _G
local rawpcall, rawxpcall, rawerror = pcall, xpcall, error
local rawsetmetatable = setmetatable
local type, select, tostring, rawget, ipairs = type, select, tostring, rawget, ipairs
local mtype, tointeger, maxinteger = math.type, math.tointeger, math.maxinteger
local unpack = table.unpack

-- Errors of the host are tables with a stable `code` (the error codes of the WIT file).
local ERR = {
  __tostring = function(e) return "patina: " .. tostring(e.code) .. ": " .. tostring(e.message) end,
  __metatable = "patina.error",
}
local function mkerr(code, message) return rawsetmetatable({ code = code, message = message }, ERR) end
local function U(ok, a, b)
  if ok then return a end
  rawerror(mkerr(a, b), 0)
end
local function bind(name)
  local f = H[name]
  return function(...) return U(f(...)) end
end

local E = {}
E._G = E
E._VERSION = "Lua 5.4"
for _, k in ipairs { "assert", "error", "getmetatable", "ipairs", "next", "pairs", "rawequal", "rawget",
                     "rawlen", "rawset", "select", "tonumber", "tostring", "type" } do
  E[k] = G[k]
end

-- A limit (fuel, time, memory) must end the call even inside pcall: a caught error is looked at
-- by the host, which raises again when the call is dead.
local function guard(ok, ...)
  if ok then return true, ... end
  H.failed((...))
  return false, ...
end
E.pcall = function(f, ...) return guard(rawpcall(f, ...)) end
-- The message handler of Lua runs at the place of the error, and when the error comes from the
-- instruction hook, with the hook switched off: a handler that loops could never be stopped. So
-- the native xpcall gets a handler of ours and the script's handler runs afterwards, protected,
-- with the hook on. (With no debug library a handler has nothing to look at but the error.)
local function same(e) return e end
local function handled(h, ok, ...)
  if ok then return true, ... end
  local err = ...
  H.failed(err)
  local hok, v = rawpcall(h, err)
  if not hok then H.failed(v) end
  return false, v
end
E.xpcall = function(f, h, ...) return handled(h, rawxpcall(f, same, ...)) end

-- A finalizer runs with the instruction hook off: it could never be stopped.
local nativeset = G.setmetatable
E.setmetatable = function(t, mt)
  if type(mt) == "table" and rawget(mt, "__gc") ~= nil then
    rawerror("__gc is not available in plugin scripts", 2)
  end
  return nativeset(t, mt)
end

-- string: the pattern functions and rep come from the host (a step budget, a size limit); what
-- would read or write memory in a way plugins have no use for is gone.
local S = G.string
S.dump, S.pack, S.packsize, S.unpack = nil, nil, nil, nil
for k, f in pairs(H.string) do S[k] = f end
E.string = S

-- The script must not learn where objects live in memory: no addresses in `tostring` of tables
-- and functions (the default text is `table: 0x...`), none in `string.format("%s")`, no `%p`.
local nativetostring = G.tostring
local function plain(v)
  local t = type(v)
  if t == "string" or t == "number" or t == "boolean" or t == "nil" then return nativetostring(v) end
  local mt = G.getmetatable(v)
  if type(mt) == "table" and rawget(mt, "__tostring") ~= nil then return nativetostring(v) end
  return t
end
E.tostring = plain
local nativeformat, sfind, smatch, ssub = S.format, S.find, S.match, S.sub
S.format = function(f, ...)
  if type(f) == "string" then
    local i = 1
    while true do
      local s = sfind(f, "%", i, true)
      if not s then break end
      if ssub(f, s + 1, s + 1) == "%" then
        i = s + 2
      else
        if smatch(f, "^[%-+ #0]*%d*%.?%d*(.)", s + 1) == "p" then
          rawerror("bad argument #1 to 'format' (invalid conversion '%p')", 2)
        end
        i = s + 1
      end
    end
  end
  local n = select("#", ...)
  local args = { ... }
  for k = 1, n do
    local t = type(args[k])
    if t ~= "string" and t ~= "number" and t ~= "boolean" and t ~= "nil" then args[k] = plain(args[k]) end
  end
  return nativeformat(f, unpack(args, 1, n))
end

-- math: no random numbers (as for WebAssembly plugins).
local M = G.math
M.random, M.randomseed = nil, nil
E.math = M
E.utf8 = G.utf8

local function int(v, n, name)
  local i = tointeger(v)
  if i == nil then
    rawerror("bad argument #" .. n .. " to '" .. name .. "' (number has no integer representation)", 3)
  end
  return i
end

-- table: insert, remove and move are written here so that their loops run under the instruction
-- hook (the C versions loop over `#t` entries without ever looking at the budget).
local T = G.table
T.insert = function(t, ...)
  local n = select("#", ...)
  local e = #t + 1
  if n == 1 then
    t[e] = (...)
  elseif n == 2 then
    local pos, v = ...
    pos = int(pos, 2, "insert")
    if pos < 1 or pos > e then rawerror("bad argument #2 to 'insert' (position out of bounds)", 2) end
    for i = e, pos + 1, -1 do t[i] = t[i - 1] end
    t[pos] = v
  else
    rawerror("wrong number of arguments to 'insert'", 2)
  end
end
T.remove = function(t, pos)
  local size = #t
  if pos == nil then pos = size else pos = int(pos, 2, "remove") end
  if pos ~= size and (pos < 1 or pos > size + 1) then
    rawerror("bad argument #2 to 'remove' (position out of bounds)", 2)
  end
  local r = t[pos]
  while pos < size do
    t[pos] = t[pos + 1]
    pos = pos + 1
  end
  t[pos] = nil
  return r
end
T.move = function(a1, f, e, t, a2)
  f, e, t = int(f, 2, "move"), int(e, 3, "move"), int(t, 4, "move")
  if a2 == nil then a2 = a1 end
  if e >= f then
    if e - f >= H.max_move or e - f < 0 then rawerror("too many elements to move", 2) end
    if t > maxinteger - (e - f) then rawerror("destination wrap around", 2) end
    if t > e or t <= f or a1 ~= a2 then
      for i = 0, e - f do a2[t + i] = a1[f + i] end
    else
      for i = e - f, 0, -1 do a2[t + i] = a1[f + i] end
    end
  end
  return a2
end
local nativesort = T.sort
T.sort = function(t, f)
  if #t > H.max_sort then rawerror("the table is too long to sort", 2) end
  return nativesort(t, f)
end
E.table = T

-- Scripts of the plugin's own package only, from memory; the loader of the host reads nothing else.
E.load = function(chunk, name, mode, env)
  if type(chunk) ~= "string" then return nil, "load takes text only" end
  return H.load(chunk, name, env or E)
end
local loaded, loading = {}, {}
E.require = function(name)
  if type(name) ~= "string" then rawerror("bad argument #1 to 'require' (string expected)", 2) end
  local m = loaded[name]
  if m ~= nil then return m end
  if loading[name] then rawerror("loop or previous error loading module '" .. name .. "'", 2) end
  local f = H.module(name, E)
  loading[name] = true
  local r = f(name)
  loading[name] = nil
  if r == nil then r = true end
  loaded[name] = r
  return r
end

-- patina: one table per interface of the WIT file, only for the interfaces the plugin's rights
-- open. The host checks the right again on every call.
local patina = {}
local function iface(name, fns)
  if H.allowed[name] then patina[name] = fns end
end
local function logger(level) return function(m) H.log(level, tostring(m)) end end
iface("log", { log = function(level, m) H.log(level, tostring(m)) end,
               debug = logger "debug", info = logger "info", warn = logger "warn", error = logger "error" })
iface("net", { fetch = bind "fetch" })
iface("store", { get = bind "store_get", set = bind "store_set", delete = bind "store_delete",
                 keys = bind "store_keys", clear = bind "store_clear" })
iface("secrets", { has = bind "secret_has", names = bind "secret_names" })
iface("panes", { read_text = bind "pane_read_text", selection = bind "pane_selection",
                 cwd = bind "pane_cwd", send_text = bind "pane_send_text", host = bind "pane_host" })
iface("commands", { run = bind "run_command" })
iface("events", { subscribe = bind "events_subscribe", publish = bind "events_publish" })
iface("toast", { show = bind "toast" })
iface("clipboard", { write = bind "clipboard_write" })
iface("settings", { get = bind "setting_get", set = bind "setting_set" })
iface("timer", { start = bind "timer_start", cancel = bind "timer_cancel" })
iface("docks", { register = bind "register", refresh = bind "refresh", open_view = bind "open_view" })
iface("env", { now = H.clock, language = H.language })
iface("files", { open = bind "files_open", save = bind "files_save", take = bind "files_take" })
-- An interface the plugin has no right for: a clear error where WebAssembly would not load.
rawsetmetatable(patina, {
  __index = function(_, k)
    if H.interfaces[k] then
      rawerror(mkerr("denied", "the plugin has no right for the interface “" .. k .. "” (plugin.toml)"), 2)
    end
  end,
})
patina.json = H.json
E.patina = patina

-- ui: constructors of the nodes of a tree. They only fill a table; the host turns the table into
-- the flat node list of the WIT file and checks it.
local ui = {}
local function kind(k)
  return function(t)
    t = t or {}
    t.kind = k
    return t
  end
end
for _, k in ipairs { "row", "column", "grid", "section", "chip", "tile", "since", "input", "select",
                     "multi", "segment", "spacer", "separator", "list", "update", "list_update", "checkbox" } do
  ui[k] = kind(k)
end
ui.scroll = function(child)
  if child.kind then return { kind = "scroll", child } end
  child.kind = "scroll"
  return child
end
ui.text = function(a, props)
  local t = {}
  if type(a) == "table" then
    t = a
  else
    t[1] = tostring(a)
    if props then for k, v in pairs(props) do t[k] = v end end
  end
  t.kind = "text"
  return t
end
ui.span = function(text, props)
  local s = { text = tostring(text) }
  if props then for k, v in pairs(props) do s[k] = v end end
  return s
end
ui.badge = function(text, color)
  if type(text) == "table" then text.kind = "badge" return text end
  return { kind = "badge", text = tostring(text), color = color }
end
ui.icon = function(name, props)
  if type(name) == "table" then name.kind = "icon" return name end
  local t = { kind = "icon", name = name }
  if props then for k, v in pairs(props) do t[k] = v end end
  return t
end
ui.button = function(a, props)
  if type(a) == "table" then a.kind = "button" return a end
  local t = { kind = "button", label = a }
  if props then for k, v in pairs(props) do t[k] = v end end
  return t
end
ui.fill = function(n) return { fill = n or 1 } end
ui.replace = function(node) return { kind = "replace", node } end
ui.unchanged = function() return { kind = "unchanged" } end
E.ui = ui

-- The one door scripts are called through: errors never escape as Lua errors. A call that is dead
-- (a limit hit) answers nothing; an error table of the host or of the script is passed on with
-- its code; anything else is a trap of the script.
local function done(ok, a)
  if ok then return true, a end
  if H.is_dead(a) then return false end
  if type(a) == "table" and type(rawget(a, "code")) == "string" then
    local m = rawget(a, "message")
    return false, "plugin", rawget(a, "code"), type(m) == "string" and m or ""
  end
  local sok, s = rawpcall(tostring, a)
  return false, "trap", sok and s or "an error object that cannot be shown"
end
local function entry(f, ...) return done(rawpcall(f, ...)) end

return E, entry
