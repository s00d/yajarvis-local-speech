//! Плагин YaJarvis: речь в текст на самой колонке, для «Своего пайплайна» и для других плагинов.
mod audio;
mod model;
mod recognizer;

use base64::{Engine, engine::general_purpose::STANDARD};
use jarvis_plugin_sdk::{Map, Plugin, Response, Value, json, process};
use model::Files;
use recognizer::{Heard, Recognizer, Task};
use std::{path::PathBuf, sync::{Arc, Mutex}};

const TOOL: &str = "transcribe_audio";
const ABOUT: &str = "Служебный инструмент для других плагинов: переводит присланную запись в текст. В разговоре с человеком не вызывай.";
/// Длинный список подсказок портит обычную речь.
const MOST_HINTS: usize = 50;

#[derive(Clone)]
struct Settings {
    language: &'static str,
    hints: Vec<String>,
}

impl Settings {
    fn read(settings: &Map<String, Value>) -> Self {
        let text = |key: &str| settings.get(key).and_then(Value::as_str).unwrap_or_default();
        let hints = text("hints").split(',').map(str::trim).filter(|word| !word.is_empty()).map(String::from).collect();
        // В панели вариант выглядит как «Русский (ru)».
        let code = text("language").rsplit('(').next().unwrap_or_default().trim_end_matches(')');
        Self { language: language(code).unwrap_or("ru"), hints }
    }
}

/// «ru», «ru-RU» и «RU» — одно и то же.
fn language(code: &str) -> Option<&'static str> {
    let code = code.trim().to_lowercase();
    ["ru", "uk", "en"].into_iter().find(|known| code.split(['-', '_']).next() == Some(known))
}

struct Speech {
    files: Arc<Files>,
    recognizer: Recognizer,
    settings: Mutex<Settings>,
    last: Mutex<Option<Heard>>,
}

impl Speech {
    async fn transcribe(&self, request: &Value) -> Result<Value, String> {
        let settings = self.settings.lock().unwrap().clone();
        let text = |key: &str| request[key].as_str().map(str::trim).filter(|value| !value.is_empty());
        let language = match text("language") {
            Some(code) => language(code).ok_or("Язык не поддерживается, есть ru, uk и en")?,
            None => settings.language,
        };
        let mut hints = settings.hints;
        hints.extend(request["hints"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|word| word.trim().to_string()));
        hints.retain(|word| !word.is_empty() && word.chars().count() <= 60);
        hints.truncate(MOST_HINTS);
        let bytes = STANDARD.decode(text("audio_b64").ok_or("Нужна запись в audio_b64")?).map_err(|_| "audio_b64: это не base64")?;
        let rate = request["rate"].as_u64().map_or(audio::RATE, |rate| rate.try_into().unwrap_or(0));
        let sound = audio::samples(&bytes, text("format").unwrap_or("wav"), rate)?;
        self.files.ready()?;
        let heard = self.recognizer.hear(Task { sound, language, hints }).await?;
        eprintln!("{}", timing(&heard));
        let answer = json!({"text": heard.text, "language": language, "seconds": heard.sound.as_secs_f64(), "ms": (heard.loading + heard.work).as_millis() as u64});
        *self.last.lock().unwrap() = Some(heard);
        Ok(answer)
    }

    fn status(&self) -> String {
        let last = self.last.lock().unwrap().as_ref().map(|heard| format!(" Последняя запись: {}.", timing(heard)));
        self.files.ready().map_or_else(|e| e, |()| format!("Модель на месте, речь распознаю.{}", last.unwrap_or_default()))
    }
}

fn timing(heard: &Heard) -> String {
    let [sound, loading, work] = [heard.sound, heard.loading, heard.work].map(|time| time.as_secs_f64());
    format!("{sound:.1} с звука, загрузка модели {loading:.1} с, разбор {work:.1} с")
}

impl Plugin for Speech {
    fn tools(&self) -> Vec<Value> {
        vec![json!({
            "type": "function", "name": TOOL, "description": ABOUT,
            "parameters": {
                "type": "object",
                "properties": {
                    "audio_b64": {"type": "string", "description": "Запись в base64."},
                    "format": {"type": "string", "enum": ["wav", "pcm"], "description": "wav: 16 бит, любая частота, моно или стерео. pcm: 16 бит моно без заголовка. По умолчанию wav."},
                    "rate": {"type": "integer", "description": "Частота для pcm, по умолчанию 16000."},
                    "language": {"type": "string", "enum": ["ru", "uk", "en"], "description": "По умолчанию язык из настроек."},
                    "hints": {"type": "array", "items": {"type": "string"}, "description": "Редкие слова, которых стоит ждать."},
                },
                "required": ["audio_b64"],
            },
        })]
    }

    fn configure(&self, settings: Map<String, Value>) {
        *self.settings.lock().unwrap() = Settings::read(&settings);
    }

    fn request(&self, method: &str, params: Value) -> Response<'_> {
        let method = method.to_owned();
        Box::pin(async move {
            match method.as_str() {
                "tool" if params["name"] == TOOL => self.transcribe(&params["arguments"]).await,
                "tool" => Err("Нет такого инструмента".into()),
                "stt.transcribe" => self.transcribe(&params).await,
                "panel.action" => Ok(json!({"message": self.status()})),
                _ => Ok(Value::Null),
            }
        })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let result = process::serve_rpc(|init, _| {
        // Ядро запускает плагин в его папке данных, она переживает обновления.
        let files = Files::new(PathBuf::from("."));
        let _ = files.ready(); // начинает скачивать модель
        Ok(Box::new(Speech {
            recognizer: Recognizer::start(files.clone()),
            files,
            settings: Mutex::new(Settings::read(&init.settings)),
            last: Mutex::default(),
        }))
    })
    .await;
    // Обычный выход ждал бы поток tokio, застрявший в чтении stdin.
    std::process::exit(result.is_err() as i32);
}

#[test]
fn settings_and_languages() {
    let settings = json!({"language": "Украинский (uk)", "hints": " спрунки, ,лабубу "});
    let settings = Settings::read(settings.as_object().unwrap());
    assert_eq!((settings.language, settings.hints.len()), ("uk", 2));
    assert_eq!(Settings::read(&Map::new()).language, "ru");
    assert_eq!((language("ru-RU"), language("EN_us"), language("de"), language("")), (Some("ru"), Some("en"), None, None));
}
