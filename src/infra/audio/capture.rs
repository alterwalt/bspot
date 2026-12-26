use super::analyzer::{
  create_shared_analyzer, recent_audio, spectrum_for, RecentAudio, SharedAnalyzer, SpectrumData,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(not(target_os = "windows"))]
use cpal::BufferSize;
use cpal::{Device, Stream, StreamConfig};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[cfg(target_os = "linux")]
mod alsa;

/// Manages audio capture from system output (loopback)
pub struct AudioCaptureManager {
  _stream: Stream,
  analyzer: SharedAnalyzer,
  active: Arc<AtomicBool>,
}

impl AudioCaptureManager {
  /// Create a new audio capture manager sized for `display_bars`
  /// Returns None if no suitable audio device is found
  pub fn new(display_bars: usize) -> Option<Self> {
    let host = cpal::default_host();
    let device = Self::find_loopback_device(&host)?;

    // Get a compatible config that won't interfere with playback
    let config = Self::get_compatible_config(&device)?;

    let analyzer = create_shared_analyzer(config.sample_rate, display_bars);
    let active = Arc::new(AtomicBool::new(true));

    let stream = Self::build_stream(&device, &config, analyzer.clone(), active.clone())?;

    // Start the stream
    if stream.play().is_err() {
      return None;
    }

    Some(Self {
      _stream: stream,
      analyzer,
      active,
    })
  }

  /// Get the current spectrum data, sized to `desired_bars` (the analyzer
  /// rebuilds its plan when the count changes, and clamps unsupportable counts)
  pub fn get_spectrum(&self, desired_bars: usize) -> Option<SpectrumData> {
    if !self.active.load(Ordering::Relaxed) {
      return None;
    }

    spectrum_for(&self.analyzer, desired_bars)
  }

  /// The newest tenth of a second as a mono mix, while the stream lives.
  pub fn recent_audio(&self) -> Option<RecentAudio> {
    if !self.active.load(Ordering::Relaxed) {
      return None;
    }

    recent_audio(&self.analyzer)
  }

  /// Check if audio capture is currently active
  pub fn is_active(&self) -> bool {
    self.active.load(Ordering::Relaxed)
  }

  fn find_loopback_device(host: &cpal::Host) -> Option<Device> {
    #[cfg(target_os = "windows")]
    {
      // On Windows, WASAPI supports loopback on output devices
      host.default_output_device()
    }

    #[cfg(target_os = "linux")]
    {
      // CPAL's ALSA devices() uses hints and control metadata, not PCM
      // opens. Keep the very same Device: default_input_config opens and
      // caches a PCM handle that build_input_stream then takes.
      let devices = host.devices().ok()?;
      let routes = alsa::Routes::load()?;
      let monitor = devices
        .filter_map(|device| {
          let desc = device.description().ok()?;
          if !desc.supports_input() {
            return None;
          }
          let priority = routes.priority(desc.driver()?)?;
          Some((priority, device))
        })
        .min_by_key(|(priority, _)| *priority);
      if monitor.is_none() {
        log::info!("[audio-viz] no verified ALSA sink monitor or loopback; capture disabled");
      }
      monitor.map(|(_, device)| device)
    }

    #[cfg(target_os = "macos")]
    {
      // On macOS, audio loopback requires virtual audio device
      if let Some(device) = host.default_input_device() {
        return Some(device);
      }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
      host.default_input_device()
    }

    #[cfg(target_os = "macos")]
    None
  }

  /// Get a stream config that won't interfere with playback
  /// Uses default buffer size to let the audio server manage timing
  fn get_compatible_config(device: &Device) -> Option<StreamConfig> {
    #[cfg(target_os = "windows")]
    {
      if let Ok(config) = device.default_output_config() {
        return Some(config.into());
      }
    }

    #[cfg(not(target_os = "windows"))]
    {
      // Get the default config and ensure we use default buffer size
      if let Ok(config) = device.default_input_config() {
        let stream_config = StreamConfig {
          channels: config.channels(),
          sample_rate: config.sample_rate(),
          // Use Default buffer size - let PipeWire/PulseAudio manage this
          // This is critical for avoiding audio interference
          buffer_size: BufferSize::Default,
        };
        return Some(stream_config);
      }
    }

    None
  }

  /// Build the audio input stream
  fn build_stream(
    device: &Device,
    config: &StreamConfig,
    analyzer: SharedAnalyzer,
    active: Arc<AtomicBool>,
  ) -> Option<Stream> {
    let channels = config.channels as usize;
    let active_clone = active.clone();

    let data_callback = move |data: &[f32], _: &cpal::InputCallbackInfo| {
      if let Ok(mut analyzer) = analyzer.lock() {
        analyzer.push_frames(data, channels);
      }
    };

    let error_callback = move |_err: cpal::StreamError| {
      // Silently deactivate on error to avoid corrupting TUI
      active_clone.store(false, Ordering::Relaxed);
    };

    device
      .build_input_stream(config, data_callback, error_callback, None)
      .ok()
  }
}

impl Drop for AudioCaptureManager {
  fn drop(&mut self) {
    self.active.store(false, Ordering::Relaxed);
  }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
  use super::*;

  #[test]
  fn linux_visualizer_never_selects_the_default_input() {
    // Inspect ALSA device metadata only. Never ask for a format or open a stream.
    let host = cpal::default_host();
    let selected = AudioCaptureManager::find_loopback_device(&host);
    if let Some(device) = selected {
      assert_ne!(device.description().unwrap().driver(), Some("default"));
    }
  }

  #[test]
  fn only_explicit_monitors_and_loopbacks_are_candidates() {
    let routes = alsa::Routes::fixture(
      cr#"
        pcm.default { type null hint.description "Headset microphone" }
        pcm.usbwebcam { type null hint.description "USB Monitor" }
        pcm.loopback { type null hint.description "Mic (Loopback disabled)" }
        pcm.sink { type pulse hint.description "Monitor of Bluetooth" }
        pcm.alias { type pulse device "speakers.monitor" }
        pcm.unsafe { type pulse device "@DEFAULT_MONITOR@" fallback "default" }
        pcm.override { type pulse device "@DEFAULT_MONITOR@" source "mic" }
        pcm.desk { type pulse device "@DEFAULT_MONITOR@" hint.description "Desk" }
      "#,
      "",
    );
    for pcm in [
      "default",
      "sysdefault:CARD=PCH",
      "pipewire",
      "pulse",
      "bluez_input.headset",
      "hw:1",
      "hw:2",
      "usbwebcam",
      "alsa_input.usb-Headset",
      "hw:CARD=Mic,DEV=0",
      "speakers.monitor",
      "loopback",
      "hw:CARD=Loopback,DEV=1",
      "sink",
      "alias",
      "unsafe",
      "override",
    ] {
      assert_eq!(routes.priority(pcm), None, "{pcm}");
    }
    assert_eq!(routes.priority("desk"), Some(0));
    let replaced = alsa::Routes::fixture(
      cr#"
        pcm_type.pulse { lib "other.so" open "other_open" }
        pcm.desk { type pulse device "@DEFAULT_MONITOR@" }
      "#,
      "",
    );
    assert_eq!(replaced.priority("desk"), None);
  }

  #[test]
  fn loopback_needs_the_kernel_driver_and_the_matching_pcm_route() {
    let config = cr#"
      pcm.hw {
        @args [ CARD DEV ]
        @args.CARD { type string }
        @args.DEV { type integer }
        type hw card $CARD device $DEV
      }
      pcm.plughw {
        @args [ CARD DEV ]
        @args.CARD { type string }
        @args.DEV { type integer }
        type plug slave.pcm { type hw card $CARD device $DEV }
      }
    "#;
    let modules = " 0 snd_usb_audio\n 7 snd_aloop\n";
    let routes = alsa::Routes::fixture(config, modules);
    let hw = "hw:CARD=7,DEV=1";
    assert_eq!(routes.priority(hw), Some(2));
    assert_eq!(routes.priority("plughw:CARD=7,DEV=1"), Some(1));
    assert_eq!(routes.priority("hw:CARD=0,DEV=1"), None);
    assert_eq!(alsa::Routes::fixture(config, "").priority(hw), None);
    let redirected =
      std::ffi::CString::new(config.to_str().unwrap().replace("$CARD", "\"0\"")).unwrap();
    let routes = alsa::Routes::fixture(&redirected, modules);
    assert_eq!(routes.priority(hw), None);
    assert_eq!(routes.priority("plughw:CARD=7,DEV=1"), None);
  }
}
