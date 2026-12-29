-- Пример: Lua-плагин скачивает запись и отдаёт её плагину «Распознавание речи».
-- В plugin.json нужны "min_core": "0.11.2" и право "plugins".

-- Готовая функция: скопируйте её в свой плагин. Вернёт текст или nil и причину.
local function recognize(audio_b64)
  local reply = jarvis.plugins.call("local-speech", "transcribe_audio", {
    audio_b64 = audio_b64,
    hints = { "спрунки", "лабубу" },
  }, { timeout_ms = 60000 })
  if reply.ok then return reply.result.text end
  if reply.code == "not_found" then return nil, "Установите и включите плагин «Распознавание речи»" end
  return nil, reply.error
end

return {
  panel_action = function()
    local ok, file = pcall(jarvis.fetch, jarvis.settings.url, { response_encoding = "base64" })
    if not ok or not file.ok then return { message = "Запись не скачалась" } end
    local text, reason = recognize(file.body_base64)
    if not text then return { message = reason } end
    return { message = text ~= "" and text or "Речи не слышно" }
  end,
}
