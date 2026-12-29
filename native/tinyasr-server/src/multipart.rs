//! Разбор `multipart/form-data` без внешних зависимостей.

use std::collections::HashMap;

pub struct FilePart {
    pub data: Vec<u8>,
    #[allow(dead_code)]
    pub filename: String,
    #[allow(dead_code)]
    pub content_type: String,
}

pub struct Form {
    pub fields: HashMap<String, String>,
    pub files: HashMap<String, FilePart>,
}

pub fn boundary_of(content_type: &str) -> Result<String, String> {
    if !content_type
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
    {
        return Err("нужен multipart/form-data".into());
    }
    for part in content_type.split(';').skip(1) {
        let part = part.trim();
        if let Some(value) = part.strip_prefix("boundary=") {
            let value = value.trim().trim_matches('"');
            if !value.is_empty() {
                return Ok(value.to_string());
            }
        }
    }
    Err("в multipart нет boundary".into())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parameters(value: &str) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for part in value.split(';').skip(1) {
        let part = part.trim();
        if let Some((name, raw)) = part.split_once('=') {
            let raw = raw.trim().trim_matches('"');
            found.insert(name.trim().to_ascii_lowercase(), raw.to_string());
        }
    }
    found
}

impl Form {
    pub fn parse(body: &[u8], boundary: &str) -> Result<Self, String> {
        let marker = format!("--{boundary}");
        let delimiter = format!("\r\n--{boundary}");
        let start =
            find(body, marker.as_bytes()).ok_or_else(|| "нет boundary в теле".to_string())?;
        let mut position = start + marker.len();
        let mut fields = HashMap::new();
        let mut files = HashMap::new();

        loop {
            if body[position..].starts_with(b"--") {
                break;
            }
            if !body[position..].starts_with(b"\r\n") {
                return Err("некорректный multipart: после boundary нет CRLF".into());
            }
            position += 2;
            let header_end = find(&body[position..], b"\r\n\r\n")
                .ok_or_else(|| "некорректный multipart: нет конца заголовков".to_string())?
                + position;
            let headers = std::str::from_utf8(&body[position..header_end])
                .map_err(|_| "заголовок multipart не UTF-8".to_string())?;
            let data_start = header_end + 4;
            let data_end = find(&body[data_start..], delimiter.as_bytes())
                .ok_or_else(|| "некорректный multipart: нет следующего boundary".to_string())?
                + data_start;
            let data = body[data_start..data_end].to_vec();

            let mut disposition = String::new();
            let mut content_type = String::new();
            for line in headers.split("\r\n") {
                if let Some((name, value)) = line.split_once(':') {
                    match name.trim().to_ascii_lowercase().as_str() {
                        "content-disposition" => disposition = value.trim().to_string(),
                        "content-type" => content_type = value.trim().to_string(),
                        _ => {}
                    }
                }
            }
            let disposition = disposition.trim_start_matches("form-data");
            let params = parameters(disposition);
            if let Some(name) = params.get("name") {
                if let Some(filename) = params.get("filename") {
                    files.insert(
                        name.clone(),
                        FilePart {
                            data,
                            filename: filename.clone(),
                            content_type: content_type.clone(),
                        },
                    );
                } else {
                    fields.insert(name.clone(), String::from_utf8_lossy(&data).into_owned());
                }
            }
            position = data_end + delimiter.len();
        }
        Ok(Self { fields, files })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fields_and_files() {
        let body = b"--B\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nru\r\n--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\x00\xff\r\n--B--\r\n";
        let form = Form::parse(body, "B").unwrap();
        assert_eq!(form.fields.get("language").map(String::as_str), Some("ru"));
        let file = form.files.get("file").unwrap();
        assert_eq!(file.data, b"RIFF\x00\xff");
        assert_eq!(file.filename, "a.wav");
    }

    #[test]
    fn rejects_non_multipart() {
        assert!(boundary_of("application/json").is_err());
        assert_eq!(
            boundary_of("multipart/form-data; boundary=abc").unwrap(),
            "abc"
        );
    }
}
