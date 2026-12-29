-- Проверка примера без колонки: luajit examples/lua/test.lua
local reply, asked
jarvis = {
  settings = { url = "http://192.168.1.2/voice.wav" },
  fetch = function() return { ok = true, body_base64 = "UklGRg==" } end,
  plugins = { call = function(id, tool, args) asked = { id, tool, args.audio_b64 }; return reply end },
}
local plugin = dofile((arg[0]:gsub("test%.lua$", "main.lua")))
reply = { ok = true, result = { text = "Привет." } }
assert(plugin.panel_action().message == "Привет.")
assert(table.concat(asked, " ") == "local-speech transcribe_audio UklGRg==")
reply = { ok = true, result = { text = "" } }
assert(plugin.panel_action().message == "Речи не слышно")
reply = { ok = false, code = "not_found", error = "x" }
assert(plugin.panel_action().message:find("Установите"))
jarvis.fetch = function() error("нет сети") end
assert(plugin.panel_action().message == "Запись не скачалась")
print("ok")
