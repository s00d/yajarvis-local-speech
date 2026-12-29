//! Файлы модели. В архив плагина они не влезают: скачиваются один раз и остаются в папке данных.
use flate2::write::GzDecoder;
use ring::digest::{Context, SHA256};
use std::{fs, io::Write, path::PathBuf, sync::{Arc, Mutex}, time::Duration};

/// Одни и те же файлы: страница автора и ревизия, с которой взят `vendor/tinyasr`.
const SOURCES: [&str; 2] = [
    "https://dkaraush.github.io/tinyasr/models",
    "https://raw.githubusercontent.com/dkaraush/tinyasr/39021c5372df3d311c9968583c60331e03ab097b/models",
];
/// Имена и SHA-256 сжатых файлов.
const FILES: [(&str, &str); 2] = [
    ("en-ru-uk.tzf", "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53"),
    ("silero_vad.onnx", "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13"),
];

#[derive(Default)]
struct Download {
    running: bool,
    error: Option<String>,
}

pub struct Files {
    http: reqwest::Client,
    folder: PathBuf,
    download: Mutex<Download>,
}

impl Files {
    pub fn new(folder: PathBuf) -> Arc<Self> {
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(30)).build();
        Arc::new(Self { http: http.expect("настройки TLS встроены"), folder, download: Mutex::default() })
    }

    pub fn paths(&self) -> [PathBuf; 2] {
        FILES.map(|(name, _)| self.folder.join(name))
    }

    /// Готова ли модель. Если нет, начинает скачивать её и говорит об этом.
    pub fn ready(self: &Arc<Self>) -> Result<(), String> {
        if self.paths().iter().all(|path| path.is_file()) {
            return Ok(());
        }
        let mut download = self.download.lock().unwrap();
        if !download.running {
            download.running = true;
            let files = self.clone();
            tokio::spawn(async move {
                let error = files.fetch().await.err();
                *files.download.lock().unwrap() = Download { running: false, error };
            });
        }
        let last = download.error.as_ref().map(|e| format!(" Прошлая попытка: {e}.")).unwrap_or_default();
        Err(format!("Модель речи скачивается, 35 МБ. Попробуйте через пару минут.{last}"))
    }

    /// Файлы испорчены: в следующий раз скачаются заново.
    pub fn discard(&self) {
        for path in self.paths() {
            let _ = fs::remove_file(path);
        }
    }

    async fn fetch(&self) -> Result<(), String> {
        for (name, hash) in FILES {
            if self.folder.join(name).is_file() {
                continue;
            }
            let mut done = Err(String::new());
            for source in SOURCES {
                done = self.save(&format!("{source}/{name}.gz"), name, hash).await;
                match &done {
                    Ok(()) => break,
                    Err(e) => eprintln!("{source}/{name}: {e}"),
                }
            }
            done?;
            eprintln!("скачан {name}");
        }
        Ok(())
    }

    /// Распаковывает на лету. Своё имя файл получает, только когда он целый и настоящий.
    async fn save(&self, url: &str, name: &str, hash: &str) -> Result<(), String> {
        let part = self.folder.join(format!("{name}.part"));
        let network = |e: reqwest::Error| if e.is_timeout() { "сервер не отвечает" } else { "нет соединения" };
        let disk = |e: std::io::Error| format!("не записать на диск: {e}");
        let work = async {
            let mut reply = self.http.get(url).send().await.map_err(network)?;
            if reply.status() != 200 {
                return Err(format!("сервер ответил {}", reply.status().as_u16()));
            }
            let mut file = GzDecoder::new(fs::File::create(&part).map_err(disk)?);
            let mut sum = Context::new(&SHA256);
            while let Some(piece) = reply.chunk().await.map_err(network)? {
                sum.update(&piece);
                file.write_all(&piece).map_err(disk)?;
            }
            file.finish().and_then(|file| file.sync_all()).map_err(disk)?;
            if hex(sum.finish().as_ref()) != hash {
                return Err("скачался не тот файл".into());
            }
            fs::rename(&part, self.folder.join(name)).map_err(disk)
        };
        let done = work.await;
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn keeps_only_a_whole_and_genuine_file() {
        let folder = std::env::temp_dir().join(format!("local-speech-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let files = Files::new(folder.clone());
        let mut packed = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        packed.write_all(b"model").unwrap();
        let packed = packed.finish().unwrap();
        let hash = hex(ring::digest::digest(&SHA256, &packed).as_ref());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/m.gz", listener.local_addr().unwrap());
        let half = packed[..packed.len() / 2].to_vec();
        tokio::spawn(async move {
            for body in [packed.clone(), half, packed] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0; 4096]).await.unwrap();
                stream.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n").await.unwrap();
                stream.write_all(&body).await.unwrap();
            }
        });
        assert_eq!(files.save(&url, "m", "другой").await.unwrap_err(), "скачался не тот файл");
        assert!(files.save(&url, "m", &hash).await.is_err());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        files.save(&url, "m", &hash).await.unwrap();
        assert_eq!(fs::read(folder.join("m")).unwrap(), b"model");
        fs::remove_dir_all(folder).unwrap();
    }
}
