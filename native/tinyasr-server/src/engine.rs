//! Загрузка tinyasr и инференс. Модель читается из каталога модели.

use std::path::Path;
use std::time::{Duration, Instant};

use tinyasr::{Models, Transcription, Word};

pub struct Loaded {
    models: Models,
    lid: Option<tinyasr::lid::Model>,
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

pub struct Engine {
    beam: usize,
    ready: bool,
    error: Option<String>,
    models: Option<Models>,
    lid: Option<tinyasr::lid::Model>,
    last_activity: Instant,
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
            .as_ref()
            .ok_or_else(|| "модель не загружена".to_string())?;
        let mut language = language.trim().to_string();
        if language.is_empty() || language.eq_ignore_ascii_case("auto") {
            let lid = self.lid.as_ref().ok_or_else(|| {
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
}

fn words_text(words: &[Word]) -> String {
    let mut out = String::new();
    for (index, word) in words.iter().enumerate() {
        if index > 0 && !word.join {
            out.push(' ');
        }
        out.push_str(&word.text);
    }
    out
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
}
