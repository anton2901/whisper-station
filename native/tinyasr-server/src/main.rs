//! Локальный OpenAI-совместимый сервер распознавания на tinyasr.
//!
//! Повторяет контракт встроенного Python-сервера: `/health`, `/v1/models`,
//! `/v1/audio/transcriptions`. Запускается приложением как отдельный процесс,
//! поэтому сбой нативной библиотеки не роняет Qt-приложение.

mod engine;
mod http;
mod multipart;
mod wav;

use std::collections::HashSet;
use std::env;
use std::net::TcpListener;
use std::process;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use engine::Engine;
use http::{Request, Response};
use multipart::Form;
use wav::{parse_wav, pcm16_to_f32};

const LOOPBACK_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "::1"];
const ENDPOINT: &str = "/v1/audio/transcriptions";
const DEFAULT_IDLE_SECONDS: u64 = 1800;
const MAX_AUDIO: usize = 64 * 1024 * 1024 + 8192;
const MAX_STREAM_CHUNK: usize = 4 * 1024 * 1024;

struct Config {
    host: String,
    port: u16,
    model: String,
    models_dir: std::path::PathBuf,
    threads: usize,
    beam: usize,
    parent_pid: i32,
    idle_seconds: u64,
}

impl Config {
    fn from_env() -> Result<Self, String> {
        let host = env::var("WHISPER_HOST").unwrap_or_else(|_| "127.0.0.1".into());
        if !LOOPBACK_HOSTS.contains(&host.as_str()) {
            return Err(format!(
                "WHISPER_HOST={host:?}: сервер слушает только loopback (127.0.0.1, localhost, ::1)"
            ));
        }
        let port = match env::var("WHISPER_PORT") {
            Ok(raw) => raw
                .trim()
                .parse::<u16>()
                .map_err(|_| format!("WHISPER_PORT={raw:?} — не число"))?,
            Err(_) => 8765,
        };
        let model = env::var("WHISPER_MODEL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "tinyasr-en-ru-uk".into());
        let models_dir = env::var("WHISPER_MODELS_DIR")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .map(std::path::PathBuf::from)
            .ok_or_else(|| "WHISPER_MODELS_DIR не задан".to_string())?;
        Ok(Self {
            host,
            port,
            model,
            models_dir,
            threads: parse("WHISPER_THREADS").unwrap_or(0),
            beam: parse("WHISPER_BEAM").unwrap_or(4).max(1),
            parent_pid: parse("WHISPER_PARENT_PID").unwrap_or(0),
            idle_seconds: parse("WHISPER_IDLE_SECONDS").unwrap_or(DEFAULT_IDLE_SECONDS),
        })
    }

    fn threads_effective(&self) -> usize {
        if self.threads > 0 {
            return self.threads;
        }
        if let Some(cores) = physical_cores() {
            return cores;
        }
        let cores = thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(4);
        cores.saturating_sub(2).max(2)
    }
}

/// Физические ядра: на i5-12400F 6 потоков быстрее 10 логических (HT не
/// помогает tinyasr; замер — в docs/VERIFICATION.md).
fn physical_cores() -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        let entries = std::fs::read_dir("/sys/devices/system/cpu").ok()?;
        let mut seen = HashSet::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("cpu") || !name[3..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let topology = entry.path().join("topology");
            let Ok(package) = std::fs::read_to_string(topology.join("physical_package_id")) else {
                continue;
            };
            let Ok(core) = std::fs::read_to_string(topology.join("core_id")) else {
                continue;
            };
            seen.insert((package.trim().to_string(), core.trim().to_string()));
        }
        if !seen.is_empty() {
            return Some(seen.len());
        }
    }
    None
}

fn parse<T: std::str::FromStr>(name: &str) -> Option<T> {
    env::var(name).ok()?.trim().parse().ok()
}

#[derive(Clone)]
struct State {
    inner: Arc<Mutex<Engine>>,
}

impl State {
    fn new(cfg: &Config) -> Self {
        let state = Self {
            inner: Arc::new(Mutex::new(Engine::loading(cfg.beam))),
        };
        let inner = Arc::clone(&state.inner);
        let model = cfg.model.clone();
        let dir = model_dir(cfg);
        let threads = cfg.threads_effective();
        thread::Builder::new()
            .name("model-loader".into())
            .spawn(move || {
                let loaded = Engine::load(&dir, &model, threads);
                match &loaded {
                    Ok(_) => log(&format!("модель {model} загружена из {}", dir.display())),
                    Err(message) => log(message),
                }
                if let Ok(mut engine) = inner.lock() {
                    engine.finish_loading(loaded);
                }
            })
            .expect("model-loader thread");
        state
    }
}

fn model_dir(cfg: &Config) -> std::path::PathBuf {
    cfg.models_dir.join(&cfg.model)
}

fn missing_model(cfg: &Config) -> Option<String> {
    let dir = model_dir(cfg);
    if !dir.join("model.tzf").is_file() {
        return Some(format!(
            "модель {} не скачана: whisper-station model download --name {} --yes",
            cfg.model, cfg.model
        ));
    }
    if !dir.join("silero_vad.onnx").is_file() {
        return Some(format!(
            "для модели {} нет silero_vad.onnx: переустановите модель",
            cfg.model
        ));
    }
    None
}

fn watch_lifetime(cfg: Arc<Config>, state: State) {
    loop {
        thread::sleep(Duration::from_secs(2));
        if cfg.parent_pid > 0 && !parent_alive(cfg.parent_pid) {
            log(&format!(
                "приложение {} завершилось — останавливаюсь",
                cfg.parent_pid
            ));
            process::exit(0);
        }
        if cfg.idle_seconds > 0 {
            let idle = state
                .inner
                .lock()
                .map(|engine| engine.idle_for().as_secs() >= cfg.idle_seconds)
                .unwrap_or(false);
            if idle {
                log(&format!("простой {} с — останавливаюсь", cfg.idle_seconds));
                process::exit(0);
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn parent_alive(pid: i32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(target_os = "linux"))]
fn parent_alive(_pid: i32) -> bool {
    true
}

pub fn log(message: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs())
        .unwrap_or(0);
    eprintln!("[{now}] {message}");
}

fn handle(mut stream: std::net::TcpStream, cfg: &Config, state: &State) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    match http::read_request(&mut stream) {
        Ok(request) => {
            let response = route_request(&request, cfg, state);
            let _ = http::write_response(&mut stream, &response);
        }
        Err((status, message)) => {
            let response = json_error(status, &message);
            let _ = http::write_response(&mut stream, &response);
        }
    }
}

fn json_error(status: u16, message: &str) -> Response {
    http::json_response(
        status,
        &format!("{{\"error\":{}}}", http::json_string(message)),
    )
}

fn transcribe_response(request: &Request, state: &State) -> Response {
    let content_type = request.header("content-type").unwrap_or("");
    let boundary = match multipart::boundary_of(content_type) {
        Ok(value) => value,
        Err(message) => return json_error(415, &message),
    };
    let form = match Form::parse(&request.body, &boundary) {
        Ok(value) => value,
        Err(message) => return json_error(400, &message),
    };
    let Some(part) = form.files.get("file") else {
        return json_error(400, "нет поля file с аудио");
    };
    if part.data.len() > MAX_AUDIO {
        return json_error(413, "аудио больше предела");
    }
    let wav = match parse_wav(&part.data) {
        Ok(value) => value,
        Err(message) => return json_error(400, &message),
    };
    let language = form
        .fields
        .get("language")
        .map(String::as_str)
        .unwrap_or("auto");
    let prompt = form.fields.get("prompt").map(String::as_str).unwrap_or("");
    let format = form
        .fields
        .get("response_format")
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_else(|| "json".into());

    let mut engine = match state.inner.lock() {
        Ok(value) => value,
        Err(_) => return json_error(500, "движок недоступен"),
    };
    if !engine.is_ready() {
        if let Some(error) = engine.error() {
            return json_error(503, error);
        }
        return json_error(503, "модель ещё загружается");
    }
    let result = match engine.transcribe(&wav.pcm, language, prompt) {
        Ok(value) => value,
        Err(message) => return json_error(400, &message),
    };
    match format.as_str() {
        "text" => http::text_response(200, &result.text),
        "verbose_json" => {
            let segments = result
                .segments
                .iter()
                .map(|segment| {
                    format!(
                        "{{\"start\":{:.2},\"end\":{:.2},\"text\":{}}}",
                        segment.start,
                        segment.end,
                        http::json_string(&segment.text)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            http::json_response(
                200,
                &format!(
                    "{{\"text\":{},\"language\":{},\"duration\":{:.2},\"segments\":[{}]}}",
                    http::json_string(&result.text),
                    http::json_string(&result.language),
                    result.duration,
                    segments
                ),
            )
        }
        _ => http::json_response(
            200,
            &format!("{{\"text\":{}}}", http::json_string(&result.text)),
        ),
    }
}

fn stream_response(request: &Request, state: &State) -> Response {
    let params = http::query(&request.target);
    let id = params.get("session").map(String::as_str).unwrap_or("");
    if id.is_empty() || id.len() > 128 {
        return json_error(400, "нет session");
    }
    if params.get("cancel").is_some_and(|value| value == "1") {
        if let Ok(mut engine) = state.inner.lock() {
            engine.stream_cancel(id);
        }
        return http::json_response(200, "{\"text\":\"\"}");
    }
    if request.body.len() > MAX_STREAM_CHUNK {
        return json_error(413, "аудио больше предела");
    }
    let pcm = match pcm16_to_f32(&request.body) {
        Ok(value) => value,
        Err(message) => return json_error(400, &message),
    };
    let language = params.get("language").map(String::as_str).unwrap_or("auto");
    let prompt = params.get("prompt").map(String::as_str).unwrap_or("");
    let finish = params.get("finish").is_some_and(|value| value == "1");
    let mut engine = match state.inner.lock() {
        Ok(value) => value,
        Err(_) => return json_error(500, "движок недоступен"),
    };
    if !engine.is_ready() {
        if let Some(error) = engine.error() {
            return json_error(503, error);
        }
        return json_error(503, "модель ещё загружается");
    }
    match engine.stream_push(id, language, prompt, &pcm, finish) {
        Ok(reply) => http::json_response(
            200,
            &format!(
                "{{\"text\":{},\"language\":{}}}",
                http::json_string(&reply.text),
                match &reply.language {
                    Some(language) => http::json_string(language),
                    None => "null".into(),
                }
            ),
        ),
        Err(message) => json_error(400, &message),
    }
}

fn health(cfg: &Config, state: &State) -> Response {
    let (status, error) = match state.inner.lock() {
        Ok(engine) if engine.is_ready() => ("ok", None),
        Ok(engine) => {
            if engine.error().is_some() {
                ("error", engine.error().map(str::to_string))
            } else {
                ("loading", None)
            }
        }
        Err(_) => ("error", Some("движок недоступен".into())),
    };
    let error = error.or_else(|| missing_model(cfg));
    let status = if error.is_some() { "error" } else { status };
    let payload = format!(
        "{{\"status\":{},\"engine\":\"tinyasr\",\"model\":{},\"device\":\"cpu\",\"compute_type\":\"int4\",\"threads\":{},\"pid\":{},\"parentPid\":{},\"idleSeconds\":{},\"error\":{},\"fallback\":null}}",
        http::json_string(status),
        http::json_string(&cfg.model),
        cfg.threads_effective(),
        process::id(),
        cfg.parent_pid,
        cfg.idle_seconds,
        match &error {
            Some(message) => http::json_string(message),
            None => "null".into(),
        }
    );
    http::json_response(200, &payload)
}

fn route_request(request: &Request, cfg: &Config, state: &State) -> Response {
    let path = request
        .target
        .split('?')
        .next()
        .unwrap_or("")
        .trim_end_matches('/');
    let path = if path.is_empty() { "/" } else { path };
    match (request.method.as_str(), path) {
        ("GET", "/health") => health(cfg, state),
        ("GET", "/v1/models") | ("GET", "/models") => http::json_response(
            200,
            &format!(
                "{{\"object\":\"list\",\"data\":[{{\"id\":{},\"object\":\"model\"}}]}}",
                http::json_string(&cfg.model)
            ),
        ),
        ("POST", ENDPOINT) => transcribe_response(request, state),
        ("POST", "/v1/audio/stream") => stream_response(request, state),
        _ => json_error(404, "not found"),
    }
}

fn main() {
    let cfg = match Config::from_env() {
        Ok(value) => Arc::new(value),
        Err(message) => {
            eprintln!("{message}");
            process::exit(2);
        }
    };
    if let Some(message) = missing_model(&cfg) {
        log(&message);
    }
    let state = State::new(&cfg);
    let listener = match TcpListener::bind((cfg.host.as_str(), cfg.port)) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("не удалось слушать {}:{}: {error}", cfg.host, cfg.port);
            process::exit(1);
        }
    };
    log(&format!(
        "tinyasr-сервер слушает {}:{}, модель {}",
        cfg.host, cfg.port, cfg.model
    ));

    if cfg.parent_pid > 0 || cfg.idle_seconds > 0 {
        let cfg_for_watch = Arc::clone(&cfg);
        let state_for_watch = state.clone();
        thread::spawn(move || watch_lifetime(cfg_for_watch, state_for_watch));
    }

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let cfg_for_thread = Arc::clone(&cfg);
                let state_for_thread = state.clone();
                thread::spawn(move || handle(stream, &cfg_for_thread, &state_for_thread));
            }
            Err(error) => log(&format!("accept: {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(model: &str) -> Config {
        let mut models_dir = std::env::temp_dir();
        models_dir.push(format!("ws-tinyasr-test-{}", process::id()));
        Config {
            host: "127.0.0.1".into(),
            port: 0,
            model: model.into(),
            models_dir,
            threads: 2,
            beam: 4,
            parent_pid: 0,
            idle_seconds: 0,
        }
    }

    fn test_state() -> State {
        State {
            inner: Arc::new(Mutex::new(Engine::loading(4))),
        }
    }

    fn request(method: &str, target: &str) -> Request {
        Request {
            method: method.into(),
            target: target.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    #[test]
    fn health_has_engine_and_missing_model() {
        let cfg = test_config("tinyasr-en-ru-uk");
        let response = route_request(&request("GET", "/health"), &cfg, &test_state());
        assert_eq!(response.status, 200);
        let body = String::from_utf8(response.body).unwrap();
        assert!(body.contains("\"engine\":\"tinyasr\""));
        assert!(body.contains("\"status\":\"error\""));
        assert!(body.contains("не скачана"));
    }

    #[test]
    fn models_and_unknown_route() {
        let cfg = test_config("tinyasr-en-ru-uk");
        let state = test_state();
        let models = route_request(&request("GET", "/v1/models"), &cfg, &state);
        let body = String::from_utf8(models.body).unwrap();
        assert!(body.contains("tinyasr-en-ru-uk"));
        let missing = route_request(&request("GET", "/nope"), &cfg, &state);
        assert_eq!(missing.status, 404);
    }
}
