-- SPDX-License-Identifier: MIT OR Apache-2.0
-- IP marks: an example of plugin API 7 as a plain Lua script. A mark rule underlines IPv4
-- addresses in the terminal text; a hover card says what kind of address it is and offers a
-- button that copies it. A command copies the address last looked at, a status bar item counts
-- the cards shown. No build step: this file is the plugin.
--
-- Every call runs in a fresh Lua state: main.lua runs again from the top, so it only defines
-- things; what must live on is in patina.store.

-- One octet 0 to 255; the pattern is Patina's linear-time engine (no look-around).
local OCTET = "(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])"
local IPV4 = "\\b(?:" .. OCTET .. "\\.){3}" .. OCTET .. "\\b"

local TEXTS = {
  en = {
    private = "Private network (RFC 1918)",
    loopback = "Loopback",
    link_local = "Link-local",
    documentation = "Documentation range (RFC 5737)",
    multicast = "Multicast or reserved",
    public = "Public address",
    seen = "Cards shown in this session: ",
    copy = "Copy",
    copied = "Copied: ",
    nothing = "Hover over an address first",
    inspected = "IPs ",
  },
  de = {
    private = "Privates Netz (RFC 1918)",
    loopback = "Loopback",
    link_local = "Link-lokal",
    documentation = "Dokumentationsbereich (RFC 5737)",
    multicast = "Multicast oder reserviert",
    public = "Öffentliche Adresse",
    seen = "Gezeigte Karten in dieser Sitzung: ",
    copy = "Kopieren",
    copied = "Kopiert: ",
    nothing = "Zuerst mit der Maus über eine Adresse fahren",
    inspected = "IPs ",
  },
}

-- Patina does not tell a plugin the language: a setting of its own does.
local function texts()
  local ok, lang = pcall(patina.settings.get, "lang")
  if ok and lang == "de" then return TEXTS.de end
  return TEXTS.en
end

local function number_of(key)
  return tonumber(patina.store.get(key)) or 0
end

-- The kind of an address and the colour of its line on the card.
local function classify(ip)
  local a, b, c = ip:match("^(%d+)%.(%d+)%.(%d+)%.%d+$")
  a, b, c = tonumber(a), tonumber(b), tonumber(c)
  if not a then return "public", "warning" end
  if a == 127 then return "loopback", "dim" end
  if a == 10 or (a == 172 and b >= 16 and b <= 31) or (a == 192 and b == 168) then
    return "private", "success"
  end
  if a == 169 and b == 254 then return "link_local", "info" end
  if (a == 192 and b == 0 and c == 2) or (a == 198 and b == 51 and c == 100)
     or (a == 203 and b == 0 and c == 113) then
    return "documentation", "accent"
  end
  if a >= 224 or a == 0 then return "multicast", "dim" end
  return "public", "warning"
end

function init()
  patina.docks.register{
    marks = {
      { id = "ipv4", pattern = IPV4, color = "info", underline = "dotted", hover = "ip" },
    },
    -- The card is declared here (its texts are message ids): it is shown at once, and replaced by
    -- what `hover` below answers (with the right `pane.read` the plugin gets the marked text).
    hovers = {
      { id = "ip", title = "hover-ip", body = { "hover-ip-body" },
        buttons = { { label = "hover-ip-copy", command = "copy-ip" } } },
    },
    commands = {
      { id = "copy-ip", title = "cmd-copy-ip", category = "network" },
    },
    bar_items = {
      { id = "inspected", bar = "status-bar", title = "bar-inspected", order = 20,
        content = { view = "inspected" } },
    },
    settings = {
      { id = "general", title = "settings-general", settings = {
        { key = "lang", title = "setting-lang", help = "setting-lang-help",
          kind = { choice = { { value = "en", label = "lang-en" }, { value = "de", label = "lang-de" } } },
          default = "en" },
      } },
    },
  }
end

-- The card over a marked address. `ctx.text` is the text under the pointer.
function hover(id, ctx)
  local t = texts()
  local ip = ctx.text
  local kind, color = classify(ip)
  local seen = number_of("seen") + 1
  patina.store.set("seen", tostring(seen))
  patina.store.set("last", ip)
  pcall(patina.docks.refresh, "ip-marks.inspected")
  return {
    title = ip,
    body = {
      { ui.span(t[kind], { color = color, bold = true }) },
      { ui.span(t.seen .. seen, { dim = true, small = true }) },
    },
    buttons = { { label = t.copy, command = "copy-ip" } },
  }
end

function on_command(id, args)
  local t = texts()
  local last = patina.store.get("last")
  if last == nil then
    patina.toast.show("warn", t.nothing)
    return
  end
  patina.clipboard.write(last)
  patina.toast.show("info", t.copied .. last)
end

function view(id, size)
  return ui.badge(texts().inspected .. number_of("seen"), "info")
end
