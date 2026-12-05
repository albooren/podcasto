//! Live capture from a CoreAudio input device through cpal.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, ErrorKind, Stream, StreamConfig};

use crate::RecorderError;
use crate::permission::{check_mic_access, mic_access};
use crate::sink::CaptureSink;
use crate::source::AudioSource;
use crate::tracks::SAMPLE_RATE;

/// Rates reported by `devices`; the session always records at 48 kHz.
const REPORTED_RATES: [u32; 6] = [16_000, 24_000, 44_100, 48_000, 88_200, 96_000];

/// A supported input configuration: (channels, min rate, max rate).
type RateRange = (u16, u32, u32);

/// An input device as shown by `podcasto devices`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct InputDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub max_channels: u16,
    pub sample_rates: Vec<u32>,
    /// Why the device's configurations could not be read, if they could not.
    pub unavailable: Option<String>,
}

/// A `devices` row. A device whose name cannot be read is skipped; one whose
/// configurations cannot be read is listed as unavailable instead of failing the list.
pub fn device_entry(
    name: Result<String, RecorderError>,
    ranges: Result<Vec<RateRange>, RecorderError>,
    default_name: Option<&str>,
) -> Option<InputDeviceInfo> {
    let name = name.ok()?;
    let is_default = default_name == Some(name.as_str());
    Some(match ranges {
        Ok(ranges) => InputDeviceInfo {
            is_default,
            max_channels: ranges.iter().map(|r| r.0).max().unwrap_or(0),
            sample_rates: common_rates(&ranges),
            unavailable: None,
            name,
        },
        Err(e) => InputDeviceInfo {
            is_default,
            max_channels: 0,
            sample_rates: Vec::new(),
            unavailable: Some(e.to_string()),
            name,
        },
    })
}

/// Common rates that fall inside at least one supported range, ascending.
pub fn common_rates(ranges: &[RateRange]) -> Vec<u32> {
    REPORTED_RATES
        .iter()
        .copied()
        .filter(|&r| ranges.iter().any(|&(_, lo, hi)| (lo..=hi).contains(&r)))
        .collect()
}

/// Highest channel count available at `rate`, or a readable error naming what is supported.
pub fn check_rate_supported(
    name: &str,
    ranges: &[RateRange],
    rate: u32,
) -> Result<u16, RecorderError> {
    ranges
        .iter()
        .filter(|&&(_, lo, hi)| (lo..=hi).contains(&rate))
        .map(|&(channels, _, _)| channels)
        .max()
        .ok_or_else(|| RecorderError::UnsupportedRate {
            device: name.to_string(),
            rate,
            supported: common_rates(ranges)
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        })
}

/// Whether a stream error ends the recording. Glitches and scheduling refusals do not.
pub fn is_fatal(kind: ErrorKind) -> bool {
    !matches!(
        kind,
        ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged
    )
}

/// Exact name first, then case-insensitive exact, then case-insensitive substring.
pub fn match_device(names: &[&str], query: &str) -> Option<usize> {
    let lower = query.to_lowercase();
    names
        .iter()
        .position(|n| *n == query)
        .or_else(|| names.iter().position(|n| n.to_lowercase() == lower))
        .or_else(|| names.iter().position(|n| n.to_lowercase().contains(&lower)))
}

fn audio_err(e: impl std::fmt::Display) -> RecorderError {
    RecorderError::Audio(e.to_string())
}

fn device_name(device: &Device) -> Result<String, RecorderError> {
    Ok(device.description().map_err(audio_err)?.name().to_string())
}

fn input_ranges(device: &Device) -> Result<Vec<RateRange>, RecorderError> {
    Ok(device
        .supported_input_configs()
        .map_err(audio_err)?
        .map(|c| (c.channels(), c.min_sample_rate(), c.max_sample_rate()))
        .collect())
}

/// Every input device on the default host, with what it supports.
pub fn list_input_devices() -> Result<Vec<InputDeviceInfo>, RecorderError> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| device_name(&d).ok());
    Ok(host
        .input_devices()
        .map_err(audio_err)?
        .filter_map(|device| {
            device_entry(
                device_name(&device),
                input_ranges(&device),
                default_name.as_deref(),
            )
        })
        .collect())
}

/// A CoreAudio input device opened at 48 kHz with all of its channels.
pub struct CpalSource {
    device: Device,
    name: String,
    channels: u16,
    stream: Option<Stream>,
}

impl CpalSource {
    /// Opens the named device (`None` = system default) and checks it can record at 48 kHz.
    pub fn open(query: Option<&str>) -> Result<CpalSource, RecorderError> {
        check_mic_access(mic_access())?;
        let host = cpal::default_host();
        let device = match query {
            None => host
                .default_input_device()
                .ok_or(RecorderError::NoDefaultDevice)?,
            Some(query) => {
                // Devices whose name cannot be read cannot be chosen by name; skip them.
                let devices: Vec<(Device, String)> = host
                    .input_devices()
                    .map_err(audio_err)?
                    .filter_map(|d| device_name(&d).ok().map(|n| (d, n)))
                    .collect();
                let names: Vec<String> = devices.iter().map(|(_, n)| n.clone()).collect();
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                let index =
                    match_device(&refs, query).ok_or_else(|| RecorderError::DeviceNotFound {
                        query: query.to_string(),
                        available: names.clone(),
                    })?;
                devices
                    .into_iter()
                    .nth(index)
                    .map(|(device, _)| device)
                    .ok_or_else(|| audio_err("device list changed while opening"))?
            }
        };
        let name = device_name(&device)?;
        let channels = check_rate_supported(&name, &input_ranges(&device)?, SAMPLE_RATE)?;
        Ok(CpalSource {
            device,
            name,
            channels,
            stream: None,
        })
    }
}

impl AudioSource for CpalSource {
    fn device_name(&self) -> String {
        self.name.clone()
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn start(&mut self, mut sink: CaptureSink) -> Result<(), RecorderError> {
        // Initialize the clock's timebase here, not inside the first real-time callback.
        crate::clock::now_ns();
        let stats = sink.stats();
        let config = StreamConfig {
            channels: self.channels,
            sample_rate: SAMPLE_RATE,
            buffer_size: BufferSize::Default,
        };
        let stream = self
            .device
            .build_input_stream::<f32, _, _>(
                config,
                move |data: &[f32], info: &cpal::InputCallbackInfo| {
                    // How long ago the first frame was captured, measured on the
                    // CoreAudio clock, taken off the sleep-inclusive clock the room uses.
                    let capture = info.timestamp().capture.as_nanos() as u64;
                    sink.push_interleaved_with(data, || {
                        let ago = crate::clock::absolute_now_ns().saturating_sub(capture);
                        crate::clock::now_ns().saturating_sub(ago)
                    });
                },
                move |err: cpal::Error| {
                    if err.kind() == ErrorKind::Xrun {
                        stats.note_xrun();
                    } else if is_fatal(err.kind()) {
                        stats.fail(err.to_string());
                    }
                },
                None,
            )
            .map_err(audio_err)?;
        stream.play().map_err(audio_err)?;
        self.stream = Some(stream);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(stream) = self.stream.take() {
            let _ = stream.pause();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_48k_in_range() {
        assert_eq!(
            check_rate_supported("X", &[(2, 44_100, 96_000)], 48_000).unwrap(),
            2
        );
    }

    #[test]
    fn picks_max_channels_at_rate() {
        let ranges = [
            (1, 48_000, 48_000),
            (8, 48_000, 48_000),
            (16, 96_000, 96_000),
        ];
        assert_eq!(check_rate_supported("X", &ranges, 48_000).unwrap(), 8);
    }

    #[test]
    fn rejects_16k_only_device() {
        let err = check_rate_supported("AirPods", &[(1, 16_000, 16_000)], 48_000).unwrap_err();
        assert_eq!(
            err.to_string(),
            r#"device "AirPods" does not support 48000 Hz input (supported: 16000)"#
        );
    }

    #[test]
    fn lists_common_rates_inside_ranges() {
        assert_eq!(
            common_rates(&[(1, 44_100, 48_000), (2, 96_000, 96_000)]),
            vec![44_100, 48_000, 96_000]
        );
        assert_eq!(common_rates(&[(1, 16_000, 24_000)]), vec![16_000, 24_000]);
    }

    #[test]
    fn device_loss_is_fatal_glitches_are_not() {
        assert!(is_fatal(cpal::ErrorKind::DeviceNotAvailable));
        assert!(is_fatal(cpal::ErrorKind::StreamInvalidated));
        assert!(is_fatal(cpal::ErrorKind::PermissionDenied));
        assert!(!is_fatal(cpal::ErrorKind::Xrun));
        assert!(!is_fatal(cpal::ErrorKind::RealtimeDenied));
        assert!(!is_fatal(cpal::ErrorKind::DeviceChanged));
    }

    #[test]
    fn finds_device_by_exact_then_substring() {
        let names = ["MacBook Pro Mikrofonu", "Scarlett 8i6 USB", "scarlett"];
        assert_eq!(match_device(&names, "scarlett"), Some(2));
        assert_eq!(match_device(&names, "SCARLETT 8i6"), Some(1));
        assert_eq!(match_device(&names, "zoom"), None);
    }

    #[test]
    fn unreadable_device_name_is_skipped() {
        let entry = device_entry(
            Err(RecorderError::Audio("gone".into())),
            Ok(vec![(1, 48_000, 48_000)]),
            None,
        );
        assert!(entry.is_none());
    }

    #[test]
    fn unreadable_configs_are_listed_as_unavailable() {
        let entry = device_entry(
            Ok("Broken USB".into()),
            Err(RecorderError::Audio("no configs".into())),
            Some("Broken USB"),
        )
        .unwrap();
        assert!(entry.is_default);
        assert_eq!(entry.max_channels, 0);
        assert!(entry.sample_rates.is_empty());
        assert!(entry.unavailable.unwrap().contains("no configs"));
    }

    #[test]
    fn readable_device_entry() {
        let entry = device_entry(
            Ok("Mic".into()),
            Ok(vec![(2, 44_100, 48_000)]),
            Some("Other"),
        )
        .unwrap();
        assert!(!entry.is_default);
        assert_eq!(entry.max_channels, 2);
        assert_eq!(entry.sample_rates, vec![44_100, 48_000]);
        assert!(entry.unavailable.is_none());
    }
}
