//! Render through the runner and send real input, including between paints.
use super::*;
use crate::core::app::{LyricsStatus, MainPage as Page, Panel, QueueState};
use crate::core::geometry::Viewport;
use crate::core::plugin_api::PlayableInfo;
use crate::core::test_helpers::{playing_with_art, take_transport, Transport};
use crate::tui::layout::player_areas;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, buffer::Buffer, style::Color, Terminal};
use rspotify::model::PlayableItem;
use std::{sync::mpsc, time::Duration};

const SONG: &str = "0000000000000000000002";

fn fixture() -> (App, mpsc::Receiver<IoEvent>, tempfile::TempDir) {
  let (tx, rx) = mpsc::channel();
  let mut app = App::new(tx, UserConfig::new(), Some(std::time::SystemTime::now()));
  let root = tempfile::tempdir().unwrap();
  app.state_path = Some(root.path().join("state.yml"));
  let mut ctx = playing_with_art(SONG, "");
  let Some(PlayableItem::Track(track)) = &mut ctx.item else {
    unreachable!()
  };
  track.name = "The Calvary Cross".into();
  track.artists[0].name = "Richard & Linda Thompson".into();
  track.album.name = "I Want to See the Bright Lights Tonight".into();
  track.duration = chrono::Duration::seconds(233);
  let current = crate::infra::network::mapping::playable_info(ctx.item.as_ref().unwrap()).unwrap();
  app.accept_playback_poll(ctx);
  app.song_progress_ms = 94_000;
  let PlayableInfo::Track(mut next) = current.clone() else {
    unreachable!()
  };
  for (i, name) in [
    "Down Where the Drunkards Roll",
    "We Sing Hallelujah",
    "Has He Got a Friend for Me",
    "The Little Beggar Girl",
    "The End of the Rainbow",
    "The Great Valerio",
  ]
  .into_iter()
  .enumerate()
  {
    next.name = name.into();
    next.uri = Some(format!("spotify:track:{:022}", i + 10));
    next.duration_ms = 194_000 + i as u64 * 13_000;
    app.native_queue.push(next.clone());
  }
  app.queue = Some(QueueState {
    currently_playing: Some(current),
    queue: app
      .native_queue
      .iter()
      .cloned()
      .map(PlayableInfo::Track)
      .collect(),
  });
  app.note_queue_origin(app.transport_origin());
  (app, rx, root)
}

fn paint(app: &mut App, width: u16, height: u16) -> Buffer {
  app.view.size = Viewport { width, height };
  prepare_pages(app);
  let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
  let active = app.get_current_route().active_block;
  terminal.draw(|f| draw_frame(f, app, active)).unwrap();
  terminal.backend().buffer().clone()
}

fn text(b: &Buffer) -> String {
  b.content
    .chunks(b.area.width as usize)
    .map(|line| line.iter().map(|c| c.symbol()).collect::<String>())
    .collect::<Vec<_>>()
    .join("\n")
}

fn at(b: &Buffer, needle: &str) -> (u16, u16) {
  for y in 0..b.area.height {
    for x in 0..b.area.width {
      if needle.chars().enumerate().all(|(i, c)| {
        x + (i as u16) < b.area.width && b[(x + i as u16, y)].symbol() == c.to_string()
      }) {
        return (x, y);
      }
    }
  }
  panic!("missing {needle}:\n{}", text(b))
}

fn mouse(app: &mut App, (column, row): (u16, u16), kind: MouseEventKind) {
  handlers::mouse_handler(
    MouseEvent {
      column,
      row,
      kind,
      modifiers: KeyModifiers::NONE,
    },
    app,
  );
}

fn click(app: &mut App, pos: (u16, u16)) {
  mouse(app, pos, MouseEventKind::Down(MouseButton::Left));
}

fn type_keys(app: &mut App, input: &str) {
  for c in input.chars() {
    assert!(!dispatch_key(Key::Char(c), app));
  }
}

fn library_songs(app: &mut App, count: usize) -> Buffer {
  use crate::core::app::TrackTableContext;
  use crate::core::plugin_api::TrackInfo;
  use crate::core::test_helpers::full_track;
  let b = paint(app, 130, 38);
  click(app, at(&b, "2 Library"));
  app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
  let tracks = (0..count)
    .map(|i| TrackInfo::from(&full_track(&format!("{i:022}"), &format!("Song{i:02}"))))
    .collect();
  app.set_track_table(tracks, TrackTableContext::SavedTracks);
  paint(app, 130, 38)
}

#[test]
fn library_song_single_click_starts_each_selection_after_returning_from_player() {
  let (mut app, rx, _dir) = fixture();
  let b = library_songs(&mut app, 5);
  let start = |i| {
    Transport::Start(
      None,
      Some((0..5).map(|n| format!("spotify:track:{n:022}")).collect()),
      Some(i),
    )
  };
  click(&mut app, at(&b, "Song00"));
  assert_eq!(take_transport(&rx), start(0));
  type_keys(&mut app, "1");
  let b = paint(&mut app, 130, 38);
  assert!(app.player_visible());
  click(&mut app, at(&b, "2 Library"));
  for i in [3, 1] {
    let b = paint(&mut app, 130, 38);
    let pos = at(&b, &format!("Song{i:02}"));
    click(&mut app, pos);
    mouse(&mut app, pos, MouseEventKind::Up(MouseButton::Left));
    assert_eq!(app.view.track_table_index, i);
    assert_eq!(take_transport(&rx), start(i));
    assert!(rx.try_recv().is_err());
  }
}

#[test]
fn library_song_click_ignores_blank_space_and_borders() {
  let (mut app, rx, _dir) = fixture();
  let b = library_songs(&mut app, 3);
  let (x, y) = at(&b, "Song02");
  let border = (0..x).rev().find(|&c| b[(c, y)].symbol() == "│").unwrap();
  for pos in [(x, y + 1), (border, y), (x, y - 3)] {
    click(&mut app, pos);
    assert!(rx.try_recv().is_err(), "dispatched at {pos:?}");
    assert_eq!(app.view.track_table_index, 0);
  }
  click(&mut app, (x, y));
  assert!(matches!(
    take_transport(&rx),
    Transport::Start(_, _, Some(2))
  ));
}

#[test]
fn library_song_click_uses_the_last_rendered_row_not_scroll_padding() {
  let (mut app, rx, _dir) = fixture();
  library_songs(&mut app, 90);
  app.view.track_table_index = 45;
  let b = paint(&mut app, 115, 26);
  let last = text(&b)
    .lines()
    .rev()
    .find_map(|line| {
      let (_, rest) = line.split_once("Song")?;
      rest.get(..2)?.parse::<usize>().ok()
    })
    .unwrap();
  assert!(last > 45);
  click(&mut app, at(&b, &format!("Song{last:02}")));
  let Transport::Start(None, Some(uris), Some(index)) = take_transport(&rx) else {
    panic!("expected a song list");
  };
  assert_eq!(uris[index], format!("spotify:track:{last:022}"));
}

#[test]
fn library_song_right_click_queues_the_pointed_track_without_moving_or_playing() {
  use crate::core::app::{SelectedFullAlbum, TrackTableContext};
  let (mut app, rx, _dir) = fixture();
  library_songs(&mut app, 5);
  let tracks = app.track_table.tracks.clone();
  let playlist = "37i9dQZF1DXcBWIGoYBM5M";
  app.reset_playlist_tracks_view(
    rspotify::model::PlaylistId::from_id(playlist)
      .unwrap()
      .into_static(),
    TrackTableContext::MyPlaylists,
  );
  app.set_track_table(tracks.clone(), TrackTableContext::MyPlaylists);
  let queue = |app: &mut App| {
    let b = paint(app, 130, 38);
    let cursors = |app: &App| {
      (
        app.view.track_table_index,
        app.view.saved_album_tracks_index,
        app.view.recently_played_index,
      )
    };
    let before = cursors(app);
    let pos = at(&b, "Song03");
    mouse(app, pos, MouseEventKind::Down(MouseButton::Right));
    mouse(app, pos, MouseEventKind::Up(MouseButton::Right));
    assert_eq!(cursors(app), before);
    assert_eq!(
      take_transport(&rx),
      Transport::Enqueue(format!("spotify:track:{:022}", 3))
    );
    assert!(rx.try_recv().is_err());
    click(app, at(&b, "Song01"));
    take_transport(&rx)
  };
  assert_eq!(
    queue(&mut app),
    Transport::Start(
      Some(format!("spotify:playlist:{playlist}")),
      Some(vec![format!("spotify:track:{:022}", 1)]),
      Some(0)
    )
  );
  app.selected_album_full = Some(SelectedFullAlbum {
    album: crate::core::plugin_api::AlbumInfo {
      uri: Some("spotify:album:album1".into()),
      tracks: tracks.clone(),
      ..Default::default()
    },
    selected_index: 0,
  });
  app.push_navigation_stack(RouteId::AlbumTracks, ActiveBlock::AlbumTracks);
  assert_eq!(
    queue(&mut app),
    Transport::Start(Some("spotify:album:album1".into()), None, Some(1))
  );
  app.recently_played = Some(crate::core::pagination::CursorPaged {
    items: tracks,
    ..Default::default()
  });
  app.push_navigation_stack(RouteId::RecentlyPlayed, ActiveBlock::RecentlyPlayed);
  assert!(matches!(
    queue(&mut app),
    Transport::Start(None, Some(_), Some(1))
  ));
  assert!(rx.try_recv().is_err());
}

#[test]
fn library_song_missing_uri_never_starts_a_neighbor_or_queues() {
  let (mut app, rx, _dir) = fixture();
  library_songs(&mut app, 4);
  let mut tracks = app.track_table.tracks.clone();
  tracks[1].uri = None;
  tracks[2].is_playable = false;
  app.recently_played = Some(crate::core::pagination::CursorPaged {
    items: tracks,
    ..Default::default()
  });
  app.push_navigation_stack(RouteId::RecentlyPlayed, ActiveBlock::RecentlyPlayed);
  let b = paint(&mut app, 130, 38);
  for name in ["Song01", "Song02"] {
    let pos = at(&b, name);
    click(&mut app, pos);
    mouse(&mut app, pos, MouseEventKind::Down(MouseButton::Right));
    assert!(rx.try_recv().is_err());
  }
  click(&mut app, at(&b, "Song03"));
  assert!(matches!(
    take_transport(&rx),
    Transport::Start(None, Some(_), Some(2))
  ));
}

#[test]
fn library_song_accent_follows_up_next_not_history_or_stale_device_rows() {
  let (mut app, rx, _dir) = fixture();
  set_order(&mut app, &[2, 3, 3, 5]);
  let b = library_songs(&mut app, 16);
  let hint: Color = app.user_config.theme.hint.into();
  let active: Color = app.user_config.theme.active.into();
  let normal = b[at(&b, "Song04")].fg;
  assert_ne!(hint, normal);
  assert_ne!(hint, active);
  assert_eq!(b[at(&b, "Song03")].fg, hint);
  assert_eq!(b[at(&b, "Song02")].fg, active);
  assert_eq!(b[at(&b, "Song10")].fg, normal, "parked local queue");
  app.view.track_table_index = 5;
  let b = paint(&mut app, 130, 38);
  let selected = &b[at(&b, "Song05")];
  assert!(selected
    .modifier
    .contains(ratatui::style::Modifier::REVERSED));
  assert_eq!(selected.fg, hint);
  let old = app.transport_origin();
  app.accept_playback_poll(playing_with_art("0000000000000000000003", ""));
  app.note_queue_origin(old);
  let b = paint(&mut app, 130, 38);
  assert_eq!(b[at(&b, "Song02")].fg, normal);
  assert_eq!(b[at(&b, "Song03")].fg, active);
  assert_ne!(b[at(&b, "Song05")].fg, hint);
  assert!(rx.try_recv().is_err());
}

#[test]
fn library_song_queue_refresh_is_coalesced_and_waits_for_confirmation() {
  let (mut app, rx, _dir) = fixture();
  let b = library_songs(&mut app, 8);
  app.follow_up_next(Some(SONG));
  assert_eq!(take_transport(&rx), Transport::Queue);
  let pos = at(&b, "Song03");
  let hint: Color = app.user_config.theme.hint.into();
  mouse(&mut app, pos, MouseEventKind::Down(MouseButton::Right));
  assert_eq!(
    take_transport(&rx),
    Transport::Enqueue(format!("spotify:track:{:022}", 3))
  );
  assert_ne!(paint(&mut app, 130, 38)[pos].fg, hint);
  app.follow_up_next(Some(SONG));
  assert!(rx.try_recv().is_err());
  // The network handler requests a fresh mirror on successful enqueue.
  app.request_up_next();
  app.follow_up_next(Some(SONG));
  assert_eq!(take_transport(&rx), Transport::Queue);
  set_order(&mut app, &[3]);
  assert_eq!(paint(&mut app, 130, 38)[pos].fg, hint);
  set_order(&mut app, &[]);
  assert_ne!(paint(&mut app, 130, 38)[pos].fg, hint);
  app.follow_up_next(Some(SONG));
  assert!(rx.try_recv().is_err());
}

#[cfg(feature = "streaming")]
#[test]
fn library_song_native_enqueue_appears_immediately_in_both_views() {
  let (mut app, rx, _dir) = fixture();
  let _native = app.record_native_seeks();
  app.native_device_id = Some("native".into());
  app.last_track_id = Some(SONG.into());
  app.is_streaming_active = true;
  let mut native = playing_with_art(SONG, "");
  native.device.id = Some("native".into());
  app.accept_playback_poll(native);
  app.native_queue.clear();
  let b = library_songs(&mut app, 5);
  let pos = at(&b, "Song03");
  mouse(&mut app, pos, MouseEventKind::Down(MouseButton::Right));
  assert_eq!(take_transport(&rx), Transport::Queue);
  assert_eq!(app.native_queue.len(), 1);
  assert_eq!(app.native_queue[0].name, "Song03");
  let hint: Color = app.user_config.theme.hint.into();
  assert_eq!(paint(&mut app, 130, 38)[pos].fg, hint);
  type_keys(&mut app, "1");
  assert!(text(&paint(&mut app, 130, 38)).contains("Song03"));
  assert!(rx.try_recv().is_err());

  library_artist(&mut app, true);
  let b = paint(&mut app, 130, 38);
  let pos = at(&b, "Hit07");
  mouse(&mut app, pos, MouseEventKind::Down(MouseButton::Right));
  assert_eq!(take_transport(&rx), Transport::Queue);
  assert_eq!(app.native_queue.len(), 2);
  assert_eq!(app.native_queue[1].name, "Hit07");
  assert_eq!(paint(&mut app, 130, 38)[pos].fg, hint);
  type_keys(&mut app, "1");
  assert!(text(&paint(&mut app, 130, 38)).contains("Hit07"));
  assert!(rx.try_recv().is_err());
}

fn library_artist(app: &mut App, related: bool) {
  use crate::core::app::{Artist, ArtistBlock};
  use crate::core::plugin_api::{AlbumInfo, ArtistInfo, TrackInfo};
  use crate::core::test_helpers::full_track;
  paint(app, 130, 38);
  type_keys(app, "2");
  app.push_navigation_stack(RouteId::Artists, ActiveBlock::Artists);
  app.artist = Some(Artist {
    artist_id: "artist1".into(),
    artist_name: "Test Artist".into(),
    image_url: None,
    albums: crate::core::pagination::Paged {
      items: vec![AlbumInfo {
        name: "Record One".into(),
        ..Default::default()
      }],
      ..Default::default()
    },
    related_artists: if related {
      vec![ArtistInfo {
        name: "Neighbor".into(),
        id: Some("artist2".into()),
        uri: Some("spotify:artist:artist2".into()),
        image_url: None,
      }]
    } else {
      Vec::new()
    },
    top_tracks: (0..10)
      .map(|i| TrackInfo::from(&full_track(&format!("{i:022}"), &format!("Hit{i:02}"))))
      .collect(),
    selected_album_index: 0,
    selected_related_artist_index: 0,
    selected_top_track_index: 0,
    artist_selected_block: ArtistBlock::TopTracks,
    artist_hovered_block: ArtistBlock::TopTracks,
  });
  app.push_navigation_stack(RouteId::Artist, ActiveBlock::ArtistBlock);
  paint(app, 130, 38);
  type_keys(app, "1");
  paint(app, 130, 38);
  assert!(app.player_visible());
  type_keys(app, "2");
  assert_eq!(app.get_current_route().id, RouteId::Artist);
}

#[test]
fn library_artist_top_tracks_play_the_clicked_song_after_a_player_round_trip() {
  use crate::core::app::ArtistBlock;
  for related in [false, true] {
    let (mut app, rx, _dir) = fixture();
    library_artist(&mut app, related);
    let artist = app.artist.as_mut().unwrap();
    artist.artist_selected_block = ArtistBlock::Albums;
    artist.artist_hovered_block = ArtistBlock::Albums;
    artist.top_tracks[1].uri = None;
    for i in [4, 0] {
      let b = paint(&mut app, 130, 38);
      let pos = at(&b, &format!("Hit{i:02}"));
      click(&mut app, pos);
      mouse(&mut app, pos, MouseEventKind::Up(MouseButton::Left));
      let Transport::Start(None, Some(uris), Some(index)) = take_transport(&rx) else {
        panic!("expected top tracks");
      };
      assert_eq!(uris[index], format!("spotify:track:{i:022}"));
      assert_eq!(uris.len(), 9);
      let artist = app.artist.as_ref().unwrap();
      assert_eq!(artist.selected_top_track_index, i);
      assert_eq!(artist.artist_selected_block, ArtistBlock::TopTracks);
      assert_eq!(artist.artist_hovered_block, ArtistBlock::TopTracks);
      assert!(rx.try_recv().is_err());
    }
  }
}

#[test]
fn library_artist_right_click_queues_only_the_song_under_the_pointer() {
  let (mut app, rx, _dir) = fixture();
  library_artist(&mut app, true);
  let artist = app.artist.as_mut().unwrap();
  artist.top_tracks[1].uri = None;
  artist.top_tracks[3].is_playable = false;
  app.set_current_route_state(Some(ActiveBlock::Library), Some(ActiveBlock::Library));
  let b = paint(&mut app, 130, 38);
  let (x, y) = at(&b, "Hit00");
  for pos in [
    at(&b, "Record One"),
    at(&b, "Neighbor"),
    at(&b, "Hit01"),
    at(&b, "Hit03"),
    (x, y - 1),
    (x, y + 10),
  ] {
    click(&mut app, pos);
    mouse(&mut app, pos, MouseEventKind::Down(MouseButton::Right));
    assert!(rx.try_recv().is_err(), "dispatched at {pos:?}");
  }
  let pos = at(&b, "Hit06");
  mouse(&mut app, pos, MouseEventKind::Down(MouseButton::Right));
  mouse(&mut app, pos, MouseEventKind::Up(MouseButton::Right));
  assert_eq!(
    take_transport(&rx),
    Transport::Enqueue(format!("spotify:track:{:022}", 6))
  );
  assert!(rx.try_recv().is_err());
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Library);
  assert_eq!(app.artist.as_ref().unwrap().selected_top_track_index, 0);
}

#[test]
fn library_artist_uses_the_scrolled_top_tracks_list_after_resize() {
  let (mut app, rx, _dir) = fixture();
  library_artist(&mut app, false);
  app.artist.as_mut().unwrap().selected_top_track_index = 9;
  let b = paint(&mut app, 80, 16);
  assert!(!text(&b).contains("Hit00"));
  let pos = at(&b, "Hit08");
  mouse(&mut app, pos, MouseEventKind::Down(MouseButton::Right));
  assert_eq!(
    take_transport(&rx),
    Transport::Enqueue(format!("spotify:track:{:022}", 8))
  );
  click(&mut app, pos);
  assert!(matches!(
    take_transport(&rx),
    Transport::Start(None, Some(_), Some(8))
  ));
  assert!(rx.try_recv().is_err());
}

#[test]
fn library_artist_top_tracks_accent_follows_the_queue_not_the_cursor() {
  let (mut app, rx, _dir) = fixture();
  library_artist(&mut app, false);
  set_order(&mut app, &[0, 2, 4]);
  let b = paint(&mut app, 130, 38);
  let hint: Color = app.user_config.theme.hint.into();
  let active: Color = app.user_config.theme.active.into();
  assert_eq!(b[at(&b, "Hit04")].fg, hint);
  assert_eq!(b[at(&b, "Hit02")].fg, active);
  let selected = &b[at(&b, "Hit00")];
  assert_eq!(selected.fg, hint);
  assert!(selected
    .modifier
    .contains(ratatui::style::Modifier::REVERSED));
  set_order(&mut app, &[]);
  let b = paint(&mut app, 130, 38);
  assert_ne!(b[at(&b, "Hit04")].fg, hint);
  assert!(rx.try_recv().is_err());
}

fn editable_destination(app: &mut App) {
  use crate::core::test_helpers::{playlist_info, user_info};
  *app.user_mut() = Some(user_info("owner"));
  *app.playlists_mut() = Some(Default::default());
  *app.all_playlists_mut() = vec![playlist_info(
    "37i9dQZF1DXcBWIGoYBM5M",
    "Owned",
    "owner",
    false,
  )];
}

#[cfg(feature = "streaming")]
#[tokio::test]
async fn playlist_rejects_native_episode_despite_stale_song() {
  use crate::core::test_helpers::like_playback::{stale_song, toggles, EPISODE_URI};
  let (mut app, rx) = stale_song(true).await;
  editable_destination(&mut app);
  paint(&mut app, 130, 38);
  type_keys(&mut app, "w");
  assert!(
    app.pending_playlist_track_add.is_none(),
    "staged the stale song"
  );
  assert!(app.player_visible());
  assert_eq!(
    app.status_message(),
    Some(app.strings().status.app.playlist_tracks_only)
  );
  assert!(rx.try_recv().is_err());
  type_keys(&mut app, "F");
  assert_eq!(toggles(&rx), [EPISODE_URI]);
  type_keys(&mut app, "2");
  app.set_current_route_state(Some(ActiveBlock::PlayBar), Some(ActiveBlock::PlayBar));
  type_keys(&mut app, "w");
  assert_eq!(app.get_current_route().active_block, ActiveBlock::PlayBar);
  assert!(app.pending_playlist_track_add.is_none());
  assert!(rx.try_recv().is_err());
}

#[test]
fn playlist_confirms_the_original_track_after_a_skip() {
  let (mut app, rx, _dir) = fixture();
  editable_destination(&mut app);
  paint(&mut app, 130, 38);
  type_keys(&mut app, "w");
  assert_eq!(app.get_current_route().id, RouteId::Dialog);
  app.accept_playback_poll(playing_with_art("0000000000000000000003", ""));
  dispatch_key(Key::Enter, &mut app);
  assert_eq!(
    take_transport(&rx),
    Transport::PlaylistAdd(
      "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M".into(),
      format!("spotify:track:{SONG}")
    )
  );
  assert!(app.pending_playlist_track_add.is_none());
  app.claim_decoded_sink(crate::core::source::Source::Subsonic);
  type_keys(&mut app, "w");
  assert!(app.pending_playlist_track_add.is_none());
  assert!(rx.try_recv().is_err());
}

#[cfg(feature = "streaming")]
#[test]
fn playlist_only_accepts_a_typed_queue_track() {
  let (mut app, rx, _dir) = fixture();
  editable_destination(&mut app);
  let mut track = app.native_queue[0].clone();
  for uri in [
    None,
    Some("spotify:episode:0123456789012345678901"),
    Some("0000000000000000000007"),
    Some("spotify:track:0000000000000000000007"),
  ] {
    track.uri = uri.map(str::to_owned);
    app.queue_now = Some(crate::infra::queue::QueueNowPlaying::Spotify {
      track: track.clone(),
    });
    paint(&mut app, 130, 38);
    type_keys(&mut app, "w");
    if let Some(id @ "spotify:track:0000000000000000000007") = uri {
      dispatch_key(Key::Enter, &mut app);
      assert_eq!(
        take_transport(&rx),
        Transport::PlaylistAdd("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M".into(), id.into())
      );
    }
    assert!(app.pending_playlist_track_add.is_none(), "{uri:?}");
    assert!(rx.try_recv().is_err());
  }
}

#[test]
fn responsive_player_frames_are_transparent_and_restore_after_collapse() {
  let (mut app, _rx, _dir) = fixture();
  for (w, h) in [
    (130, 38),
    (80, 24),
    (40, 16),
    (30, 16),
    (30, 9),
    (12, 4),
    (1, 1),
    (140, 40),
  ] {
    let b = paint(&mut app, w, h);
    let screen = text(&b);
    if let Some(dir) = std::env::var_os("PLAYER_CAPTURE_DIR") {
      std::fs::write(
        std::path::PathBuf::from(dir).join(format!("{w}x{h}.txt")),
        &screen,
      )
      .unwrap();
    }
    assert!(b.content.iter().all(|c| c.bg == Color::Reset));
    let areas = player_areas(&app);
    if w == 130 {
      assert_eq!(b[at(&b, "The Calvary Cross")].fg, Color::Rgb(166, 209, 137));
      assert!(
        screen.contains("shuffle off ^s") && screen.contains("repeat off ^r"),
        "{screen}"
      );
    }
    if w >= 40 {
      for label in [
        "The Calvary Cross",
        "Richard & Linda",
        "-5s",
        "+5s",
        "3:53",
        "up next",
        "We Sing",
      ] {
        assert!(screen.contains(label), "{label}: {screen}");
      }
      assert_eq!(screen.matches("now playing").count(), 1);
      assert_eq!(
        !areas.spectrum.is_empty(),
        w >= 80 && Panel::Spectrum.supported()
      );
      if !areas.spectrum.is_empty() {
        assert_eq!(
          ui::audio_analysis::visualizer_inner_width(&app),
          Some(w - 2)
        );
        assert!(screen.contains(app.strings().screens.no_capture));
      }
    } else {
      assert!(areas.spectrum.is_empty());
    }
    if w == 30 {
      assert!(screen.contains("-5s") && screen.contains("+5s"), "{screen}");
    }
  }
  app.runtime_state.playbar_height_rows = 1;
  let b = paint(&mut app, 80, 24);
  assert_eq!(player_areas(&app).bar.height, 1);
  let old = at(&b, "-5s");
  app.runtime_state.playbar_height_rows = 0;
  let hidden = paint(&mut app, 80, 24);
  assert!(!text(&hidden).contains("-5s"));
  click(&mut app, old);
  assert_eq!(app.song_progress_ms, 94_000);
}

#[test]
fn non_home_start_and_explicit_palettes_survive_player_visits() {
  use crate::core::theme::ThemePreset;
  for preset in [ThemePreset::Terminal, ThemePreset::Custom] {
    let (tx, _rx) = mpsc::channel();
    let mut config = UserConfig::new();
    config.behavior.startup_route = "stats".into();
    config.current_preset = preset;
    config.theme = preset.to_theme();
    let palette = config.theme;
    let mut app = App::new(tx, config, Some(std::time::SystemTime::now()));
    paint(&mut app, 100, 32);
    assert_eq!(app.get_current_route().id, RouteId::Stats);
    type_keys(&mut app, "1");
    assert!(app.player_visible());
    assert_eq!(app.user_config.theme, palette);
    type_keys(&mut app, "2");
    assert_eq!(app.get_current_route().id, RouteId::Stats);
  }
}

#[test]
fn settings_capture_and_unsaved_prompt_get_the_key_before_pages_and_quit() {
  use crate::core::app::{SettingValue, SettingsCategory};
  let (mut app, rx, _dir) = fixture();
  paint(&mut app, 100, 32);
  type_keys(&mut app, "4");
  app.view.settings_category = SettingsCategory::Keybindings;
  app.load_settings_for_category();
  dispatch_key(Key::Enter, &mut app);
  assert!(app.view.settings_edit_mode);
  type_keys(&mut app, "3");
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Settings);
  assert!(
    matches!(&app.settings_items[app.view.settings_selected_index].value, SettingValue::Key(k) if k == "3")
  );
  type_keys(&mut app, "2");
  assert!(app.view.settings_unsaved_prompt_visible);
  type_keys(&mut app, "1");
  assert!(app.view.settings_unsaved_prompt_visible);
  dispatch_key(Key::Esc, &mut app);
  assert!(!app.view.settings_unsaved_prompt_visible);
  type_keys(&mut app, "qN");
  assert_eq!(app.get_current_route().id, RouteId::ExitPrompt);
  dispatch_key(Key::Esc, &mut app);
  assert!(app.player_visible());
  assert!(rx.try_recv().is_err());
}

#[test]
fn half_pages_focus_and_prefix_cancellation_never_mutate_the_queue() {
  let (mut app, rx, _dir) = fixture();
  paint(&mut app, 40, 16);
  dispatch_key(Key::Ctrl('d'), &mut app);
  assert_eq!(app.view.player.cursor, Some(3));
  dispatch_key(Key::Ctrl('u'), &mut app);
  assert_eq!(app.view.player.cursor, Some(0));
  type_keys(&mut app, "Gg");
  app.view.player.prefix = Instant::now().checked_sub(Duration::from_secs(2));
  type_keys(&mut app, "gkg");
  assert_eq!(app.view.player.cursor, Some(5));
  type_keys(&mut app, "gy");
  assert!(player_areas(&app).queue.is_empty());
  dispatch_key(Key::Tab, &mut app);
  assert_eq!(app.view.player.focused(), Panel::Queue);
  dispatch_key(Key::BackTab, &mut app);
  assert_eq!(app.view.player.focused(), Panel::Lyrics);
  type_keys(&mut app, "/sing");
  assert_eq!(app.view.player.focused(), Panel::Queue);
  assert_eq!(app.view.player.filter, "sing");
  assert!(rx.try_recv().is_err());
}

#[test]
fn player_gauge_step_force_previous_and_management_reach_the_real_dispatcher() {
  for (key, target) in [
    (">", Transport::ConnectSeek(99_000)),
    ("p", Transport::ConnectSeek(0)),
    ("P", Transport::ForcePrevious),
    ("Q", Transport::Queue),
  ] {
    let (mut app, rx, _dir) = fixture();
    paint(&mut app, 130, 38);
    type_keys(&mut app, key);
    assert_eq!(take_transport(&rx), target, "{key}");
    if key == "Q" {
      assert_eq!(app.get_current_route().active_block, ActiveBlock::Queue);
    }
  }
  let (mut app, rx, _dir) = fixture();
  let b = paint(&mut app, 130, 38);
  let start = at(&b, &app.user_config.behavior.gauge_filled_icon);
  click(&mut app, at(&b, "1:34"));
  assert!(rx.try_recv().is_err());
  click(&mut app, start);
  assert_eq!(take_transport(&rx), Transport::ConnectSeek(0));
}

#[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
#[test]
fn quiet_frames_do_not_flash_the_player_waiting_message() {
  let (mut app, _, _dir) = fixture();
  let waiting = |app: &mut App| text(&paint(app, 130, 38)).contains("Waiting for local audio");
  app.audio_capture_active = true;
  app.spectrum_data = Some(Default::default());
  assert!(waiting(&mut app));
  for (written, level) in [(512, 0.6), (1024, 0.0), (1024, 0.0), (1536, 0.0001)] {
    app.spectrum_data = Some(crate::infra::audio::SpectrumData {
      bands: vec![level; 64],
      written,
      ..Default::default()
    });
    assert!(!waiting(&mut app), "{written} frames, level {level}");
  }
  app.audio_capture_active = false;
  assert!(waiting(&mut app));
  app.spectrum_data = None;
  let screen = text(&paint(&mut app, 130, 38));
  assert!(screen.contains(app.strings().screens.no_capture));
}

#[test]
fn page_keys_and_header_restore_bookmarks_without_stealing_text() {
  let (mut app, rx, _dir) = fixture();
  let b = paint(&mut app, 130, 38);
  click(&mut app, at(&b, "2 Library"));
  let library = text(&paint(&mut app, 130, 38));
  assert!(
    library.contains("Browse collections") && !library.contains("Welcome"),
    "{library}"
  );
  type_keys(&mut app, "222j");
  assert_eq!(app.navigation_depth(), 1);
  let cursor = app.library_cursor();
  assert!(cursor > 0);
  type_keys(&mut app, "3");
  let query = "1234qay /ggvVuUF?";
  type_keys(&mut app, query);
  assert_eq!(app.view.input.iter().collect::<String>(), query);
  let b = paint(&mut app, 130, 38);
  assert!(text(&b).contains("Spotify Search (3)"));
  click(&mut app, at(&b, "4 Settings"));
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Settings);
  type_keys(&mut app, "/1234qay");
  assert_eq!(app.view.settings_filter, "1234qay");
  dispatch_key(Key::Esc, &mut app);
  type_keys(&mut app, "2");
  assert_eq!(app.library_cursor(), cursor);
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Library);
  type_keys(&mut app, "3");
  assert_eq!(app.view.input.iter().collect::<String>(), query);
  dispatch_key(Key::Esc, &mut app);
  type_keys(&mut app, "1/1234qay");
  assert_eq!(app.view.player.filter, "1234qay");
  dispatch_key(Key::Esc, &mut app);
  assert!(rx.try_recv().is_err());
  type_keys(&mut app, "q");
  assert_eq!(app.get_current_route().id, RouteId::ExitPrompt);
  dispatch_key(Key::Esc, &mut app);
  assert!(app.player_visible());
}

#[test]
fn persisted_lyrics_focus_survives_a_fullscreen_queue_filter() {
  let (mut app, rx, _dir) = fixture();
  app.runtime_state.player_panels = [true, false, false, true];
  paint(&mut app, 40, 16);
  assert_eq!(app.view.player.focused(), Panel::Lyrics);
  type_keys(&mut app, "U/sing");
  dispatch_key(Key::Enter, &mut app);
  dispatch_key(Key::Esc, &mut app);
  assert_eq!(app.view.player.focused(), Panel::Lyrics);
  assert!(app.view.player.filter.is_empty());
  assert!(!app.inline_panel(Panel::Queue));
  assert_eq!(ui::audio_analysis::visualizer_inner_width(&app), None);
  assert!(!animation_active(&app));
  assert!(rx.try_recv().is_err());
}

#[test]
fn a_detached_pitch_pane_does_not_suppress_the_player_spectrum() {
  use crate::core::pane::Pane;
  use crate::tui::layout::visible_pane_area;
  use ui::audio_analysis::visualizer_inner_width;

  let (mut app, _rx, _dir) = fixture();
  paint(&mut app, 140, 40);
  type_keys(&mut app, "2v");
  app.sync_audio_analysis(Some(SONG));
  paint(&mut app, 140, 40);
  assert!(app.pitch_view_shows());
  dispatch_key(Key::Alt('d'), &mut app);
  paint(&mut app, 140, 40);
  assert!(visible_pane_area(&app, Pane::Visualizer).is_some());
  assert!(app.pitch_view_shows());

  type_keys(&mut app, "1");
  for key in ["", "V", "V"] {
    type_keys(&mut app, key);
    let frame = paint(&mut app, 140, 40);
    assert!(app.player_visible() && app.pane_open(Pane::Visualizer));
    assert!(visible_pane_area(&app, Pane::Visualizer).is_none());
    assert!(!app.pitch_view_shows(), "hidden pitch pane after {key:?}");
    if Panel::Spectrum.supported() {
      assert_eq!(visualizer_inner_width(&app), Some(138));
      assert!(text(&frame).contains(app.strings().screens.no_capture));
    } else {
      assert_eq!(visualizer_inner_width(&app), None);
      assert!(player_areas(&app).spectrum.is_empty());
    }
  }
  type_keys(&mut app, "2");
  paint(&mut app, 140, 40);
  assert!(visible_pane_area(&app, Pane::Visualizer).is_some());
  assert!(app.runtime_state.pitch_view_chosen && app.pitch_view_shows());
}

#[test]
fn strip_and_queue_hints_are_live_and_library_keeps_the_analysis_screen() {
  let (mut app, _rx, _dir) = fixture();
  let b = paint(&mut app, 130, 38);
  click(&mut app, at(&b, "k browse"));
  assert_eq!(app.view.player.cursor, Some(0));
  click(&mut app, at(&b, "enter follow"));
  assert_eq!(app.view.player.cursor, None);
  click(&mut app, at(&b, "U full"));
  assert_eq!(app.view.player.full, Some(Panel::Queue));
  dispatch_key(Key::Esc, &mut app);
  let b = paint(&mut app, 130, 38);
  click(&mut app, at(&b, "? Help"));
  assert_eq!(app.get_current_route().active_block, ActiveBlock::HelpMenu);
  dispatch_key(Key::Esc, &mut app);
  type_keys(&mut app, "2v");
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Analysis);
  dispatch_key(Key::Esc, &mut app);
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Library);
}

#[test]
fn catalog_box_and_search_selection_use_one_page_and_escape_one_layer() {
  use crate::core::app::{SearchResult, SearchResultBlock};
  let (mut app, rx, _dir) = fixture();
  paint(&mut app, 130, 38);
  type_keys(&mut app, "2");
  let b = paint(&mut app, 130, 38);
  click(&mut app, at(&b, "Spotify Search (3)"));
  assert_eq!(app.view.player.page, Page::Search);
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
  app.set_search_results(SearchResult {
    tracks: Some(crate::core::pagination::Paged {
      items: vec![app.native_queue[0].clone(); 30],
      total: 30,
      ..Default::default()
    }),
    ..Default::default()
  });
  app.set_current_route_state(Some(ActiveBlock::SearchResultBlock), None);
  app.view.search_selected_block = SearchResultBlock::SongSearch;
  type_keys(&mut app, "G");
  assert_eq!(app.view.search_selected_tracks_index, Some(29));
  dispatch_key(Key::Ctrl('u'), &mut app);
  assert_eq!(app.view.search_selected_tracks_index, Some(10));
  type_keys(&mut app, "gg");
  assert_eq!(app.view.search_selected_tracks_index, Some(0));
  dispatch_key(Key::Esc, &mut app);
  assert_eq!(app.view.search_selected_block, SearchResultBlock::Empty);
  assert_eq!(app.view.player.page, Page::Search);
  assert!(rx.try_recv().is_err());
}

#[test]
fn panel_labels_and_keys_round_trip_hidden_state_focus_and_scroll() {
  let (mut app, _rx, _dir) = fixture();
  for panel in Panel::ALL {
    let b = paint(&mut app, 130, 38);
    let (toggle, full) = ui::player_page::panel_keys(&app, panel);
    if !panel.supported() {
      assert!(!app.inline_panel(panel));
      continue;
    }
    let original = app.inline_panel(panel);
    let label = format!("{toggle}/{full}");
    let (x, y) = at(&b, &label);
    click(&mut app, (x, y));
    assert_ne!(app.inline_panel(panel), original);
    let saved = app.runtime_state.player_panels;
    assert_eq!(
      crate::core::state::load(app.state_path.as_ref().unwrap())
        .unwrap()
        .player_panels,
      Some(saved)
    );
    app.view.player.browse(2, Instant::now());
    let focus = app.view.player.focus;
    paint(&mut app, 130, 38);
    click(&mut app, (x + 2, y));
    assert_eq!(app.view.player.full, Some(panel));
    paint(&mut app, 40, 16);
    type_keys(&mut app, "j");
    dispatch_key(full, &mut app);
    assert_eq!(app.view.player.full, None);
    assert_eq!(app.view.player.focus, focus);
    assert_eq!(app.view.player.cursor, Some(2));
    dispatch_key(full, &mut app);
    dispatch_key(Key::Esc, &mut app);
    assert_eq!(app.runtime_state.player_panels, saved);
    assert_eq!(app.view.player.full, None);
    dispatch_key(toggle, &mut app);
    assert_eq!(app.inline_panel(panel), original);
  }
}

fn set_order(app: &mut App, songs: &[u8]) {
  let current = app.queue.as_ref().unwrap().currently_playing.clone();
  let Some(PlayableInfo::Track(template)) = current.as_ref() else {
    unreachable!()
  };
  let queue = songs
    .iter()
    .map(|id| {
      let mut song = template.clone();
      song.name = format!("Song{id}");
      song.uri = Some(format!("spotify:track:{id:022}"));
      PlayableInfo::Track(song)
    })
    .collect();
  app.queue = Some(QueueState {
    currently_playing: current,
    queue,
  });
  app.note_queue_origin(app.transport_origin());
}

#[cfg(feature = "streaming")]
#[test]
fn up_next_transfers_without_draining_the_local_queue() {
  use crate::core::app::PlaybackOwner;
  let (mut app, rx, _dir) = fixture();
  let _native = app.record_native_seeks();
  app.native_device_id = Some("native".into());
  app.last_track_id = Some(SONG.into());
  app.is_streaming_active = true;
  let mut native = playing_with_art(SONG, "");
  native.device.id = Some("native".into());
  app.accept_playback_poll(native.clone());
  assert_eq!(app.playback_owner(), PlaybackOwner::NativeSpotify);
  app.native_queue.truncate(1);
  app.native_queue[0].name = "Song7".into();
  app.native_queue[0].uri = Some("spotify:track:0000000000000000000007".into());
  let old = app.transport_origin();
  set_order(&mut app, &[5, 5]);
  assert!(text(&paint(&mut app, 130, 38)).contains("Song7"));
  let mut phone = playing_with_art(SONG, "");
  phone.device.name = "Phone".into();
  app.accept_playback_poll(phone);
  assert_eq!(app.playback_owner(), PlaybackOwner::Spotify);
  app.note_queue_origin(old);
  let unknown = text(&paint(&mut app, 130, 38));
  set_order(&mut app, &[3, 4]);
  let b = paint(&mut app, 130, 38);
  let order = |app: &App| {
    app
      .view
      .player
      .future
      .iter()
      .map(|t| t.title.clone())
      .collect::<Vec<_>>()
  };
  type_keys(&mut app, "n");
  assert_eq!(take_transport(&rx), Transport::Next);
  assert!(rx.try_recv().is_err());
  assert_eq!(app.native_queue.len(), 1);
  assert_eq!(app.native_queue[0].name, "Song7");
  assert_eq!(order(&app), ["Song3", "Song4"]);
  assert!(!unknown.contains("Song5") && !unknown.contains("Song7"));
  assert!(!text(&b).contains("Song7"));
  assert!(at(&b, "Song3").1 < at(&b, "Song4").1);
  app.is_streaming_active = true;
  app.accept_playback_poll(native);
  paint(&mut app, 130, 38);
  assert_eq!(order(&app), ["Song7"]);
  set_order(&mut app, &[5, 5]);
  paint(&mut app, 130, 38);
  assert_eq!(order(&app), ["Song7", "Song5", "Song5"]);
}

#[test]
fn fullscreen_return_restores_the_queue_occurrence_after_refresh() {
  for fullscreen in ["U", "V"] {
    if fullscreen == "V" && !Panel::Spectrum.supported() {
      continue;
    }
    for back in [Key::Esc, Key::Char(fullscreen.chars().next().unwrap())] {
      let (mut app, rx, _dir) = fixture();
      app.native_queue.clear();
      set_order(&mut app, &[3, 4, 5, 4]);
      let b = paint(&mut app, 130, 38);
      click(&mut app, at(&b, "Song4"));
      assert_eq!(app.view.player.cursor, Some(2));
      for (songs, expected) in [
        (&[4, 5, 4][..], Some(1)),
        (&[5, 4, 4], Some(3)),
        (&[5, 4], None),
        (&[], None),
      ] {
        if expected == Some(3) || songs.is_empty() {
          type_keys(&mut app, "G");
        }
        type_keys(&mut app, fullscreen);
        assert!(app.view.player.full.is_some());
        paint(&mut app, 80, 24);
        set_order(&mut app, songs);
        paint(&mut app, 40, 16);
        assert_eq!(app.view.player.cursor, expected);
        dispatch_key(back, &mut app);
        paint(&mut app, 130, 38);
        assert_eq!(app.view.player.full, None);
        assert_eq!(app.view.player.cursor, expected, "{fullscreen} / {back}");
        if let Some(index) = expected {
          assert_eq!(app.view.player.rows().nth(index).unwrap().title, "Song4");
        }
      }
      assert!(rx.try_recv().is_err());
    }
  }
}

#[test]
fn independent_queue_consumer_validates_owner_and_preserves_occurrences() {
  let (mut app, rx, _dir) = fixture();
  paint(&mut app, 130, 38);
  let origin = app.transport_origin();
  assert!(rx.try_recv().is_err());
  assert!(!app.view.now_playing_panel);
  app.follow_up_next(Some(SONG));
  assert_eq!(take_transport(&rx), Transport::Queue);
  let remote = &mut app.queue.as_mut().unwrap().queue;
  remote.extend(vec![remote.last().unwrap().clone(); 2]);
  app.note_queue_origin(app.transport_origin());
  let b = paint(&mut app, 130, 38);
  assert_eq!(text(&b).matches("The Great Valerio").count(), 3);
  app.follow_up_next(Some(SONG));
  let pos = at(&b, "We Sing");
  click(&mut app, pos);
  assert_eq!(app.view.player.cursor, Some(2));
  mouse(&mut app, pos, MouseEventKind::ScrollDown);
  assert_eq!(app.view.player.cursor, Some(3));
  type_keys(&mut app, "G");
  assert_eq!(app.view.player.cursor, Some(8));
  type_keys(&mut app, "2");
  paint(&mut app, 130, 38);
  type_keys(&mut app, "1");
  paint(&mut app, 130, 38);
  assert_eq!(app.view.player.cursor, Some(8));
  app.native_queue.remove(0);
  app.queue.as_mut().unwrap().queue.remove(0);
  app.note_queue_origin(app.transport_origin());
  paint(&mut app, 130, 38);
  assert_eq!(app.view.player.cursor, Some(7));
  type_keys(&mut app, "gg");
  assert_eq!(app.view.player.cursor, Some(0));
  type_keys(&mut app, "/valerio");
  assert_eq!(ui::player_page::filtered(&app).len(), 3);
  assert_eq!(app.native_queue.len(), 5);
  dispatch_key(Key::Enter, &mut app);
  dispatch_key(Key::Enter, &mut app);
  assert_eq!(app.view.player.cursor, None);
  assert!(rx.try_recv().is_err());
  let mut moved = playing_with_art(SONG, "");
  moved.device.id = Some("elsewhere".into());
  app.accept_playback_poll(moved);
  app.follow_up_next(Some(SONG));
  assert_eq!(take_transport(&rx), Transport::Queue);
  paint(&mut app, 130, 38);
  app.follow_up_next(Some(SONG));
  assert!(rx.try_recv().is_err());
  app.note_queue_origin(origin);
  paint(&mut app, 130, 38);
  assert!(app.view.player.future.is_empty());
  assert_eq!(app.native_queue.len(), 5);
  assert!(app.view.player.history.is_empty());
  app.accept_playback_poll(playing_with_art("0000000000000000000003", ""));
  for _ in 0..3 {
    paint(&mut app, 130, 38);
  }
  assert_eq!(app.view.player.history.len(), 1);
}

#[test]
fn selection_and_lyrics_return_at_ten_seconds_not_during_interactions() {
  let (mut app, _rx, _dir) = fixture();
  paint(&mut app, 80, 24);
  let start = Instant::now();
  let at = |ms| start + Duration::from_millis(ms);
  app.view.player.browse(2, start);
  app.view.lyrics_view.manual_index = Some(1);
  app.view.lyrics_view.last_manual_input = Some(start);
  app.player_idle(at(9900), false);
  assert_eq!(app.view.player.cursor, Some(2));
  assert_eq!(app.view.lyrics_view.manual_index, Some(1));
  app.player_idle(at(10000), false);
  assert_eq!(app.view.player.cursor, None);
  assert_eq!(app.view.lyrics_view.manual_index, None);
  app.view.player.browse(3, at(11000));
  app.view.player.editing = true;
  app.player_idle(at(22000), false);
  app.view.player.editing = false;
  app.view.player.dragging = true;
  app.player_idle(at(33000), false);
  app.view.player.dragging = false;
  app.player_idle(at(44000), true);
  app.player_idle(at(53900), false);
  assert_eq!(app.view.player.cursor, Some(3));
  app.player_idle(at(54000), false);
  assert_eq!(app.view.player.cursor, None);
}

#[test]
fn lyrics_do_not_follow_a_title_to_another_recording() {
  use crate::core::test_helpers::{assert_lyric_seek, lyric_request};
  use crate::infra::network::utils::publish_lyrics;
  const B: &str = "0000000000000000000003";
  for panel in ["y", "Y"] {
    for same_metadata in [false, true] {
      let (mut app, rx, _dir) = fixture();
      app.user_config.behavior.enable_lyrics = true;
      app.accept_playback_poll(playing_with_art(SONG, ""));
      let first = lyric_request(&mut app, &rx, SONG);
      let lines = || {
        Some((
          vec![(0, "A start".into()), (100_000, "A last".into())],
          true,
        ))
      };
      publish_lyrics(&mut app, &first, lines());
      paint(&mut app, 130, 38);
      type_keys(&mut app, panel);
      type_keys(&mut app, "G");
      assert!(text(&paint(&mut app, 130, 38)).contains("A last"));
      assert_eq!(app.view.lyrics_view.manual_index, Some(1));
      let mut b = playing_with_art(B, "");
      if !same_metadata {
        let Some(PlayableItem::Track(t)) = &mut b.item else {
          unreachable!()
        };
        t.album.name = "New album".into();
        t.duration = chrono::Duration::seconds(230);
      }
      app.accept_playback_poll(b);
      dispatch_key(Key::Enter, &mut app);
      assert!(rx.try_recv().is_err());
      let screen = text(&paint(&mut app, 130, 38));
      type_keys(&mut app, "G");
      dispatch_key(Key::Enter, &mut app);
      assert!(rx.try_recv().is_err(), "stale lyric activation on {panel}");
      assert!(!screen.contains("A last"));
      assert_eq!(app.view.lyrics_view.manual_index, None);
      let second = lyric_request(&mut app, &rx, B);
      assert_eq!(app.lyrics_status(), LyricsStatus::Loading);
      assert!(app.lyrics().is_none());
      publish_lyrics(&mut app, &first, lines());
      assert!(text(&paint(&mut app, 130, 38)).contains(app.strings().screens.lyrics_loading));
      type_keys(&mut app, "G");
      dispatch_key(Key::Enter, &mut app);
      assert!(rx.try_recv().is_err());
      assert_eq!(app.view.lyrics_view.manual_index, None);
      publish_lyrics(
        &mut app,
        &second,
        Some((vec![(0, "B start".into()), (42_000, "B last".into())], true)),
      );
      publish_lyrics(&mut app, &first, None);
      assert!(text(&paint(&mut app, 130, 38)).contains("B last"));
      type_keys(&mut app, "G");
      dispatch_key(Key::Enter, &mut app);
      assert_lyric_seek(&app, &rx, &format!("spotify:track:{B}"), 42_000);
    }
  }
}

#[cfg(feature = "subsonic")]
#[test]
fn timed_lyrics_still_seek_the_decoded_owner() {
  let (mut app, rx) = App::subsonic_without_duration();
  app.runtime_state.player_panels[Panel::Lyrics as usize] = true;
  app.user_config.behavior.enable_lyrics = true;
  let request = app.seed_lyrics_identity();
  assert_eq!(request.uri.as_deref(), Some("subsonic:track:1"));
  crate::infra::network::utils::publish_lyrics(
    &mut app,
    &request,
    Some((
      vec![(0, "start".into()), (15_000, "decoded line".into())],
      true,
    )),
  );
  paint(&mut app, 130, 38);
  type_keys(&mut app, "YG");
  assert!(text(&paint(&mut app, 130, 38)).contains("decoded line"));
  dispatch_key(Key::Enter, &mut app);
  assert_eq!(take_transport(&rx), Transport::Seek(15_000));
  assert!(rx.try_recv().is_err());
}

#[test]
fn lyrics_wait_for_identity_and_only_synced_lines_can_seek() {
  let (mut app, rx, _dir) = fixture();
  app.user_config.behavior.enable_lyrics = false;
  paint(&mut app, 130, 38);
  type_keys(&mut app, "y");
  assert!(text(&paint(&mut app, 130, 38)).contains("Lyrics disabled"));
  app.user_config.behavior.enable_lyrics = true;
  assert!(text(&paint(&mut app, 130, 38)).contains("Waiting for lyrics"));
  app.desired_lyrics_identity = app.current_lyrics_identity();
  for (status, note) in [
    (LyricsStatus::Loading, app.strings().screens.lyrics_loading),
    (LyricsStatus::NotFound, app.strings().screens.lyrics_missing),
  ] {
    app.set_lyrics(status, None, false);
    let screen = text(&paint(&mut app, 130, 38));
    assert!(screen.contains(note), "{screen}");
  }
  let lines = vec![(0, "first line".into()), (100_000, "next line".into())];
  app.set_lyrics(LyricsStatus::Found, Some(lines.clone()), false);
  assert!(text(&paint(&mut app, 130, 38)).contains("timing estimated"));
  type_keys(&mut app, "j");
  dispatch_key(Key::Enter, &mut app);
  assert!(rx.try_recv().is_err());
  app.set_lyrics(LyricsStatus::Found, Some(lines), true);
  type_keys(&mut app, "l");
  dispatch_key(Key::Enter, &mut app);
  assert_eq!(take_transport(&rx), Transport::ConnectSeek(99_500));
  app.accept_playback_poll(playing_with_art("0000000000000000000003", ""));
  assert!(!text(&paint(&mut app, 130, 38)).contains("first line"));
}

fn check_pause_binding(binding: &str, effective: Key, hint: &str) {
  for pointer in [false, true] {
    let (mut app, rx, dir) = fixture();
    let config_file_path = dir.path().join("config.yml");
    std::fs::write(
      &config_file_path,
      format!("keybindings:\n  toggle_playback: '{binding}'\n"),
    )
    .unwrap();
    app.user_config.path_to_config =
      Some(crate::core::user_config::UserConfigPaths { config_file_path });
    app.user_config.load_config().unwrap();
    editable_destination(&mut app);
    app.runtime_state.player_panels[Panel::Lyrics as usize] = true;
    let b = paint(&mut app, 130, 38);
    let pos = at(&b, hint);
    if binding == "esc" {
      assert!(text(&b).contains("Play/pause: <Esc>"));
      assert!(!text(&b).contains("Ⅱ esc"));
    }
    let panels = app.runtime_state.player_panels;
    let focus = app.view.player.focus;
    let help = crate::tui::keymap::help_rows(&app);
    assert!(help
      .iter()
      .any(|row| row[0] == app.strings().help.toggle_playback && row[1] == effective.to_string()));
    if pointer {
      click(&mut app, pos);
    } else {
      assert!(!dispatch_key(effective, &mut app));
    }
    assert!(app.pending_playlist_track_add.is_none());
    assert!(app.player_visible());
    assert_eq!(app.runtime_state.player_panels, panels);
    assert_eq!(app.view.player.full, None);
    assert_eq!(app.view.player.focus, focus);
    assert_eq!(app.view.player.cursor, None);
    assert_eq!(take_transport(&rx), Transport::Pause);
    assert!(rx.try_recv().is_err());
    assert!(!help.iter().any(|r| match effective {
      Key::Char('w') => r[0] == app.strings().help.add_playing_to_playlist,
      Key::Tab => r[0] == "Panel focus" && r[1].starts_with("Tab"),
      Key::Ctrl('n') => r[0] != app.strings().help.toggle_playback && r[1].contains("<Ctrl+n>"),
      _ => false,
    }));
  }
}

#[test]
fn pause_binding_overrides_panel() {
  check_pause_binding("u", Key::Char('u'), "Ⅱ u");
}

#[test]
fn pause_binding_overrides_playlist() {
  check_pause_binding("w", Key::Char('w'), "Ⅱ w");
}

#[test]
fn pause_binding_overrides_focus() {
  check_pause_binding("tab", Key::Tab, "Ⅱ tab");
}

#[test]
fn pause_binding_overrides_navigation_alias() {
  check_pause_binding("ctrl-n", Key::Ctrl('n'), "Ⅱ ^n");
}

#[test]
fn pause_binding_cannot_take_escape() {
  check_pause_binding("esc", Key::Char(' '), "Ⅱ space");
}

#[test]
fn listening_party_precedes_the_cursor_alias() {
  let (mut app, rx, _dir) = fixture();
  paint(&mut app, 130, 38);
  type_keys(&mut app, "jj");
  dispatch_key(Key::Ctrl('p'), &mut app);
  assert_eq!(app.get_current_route().id, RouteId::Party);
  assert_eq!(app.view.player.cursor, Some(2));
  dispatch_key(Key::Esc, &mut app);
  type_keys(&mut app, "k");
  assert_eq!(app.view.player.cursor, Some(1));
  dispatch_key(Key::Up, &mut app);
  assert_eq!(app.view.player.cursor, Some(0));
  assert!(rx.try_recv().is_err());
}

#[test]
fn queue_editor_only_captures_keys_while_visible() {
  for shrink in [false, true] {
    let (mut app, rx, _dir) = fixture();
    if shrink {
      paint(&mut app, 130, 38);
      type_keys(&mut app, "/1234qF/gg");
      assert!(text(&paint(&mut app, 130, 38)).contains("/1234qF/gg"));
    }
    paint(&mut app, 12, 4);
    if !shrink {
      type_keys(&mut app, "/");
    }
    assert!(!app.view.player.editing);
    assert!(app.view.player.filter.is_empty());
    type_keys(&mut app, "q");
    assert_eq!(app.get_current_route().id, RouteId::ExitPrompt);
    dispatch_key(Key::Esc, &mut app);
    #[cfg(feature = "streaming")]
    {
      type_keys(&mut app, "F");
      assert_eq!(
        crate::core::test_helpers::like_playback::toggles(&rx),
        [format!("spotify:track:{SONG}")]
      );
    }
    type_keys(&mut app, "3");
    assert_eq!(app.view.player.page, Page::Search);
    dispatch_key(Key::Esc, &mut app);
    type_keys(&mut app, "1");
    paint(&mut app, 130, 38);
    type_keys(&mut app, "/qF3");
    assert!(text(&paint(&mut app, 130, 38)).contains("/qF3"));
    assert!(!dispatch_key(Key::Esc, &mut app));
    assert!(app.player_visible() && !app.view.player.editing);
    assert!(app.view.player.filter.is_empty());
    assert!(rx.try_recv().is_err());
  }
}

#[test]
fn modal_clicks_cannot_reach_the_header_or_playbar() {
  let (mut app, rx, _dir) = fixture();
  app.user_config.behavior.sync_token = Some(Default::default());
  app
    .user_config
    .behavior
    .playbar_control_labels
    .insert("play_pause".into(), "PAUSE_TEST".into());
  paint(&mut app, 150, 40);
  type_keys(&mut app, "2");
  app.push_navigation_stack(RouteId::Friends, ActiveBlock::Friends);
  let b = paint(&mut app, 150, 40);
  let header = at(&b, "1 Player");
  let pause = at(&b, "PAUSE_TEST");
  type_keys(&mut app, "a1234qF/gg");
  assert!(text(&paint(&mut app, 150, 40)).contains("1234qF/gg"));
  click(&mut app, header);
  assert_eq!(app.view.player.page, Page::Library);
  click(&mut app, pause);
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Friends);
  assert!(app.view.friend_add_dialog_visible);
  assert_eq!(
    app.view.friend_add_input.iter().collect::<String>(),
    "1234qF/gg"
  );
  assert!(rx.try_recv().is_err());
  dispatch_key(Key::Tab, &mut app);
  assert!(matches!(
    app.view.friend_add_mode,
    crate::core::app::FriendAddMode::Search
  ));
  dispatch_key(Key::Esc, &mut app);
  assert!(!app.view.friend_add_dialog_visible);
  app.push_navigation_stack(RouteId::CreatePlaylist, ActiveBlock::CreatePlaylistForm);
  let form = paint(&mut app, 150, 40);
  click(&mut app, at(&form, "PAUSE_TEST"));
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::CreatePlaylistForm
  );
  assert!(rx.try_recv().is_err());
  dispatch_key(Key::Esc, &mut app);
  paint(&mut app, 150, 40);
  click(&mut app, pause);
  assert_eq!(take_transport(&rx), Transport::Pause);
  type_keys(&mut app, "q");
  paint(&mut app, 150, 40);
  click(&mut app, header);
  click(&mut app, pause);
  assert_eq!(app.get_current_route().id, RouteId::ExitPrompt);
  assert!(rx.try_recv().is_err());
  dispatch_key(Key::Esc, &mut app);
  paint(&mut app, 150, 40);
  click(&mut app, header);
  assert!(app.player_visible());
}

#[test]
fn remapped_transport_wins_and_clicks_require_the_last_painted_size() {
  for pointer in [false, true] {
    let (mut app, rx, _dir) = fixture();
    app
      .user_config
      .load_keybindings(
        serde_yaml::from_str("toggle_playback: u\npage_library: '8'\nplayer_lyrics: f9").unwrap(),
      )
      .unwrap();
    let b = paint(&mut app, 130, 38);
    assert!(text(&b).contains("8 Library"));
    assert_ne!(app.user_config.keys.player_queue, Key::Char('u'));
    assert_eq!(app.user_config.keys.cover_art_view, Key::Alt('g'));
    assert!(text(&b).contains("f9/Y"), "{}", text(&b));
    let pos = at(&b, "Ⅱ u");
    app.view.size.width = 40;
    click(&mut app, pos);
    assert!(rx.try_recv().is_err());
    app.view.size.width = 130;
    if pointer {
      click(&mut app, pos);
    } else {
      type_keys(&mut app, "u");
    }
    assert_eq!(take_transport(&rx), Transport::Pause);
    assert!(rx.try_recv().is_err());
    type_keys(&mut app, "8");
    assert_eq!(app.view.player.page, Page::Library);
  }
}

#[cfg(feature = "cover-art")]
#[test]
fn cover_arrival_does_not_move_the_painted_player_buttons() {
  crate::tui::cover_art::init_test_renderer();
  let (mut app, rx, _dir) = fixture();
  app.user_config.behavior.draw_cover_art = true;
  app.user_config.behavior.draw_cover_art_forced = true;
  let b = paint(&mut app, 80, 24);
  let pos = at(&b, "Ⅱ");
  app
    .cover_art
    .store_decoded(SONG.into(), image::DynamicImage::new_rgb8(128, 128));
  click(&mut app, pos);
  assert_eq!(take_transport(&rx), Transport::Pause);
  let after = paint(&mut app, 80, 24);
  assert_ne!(at(&after, "Ⅱ"), pos);
}

#[cfg(feature = "streaming")]
#[tokio::test]
async fn episode_heart_tracks_the_displayed_id_not_the_cached_track() {
  use crate::core::test_helpers::like_playback::{stale_song, EPISODE_URI};
  let (mut app, rx) = stale_song(true).await;
  app
    .user_config
    .behavior
    .playbar_control_labels
    .remove("like");
  let before = text(&paint(&mut app, 40, 16));
  assert!(
    before.contains("♡ F") && before.contains("-15s") && before.contains("+30s"),
    "{before}"
  );
  let id = EPISODE_URI.strip_prefix("spotify:episode:").unwrap();
  app.liked_song_ids_set_mut().insert(id.to_string());
  assert!(text(&paint(&mut app, 40, 16)).contains("♥ F"));
  assert!(rx.try_recv().is_err());
}

#[cfg(feature = "streaming")]
#[tokio::test]
async fn same_title_stale_song_never_receives_episode_like() {
  use crate::core::test_helpers::like_playback::*;
  for pointer in [true, false] {
    let (mut app, rx) = stale_song(true).await;
    let b = paint(&mut app, 140, 40);
    assert!(text(&b).contains("Native episode") && text(&b).contains("2:00:00"));
    if pointer {
      click(&mut app, at(&b, "@ F"));
    } else {
      type_keys(&mut app, "F");
    }
    assert_eq!(toggles(&rx), [EPISODE_URI]);
    assert!(app.liked_song_ids_set().contains(SONG));
  }
}
