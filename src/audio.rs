//! Запись любого вида в то, что понимает модель: моно, 16 кГц, числа от -1 до 1.

pub const RATE: u32 = 16_000;
/// Дольше колонка разбирала бы запись больше, чем ядро готово ждать.
const LONGEST: usize = 60;

/// `format`: «wav» или «pcm» (16 бит, моно, без заголовка, частота `rate`).
pub fn samples(bytes: &[u8], format: &str, rate: u32) -> Result<Vec<f32>, String> {
    let (data, channels, rate) = match format {
        "wav" => wav(bytes)?,
        "pcm" => (bytes, 1, rate),
        other => return Err(format!("Формат «{}» не поддерживается, нужен wav или pcm", other.chars().take(20).collect::<String>())),
    };
    if !(8_000..=192_000).contains(&rate) {
        return Err(format!("Частота {rate} Гц не поддерживается"));
    }
    let frame = channels * 2;
    let count = data.len() / frame;
    if count == 0 {
        return Err("Запись пустая".into());
    }
    if count > LONGEST * rate as usize {
        return Err(format!("Запись длиннее {LONGEST} секунд"));
    }
    let mono = data.chunks_exact(frame).map(|frame| {
        let sum: f32 = frame.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32).sum();
        sum / channels as f32 / 32768.0
    });
    Ok(resample(mono.collect(), rate))
}

/// Среднее по отрезку вместо фильтра: для речи хватает.
fn resample(sound: Vec<f32>, rate: u32) -> Vec<f32> {
    if rate == RATE {
        return sound;
    }
    let step = rate as f64 / RATE as f64;
    let count = (sound.len() as f64 / step) as usize;
    let part = |i: usize| {
        let from = ((i as f64 * step) as usize).min(sound.len() - 1);
        let to = (((i + 1) as f64 * step) as usize).clamp(from + 1, sound.len());
        sound[from..to].iter().sum::<f32>() / (to - from) as f32
    };
    (0..count).map(part).collect()
}

/// Данные, число каналов и частота. Длина в заголовке бывает неверной: у потоковых записей там 0 или максимум.
fn wav(bytes: &[u8]) -> Result<(&[u8], usize, u32), String> {
    let number = |at: usize, size: usize| bytes[at..at + size].iter().rev().fold(0usize, |sum, byte| sum << 8 | *byte as usize);
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Это не WAV".into());
    }
    let (mut at, mut format) = (12, None);
    while at + 8 <= bytes.len() {
        let (name, body) = (&bytes[at..at + 4], at + 8);
        let size = number(at + 4, 4);
        if name == b"fmt " && size >= 16 && body + 16 <= bytes.len() {
            let (codec, channels, bits) = (number(body, 2), number(body + 2, 2), number(body + 14, 2));
            if !matches!(codec, 1 | 0xFFFE) || bits != 16 || !(1..=8).contains(&channels) {
                return Err("Нужен WAV без сжатия, 16 бит".into());
            }
            format = Some((channels, number(body + 4, 4) as u32));
        }
        if name == b"data" {
            let (channels, rate) = format.ok_or("Повреждённый WAV")?;
            let end = if size == 0 { bytes.len() } else { body.saturating_add(size).min(bytes.len()) };
            return Ok((&bytes[body..end], channels, rate));
        }
        at = body.saturating_add(size).saturating_add(size % 2);
    }
    Err("Повреждённый WAV".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(channels: u16, rate: u32, size: u32, sound: &[i16]) -> Vec<u8> {
        let mut file = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x10\0\0\0\x01\0".to_vec();
        file.extend(channels.to_le_bytes());
        file.extend(rate.to_le_bytes());
        file.extend([0; 6]);
        file.extend(b"\x10\0data");
        file.extend(size.to_le_bytes());
        file.extend(sound.iter().flat_map(|s| s.to_le_bytes()));
        file
    }

    #[test]
    fn reads_any_rate_and_channels() {
        assert_eq!(samples(&file(1, 16_000, 4, &[16384, -16384]), "wav", 0).unwrap(), [0.5, -0.5]);
        assert_eq!(samples(&file(2, 16_000, 0, &[16384, 0]), "wav", 0).unwrap(), [0.25]);
        assert_eq!(samples(&file(1, 48_000, u32::MAX, &[16384; 6]), "wav", 0).unwrap(), [0.5, 0.5]);
        assert_eq!(samples(&[0, 64], "pcm", 8_000).unwrap(), [0.5, 0.5]);
    }

    #[test]
    fn broken_input_is_an_error_not_a_crash() {
        let good = file(1, 16_000, 4, &[1, 2]);
        for cut in 0..good.len() - 3 {
            assert!(samples(&good[..cut], "wav", 0).is_err(), "{cut}");
        }
        assert!(samples(&file(0, 16_000, 4, &[1, 2]), "wav", 0).is_err());
        assert!(samples(&file(1, 0, 4, &[1, 2]), "wav", 0).is_err());
        assert!(samples(b"\0", "pcm", 16_000).is_err());
        assert!(samples(&[0; 4], "mp3", 16_000).is_err());
        assert!(samples(&vec![0; 16_000 * 2 * 61], "pcm", 16_000).is_err());
    }
}
