//! Очередь записей и поток, который один владеет моделью.
use crate::{audio::RATE, model::Files};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, mpsc::{self, RecvTimeoutError, SyncSender}},
    time::{Duration, Instant},
};
use tinyasr::{Models, Transcription};
use tokio::sync::oneshot;

/// Модель занимает около 70 МБ, а загружается секунду-две: держим её, пока идёт разговор.
const IDLE: Duration = Duration::from_secs(120);
const QUEUE: usize = 8;
/// Одно ядро процессора оставляем колонке.
const THREADS: usize = 3;
/// Самый точный поиск из тех, что рекомендует библиотека.
const BEAM: usize = 4;
/// Насколько сильно ждать слов из подсказок. Подобрано на коротких фразах: 1,3 мало, с 4 слова мерещатся.
const HINTS_WEIGHT: f32 = 2.5;

pub struct Task {
    pub sound: Vec<f32>,
    pub language: &'static str,
    pub hints: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Heard {
    pub text: String,
    pub sound: Duration,
    /// Сколько заняла загрузка модели; ноль, если она уже была в памяти.
    pub loading: Duration,
    pub work: Duration,
}

type Answer = Result<Heard, String>;

#[derive(Clone)]
pub struct Recognizer(SyncSender<(Task, oneshot::Sender<Answer>)>);

impl Recognizer {
    pub fn start(files: Arc<Files>) -> Self {
        let (queue, tasks) = mpsc::sync_channel::<(Task, oneshot::Sender<Answer>)>(QUEUE);
        std::thread::spawn(move || {
            let mut models = None;
            loop {
                match tasks.recv_timeout(IDLE) {
                    // Заказчик не дождался: не тратим время.
                    Ok((_, reply)) if reply.is_closed() => {}
                    Ok((task, reply)) => {
                        let answer = catch_unwind(AssertUnwindSafe(|| hear(&files, &mut models, &task))).unwrap_or_else(|_| {
                            models = None;
                            Err("Распознавание сломалось на этой записи".into())
                        });
                        let _ = reply.send(answer);
                    }
                    Err(RecvTimeoutError::Timeout) => models = None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self(queue)
    }

    pub async fn hear(&self, task: Task) -> Answer {
        let (reply, answer) = oneshot::channel();
        self.0.try_send((task, reply)).map_err(|_| "Распознавание занято, повторите позже")?;
        answer.await.map_err(|_| "Распознавание остановлено".to_string())?
    }
}

fn hear(files: &Files, slot: &mut Option<Models>, task: &Task) -> Answer {
    let start = Instant::now();
    let mut loading = Duration::ZERO;
    let models = match slot {
        Some(models) => models,
        None => {
            let [model, voice] = files.paths();
            let mut models = Models::load_file(model, voice).map_err(|e| {
                files.discard();
                format!("Модель речи не читается, скачаю заново: {e}")
            })?;
            models.set_threads(THREADS);
            loading = start.elapsed();
            slot.insert(models)
        }
    };
    let mut listener = Transcription::new(models, task.language, BEAM)?;
    let hints: Vec<&str> = task.hints.iter().map(String::as_str).collect();
    listener.set_context_phrases(&hints, HINTS_WEIGHT);
    // Без тишины вокруг одно короткое слово принимается за шум.
    listener.push(&[0.0; RATE as usize / 2]);
    listener.push(&task.sound);
    listener.push(&[0.0; RATE as usize]);
    listener.finish();
    let mut text = String::new();
    for word in listener.flatten() {
        if !text.is_empty() && !word.join {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    let sound = Duration::from_secs_f64(task.sound.len() as f64 / RATE as f64);
    Ok(Heard { text, sound, loading, work: start.elapsed() - loading })
}
