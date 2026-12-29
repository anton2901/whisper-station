//! Минимальный HTTP/1.1-слой на стандартной библиотеке.
//!
//! Сервер локальный и однопользовательский: один запрос на соединение,
//! `Connection: close`, без chunked-кодирования.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;

pub const MAX_HEADERS: usize = 64 * 1024;
pub const MAX_BODY: usize = 64 * 1024 * 1024 + 8192;

pub struct Request {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

pub fn json_response(status: u16, body: &str) -> Response {
    Response {
        status,
        content_type: "application/json; charset=utf-8",
        body: body.as_bytes().to_vec(),
        headers: Vec::new(),
    }
}

pub fn text_response(status: u16, body: &str) -> Response {
    Response {
        status,
        content_type: "text/plain; charset=utf-8",
        body: body.as_bytes().to_vec(),
        headers: Vec::new(),
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

pub fn write_response(stream: &mut TcpStream, response: &Response) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n{}\r\n",
        response.status,
        reason(response.status),
        response.content_type,
        response.body.len(),
        response
            .headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}\r\n"))
            .collect::<String>()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

/// Читает один запрос. Ошибка возвращается как код и текст для JSON-ответа.
pub fn read_request(stream: &mut TcpStream) -> Result<Request, (u16, String)> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(position) = find(&buffer, b"\r\n\r\n") {
            break position;
        }
        if buffer.len() > MAX_HEADERS {
            return Err((431, "заголовки слишком большие".into()));
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err((400, "пустой запрос".into())),
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            Err(_) => return Err((408, "не удалось прочитать запрос".into())),
        }
    };

    let head = std::str::from_utf8(&buffer[..header_end])
        .map_err(|_| (400, "заголовки не UTF-8".to_string()))?;
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    if method.is_empty() || target.is_empty() {
        return Err((400, "некорректная строка запроса".into()));
    }
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| (400, "некорректный заголовок".to_string()))?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    let content_length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > MAX_BODY {
        return Err((413, "аудио больше предела".into()));
    }
    let expected = header_end + 4 + content_length;
    while buffer.len() < expected {
        match stream.read(&mut chunk) {
            Ok(0) => return Err((400, "тело запроса оборвано".into())),
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            Err(_) => return Err((408, "не удалось прочитать тело".into())),
        }
    }
    Ok(Request {
        method,
        target,
        headers,
        body: buffer[header_end + 4..expected].to_vec(),
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Экранирует строку и возвращает её в кавычках — готовое JSON-значение.
pub fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            character if (character as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => out.push(character),
        }
    }
    out.push('"');
    out
}

/// Параметры query-строки запроса (`?session=...&language=...`).
pub fn query(target: &str) -> HashMap<String, String> {
    let mut found = HashMap::new();
    let Some((_, raw)) = target.split_once('?') else {
        return found;
    };
    for item in raw.split('&') {
        if item.is_empty() {
            continue;
        }
        let (name, value) = item.split_once('=').unwrap_or((item, ""));
        found.insert(percent_decode(name), percent_decode(value));
    }
    found
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = |byte: u8| -> Option<u8> {
                    match byte {
                        b'0'..=b'9' => Some(byte - b'0'),
                        b'a'..=b'f' => Some(byte - b'a' + 10),
                        b'A'..=b'F' => Some(byte - b'A' + 10),
                        _ => None,
                    }
                };
                match (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(high * 16 + low);
                        index += 3;
                    }
                    _ => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query_parameters() {
        let params =
            query("/v1/audio/stream?session=abc&language=ru&prompt=Hello%2C+world&finish=1");
        assert_eq!(params.get("session").map(String::as_str), Some("abc"));
        assert_eq!(params.get("language").map(String::as_str), Some("ru"));
        assert_eq!(
            params.get("prompt").map(String::as_str),
            Some("Hello, world")
        );
        assert_eq!(params.get("finish").map(String::as_str), Some("1"));
        assert!(query("/health").is_empty());
    }
}
