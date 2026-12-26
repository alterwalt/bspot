//! Terminal page bookmarks and the playback list's session-local observations.
use super::{ActiveBlock, App, InputContext, PlaybackOwner, Route, RouteId, SeekOrigin};
use crate::core::pane::Pane;
use crate::core::plugin_api::{PlayableInfo, TrackInfo};
use crate::core::state::PersistedRuntimeState;
use crate::core::theme::ThemePreset;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
  #[default]
  Player,
  Library,
  Search,
  Settings,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Panel {
  Art,
  #[default]
  Queue,
  Spectrum,
  Lyrics,
}

impl Panel {
  pub const ALL: [Self; 4] = [Self::Art, Self::Queue, Self::Spectrum, Self::Lyrics];
  pub fn supported(self) -> bool {
    (self != Self::Art || cfg!(feature = "cover-art"))
      && (self != Self::Spectrum || cfg!(any(feature = "audio-viz", feature = "audio-viz-cpal")))
  }
}

#[derive(Default)]
struct Bookmark {
  stack: Vec<Route>,
  pane: Pane,
  input: Vec<char>,
  index: usize,
  cursor: u16,
  context: InputContext,
  playlist: Option<usize>,
}

#[derive(Default)]
pub(crate) struct PlayerView {
  pub started: bool,
  pub page: Page,
  pub previous: Page,
  pub leave_settings: Option<Page>,
  pub quit_after_settings: bool,
  bookmarks: [Bookmark; 4],
  pub focus: Panel,
  pub full: Option<Panel>,
  before_full: Option<InlinePosition>,
  pub prefix: Option<Instant>,
  pub filter: String,
  pub editing: bool,
  pub dragging: bool,
  pub cursor: Option<usize>,
  pub moved: Option<Instant>,
  pub history: Vec<PlayerRow>,
  pub current: Option<PlayerRow>,
  pub future: Vec<PlayerRow>,
  // Rebuild with Up Next, not once per visible Library row or animation frame.
  pub queued_uris: std::collections::HashSet<String>,
  observed: Option<SeekOrigin>,
  requested: Option<SeekOrigin>,
  queue_origin: Option<SeekOrigin>,
  queue_dirty: bool,
  native_len: usize,
}

struct InlinePosition {
  cursor: Option<usize>,
  filter: String,
  lyric: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlayerRow {
  pub uri: Option<String>,
  pub title: String,
  pub artist: String,
  pub album: String,
  pub duration: u64,
}

impl From<&TrackInfo> for PlayerRow {
  fn from(t: &TrackInfo) -> Self {
    Self {
      uri: t.uri.clone(),
      title: t.name.clone(),
      artist: t.artists.join(", "),
      album: t.album.clone(),
      duration: t.duration_ms,
    }
  }
}

impl From<&PlayableInfo> for PlayerRow {
  fn from(item: &PlayableInfo) -> Self {
    match item {
      PlayableInfo::Track(t) => t.into(),
      PlayableInfo::Episode(e) => Self {
        uri: e.uri.clone(),
        title: e.name.clone(),
        artist: e.show_name.clone(),
        album: String::new(),
        duration: e.duration_ms,
      },
    }
  }
}

impl PlayerView {
  fn selection(&self, index: Option<usize>) -> Option<(PlayerRow, usize)> {
    let index = index?;
    let row = self.rows().nth(index)?;
    let occurrence = self.rows().take(index).filter(|r| r.same_item(row)).count();
    Some((row.clone(), occurrence))
  }

  fn resolve(&self, selection: Option<(PlayerRow, usize)>) -> Option<usize> {
    let (selected, occurrence) = selection?;
    self
      .rows()
      .enumerate()
      .filter(|(_, row)| row.same_item(&selected))
      .nth(occurrence)
      .map(|(index, _)| index)
  }

  pub fn rows(&self) -> impl Iterator<Item = &PlayerRow> {
    self.history.iter().chain(&self.current).chain(&self.future)
  }

  pub fn follow(&mut self) {
    self.cursor = None;
    self.moved = None;
  }

  pub fn browse(&mut self, row: usize, now: Instant) {
    self.cursor = Some(row);
    self.moved = Some(now);
  }

  pub fn focused(&self) -> Panel {
    self.full.unwrap_or(self.focus)
  }
}

impl PlayerRow {
  fn same_item(&self, other: &Self) -> bool {
    if self.uri.is_some() {
      self.uri == other.uri
    } else {
      self == other
    }
  }
}

impl App {
  /// Backing rows in display order, independent of keyboard focus and cursor.
  pub(crate) fn library_songs(&self) -> Option<&[TrackInfo]> {
    use super::{AlbumTableContext, TrackTableContext};
    if !self.view.player.started || self.view.player.page != Page::Library {
      return None;
    }
    match self.get_current_route().id {
      RouteId::TrackTable | RouteId::Recommendations => match self.track_table.context {
        Some(TrackTableContext::AlbumSearch) | None => None,
        Some(_) => Some(&self.track_table.tracks),
      },
      RouteId::AlbumTracks => match self.album_table_context {
        AlbumTableContext::Full => Some(&self.selected_album_full.as_ref()?.album.tracks),
        AlbumTableContext::Simplified => {
          Some(&self.selected_album_simplified.as_ref()?.tracks.items)
        }
      },
      RouteId::RecentlyPlayed => Some(&self.recently_played.as_ref()?.items),
      RouteId::Artist => {
        let artist = self.artist.as_ref()?;
        artist.top_tracks_visible().then_some(&artist.top_tracks)
      }
      _ => None,
    }
  }

  pub(crate) fn player_visible(&self) -> bool {
    let route = self.get_current_route();
    self.view.player.started
      && self.view.player.page == Page::Player
      && route.id == RouteId::Home
      && matches!(route.active_block, ActiveBlock::Empty | ActiveBlock::Home)
  }

  pub(crate) fn start_pages(&mut self) {
    if self.view.player.started {
      return;
    }
    self.view.player.started = true;
    if !self.inline_panel(Panel::Queue) && self.inline_panel(Panel::Lyrics) {
      self.view.player.focus = Panel::Lyrics;
    }
    if self
      .navigation_stack
      .first()
      .is_some_and(|route| route.id != RouteId::Home)
    {
      self.view.player.page = Page::Library;
    }
    let config = &mut self.user_config;
    let warning = config.resolve_page_bindings();
    if config.current_preset == ThemePreset::Default
      && config.theme == ThemePreset::Default.to_theme()
    {
      config.current_preset = ThemePreset::CatppuccinFrappe;
      config.theme = config.current_preset.to_theme();
    }
    if let Some(message) = warning {
      self.set_status_message(message, 6);
    }
  }

  /// Park the actual route stack, not a growing chain of visits to other pages.
  pub(crate) fn switch_page(&mut self, page: Page) {
    let old = self.view.player.page;
    if page == old {
      return;
    }
    self.display_revisions.bump(super::DisplayDomain::Route);
    let view = &mut self.view;
    view.player.previous = old;
    view.player.page = page;
    view.player.prefix = None;
    view.player.dragging = false;
    view.dragged_pane_split = None;
    view.player.bookmarks[old as usize] = Bookmark {
      stack: std::mem::take(&mut self.navigation_stack),
      pane: view.focused_pane,
      input: std::mem::take(&mut view.input),
      index: view.input_idx,
      cursor: view.input_cursor_position,
      context: view.input_context,
      playlist: view.selected_playlist_index,
    };
    let saved = std::mem::take(&mut view.player.bookmarks[page as usize]);
    view.focused_pane = saved.pane;
    view.input = saved.input;
    view.input_idx = saved.index;
    view.input_cursor_position = saved.cursor;
    view.input_context = saved.context;
    view.selected_playlist_index = saved.playlist;
    self.navigation_stack = saved.stack;
    if !self.navigation_stack.is_empty() {
      return;
    }
    match page {
      Page::Player => self.navigation_stack.push(super::route::DEFAULT_ROUTE),
      Page::Library => self.push_navigation_stack(RouteId::Home, ActiveBlock::Library),
      Page::Search => self.push_navigation_stack(RouteId::Search, ActiveBlock::Input),
      Page::Settings => self.open_settings_screen(),
    }
  }

  pub(crate) fn inline_panel(&self, panel: Panel) -> bool {
    panel.supported() && self.runtime_state.player_panels[panel as usize]
  }

  pub(crate) fn expand_panel(&mut self, panel: Option<Panel>) {
    let view = &mut self.view;
    let player = &mut view.player;
    if player.full.is_none() && panel.is_some() {
      player.before_full = Some(InlinePosition {
        cursor: player.cursor,
        filter: player.filter.clone(),
        lyric: view.lyrics_view.manual_index,
      });
    } else if panel.is_none() {
      if let Some(saved) = player.before_full.take() {
        let now = Instant::now();
        player.cursor = saved.cursor;
        player.moved = saved.cursor.map(|_| now);
        player.filter = saved.filter;
        view.lyrics_view.manual_index = saved.lyric;
        view.lyrics_view.last_manual_input = saved.lyric.map(|_| now);
      }
    }
    player.full = panel;
  }

  pub(crate) fn toggle_inline_panel(&mut self, panel: Panel) {
    let pref = &mut self.runtime_state.player_panels[panel as usize];
    *pref = !*pref;
    if self
      .save_runtime_state(&PersistedRuntimeState {
        player_panels: Some(self.runtime_state.player_panels),
        ..Default::default()
      })
      .is_err()
    {
      self.set_error_status_message("Could not save Player panel preferences", 4);
    }
  }

  pub(crate) fn player_item(&self) -> Option<PlayerRow> {
    if self.playback_owner() == PlaybackOwner::None {
      return None;
    }
    if self.playback_owner() == PlaybackOwner::Queue {
      return self.queue_now_track().map(Into::into);
    }
    if let Some((_, track)) = self.active_native_item() {
      return Some(PlayerRow {
        uri: self
          .current_save_uri()
          .or_else(|| self.transport_origin().item),
        title: track.name.clone(),
        artist: track.artists.join(", "),
        album: track.album.clone(),
        duration: track.duration_ms.into(),
      });
    }
    if let Some(ctx) = self.spotify_controls_context() {
      let item = crate::infra::network::mapping::playable_info(ctx.item.as_ref()?)?;
      return Some((&item).into());
    }
    if !self.apple_music_owns_playback() && !self.active_decoded_source() {
      return None;
    }
    let snapshot = crate::infra::media_metadata::current_playback_snapshot(self)?;
    Some(PlayerRow {
      artist: snapshot.primary_artist(),
      title: snapshot.metadata.title,
      album: snapshot.metadata.album,
      uri: snapshot.item_uri,
      duration: snapshot.metadata.duration_ms.into(),
    })
  }

  /// Stamp the response with the request's owner/device, not the one at completion.
  pub(crate) fn note_queue_origin(&mut self, origin: SeekOrigin) {
    self.view.player.queue_origin = Some(origin);
    self.view.player.queue_dirty = true;
  }

  pub(super) fn sync_player_queue(&mut self) -> bool {
    let player = &self.view.player;
    let queue_visible = player.started
      && player.page == Page::Player
      && (self.inline_panel(Panel::Queue) || player.full == Some(Panel::Queue));
    // The Library accent is a second view of Up Next. Share its refresh on
    // entry, track/device changes and successful external enqueues.
    let consume = (queue_visible || self.library_songs().is_some())
      && matches!(
        self.playback_owner(),
        PlaybackOwner::Spotify | PlaybackOwner::NativeSpotify
      );
    let requested = consume.then(|| self.transport_origin());
    if requested != player.requested {
      self.view.player.requested = requested;
      if consume {
        self.request_up_next();
      }
    }
    consume
  }

  /// Sample under the runner lock, before drawing. Only the driver dispatches
  /// queue requests; a resize or an overlay is not a new visit.
  pub(crate) fn observe_player(&mut self) {
    let origin = self.transport_origin();
    let current = self.player_item();
    let uri = current.as_ref().and_then(|row| row.uri.as_ref());
    let spotify = matches!(
      origin.owner,
      PlaybackOwner::Spotify | PlaybackOwner::NativeSpotify
    );
    let changed = self.view.player.observed.as_ref() != Some(&origin);
    // Mirror next_track: an external Connect device cannot consume the
    // local queue. A parked native context can, even during recovery.
    let local = match origin.owner {
      PlaybackOwner::NativeSpotify | PlaybackOwner::Decoded | PlaybackOwner::Queue => true,
      PlaybackOwner::Spotify => self.native_parked_here(),
      PlaybackOwner::AppleMusic | PlaybackOwner::None => false,
    };
    let pending = if local {
      self.native_queue.as_slice()
    } else {
      &[]
    };
    let player = &mut self.view.player;
    if player.queue_origin.as_ref() != Some(&origin) || self.queue.is_none() {
      player.queue_dirty |= player.queue_origin.take().is_some();
    }
    // Don't copy all the queue strings on each animation frame.
    if !changed
      && !player.queue_dirty
      && player.current == current
      && pending.len() == player.native_len
      && pending.iter().zip(&player.future).all(|(t, r)| {
        t.uri == r.uri && t.name == r.title && t.album == r.album && t.duration_ms == r.duration
      })
    {
      return;
    }
    player.native_len = pending.len();
    player.queue_dirty = false;
    // Rebase both cursors against the same old rows. If an occurrence or
    // its owner disappears, resume following rather than picking a neighbor.
    let (selected, saved) = if player
      .observed
      .as_ref()
      .is_some_and(|old| old.owner == origin.owner && old.device == origin.device)
    {
      (
        player.selection(player.cursor),
        player.selection(player.before_full.as_ref().and_then(|s| s.cursor)),
      )
    } else {
      (None, None)
    };
    if let (Some(old), Some(uri)) = (player.current.as_ref(), uri) {
      if old.uri.as_ref().is_some_and(|id| id != uri) {
        if player.history.len() == 100 {
          player.history.remove(0);
        }
        player.history.push(old.clone());
      }
    }
    if player.current != current {
      self.view.lyrics_view.reset();
      if let Some(saved) = &mut player.before_full {
        saved.lyric = None;
      }
    }
    player.future.clear();
    player.future.extend(pending.iter().map(PlayerRow::from));
    if let Some(queue) = self
      .queue
      .as_ref()
      .filter(|_| spotify && player.queue_origin.as_ref() == Some(&origin))
    {
      let matches = queue
        .currently_playing
        .as_ref()
        .is_some_and(|item| uri.is_some() && PlayerRow::from(item).uri.as_ref() == uri);
      if matches {
        player
          .future
          .extend(queue.queue.iter().map(PlayerRow::from));
      }
    }
    player.queued_uris.clear();
    player.queued_uris.extend(
      player
        .future
        .iter()
        .filter_map(|row| row.uri.as_ref())
        .filter(|uri| !uri.is_empty())
        .cloned(),
    );
    player.current = current;
    player.observed = Some(origin);
    player.cursor = player.resolve(selected);
    if player.cursor.is_none() {
      player.follow();
    }
    let cursor = player.resolve(saved);
    if let Some(saved) = &mut player.before_full {
      saved.cursor = cursor;
    }
  }

  pub(super) fn player_owns_lyrics_timer(&self) -> bool {
    self.view.player.started
      && self.get_current_route().id != RouteId::LyricsView
      && (self.player_visible() || !self.pane_open(Pane::Lyrics))
  }

  pub(crate) fn player_idle(&mut self, now: Instant, blocked: bool) {
    let lyrics_timer = self.player_owns_lyrics_timer();
    let view = &mut self.view;
    let player = &mut view.player;
    let suspended = blocked || player.editing || !player.filter.is_empty() || player.dragging;
    let expired = |at: &mut Option<Instant>, hidden: bool| {
      if suspended || hidden {
        if at.is_some() {
          *at = Some(now);
        }
        false
      } else {
        at.is_some_and(|then| now.saturating_duration_since(then) >= Duration::from_secs(10))
      }
    };
    if expired(
      &mut player.moved,
      player.full.is_some_and(|p| p != Panel::Queue),
    ) {
      player.follow();
    }
    if lyrics_timer
      && expired(
        &mut view.lyrics_view.last_manual_input,
        player.full.is_some_and(|p| p != Panel::Lyrics),
      )
    {
      view.lyrics_view.manual_index = None;
    }
  }
}
