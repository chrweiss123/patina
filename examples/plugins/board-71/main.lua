-- SPDX-License-Identifier: MIT OR Apache-2.0
-- Board 7.1: a small task board that shows the additions of plugin API 7.1 in plain Lua.
--   * ui.checkbox and struck text: a task is a check box; done tasks are struck through.
--   * [docks.enabled_by]: the switch "show-board" of the settings page hides view, command and
--     status bar item (see plugin.toml).
--   * counters: the status bar item has two coloured counters (open, done).
--   * panes.host and commands.patina: "Reconnect" reads the host of the active pane and asks
--     Patina to connect to it. Patina asks the user first, and shows the host.
--   * docks.open_view: the command "Open the board" opens the plugin's own view.
--   * env.now: the board shows the local time of the last change.
--   * files.save: "Save the task list as a file" opens a dialog of Patina; the user picks the
--     path, and the plugin hears only the file name (event file.chosen).
--   * net_target: the setting "tracker" holds a server address the user types (inside the schema
--     of plugin.toml); "Check tracker" asks it for /status.
--   * Settings page: a coloured choice ("level"), a button that runs the command "export", and
--     rows the plugin writes with settings.set ("summary", a tree the user only reads).
-- Every call runs in a fresh Lua state: the tasks live in patina.store.

local TASKS = { "Write the report", "Check the backups", "Rotate the keys" }

local function done(i) return patina.store.get("done" .. i) == "1" end

local function counts()
  local d = 0
  for i = 1, #TASKS do if done(i) then d = d + 1 end end
  return #TASKS - d, d
end

-- The rows of the "summary" tree on the settings page: one per task, in the colour of its state.
local function publish_summary()
  local rows = {}
  for i, task in ipairs(TASKS) do
    rows[#rows + 1] = { label = task, value = done(i) and "done" or "open",
                        color = done(i) and "success" or "warning" }
  end
  pcall(patina.settings.set, "summary", patina.json.encode(rows))
end

function init()
  patina.events.subscribe{ "focus.changed" }
  local open, closed = counts()
  patina.docks.register{
    views = { { id = "board", title = "view-board", dock = "left" } },
    commands = {
      { id = "open-board", title = "cmd-open-board", category = "board" },
      { id = "reconnect", title = "cmd-reconnect", category = "board" },
      { id = "export", title = "cmd-export", category = "board" },
      { id = "check", title = "cmd-check", category = "board" },
    },
    bar_items = {
      { id = "tasks", bar = "status-bar", title = "bar-tasks", order = 30,
        content = { counters = {
          { label = "open", value = open, color = "warning" },
          { label = "done", value = closed, color = "success" },
        } } },
    },
    settings = {
      { id = "general", title = "settings-general", settings = {
        { key = "show-board", title = "setting-show-board", help = "setting-show-board-help",
          kind = "flag", default = true },
        -- The schema (host, ports) is in plugin.toml; a script registers the kind as text.
        { key = "tracker", title = "setting-tracker", help = "setting-tracker-help",
          kind = "text", default = "" },
        -- A choice with colours; the same colours as in plugin.toml.
        { key = "level", title = "setting-level", default = "calm",
          kind = { choice = {
            { value = "calm", label = "level-calm", color = "success" },
            { value = "busy", label = "level-busy", color = "warning" },
            { value = "late", label = "level-late", color = "danger" } } } },
        -- A button and a tree are registered as text; plugin.toml says what they are.
        { key = "save-now", title = "setting-save-now", kind = "text", default = "" },
        { key = "summary", title = "setting-summary", kind = "text", default = "" },
      } },
    },
  }
  publish_summary()
end

function view(id, size)
  local rows = {}
  for i, task in ipairs(TASKS) do
    if done(i) then
      -- A done task: the box stays checked and the text is struck through.
      rows[#rows + 1] = ui.row{ spacing = 6,
        ui.checkbox{ id = "task-" .. i, label = "", checked = true },
        ui.text(task, { strike = true, dim = true }) }
    else
      rows[#rows + 1] = ui.checkbox{ id = "task-" .. i, label = task, checked = false }
    end
  end
  local clock = patina.env.now()
  local minutes = ((clock.unix + clock.utc_offset) // 60) % 1440
  rows[#rows + 1] = ui.text(string.format("%02d:%02d %s", minutes // 60, minutes % 60, clock.zone),
                            { small = true, dim = true })
  return ui.column{ spacing = 6, padding = 8, table.unpack(rows) }
end

-- A click on a check box: `event.value` is "true" or "false".
function on_ui(view_id, event)
  local i = tonumber(tostring(event.id):match("^task%-(%d+)$"))
  if event.kind == "change" and i then
    patina.store.set("done" .. i, event.value == "true" and "1" or "0")
    local open, closed = counts()
    publish_summary()
    patina.events.publish("tasks", patina.json.encode({ open, closed }))
    pcall(patina.docks.refresh, "board-71.board")
  end
end

-- The pane that has the focus (events.focus), kept for "Reconnect".
function on_event(event)
  if event.kind == "focus.changed" and event.pane then
    patina.store.set("pane", tostring(event.pane))
  elseif event.kind == "file.chosen" then
    -- The answer of the file dialog: the file name, never the path.
    local answer = patina.json.decode(event.data)
    if answer.ok then patina.toast.show("info", "Saved " .. answer.name) end
  end
end

function on_command(id, args)
  if id == "open-board" then
    patina.docks.open_view("board")
  elseif id == "export" then
    -- The user picks the place in a dialog of Patina; the plugin never learns the path.
    local lines = {}
    for i, task in ipairs(TASKS) do
      lines[#lines + 1] = (done(i) and "[x] " or "[ ] ") .. task
    end
    patina.files.save("export", "Save the task list", "tasks.txt", table.concat(lines, "\n") .. "\n")
  elseif id == "check" then
    -- "tracker" is the key of the net_target setting. Until the user has typed an address the
    -- call is refused.
    local ok, r = pcall(patina.net.fetch, { target = "tracker", method = "get", path = "/status" })
    if ok then
      patina.toast.show("info", "Tracker answered: " .. r.status)
    else
      patina.toast.show("warn", "Type the address of the tracker on the settings page first.")
    end
  elseif id == "reconnect" then
    -- The host of the active pane is not a secret; it is masked while presenting.
    local pane = tonumber(patina.store.get("pane"))
    local host = pane and patina.panes.host(pane)
    if not host then
      patina.toast.show("warn", "This pane has no host.")
      return
    end
    -- Patina asks the user with the host in the question; the call returns when it is asked.
    patina.commands.run("hosts.connect", { host = host.name })
  end
end
