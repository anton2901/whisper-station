//! Загрузка tinyasr, файловый инференс и живые сессии для HUD.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use tinyasr::{Event, Models, Options, Session, Transcription, Word};

const LIVE_TTL: Duration = Duration::from_secs(180);
const LIVE_MAX: usize = 4;
const AUTO_MIN_SAMPLES: usize = 16_000;
const AUTO_MAX_SAMPLES: usize = 30 * 16_000;

pub struct Loaded {
    models: &'static Models,
    lid: Option<&'static tinyasr::lid::Model>,
}

pub struct Segment {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

pub struct Transcript {
    pub text: String,
    pub language: String,
    #[allow(dead_code)]
    pub duration: f64,
    pub segments: Vec<Segment>,
}

pub struct StreamReply {
    pub text: String,
    pub language: Option<String>,
}

enum LiveCommand {
    Push {
        pcm: Vec<f32>,
        finish: bool,
        reply: Sender<Result<StreamReply, String>>,
    },
    Cancel,
}

struct LiveHandle {
    tx: Sender<LiveCommand>,
    last_used: Instant,
}

pub struct Engine {
    beam: usize,
    ready: bool,
    error: Option<String>,
    models: Option<&'static Models>,
    lid: Option<&'static tinyasr::lid::Model>,
    last_activity: Instant,
    live: HashMap<String, LiveHandle>,
}

impl Engine {
    pub fn loading(beam: usize) -> Self {
        Self {
            beam,
            ready: false,
            error: None,
            models: None,
            lid: None,
            last_activity: Instant::now(),
            live: HashMap::new(),
        }
    }

    pub fn load(dir: &Path, model: &str, threads: usize) -> Result<Loaded, String> {
        let asr = dir.join("model.tzf");
        let vad = dir.join("silero_vad.onnx");
        if !asr.is_file() {
            return Err(format!(
                "модель {model} не скачана: whisper-station model download --name {model} --yes"
            ));
        }
        if !vad.is_file() {
            return Err(format!(
                "для модели {model} нет silero_vad.onnx: переустановите модель"
            ));
        }
        let asr_path = asr.display().to_string();
        let vad_path = vad.display().to_string();
        let mut models = Models::load_file(&asr_path, &vad_path)
            .map_err(|reason| format!("не удалось загрузить модель {model}: {reason}"))?;
        models.set_threads(threads);
        let lid = match dir.join("tinylid.bin") {
            path if path.is_file() => {
                let mut lid = tinyasr::lid::Model::from_file(&path)
                    .map_err(|reason| format!("не удалось загрузить tinylid: {reason}"))?;
                let vad_bytes = std::fs::read(&vad).map_err(|error| format!("VAD: {error}"))?;
                lid.set_vad(&vad_bytes)
                    .map_err(|reason| format!("tinylid не принял VAD: {reason}"))?;
                lid.set_threads(threads);
                Some(lid)
            }
            _ => None,
        };
        // Модель живёт до конца процесса: так Session может хранить ссылку на
        // неё внутри отдельного потока живой сессии.
        let models: &'static Models = Box::leak(Box::new(models));
        let lid = lid.map(|model| -> &'static tinyasr::lid::Model { Box::leak(Box::new(model)) });
        Ok(Loaded { models, lid })
    }

    pub fn finish_loading(&mut self, loaded: Result<Loaded, String>) {
        match loaded {
            Ok(loaded) => {
                self.models = Some(loaded.models);
                self.lid = loaded.lid;
                self.ready = true;
                self.error = None;
                self.last_activity = Instant::now();
            }
            Err(message) => {
                self.error = Some(message);
                self.ready = false;
            }
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn idle_for(&self) -> Duration {
        self.last_activity.elapsed()
    }

    pub fn transcribe(
        &mut self,
        pcm: &[f32],
        language: &str,
        prompt: &str,
    ) -> Result<Transcript, String> {
        let models = self
            .models
            .ok_or_else(|| "модель не загружена".to_string())?;
        let mut language = language.trim().to_string();
        if language.is_empty() || language.eq_ignore_ascii_case("auto") {
            let lid = self.lid.ok_or_else(|| {
                "для языка auto нужен tinylid.bin: переустановите модель tinyasr".to_string()
            })?;
            let candidates = models.langs();
            let (detected, _probability) = lid
                .detect(pcm, &candidates)
                .ok_or_else(|| "не удалось определить язык: в записи нет речи".to_string())?;
            language = detected;
        }

        let mut transcription =
            Transcription::new(models, &language, self.beam).map_err(|reason| reason)?;
        let phrases = split_hotwords(prompt);
        if !phrases.is_empty() {
            transcription.set_context_phrases(&phrases, 0.0);
        }
        transcription.push(pcm);
        transcription.finish();
        let language = transcription.lang().to_string();
        let mut segments = Vec::new();
        for words in transcription {
            let text = words_text(&words);
            if text.trim().is_empty() {
                continue;
            }
            let start = words.first().map(|word| word.start).unwrap_or(0.0);
            let end = words.last().map(|word| word.end).unwrap_or(start);
            segments.push(Segment { start, end, text });
        }
        let text = segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        self.last_activity = Instant::now();
        Ok(Transcript {
            text,
            language,
            duration: pcm.len() as f64 / 16_000.0,
            segments,
        })
    }

    /// Один шаг живой сессии: накопить PCM и вернуть текущий текст.
    pub fn stream_push(
        &mut self,
        id: &str,
        language: &str,
        prompt: &str,
        pcm: &[f32],
        finish: bool,
    ) -> Result<StreamReply, String> {
        let models = self
            .models
            .ok_or_else(|| "модель не загружена".to_string())?;
        self.prune_live();
        self.last_activity = Instant::now();
        if !self.live.contains_key(id) {
            let tx = spawn_live(
                models,
                self.lid,
                self.beam,
                language.to_string(),
                prompt.to_string(),
            )?;
            self.live.insert(
                id.to_string(),
                LiveHandle {
                    tx,
                    last_used: Instant::now(),
                },
            );
        }
        let handle = self
            .live
            .get_mut(id)
            .ok_or_else(|| "живая сессия недоступна".to_string())?;
        handle.last_used = Instant::now();
        let (reply_tx, reply_rx) = mpsc::channel();
        if handle
            .tx
            .send(LiveCommand::Push {
                pcm: pcm.to_vec(),
                finish,
                reply: reply_tx,
            })
            .is_err()
        {
            self.live.remove(id);
            return Err("живая сессия завершилась".to_string());
        }
        let result = reply_rx
            .recv()
            .map_err(|_| "живая сессия завершилась".to_string())?;
        if finish || result.is_err() {
            self.live.remove(id);
        }
        self.last_activity = Instant::now();
        result
    }

    pub fn stream_cancel(&mut self, id: &str) {
        if let Some(handle) = self.live.remove(id) {
            let _ = handle.tx.send(LiveCommand::Cancel);
        }
    }

    fn prune_live(&mut self) {
        let now = Instant::now();
        let expired = self
            .live
            .iter()
            .filter(|(_, handle)| now.duration_since(handle.last_used) > LIVE_TTL)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in expired {
            self.stream_cancel(&id);
        }
        while self.live.len() > LIVE_MAX {
            let oldest = self
                .live
                .iter()
                .min_by_key(|(_, handle)| handle.last_used)
                .map(|(id, _)| id.clone());
            let Some(id) = oldest else { break };
            self.stream_cancel(&id);
        }
    }
}

fn spawn_live(
    models: &'static Models,
    lid: Option<&'static tinyasr::lid::Model>,
    beam: usize,
    language: String,
    prompt: String,
) -> Result<Sender<LiveCommand>, String> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("tinyasr-live".into())
        .spawn(move || live_worker(models, lid, beam, language, prompt, rx))
        .map_err(|error| format!("не удалось запустить живую сессию: {error}"))?;
    Ok(tx)
}

fn live_worker(
    models: &'static Models,
    lid: Option<&'static tinyasr::lid::Model>,
    beam: usize,
    language: String,
    prompt: String,
    rx: Receiver<LiveCommand>,
) {
    let mut live = LiveState::new(models, lid, beam, language, prompt);
    while let Ok(command) = rx.recv() {
        match command {
            LiveCommand::Cancel => return,
            LiveCommand::Push { pcm, finish, reply } => {
                let result = live.push(&pcm, finish);
                let _ = reply.send(result);
                if finish {
                    return;
                }
            }
        }
    }
}

struct LiveState {
    models: &'static Models,
    lid: Option<&'static tinyasr::lid::Model>,
    beam: usize,
    requested_language: String,
    phrases: Vec<String>,
    session: Option<Session<'static>>,
    actual_language: Option<String>,
    buffered: Vec<f32>,
    detect_wait: usize,
    committed: Vec<Word>,
    partial: Vec<Word>,
}

impl LiveState {
    fn new(
        models: &'static Models,
        lid: Option<&'static tinyasr::lid::Model>,
        beam: usize,
        language: String,
        prompt: String,
    ) -> Self {
        let requested_language = language.trim().to_string();
        Self {
            models,
            lid,
            beam,
            requested_language,
            phrases: split_hotwords(&prompt)
                .into_iter()
                .map(str::to_string)
                .collect(),
            session: None,
            actual_language: None,
            buffered: Vec::new(),
            detect_wait: 0,
            committed: Vec::new(),
            partial: Vec::new(),
        }
    }

    fn is_auto(&self) -> bool {
        self.requested_language.is_empty() || self.requested_language.eq_ignore_ascii_case("auto")
    }

    fn push(&mut self, pcm: &[f32], finish: bool) -> Result<StreamReply, String> {
        if self.session.is_none() {
            if self.is_auto() {
                self.buffered.extend_from_slice(pcm);
                self.detect_wait += pcm.len();
                if self.buffered.len() > AUTO_MAX_SAMPLES {
                    let drop = self.buffered.len() - AUTO_MAX_SAMPLES;
                    self.buffered.drain(..drop);
                }
                self.try_detect()?;
            } else {
                let language = self.requested_language.clone();
                self.create_session(&language)?;
                self.push_to_session(pcm);
            }
        } else {
            self.push_to_session(pcm);
        }
        if finish {
            if self.session.is_none() && self.is_auto() {
                self.try_detect()?;
            }
            if self.session.is_some() {
                let events = self.session.as_mut().map(|session| session.finish());
                if let Some(events) = events {
                    self.apply(events);
                }
            }
        }
        Ok(StreamReply {
            text: live_text(&self.committed, &self.partial),
            language: self.actual_language.clone(),
        })
    }

    fn try_detect(&mut self) -> Result<(), String> {
        if self.session.is_some() || !self.is_auto() || self.buffered.len() < AUTO_MIN_SAMPLES {
            return Ok(());
        }
        if self.detect_wait < AUTO_MIN_SAMPLES {
            return Ok(());
        }
        self.detect_wait = 0;
        let lid = self.lid.ok_or_else(|| {
            "для языка auto нужен tinylid.bin: переустановите модель tinyasr".to_string()
        })?;
        let candidates = self.models.langs();
        if let Some((language, _probability)) = lid.detect(&self.buffered, &candidates) {
            self.create_session(&language)?;
            let buffered = std::mem::take(&mut self.buffered);
            if let Some(session) = self.session.as_mut() {
                let events = session.push(&buffered);
                self.apply(events);
            }
        }
        Ok(())
    }

    fn create_session(&mut self, language: &str) -> Result<(), String> {
        let options = Options {
            beam: self.beam,
            ..Options::default()
        };
        let mut session = Session::new(self.models, language, options)?;
        if !self.phrases.is_empty() {
            let phrases = self.phrases.iter().map(String::as_str).collect::<Vec<_>>();
            session.set_context_phrases(&phrases, 0.0);
        }
        self.actual_language = Some(session.lang().to_string());
        self.session = Some(session);
        Ok(())
    }

    fn push_to_session(&mut self, pcm: &[f32]) {
        if let Some(session) = self.session.as_mut() {
            let events = session.push(pcm);
            self.apply(events);
        }
    }

    fn apply(&mut self, events: Vec<Event>) {
        for event in events {
            match event {
                Event::Commit(words) => {
                    self.committed.extend(words);
                    self.partial.clear();
                }
                Event::Replace(words) => {
                    self.committed = words;
                    self.partial.clear();
                }
                Event::Partial { open, tail } => {
                    self.partial = open;
                    self.partial.extend(tail);
                }
                Event::Eou { .. } => {}
            }
        }
    }
}

fn live_text(committed: &[Word], partial: &[Word]) -> String {
    let mut out = String::new();
    for word in committed.iter().chain(partial.iter()) {
        if !out.is_empty() && !word.join {
            out.push(' ');
        }
        out.push_str(&word.text);
    }
    out
}

fn words_text(words: &[Word]) -> String {
    live_text(words, &[])
}

fn split_hotwords(prompt: &str) -> Vec<&str> {
    prompt
        .split([',', '\n'])
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_hotwords() {
        assert_eq!(
            split_hotwords("Kubernetes, ChargeBee,  «Авито» "),
            vec!["Kubernetes", "ChargeBee", "«Авито»"]
        );
        assert!(split_hotwords("  ").is_empty());
    }

    #[test]
    fn joins_words_with_script_join() {
        let words = vec![
            Word {
                text: "Hello".into(),
                start: 0.0,
                end: 0.5,
                join: false,
            },
            Word {
                text: ",".into(),
                start: 0.5,
                end: 0.5,
                join: true,
            },
            Word {
                text: "мир".into(),
                start: 0.5,
                end: 1.0,
                join: false,
            },
        ];
        assert_eq!(words_text(&words), "Hello, мир");
    }

    #[test]
    fn joins_committed_and_partial() {
        let committed = vec![Word {
            text: "Hello".into(),
            start: 0.0,
            end: 0.5,
            join: false,
        }];
        let partial = vec![Word {
            text: "мир".into(),
            start: 0.5,
            end: 1.0,
            join: false,
        }];
        assert_eq!(live_text(&committed, &partial), "Hello мир");
    }
}
