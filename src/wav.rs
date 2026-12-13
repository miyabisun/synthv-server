//! Pure WAV header parser and playability validator.

use serde::Serialize;

/// Parsed metadata from a RIFF/WAVE file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WavInfo {
    pub file_size_bytes: u64,
    pub audio_format: u16,
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub data_size_bytes: u32,
    pub duration_seconds: f64,
}

/// Validates a WAV byte buffer and extracts audio metadata.
///
/// Ensures the file has a valid `RIFF`/`WAVE` container, a supported `fmt ` chunk
/// (PCM=1, IEEE float=3, or Extensible=65534), non-zero sample rate/channels/bit depth,
/// and a non-empty `data` chunk.
///
/// # Errors
/// Returns a descriptive error string if the bytes are not a valid, non-empty WAV file.
pub fn parse_wav_bytes(bytes: &[u8]) -> Result<WavInfo, String> {
    if bytes.len() < 44 {
        return Err(format!(
            "WAV file is too short ({} bytes, minimum 44)",
            bytes.len()
        ));
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("missing RIFF/WAVE header".to_owned());
    }

    let mut offset = 12usize;
    let mut fmt_parsed: Option<(u16, u16, u32, u16)> = None;
    let mut data_size: Option<u32> = None;

    while offset + 8 <= bytes.len() {
        let chunk_id = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]);
        let chunk_data_start = offset + 8;
        let chunk_data_end = chunk_data_start.saturating_add(chunk_size as usize);
        if chunk_data_end > bytes.len() {
            return Err(format!(
                "WAV chunk {:?} extends past end of file",
                String::from_utf8_lossy(chunk_id)
            ));
        }

        if chunk_id == b"fmt " {
            if chunk_size < 16 {
                return Err(format!("WAV fmt chunk too small ({chunk_size} bytes)"));
            }
            let d = &bytes[chunk_data_start..chunk_data_end];
            let audio_format = u16::from_le_bytes([d[0], d[1]]);
            let channels = u16::from_le_bytes([d[2], d[3]]);
            let sample_rate = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
            let bits_per_sample = u16::from_le_bytes([d[14], d[15]]);
            fmt_parsed = Some((audio_format, channels, sample_rate, bits_per_sample));
        } else if chunk_id == b"data" {
            data_size = Some(chunk_size);
        }

        // RIFF chunks are padded to even byte boundaries.
        let padded = (chunk_size as usize).saturating_add((chunk_size as usize) & 1);
        offset = chunk_data_start.saturating_add(padded);
    }

    let (audio_format, channels, sample_rate, bits_per_sample) =
        fmt_parsed.ok_or_else(|| "WAV file is missing fmt chunk".to_owned())?;
    let data_size_bytes = data_size.ok_or_else(|| "WAV file is missing data chunk".to_owned())?;

    if !matches!(audio_format, 1 | 3 | 0xFFFE) {
        return Err(format!("unsupported WAV audio format code {audio_format}"));
    }
    if channels == 0 || sample_rate == 0 || bits_per_sample == 0 {
        return Err("WAV fmt chunk has zero channels, sample rate, or bit depth".to_owned());
    }
    if data_size_bytes == 0 {
        return Err("WAV data chunk is empty (0 bytes of audio)".to_owned());
    }

    let bytes_per_sample = u32::from(bits_per_sample) / 8;
    let frame_size = u32::from(channels).saturating_mul(bytes_per_sample);
    if frame_size == 0 {
        return Err("WAV frame size is zero".to_owned());
    }
    let total_frames = f64::from(data_size_bytes) / f64::from(frame_size);
    let duration_seconds = total_frames / f64::from(sample_rate);

    Ok(WavInfo {
        file_size_bytes: bytes.len() as u64,
        audio_format,
        channels,
        sample_rate,
        bits_per_sample,
        data_size_bytes,
        duration_seconds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_pcm_wav(channels: u16, sample_rate: u32, bits: u16, samples_bytes: &[u8]) -> Vec<u8> {
        let byte_rate = sample_rate * u32::from(channels) * u32::from(bits / 8);
        let block_align = channels * (bits / 8);
        let data_len = u32::try_from(samples_bytes.len()).unwrap();
        let riff_size = 36 + data_len;

        let mut out = Vec::with_capacity(44 + samples_bytes.len());
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(samples_bytes);
        out
    }

    #[test]
    fn parses_valid_24bit_mono_48khz_wav() {
        // 1 second of 48kHz 24-bit mono = 48000 * 3 bytes
        let audio = vec![0u8; 48_000 * 3];
        let wav = build_pcm_wav(1, 48_000, 24, &audio);
        let info = parse_wav_bytes(&wav).unwrap();
        assert_eq!(info.channels, 1, "channels should be 1");
        assert_eq!(info.sample_rate, 48_000, "sample_rate should be 48000");
        assert_eq!(info.bits_per_sample, 24, "bits_per_sample should be 24");
        assert!(
            (info.duration_seconds - 1.0).abs() < 1e-6,
            "duration should be 1.0 second"
        );
    }

    #[test]
    fn rejects_empty_or_malformed_wav() {
        assert!(
            parse_wav_bytes(b"short").is_err(),
            "short buffer must be rejected"
        );
        let empty_audio = build_pcm_wav(1, 48_000, 16, &[]);
        assert!(
            parse_wav_bytes(&empty_audio).is_err(),
            "0-byte data chunk must be rejected"
        );
        let mut bad_magic = build_pcm_wav(1, 48_000, 16, &[0, 1, 2, 3]);
        bad_magic[0..4].copy_from_slice(b"XXXX");
        assert!(
            parse_wav_bytes(&bad_magic).is_err(),
            "invalid RIFF header must be rejected"
        );
    }
}
