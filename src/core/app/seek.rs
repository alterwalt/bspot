use super::*;

/// How long to ignore position updates after a seek (ms)
/// This prevents the UI from jumping back to old positions while the seek completes
pub const SEEK_POSITION_IGNORE_MS: u128 = 500;
const SOURCE_SEEK_THROTTLE_MS: u128 = 50;

#[derive(PartialEq, Eq)]
pub(crate) struct SeekOrigin {
  pub(super) owner: PlaybackOwner,
  pub(crate) device: Option<String>,
  pub(crate) item: Option<String>,
  #[cfg(feature = "audio-decode-queue")]
  decoded: Option<DecodedOrigin>,
}

// A skip can reuse the player, and a replacement session can reuse the URI.
#[cfg(feature = "audio-decode-queue")]
struct DecodedOrigin {
  player: std::sync::Weak<crate::infra::audio::LocalPlayer>,
  stage: u64,
}

#[cfg(feature = "audio-decode-queue")]
impl PartialEq for DecodedOrigin {
  fn eq(&self, other: &Self) -> bool {
    self.stage == other.stage && self.player.ptr_eq(&other.player)
  }
}

#[cfg(feature = "audio-decode-queue")]
impl Eq for DecodedOrigin {}

/// The same audible item supplies the gauge, the step labels and both gestures.
pub(crate) struct SeekTarget {
  pub(crate) origin: SeekOrigin,
  pub position_ms: u32,
  pub duration_ms: u32,
  pub backward_ms: u32,
  pub forward_ms: u32,
}

#[cfg(feature = "streaming")]
pub(super) trait NativeSeekPlayer {
  fn device_name(&self) -> &str;
  fn seek(&self, position_ms: u32);
}

#[cfg(feature = "streaming")]
impl NativeSeekPlayer for crate::infra::player::StreamingPlayer {
  fn device_name(&self) -> &str {
    self.device_name()
  }

  fn seek(&self, position_ms: u32) {
    self.seek(position_ms);
  }
}

#[cfg(all(test, feature = "streaming"))]
impl NativeSeekPlayer for std::sync::mpsc::Sender<u32> {
  fn device_name(&self) -> &str {
    "spotatui"
  }

  fn seek(&self, position_ms: u32) {
    self.send(position_ms).unwrap();
  }
}

impl App {
  #[cfg(feature = "streaming")]
  pub(super) fn available_native_player(&self) -> Option<&dyn NativeSeekPlayer> {
    #[cfg(test)]
    if let Some(recorder) = &self.native_seek_recorder {
      return Some(recorder);
    }
    let player = self.streaming_player.as_deref()?;
    player.is_available().then_some(player)
  }

  #[cfg(all(test, feature = "streaming"))]
  pub(crate) fn record_native_seeks(&mut self) -> std::sync::mpsc::Receiver<u32> {
    let (tx, rx) = std::sync::mpsc::channel();
    self.native_seek_recorder = Some(tx);
    rx
  }

  pub(super) fn cancel_pending_seeks(&mut self) {
    self.seek_generation = self.seek_generation.wrapping_add(1);
    self.pending_seek_origin = None;
    self.seek_ms = None;
    self.pending_api_seek = None;
    self.last_api_seek = None;
    self.last_source_seek = None;
    self.last_source_target = None;
    self.pending_source_seek = None;
    #[cfg(feature = "streaming")]
    {
      self.pending_native_seek = None;
    }
  }

  /// Recheck after the pump and rate gate, not just at the throttle flush.
  pub(crate) fn connect_seek_origin(&self, generation: u64) -> Option<&SeekOrigin> {
    let origin = self.pending_seek_origin.as_ref()?;
    (generation == self.seek_generation
      && origin.owner == PlaybackOwner::Spotify
      && self.pending_seek_is_current())
    .then_some(origin)
  }

  pub(super) fn apply_seek(&mut self, seek_ms: u32) {
    if let Some(target) = self.seek_target() {
      if target.origin.owner == PlaybackOwner::Spotify {
        self.dispatch(IoEvent::ConnectSeek(
          seek_ms.min(target.duration_ms - 1),
          self.seek_generation,
        ));
      }
    }
  }

  /// The length of the Spotify item that plays, or `None` under another owner.
  pub(super) fn playing_duration_ms(&self) -> Option<u32> {
    match self.playing_item() {
      PlayingItem::Spotify(PlayableItem::Track(track)) => {
        u32::try_from(track.duration.num_milliseconds()).ok()
      }
      PlayingItem::Spotify(PlayableItem::Episode(episode)) => {
        u32::try_from(episode.duration.num_milliseconds()).ok()
      }
      PlayingItem::QueuedSpotify(track) => {
        Some(u32::try_from(track.duration_ms).unwrap_or(u32::MAX))
      }
      PlayingItem::Spotify(_) | PlayingItem::NotSpotify | PlayingItem::Nothing => None,
    }
  }

  /// TrackChanged can precede the poll for this item, but its metadata must
  /// never override a different Connect device after a transfer.
  pub(crate) fn active_native_item(&self) -> Option<(&str, &NativeTrackInfo)> {
    if self.playback_owner() != PlaybackOwner::NativeSpotify {
      return None;
    }
    Some((
      self.last_track_id.as_deref()?,
      self.native_track_info.as_ref()?,
    ))
  }

  /// Identity only: a read-only gauge can still have actionable buttons.
  #[cfg(feature = "tui")]
  pub(crate) fn transport_origin(&self) -> SeekOrigin {
    if let Some(target) = self.seek_target() {
      return target.origin;
    }
    let owner = self.playback_owner();
    let (device, item) = if let Some(ctx) = self.spotify_controls_context() {
      (
        ctx.device.id.clone(),
        ctx
          .item
          .as_ref()
          .and_then(PlayableItem::id)
          .map(|id| id.uri()),
      )
    } else {
      (
        None,
        crate::infra::media_metadata::current_playback_snapshot(self).and_then(|p| p.item_uri),
      )
    };
    SeekOrigin {
      owner,
      device,
      item,
      #[cfg(feature = "audio-decode-queue")]
      decoded: None,
    }
  }

  pub(crate) fn seek_target(&self) -> Option<SeekTarget> {
    // A queued Spotify track is a direct librespot load. No new gestures
    // during recovery; an existing pending seek can wait for the same slot.
    #[cfg(feature = "streaming")]
    if self.queue_now_is_spotify() && self.available_native_player().is_none() {
      return None;
    }
    self.current_seek_item()
  }

  fn current_seek_item(&self) -> Option<SeekTarget> {
    let mut origin = SeekOrigin {
      owner: self.playback_owner(),
      device: None,
      item: None,
      #[cfg(feature = "audio-decode-queue")]
      decoded: None,
    };
    let position = self.seek_ms.unwrap_or(self.playback_position_ms()?);
    let (duration_ms, position, episode) = if let Some((id, info)) = self.active_native_item() {
      if !self.spotify_allows(rspotify::model::DisallowKey::Seeking) {
        return None;
      }
      origin.device = self.native_device_id.clone();
      let episode = info.kind == NativeTrackKind::Episode;
      let kind = if episode { "episode" } else { "track" };
      origin.item = Some(if id.starts_with("spotify:") {
        id.to_owned()
      } else {
        format!("spotify:{kind}:{id}")
      });
      (info.duration_ms, position, episode)
    } else {
      match self.playing_item() {
        PlayingItem::Nothing => return None,
        PlayingItem::NotSpotify => {
          if !self.apple_music_owns_playback() {
            if self.decoded_change_pending() || self.active_source_position_ms().is_none() {
              return None;
            }
            #[cfg(feature = "audio-decode-queue")]
            {
              let player = self.active_decoded_player()?;
              origin.decoded = Some(DecodedOrigin {
                player: Arc::downgrade(player),
                stage: player.current_stage(),
              });
            }
          }
          let snapshot = crate::infra::media_metadata::current_playback_snapshot(self)?;
          origin.item = snapshot.item_uri;
          (snapshot.metadata.duration_ms, snapshot.progress_ms, false)
        }
        PlayingItem::QueuedSpotify(track) => {
          origin.item = track.uri.clone();
          (self.playing_duration_ms()?, position, false)
        }
        PlayingItem::Spotify(item) => {
          let ctx = self.spotify_controls_context()?;
          if self.native_parked_here()
            || ctx.device.is_restricted
            || ctx
              .actions
              .disallows
              .contains(&rspotify::model::DisallowKey::Seeking)
          {
            return None;
          }
          origin.device = ctx.device.id.clone();
          origin.item = item.id().map(|id| id.uri());
          (
            self.playing_duration_ms()?,
            position,
            matches!(item, PlayableItem::Episode(_)),
          )
        }
      }
    };
    // Decoded files can be seekable without a catalog length. Radio has no
    // active_source_position_ms and was excluded above. Never invent a gauge.
    if duration_ms == 0 && !self.active_decoded_source() {
      return None;
    }
    let pending = if self.pending_seek_origin.as_ref() == Some(&origin) {
      #[cfg(feature = "streaming")]
      let native = self.pending_native_seek;
      #[cfg(not(feature = "streaming"))]
      let native = None;
      native
        .or(self.pending_api_seek)
        .or(self.pending_source_seek)
        .or(self.last_source_target)
    } else {
      None
    };
    let step = self.user_config.behavior.seek_milliseconds;
    Some(SeekTarget {
      origin,
      position_ms: pending.unwrap_or_else(|| u32::try_from(position).unwrap_or(u32::MAX)),
      duration_ms,
      backward_ms: if episode { 15_000 } else { step },
      forward_ms: if episode { 30_000 } else { step },
    })
  }

  pub fn seek_forwards(&mut self) {
    self.seek_by(|t| (t.forward_ms != 0).then_some(t.position_ms.saturating_add(t.forward_ms)));
  }

  pub fn seek_backwards(&mut self) {
    self.seek_by(|t| (t.backward_ms != 0).then_some(t.position_ms.saturating_sub(t.backward_ms)));
  }

  pub fn seek_to(&mut self, position_ms: u32) {
    if self.apple_music_owns_playback() {
      self.seek_apple_music(position_ms);
      return;
    }
    self.seek_by(|_| Some(position_ms));
  }

  fn seek_by(&mut self, position: impl FnOnce(&SeekTarget) -> Option<u32>) {
    if self.native_parked_here() {
      self.refuse_parked_gesture();
      return;
    }
    let Some(target) = self.seek_target() else {
      return;
    };
    let Some(requested) = position(&target) else {
      return;
    };
    // Seeking *to* the duration advances some players to the next item.
    let new_progress = target
      .duration_ms
      .checked_sub(1)
      .map_or(requested, |end| requested.min(end));
    if self.apple_music_owns_playback() {
      self.seek_apple_music(new_progress);
      return;
    }
    self.seek_generation = self.seek_generation.wrapping_add(1);
    if self.pending_seek_origin.as_ref() != Some(&target.origin) {
      self.last_source_seek = None;
    }
    self.pending_seek_origin = Some(target.origin);
    self.pending_api_seek = None;
    self.last_source_target = None;
    self.pending_source_seek = None;
    #[cfg(feature = "streaming")]
    {
      self.pending_native_seek = None;
    }
    if self.active_decoded_source() {
      self.queue_source_seek(new_progress);
      return;
    }
    #[cfg(feature = "streaming")]
    if self.queue_now_is_spotify() || self.is_native_streaming_active_for_playback() {
      // Always update UI immediately
      self.song_progress_ms = new_progress as u128;
      self.seek_ms = None;

      // Throttle actual seeks to avoid overwhelming librespot (max ~20/sec)
      const SEEK_THROTTLE_MS: u128 = 50;
      let should_seek_now = self
        .last_native_seek
        .is_none_or(|t| t.elapsed().as_millis() >= SEEK_THROTTLE_MS);

      if should_seek_now {
        self.execute_native_seek(new_progress);
      } else {
        // Queue the seek - will be flushed by tick loop or next seek
        self.pending_native_seek = Some(new_progress);
      }
      return;
    }

    self.queue_api_seek(new_progress);
  }

  fn pending_seek_is_current(&self) -> bool {
    self
      .current_seek_item()
      .is_some_and(|target| self.pending_seek_origin.as_ref() == Some(&target.origin))
  }

  /// Queue a decoded-source (local/Subsonic/YouTube) seek with throttling
  fn queue_source_seek(&mut self, position_ms: u32) {
    // Always update UI immediately
    self.song_progress_ms = position_ms as u128;
    self.seek_ms = None;

    let should_seek_now = self
      .last_source_seek
      .is_none_or(|t| t.elapsed().as_millis() >= SOURCE_SEEK_THROTTLE_MS);

    if should_seek_now {
      self.execute_source_seek(position_ms);
    } else {
      // Queue the seek - will be flushed by tick loop or next seek
      self.pending_source_seek = Some(position_ms);
    }
  }

  /// Execute a decoded-source seek and update tracking state
  fn execute_source_seek(&mut self, position_ms: u32) {
    self.pending_source_seek = None;
    self.last_source_seek = Some(Instant::now());
    self.last_source_target = Some(position_ms);
    #[cfg(feature = "audio-decode-queue")]
    if !self.try_dispatch(IoEvent::DecodedSeek(position_ms, self.seek_generation)) {
      self.finish_decoded_seek(self.seek_generation);
    }
  }

  #[cfg(any(test, feature = "audio-decode"))]
  pub(super) fn cancel_decoded_seek(&mut self) {
    if self.last_source_target.is_some()
      || (self.pending_source_seek.is_some() && !self.apple_music_owns_playback())
    {
      self.cancel_pending_seeks();
    }
  }

  #[cfg(feature = "audio-decode-queue")]
  pub(crate) fn decoded_seek_is_current(&self, generation: u64) -> bool {
    self.seek_generation == generation
      && self.last_source_target.is_some()
      && self.pending_seek_is_current()
  }

  /// Success and failure both return position authority to the live sink.
  /// A newer gesture owns its own target even if this one was still running.
  #[cfg(feature = "audio-decode-queue")]
  pub(crate) fn finish_decoded_seek(&mut self, generation: u64) {
    if self.seek_generation == generation && self.last_source_target.take().is_some() {
      if self.pending_seek_is_current() {
        if let Some(position) = self.active_source_position_ms() {
          self.song_progress_ms = position;
        }
      } else {
        self.cancel_pending_seeks();
      }
    }
  }

  /// Flush any pending decoded-source seek (called from tick loop)
  pub fn flush_pending_source_seek(&mut self) {
    // Queued for a decoded owner; once that owner is gone the value would
    // reach whoever holds the sink now.
    if self.apple_music_owns_playback() {
      self.flush_apple_music_seek();
      return;
    }
    if (self.pending_source_seek.is_some() || self.last_source_target.is_some())
      && !self.pending_seek_is_current()
    {
      self.cancel_pending_seeks();
      return;
    }
    if let Some(position) = self.pending_source_seek {
      let should_flush = self
        .last_source_seek
        .is_none_or(|t| t.elapsed().as_millis() >= SOURCE_SEEK_THROTTLE_MS);

      if should_flush {
        self.execute_source_seek(position);
      }
    }
  }

  /// Queue an API-based seek with throttling (for external device control)
  fn queue_api_seek(&mut self, position_ms: u32) {
    // Always update UI immediately
    self.song_progress_ms = position_ms as u128;
    self.seek_ms = None;

    self.pending_api_seek = Some(position_ms);
    self.flush_pending_api_seek();
  }

  /// Flush any pending API seek (called from tick loop)
  pub fn flush_pending_api_seek(&mut self) {
    // Queued for an external Connect device; under any other owner the Web
    // API seek would land on a device that is not the audible one.
    let Some(position) = self.pending_api_seek.take() else {
      return;
    };
    if !self.pending_seek_is_current() {
      return;
    }
    // Both immediate dispatch and a tick flush start a window. Gestures
    // inside it coalesce without pushing the deadline back.
    let now = tokio::time::Instant::now().into_std();
    if self
      .last_api_seek
      .is_some_and(|t| now.duration_since(t) < Duration::from_millis(200))
    {
      self.pending_api_seek = Some(position);
      return;
    }
    self.last_api_seek = Some(now);
    self.instant_since_last_current_playback_poll = now;
    self.apply_seek(position);
  }

  /// Execute a native seek and update tracking state
  #[cfg(feature = "streaming")]
  fn execute_native_seek(&mut self, position_ms: u32) {
    if let Some(player) = self.available_native_player() {
      player.seek(position_ms);
      self.last_native_seek = Some(Instant::now());
      self.pending_native_seek = None;
      self.record_native_seek(position_ms);

      // Notify MPRIS clients that position jumped
      #[cfg(all(feature = "mpris", target_os = "linux"))]
      if let Some(ref mpris) = self.mpris_manager {
        mpris.emit_seeked(position_ms as u64);
      }
    }
  }

  /// Flush any pending native seek (called from tick loop)
  #[cfg(feature = "streaming")]
  pub fn flush_pending_native_seek(&mut self) {
    // Queued for librespot; a decoded source that took the sink since leaves
    // librespot paused, and a seek would move the wrong player.
    if self.pending_native_seek.is_some() && !self.pending_seek_is_current() {
      self.pending_native_seek = None;
      return;
    }
    if let Some(position) = self.pending_native_seek {
      // Only flush if enough time has passed since last seek
      const SEEK_THROTTLE_MS: u128 = 50;
      let should_flush = self
        .last_native_seek
        .is_none_or(|t| t.elapsed().as_millis() >= SEEK_THROTTLE_MS);

      if should_flush {
        self.execute_native_seek(position);
      }
    }
  }
}

#[cfg(test)]
mod playbar_tests {
  use super::*;
  use crate::core::action::Action;
  use crate::core::app::test_support::*;

  fn connected(item: PlayableItem) -> (App, std::sync::mpsc::Receiver<IoEvent>) {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    let mut context = make_external_context();
    context.item = Some(item);
    app.current_playback_context = Some(context);
    (app, rx)
  }

  #[cfg(feature = "subsonic")]
  impl App {
    pub(crate) fn age_source_seek(&mut self, elapsed: Duration) {
      self.last_source_seek = Some(Instant::now() - elapsed);
    }

    pub(crate) fn subsonic_without_duration() -> (Self, std::sync::mpsc::Receiver<IoEvent>) {
      use crate::infra::subsonic::{SubsonicPlaybackState, SubsonicSource};
      use std::sync::Arc;
      let (mut app, rx) = connected(PlayableItem::Track(full_track("a", "Suspended")));
      let mut track = queue_track(Some("subsonic:track:1"), "Unknown length");
      track.duration_ms = 0;
      app.subsonic_playback = Some(SubsonicPlaybackState {
        player: Arc::new(crate::infra::audio::LocalPlayer::without_audio_device()),
        source: Arc::new(SubsonicSource::new("https://example.invalid", "", "")),
        tracks: vec![track],
        index: 0,
        advancing: false,
        tempfile: tempfile::NamedTempFile::new().unwrap(),
        shuffle_backup: None,
        resume_at: None,
      });
      (app, rx)
    }
  }

  #[cfg(feature = "subsonic")]
  #[test]
  fn playbar_subsonic_steps_survive_a_late_position_even_without_catalog_duration() {
    for duration in [0, 180_000] {
      let (mut app, rx) = App::subsonic_without_duration();
      app.subsonic_playback.as_mut().unwrap().tracks[0].duration_ms = duration;
      app.seek_forwards();
      assert!(matches!(rx.try_recv(), Ok(IoEvent::DecodedSeek(5_000, _))));
      app.song_progress_ms = app.active_source_position_ms().unwrap();
      assert_eq!(app.song_progress_ms, 0);
      app.seek_forwards();
      app.flush_pending_source_seek();
      assert!(rx.try_recv().is_err());
      app.last_source_seek = Some(app.last_source_seek.unwrap() - Duration::from_millis(51));
      app.flush_pending_source_seek();
      assert!(matches!(rx.try_recv(), Ok(IoEvent::DecodedSeek(10_000, _))));
      app.last_source_seek = Some(app.last_source_seek.unwrap() - Duration::from_millis(80));
      app.seek_backwards();
      assert!(matches!(rx.try_recv(), Ok(IoEvent::DecodedSeek(5_000, _))));
      app.seek_to(32_000);
      app.subsonic_playback = None;
      app.last_source_seek = Some(app.last_source_seek.unwrap() - Duration::from_millis(51));
      app.flush_pending_source_seek();
      assert!(app.pending_source_seek.is_none());
      assert!(rx.try_recv().is_err());
    }
  }

  #[cfg(feature = "internet-radio")]
  #[test]
  fn playbar_radio_cannot_seek_even_over_a_suspended_track() {
    let (mut app, rx) = connected(PlayableItem::Track(full_track("a", "Suspended")));
    app.radio_playback = Some(crate::infra::radio::RadioPlaybackState {
      player: std::sync::Arc::new(crate::infra::audio::LocalPlayer::without_audio_device()),
      station: queue_track(Some("radio:https://example.invalid"), "Live"),
      now_playing: Default::default(),
    });
    assert!(app.seek_target().is_none());
    app.seek_forwards();
    app.seek_to(10_000);
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn later_transport_supersedes_both_episode_steps_before_the_next_poll() {
    for action in [
      Action::PreviousTrack,
      Action::NextTrack,
      Action::PlayUris {
        uris: vec!["spotify:track:b".into()],
        offset: None,
      },
      Action::TransferPlayback {
        device_id: "speaker".into(),
        persist: false,
      },
    ] {
      let (mut app, rx) = connected(PlayableItem::Episode(
        crate::infra::media_metadata::tests::episode(),
      ));
      app.song_progress_ms = 60_000;
      app.apply(Action::SeekForward);
      app.apply(Action::SeekForward);
      assert!(matches!(rx.try_recv(), Ok(IoEvent::ConnectSeek(90_000, _))));
      assert_eq!(app.pending_api_seek, Some(120_000));
      app.apply(action.clone());
      let event = rx.try_recv().unwrap();
      let restart = matches!(action, Action::PreviousTrack);
      assert!(matches!(
        (action, event),
        (Action::PreviousTrack, IoEvent::ConnectSeek(0, _))
          | (Action::NextTrack, IoEvent::NextTrack)
          | (
            Action::PlayUris { .. },
            IoEvent::StartPlayback(_, Some(_), _)
          )
          | (
            Action::TransferPlayback { .. },
            IoEvent::TransferPlaybackToDevice(..)
          )
      ));
      app.last_api_seek = app.last_api_seek.map(|at| at - Duration::from_millis(201));
      app.flush_pending_api_seek();
      assert!(rx.try_recv().is_err(), "stale seek after a newer command");
      if restart {
        assert_eq!(app.playback_position_ms(), Some(0));
      }
    }
  }

  #[test]
  fn episode_steps_accumulate_on_the_pending_connect_seek() {
    let (mut app, rx) = connected(PlayableItem::Episode(
      crate::infra::media_metadata::tests::episode(),
    ));
    app.song_progress_ms = 60_000;
    app.apply(Action::SeekBackward);
    assert!(matches!(rx.try_recv(), Ok(IoEvent::ConnectSeek(45_000, _))));
    app.apply(Action::SeekForward);
    assert_eq!(app.pending_api_seek, Some(75_000));
    app.song_progress_ms = 45_000; // A late position report is not the next step's base.
    app.apply(Action::SeekForward);
    assert_eq!(app.song_progress_ms, 105_000);
    assert!(rx.try_recv().is_err());
    app.flush_pending_api_seek();
    assert!(rx.try_recv().is_err());
    app.last_api_seek = Some(app.last_api_seek.unwrap() - Duration::from_millis(201));
    app.flush_pending_api_seek();
    assert!(matches!(
      rx.try_recv(),
      Ok(IoEvent::ConnectSeek(105_000, _))
    ));
  }

  #[tokio::test(start_paused = true)]
  async fn connect_flush_starts_a_fresh_dispatch_window() {
    let (mut app, rx) = connected(PlayableItem::Track(full_track("a", "A")));
    let start = tokio::time::Instant::now();
    let mut sent = Vec::new();
    for (at, gesture) in [
      (0, true),
      (1, true),
      (201, false),
      (202, true),
      (400, false),
      (401, false),
      (601, false),
    ] {
      tokio::time::advance(Duration::from_millis(at) - start.elapsed()).await;
      if gesture {
        app.seek_forwards();
      } else {
        app.flush_pending_api_seek();
      }
      if at == 202 {
        assert_eq!(app.playback_position_ms(), Some(15_000));
      }
      for event in rx.try_iter() {
        let IoEvent::ConnectSeek(ms, _) = event else {
          panic!("unexpected transport")
        };
        sent.push((start.elapsed().as_millis(), ms));
      }
    }
    assert_eq!(sent, [(0, 5_000), (201, 10_000), (401, 15_000)]);
  }

  #[test]
  fn music_steps_and_absolute_seeks_stay_inside_the_song() {
    let (mut app, rx) = connected(PlayableItem::Track(full_track("a", "A")));
    app.user_config.behavior.seek_milliseconds = 7_500;
    app.song_progress_ms = 175_000;
    app.apply(Action::SeekForward);
    assert!(matches!(
      rx.try_recv(),
      Ok(IoEvent::ConnectSeek(179_999, _))
    ));
    app.apply(Action::SeekTo(u32::MAX));
    assert_eq!(app.song_progress_ms, 179_999);
    app.apply(Action::SeekBackward);
    assert_eq!(app.song_progress_ms, 172_499);
    app.apply(Action::SeekTo(1));
    app.apply(Action::SeekBackward);
    assert_eq!(app.pending_api_seek, Some(0));
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn playbar_zero_music_step_does_not_send_an_absolute_seek() {
    let (mut app, rx) = connected(PlayableItem::Track(full_track("a", "A")));
    app.user_config.behavior.seek_milliseconds = 0;
    app.seek_forwards();
    app.seek_backwards();
    assert!(rx.try_recv().is_err());
    assert!(app.pending_api_seek.is_none());
    app.seek_to(5_000);
    assert!(matches!(rx.try_recv(), Ok(IoEvent::ConnectSeek(5_000, _))));
  }

  #[cfg(feature = "streaming")]
  #[test]
  fn playbar_native_episode_wins_over_lagging_track_but_not_another_device() {
    let (mut app, _rx) = connected(PlayableItem::Track(full_track("a", "A")));
    let _native = app.record_native_seeks();
    let mut ctx = make_external_context();
    ctx.item = Some(PlayableItem::Track(full_track("a", "A")));
    ctx.device.id = Some("native".into());
    app.native_device_id = ctx.device.id.clone();
    app.current_playback_context = Some(ctx);
    app.is_streaming_active = true;
    crate::infra::player::deliver_native_episode(&mut app);
    let episode = app.seek_target().unwrap();
    assert_eq!((episode.backward_ms, episode.forward_ms), (15_000, 30_000));
    assert_eq!(episode.duration_ms, 7_200_000);
    app.current_playback_context = Some(crate::core::test_helpers::playing_with_art("b", ""));
    let track = app.seek_target().unwrap();
    assert_eq!((track.backward_ms, track.forward_ms), (5_000, 5_000));
    assert_eq!(track.duration_ms, 180_000);
  }

  #[test]
  fn playbar_never_seeks_the_spotify_item_under_a_decoded_claim() {
    let (mut app, rx) = connected(PlayableItem::Track(full_track("a", "A")));
    app.seek_to(1_000);
    assert!(matches!(rx.try_recv(), Ok(IoEvent::ConnectSeek(1_000, _))));
    app.seek_to(42_000);
    assert_eq!(app.pending_api_seek, Some(42_000));
    app.claim_decoded_sink(crate::core::source::Source::YouTube);
    app.last_api_seek = Some(app.last_api_seek.unwrap() - Duration::from_millis(201));
    app.flush_pending_api_seek();
    assert!(app.pending_api_seek.is_none());
    assert!(app.seek_target().is_none());
    app.seek_forwards();
    app.seek_backwards();
    app.seek_to(1);
    assert_eq!(app.song_progress_ms, 42_000);
    assert!(rx.try_recv().is_err());
  }

  #[tokio::test]
  async fn connect_poll_scopes_progress_and_settling_to_the_device_and_item() {
    use crate::infra::network::{playback::PlaybackNetwork, requests::fake, Network};
    for (song, transfer) in [(true, false), (false, true), (false, false)] {
      let episode = || PlayableItem::Episode(crate::infra::media_metadata::tests::episode());
      let (mut app, rx) = connected(episode());
      app.song_progress_ms = 60_000;
      app.seek_forwards();
      app.seek_forwards();
      assert_eq!(app.pending_api_seek, Some(120_000));
      assert!(matches!(rx.try_recv(), Ok(IoEvent::ConnectSeek(90_000, _))));

      let mut poll = make_external_context();
      poll.is_playing = false;
      poll.progress = Some(chrono::TimeDelta::milliseconds(10_000));
      if transfer {
        poll.device.id = Some("speaker".into());
      }
      poll.item = Some(if song {
        PlayableItem::Track(full_track("b", "Song B"))
      } else {
        poll.currently_playing_type = rspotify::model::CurrentlyPlayingType::Episode;
        episode()
      });
      let value = serde_json::to_value(poll).unwrap();
      let _fake = fake::use_in_memory_spotify(vec![("me/player", None, value)]);
      let shared = std::sync::Arc::new(tokio::sync::Mutex::new(app));
      let mut network = Network::new(None, &shared);
      network.get_current_playback().await.unwrap();
      let mut app = shared.lock().await;
      app.update_on_tick(Duration::ZERO);
      let changed = song || transfer;
      let base = if changed { 10_000 } else { 120_000 };
      assert_eq!(app.playback_position_ms(), Some(base));
      assert_eq!(app.seek_target().unwrap().position_ms, base as u32);
      app.seek_forwards();
      let expected = if song {
        15_000
      } else if transfer {
        40_000
      } else {
        150_000
      };
      assert_eq!(app.playback_position_ms(), Some(expected));
      app.last_api_seek = Some(app.last_api_seek.unwrap() - Duration::from_millis(201));
      app.flush_pending_api_seek();
      let mut seeks = rx.try_iter().filter_map(|event| match event {
        IoEvent::ConnectSeek(ms, generation) => {
          assert!(app.connect_seek_origin(generation).is_some());
          Some(ms)
        }
        IoEvent::CurrentUserSavedTracksContains(_) => None,
        _ => panic!("unexpected transport"),
      });
      assert_eq!(seeks.next(), Some(expected as u32));
      assert_eq!(seeks.next(), None);
    }
  }

  #[test]
  fn pending_connect_seek_does_not_follow_a_track_change() {
    let (mut app, rx) = connected(PlayableItem::Track(full_track("a", "A")));
    app.seek_to(1_000);
    assert!(matches!(rx.try_recv(), Ok(IoEvent::ConnectSeek(1_000, _))));
    app.seek_to(42_000);
    assert_eq!(app.pending_api_seek, Some(42_000));
    let mut next = make_external_context();
    next.item = Some(PlayableItem::Track(full_track("b", "B")));
    app.current_playback_context = Some(next);
    app.last_api_seek = Some(app.last_api_seek.unwrap() - Duration::from_millis(201));
    app.flush_pending_api_seek();
    assert!(app.pending_api_seek.is_none());
    assert!(rx.try_recv().is_err());
  }
}

#[cfg(all(test, feature = "streaming"))]
mod tests {
  use super::*;
  use crate::core::app::test_support::*;
  use crate::infra::queue::QueueNowPlaying;

  #[test]
  fn a_seek_on_the_parked_device_sends_no_web_api_seek() {
    let (mut app, rx, _recovery_rx) = parked_native_app();

    app.seek_to(30_000);

    assert!(rx.try_recv().is_err());
    assert!(app.seek_ms.is_none());
    assert_eq!(app.status_message(), Some("Press play to resume Spotify"));
  }

  fn app_with_spotify_queue_slot() -> (App, std::sync::mpsc::Receiver<IoEvent>) {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.queue_now = Some(QueueNowPlaying::Spotify {
      track: queue_track(Some("spotify:track:queued"), "Queued"),
    });
    (app, rx)
  }

  #[test]
  fn an_api_seek_queued_under_spotify_is_dropped_once_the_queue_slot_owns_playback() {
    let (mut app, rx) = app_with_spotify_queue_slot();
    let slot = app.queue_now.take();
    app.current_playback_context = Some(playing_track_context(full_track("ctx", "Context")));
    app.seek_to(1_000);
    assert!(matches!(rx.try_recv(), Ok(IoEvent::ConnectSeek(1_000, _))));
    app.seek_to(5_000);
    assert_eq!(app.pending_api_seek, Some(5_000));
    app.queue_now = slot;
    app.last_api_seek = Some(app.last_api_seek.unwrap() - Duration::from_millis(201));
    app.flush_pending_api_seek();

    assert!(app.pending_api_seek.is_none());
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn a_source_seek_is_dropped_without_a_decoded_owner() {
    let (mut app, rx) = app_with_spotify_queue_slot();
    app.pending_source_seek = Some(5_000);

    app.flush_pending_source_seek();

    assert!(app.pending_source_seek.is_none());
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn a_native_seek_survives_under_a_spotify_queue_slot() {
    let (mut app, rx) = app_with_spotify_queue_slot();
    let native = app.record_native_seeks();
    app.seek_to(100);
    assert_eq!(native.try_recv(), Ok(100));
    app.seek_to(500);
    let player = app.native_seek_recorder.take();
    app.last_native_seek = Some(app.last_native_seek.unwrap() - Duration::from_millis(51));
    app.flush_pending_native_seek();
    assert_eq!(app.pending_native_seek, Some(500));
    app.native_seek_recorder = player;
    app.flush_pending_native_seek();
    assert_eq!(native.try_recv(), Ok(500));
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn apply_seek_under_a_spotify_queue_slot_uses_the_slot_track_duration() {
    let (mut app, rx) = app_with_spotify_queue_slot();
    app.current_playback_context = Some(playing_track_context(full_track("ctx", "Context")));
    let native = app.record_native_seeks();

    // Past the slot track's 1000 ms but inside the suspended context's track.
    assert_eq!(app.playing_duration_ms(), Some(1_000));
    app.apply_seek(2_000);
    app.seek_to(2_000);
    assert_eq!(native.try_recv(), Ok(999));
    app.seek_backwards();
    app.flush_pending_native_seek();
    assert!(native.try_recv().is_err());
    app.last_native_seek = Some(app.last_native_seek.unwrap() - Duration::from_millis(51));
    app.flush_pending_native_seek();
    assert_eq!(native.try_recv(), Ok(0));
    app.seek_forwards();
    assert_eq!(app.pending_native_seek, Some(999));
    app.queue_now = None;
    app.last_native_seek = Some(app.last_native_seek.unwrap() - Duration::from_millis(51));
    app.flush_pending_native_seek();
    assert!(app.pending_native_seek.is_none());
    assert!(native.try_recv().is_err());
    assert!(rx.try_recv().is_err());
  }

  #[tokio::test]
  async fn native_episode_does_not_reclaim_a_confirmed_transfer_before_its_first_poll() {
    use crate::infra::network::{playback::PlaybackNetwork, requests::fake, Network};
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    let native = app.record_native_seeks();
    app.is_streaming_active = true;
    app.native_activation_pending = true;
    app.native_device_id = Some("native".into());
    crate::infra::player::deliver_native_episode(&mut app);
    assert!(matches!(rx.try_recv(), Ok(IoEvent::GetCurrentPlayback)));
    let shared = Arc::new(tokio::sync::Mutex::new(app));
    let mut network = Network::new(None, &shared);
    let mut song = crate::core::test_helpers::playing_with_art("b", "");
    song.device.name = "spotatui".into();
    song.progress = Some(chrono::TimeDelta::seconds(10));
    let _fake = fake::use_scripted_spotify(move |method, path| {
      assert_eq!(path, "me/player");
      match method.as_str() {
        "PUT" => Ok(serde_json::Value::Null),
        "GET" => Ok(serde_json::to_value(&song).unwrap()),
        _ => panic!("unexpected method"),
      }
    });
    network
      .transfert_playback_to_device("external".into(), false)
      .await;
    assert!(shared.lock().await.seek_target().is_none());
    network.get_current_playback().await.unwrap();
    let mut app = shared.lock().await;
    app.seek_forwards();
    assert!(
      native.try_recv().is_err(),
      "handed-off native episode got a seek"
    );
    assert!(matches!(
      rx.try_recv(),
      Ok(IoEvent::CurrentUserSavedTracksContains(_))
    ));
    assert!(matches!(rx.try_recv(), Ok(IoEvent::ConnectSeek(15_000, _))));
  }

  #[tokio::test]
  async fn native_episode_before_poll_survives_a_late_song_but_not_a_handoff() {
    use crate::infra::network::{playback::PlaybackNetwork, requests::fake, Network};
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    let native = app.record_native_seeks();
    app.native_device_id = Some("native".into());
    app.is_streaming_active = true;
    crate::infra::player::deliver_native_episode(&mut app);
    assert!(matches!(rx.try_recv(), Ok(IoEvent::GetCurrentPlayback)));
    assert_eq!(app.playback_owner(), PlaybackOwner::NativeSpotify);
    app.seek_forwards();
    assert_eq!(native.try_recv(), Ok(30_000));
    app.seek_forwards();
    let shared = Arc::new(tokio::sync::Mutex::new(app));
    let mut network = Network::new(None, &shared);
    for device in ["native", "external"] {
      let mut ctx = playing_track_context(full_track("b", "Song B"));
      ctx.device.id = Some(device.into());
      ctx.device.name = "spotatui".into();
      ctx.progress = Some(chrono::TimeDelta::milliseconds(10_000));
      let value = serde_json::to_value(ctx).unwrap();
      let _fake = fake::use_in_memory_spotify(vec![("me/player", None, value)]);
      network.get_current_playback().await.unwrap();
      let mut app = shared.lock().await;
      app.last_native_seek = Some(app.last_native_seek.unwrap() - Duration::from_millis(51));
      app.flush_pending_native_seek();
      if device == "native" {
        assert_eq!(native.try_recv(), Ok(60_000));
        assert_eq!(app.seek_target().unwrap().duration_ms, 7_200_000);
        app.seek_backwards();
        assert_eq!(app.pending_native_seek, Some(45_000));
        app.mark_native_handed_off();
        assert!(app.seek_target().is_none());
      } else {
        assert_eq!(app.playback_owner(), PlaybackOwner::Spotify);
        assert!(native.try_recv().is_err());
        assert!(app.pending_native_seek.is_none());
        assert!(matches!(
          rx.try_recv(),
          Ok(IoEvent::CurrentUserSavedTracksContains(_))
        ));
        app.seek_forwards();
        assert!(matches!(rx.try_recv(), Ok(IoEvent::ConnectSeek(15_000, _))));
        assert!(native.try_recv().is_err());
      }
    }
  }
}
