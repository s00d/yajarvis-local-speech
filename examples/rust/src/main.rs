//! Пример: Rust-плагин распознаёт `voice.wav` из своей папки данных по кнопке в панели.
//! В plugin.json нужны "api": 2, "min_core": "0.11.2" и "permissions": ["plugins"].
use base64::{Engine, engine::general_purpose::STANDARD};
use jarvis_plugin_sdk::{Plugin, Response, Value, json, process};

struct Example(process::HostLink);

/// Готовая функция: скопируйте её в свой плагин.
async fn recognize(host: &process::HostLink, wav: &[u8]) -> Result<String, String> {
    let request = json!({"audio_b64": STANDARD.encode(wav), "hints": ["спрунки"]});
    let reply = host.call_plugin("local-speech", "transcribe_audio", request, 60_000).await?;
    if reply["ok"] != true {
        return Err(match reply["code"].as_str() {
            Some("not_found") => "Установите и включите плагин «Распознавание речи»".into(),
            _ => reply["error"].as_str().unwrap_or("Речь не распознана").into(),
        });
    }
    Ok(reply["result"]["text"].as_str().unwrap_or_default().into())
}

impl Plugin for Example {
    fn request(&self, method: &str, _params: Value) -> Response<'_> {
        let method = method.to_owned();
        Box::pin(async move {
            if method != "panel.action" {
                return Ok(Value::Null);
            }
            let wav = std::fs::read("voice.wav").map_err(|e| format!("voice.wav: {e}"))?;
            Ok(json!({"message": recognize(&self.0, &wav).await?}))
        })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let result = process::serve_rpc(|_, host| Ok(Box::new(Example(host)))).await;
    std::process::exit(result.is_err() as i32);
}
