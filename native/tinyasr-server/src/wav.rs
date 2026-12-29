//! Проверка и декодирование WAV 16 кГц, моно, PCM16.

/// Сырой PCM16 (little-endian) → float32 в [-1, 1]; живой поток присылает его без WAV.
pub fn pcm16_to_f32(data: &[u8]) -> Result<Vec<f32>, String> {
    if data.len() % 2 != 0 {
        return Err("нечётный размер PCM16".into());
    }
    Ok(data
        .chunks_exact(2)
        .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32_768.0)
        .collect())
}

pub struct WavAudio {
    pub pcm: Vec<f32>,
    #[allow(dead_code)]
    pub duration: f64,
}

pub fn parse_wav(data: &[u8]) -> Result<WavAudio, String> {
    if data.len() < 12 || &data[..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("не WAV: нет RIFF/WAVE".into());
    }
    let mut format: Option<(u16, u16, u32, u16)> = None;
    let mut samples: Option<&[u8]> = None;
    let mut position = 12usize;
    while position + 8 <= data.len() {
        let id = &data[position..position + 4];
        let size =
            u32::from_le_bytes(data[position + 4..position + 8].try_into().unwrap()) as usize;
        let start = position + 8;
        let end = start
            .checked_add(size)
            .ok_or_else(|| "не WAV: слишком большой chunk".to_string())?;
        if end > data.len() {
            return Err("не WAV: chunk выходит за файл".into());
        }
        match id {
            b"fmt " if size >= 16 => {
                let tag = u16::from_le_bytes(data[start..start + 2].try_into().unwrap());
                let channels = u16::from_le_bytes(data[start + 2..start + 4].try_into().unwrap());
                let rate = u32::from_le_bytes(data[start + 4..start + 8].try_into().unwrap());
                let bits = u16::from_le_bytes(data[start + 14..start + 16].try_into().unwrap());
                format = Some((tag, channels, rate, bits));
            }
            b"data" => samples = Some(&data[start..end]),
            _ => {}
        }
        position = end + (size & 1);
    }
    let (tag, channels, rate, bits) = format.ok_or_else(|| "не WAV: нет fmt".to_string())?;
    if tag != 1 || channels != 1 || rate != 16_000 || bits != 16 {
        return Err(format!(
            "ожидался WAV 16 кГц, моно, PCM16; получено {rate} Гц, {channels} кан., {bits} бит"
        ));
    }
    let raw = samples.ok_or_else(|| "не WAV: нет data".to_string())?;
    if raw.len() % 2 != 0 {
        return Err("не WAV: нечётный размер PCM".into());
    }
    let pcm = pcm16_to_f32(raw)?;
    let duration = pcm.len() as f64 / 16_000.0;
    Ok(WavAudio { pcm, duration })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_pcm16() {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&44u32.to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&16_000u32.to_le_bytes());
        wav.extend_from_slice(&32_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&0i16.to_le_bytes());
        wav.extend_from_slice(&1000i16.to_le_bytes());
        let audio = parse_wav(&wav).unwrap();
        assert_eq!(audio.pcm.len(), 2);
        assert!((audio.pcm[1] - 1000.0 / 32_768.0).abs() < 1e-6);
    }

    #[test]
    fn rejects_odd_pcm() {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&0u32.to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&16_000u32.to_le_bytes());
        wav.extend_from_slice(&32_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&1u32.to_le_bytes());
        wav.push(0);
        assert!(parse_wav(&wav).is_err());
    }
}
