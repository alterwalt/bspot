//! One transition path for the strip, keyboard and Player panel labels.
use super::{common_key_events as nav, filter_input, lyrics_view, playbar, settings};
use crate::core::app::{
  ActiveBlock, App, ArtistBlock, MainPage as Page, Panel, RouteId, SearchResultBlock,
  TrackTableContext,
};
use crate::core::source::Source;
use crate::tui::event::Key;
use crate::tui::layout::player_areas;
use crate::tui::ui::player_page::{
  filtered, lyrics_current, page_active, pages, panel_keys, strip_visible, target, Hit,
};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use std::time::{Duration, Instant};

fn settings_busy(app: &App) -> bool {
  app.view.settings_edit_mode
    || app.view.settings_filter_editing
    || app.view.settings_unsaved_prompt_visible
}

fn defer_leave(app: &mut App, next: Option<Page>) -> bool {
  if app.get_current_route().active_block != ActiveBlock::Settings
    || !app.has_unsaved_settings_changes()
  {
    return false;
  }
  app.view.player.leave_settings = next;
  app.view.player.quit_after_settings = next.is_none();
  settings::request_exit_settings(app);
  true
}

fn quit(app: &mut App) {
  if !defer_leave(app, None) {
    app.push_navigation_stack(RouteId::ExitPrompt, ActiveBlock::ExitPrompt);
  }
}

pub(super) fn visit(app: &mut App, page: Page) {
  if page == Page::Search && (app.active_source != Source::Spotify || !app.spotify_connected) {
    app.set_status_message("Select Spotify and sign in to search its catalog", 4);
    return;
  }
  let same = page == app.view.player.page;
  if !same {
    if defer_leave(app, Some(page)) {
      return;
    }
    crate::tui::ui::player::end_scrub();
    app.switch_page(page);
  }
  if page == Page::Search && (same || app.get_current_route().active_block == ActiveBlock::Empty) {
    super::focus_global_search(app);
  } else if page == Page::Player && !app.player_visible() {
    while app.navigation_depth() > 1 {
      app.pop_navigation_stack();
    }
    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Library));
  }
}

fn panel_action(app: &mut App, panel: Panel, expand: bool) {
  if !panel.supported() {
    return;
  }
  crate::tui::ui::player::end_scrub();
  if expand {
    app.expand_panel((app.view.player.full != Some(panel)).then_some(panel));
  } else if app.view.player.full.is_none() {
    app.toggle_inline_panel(panel);
    if matches!(panel, Panel::Lyrics | Panel::Queue) {
      app.view.player.focus = if app.inline_panel(panel) {
        panel
      } else if panel == Panel::Lyrics {
        Panel::Queue
      } else {
        Panel::Lyrics
      };
    }
  }
}

fn browse(app: &mut App, delta: isize) {
  let rows = filtered(app);
  if rows.is_empty() {
    return;
  }
  let view = &app.view.player;
  let index = view.cursor.unwrap_or(view.history.len());
  let pos = rows.iter().position(|(i, _)| *i == index).unwrap_or(0);
  let next = pos.saturating_add_signed(delta).min(rows.len() - 1);
  let row = rows[next].0;
  app.view.player.browse(row, Instant::now());
}

/// The editor lives in the queue's title, not in a separate overlay.
fn filter_fits(app: &App) -> bool {
  use unicode_width::UnicodeWidthStr;
  let area = player_areas(app).queue;
  let prompt = format!(" up next {}", app.user_config.keys.search);
  // Both borders, a row of results and at least four input cells.
  area.height >= 3 && usize::from(area.width) >= prompt.width() + 6
}

pub(crate) fn reconcile_filter(app: &mut App) {
  if app.view.player.editing && app.player_visible() && !filter_fits(app) {
    filter_key(app, Key::Esc);
  }
}

fn filter_key(app: &mut App, key: Key) {
  use filter_input::FilterEdit::*;
  let view = &mut app.view.player;
  match filter_input::apply(key, &mut view.filter) {
    Cancel => {
      view.editing = false;
      view.filter.clear();
      view.follow();
    }
    Confirm => view.editing = false,
    Changed => browse(app, isize::MIN),
    Ignored => {}
  }
}

fn jump(app: &mut App, last: bool) {
  let k = &app.user_config.keys;
  let jump_key = if last { k.jump_to_end } else { k.jump_to_start };
  let delta = if last { isize::MAX } else { isize::MIN };
  if app.player_visible() {
    let a = player_areas(app);
    if app.view.player.focused() == Panel::Lyrics && !a.lyrics.is_empty() {
      if lyrics_current(app) {
        lyrics_view::handler(jump_key, app);
      }
    } else if !a.queue.is_empty() {
      browse(app, delta);
    }
    return;
  }
  match app.get_current_route().active_block {
    ActiveBlock::Settings => move_setting(app, delta),
    ActiveBlock::TrackTable | ActiveBlock::EpisodeTable => {
      super::handle_block_events(jump_key, app)
    }
    _ => super::handle_block_events(Key::Char(if last { 'L' } else { 'H' }), app),
  }
}

fn move_setting(app: &mut App, delta: isize) {
  let rows = crate::tui::ui::settings::filtered_setting_indices(app);
  if !rows.is_empty() {
    let i = rows
      .iter()
      .position(|&i| i == app.view.settings_selected_index)
      .unwrap_or(0);
    app.view.settings_selected_index = rows[i.saturating_add_signed(delta).min(rows.len() - 1)];
  }
}

fn move_search_selection(app: &mut App, delta: isize) {
  let pages = app.search_results();
  macro_rules! move_in {
    ($page:ident, $cursor:ident) => {
      if let Some(last) = pages
        .$page
        .as_ref()
        .and_then(|p| p.items.len().checked_sub(1))
      {
        let i = app.view.$cursor.unwrap_or(0).saturating_add_signed(delta);
        app.view.$cursor = Some(i.min(last));
      }
    };
  }
  match app.view.search_selected_block {
    SearchResultBlock::SongSearch => move_in!(tracks, search_selected_tracks_index),
    SearchResultBlock::AlbumSearch => move_in!(albums, search_selected_album_index),
    SearchResultBlock::ArtistSearch => move_in!(artists, search_selected_artists_index),
    SearchResultBlock::PlaylistSearch => move_in!(playlists, search_selected_playlists_index),
    SearchResultBlock::ShowSearch => move_in!(shows, search_selected_shows_index),
    SearchResultBlock::Empty => {}
  }
}

fn change_focus(app: &mut App, reverse: bool) {
  if app.player_visible() {
    if app.view.player.full.is_none() {
      let next = if app.view.player.focus == Panel::Queue {
        Panel::Lyrics
      } else {
        Panel::Queue
      };
      if app.inline_panel(next) {
        app.view.player.focus = next;
      }
    }
    return;
  }
  let route = app.get_current_route();
  if route.active_block == ActiveBlock::Settings {
    settings::handler(if reverse { Key::Left } else { Key::Right }, app);
    return;
  }
  let mut blocks = vec![ActiveBlock::Library, ActiveBlock::MyPlaylists];
  if route.id != RouteId::Home {
    blocks.extend(nav::content_active_block_for_route(&route.id));
  }
  let i = blocks
    .iter()
    .position(|b| *b == route.active_block)
    .unwrap_or(0);
  let step = if reverse { blocks.len() - 1 } else { 1 };
  let next = blocks[(i + step) % blocks.len()];
  app.set_current_route_state(Some(next), Some(next));
}

/// Called after editors and modal routing, but before the legacy back key.
pub(crate) fn handle(key: Key, app: &mut App) -> bool {
  let active = app.get_current_route().active_block;
  let prefix = app.view.player.prefix.take();
  if !page_active(app) {
    return false;
  }
  if active == ActiveBlock::Settings && settings_busy(app) {
    settings::handler(key, app);
    return true;
  }
  reconcile_filter(app);
  if app.player_visible() && app.view.player.editing {
    filter_key(app, key);
    return true;
  }
  let k = &app.user_config.keys;
  if key == k.back {
    quit(app);
    return true;
  }
  if key == k.open_settings || key == app.effective_open_settings_key() {
    visit(app, Page::Settings);
    return true;
  }
  if let Some((page, _)) = pages(app).into_iter().find(|(_, binding)| *binding == key) {
    visit(app, page);
    return true;
  }
  if crate::tui::layout::focused_detached_pane(app).is_some() && !app.player_visible() {
    return false;
  }
  if key == Key::Esc {
    if app.player_visible() {
      if app.view.player.full.is_some() {
        app.expand_panel(None);
      } else {
        app.view.player.filter.clear();
        app.view.player.follow();
      }
    } else if matches!(active, ActiveBlock::Settings | ActiveBlock::Friends)
      || (active == ActiveBlock::SearchResultBlock
        && app.view.search_selected_block != SearchResultBlock::Empty)
      || (active == ActiveBlock::ArtistBlock
        && app
          .artist
          .as_ref()
          .is_some_and(|a| a.artist_selected_block != ArtistBlock::Empty))
    {
      return false;
    } else if active == ActiveBlock::TrackTable && super::clear_active_track_filter(app) {
      return true;
    } else if app.navigation_depth() > 1 {
      app.pop_navigation_stack();
    } else {
      visit(app, Page::Player);
    }
    return true;
  }
  if app.player_visible() && crate::tui::keymap::player_command(k, key) {
    // Like targets the playing item here, not a selected Library row. The
    // other commands fall through to the existing global dispatch once.
    return key == k.like_track && playbar::handle_action_key(key, app);
  }
  if matches!(key, Key::Tab | Key::BackTab) {
    change_focus(app, key == Key::BackTab);
    return true;
  }
  if key == k.list_first {
    if prefix.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
      jump(app, false);
    } else {
      app.view.player.prefix = Some(Instant::now());
    }
    return true;
  }
  if key == k.list_last {
    jump(app, true);
    return true;
  }
  if !app.player_visible() {
    if key == k.search && active != ActiveBlock::Settings && app.active_source == Source::Spotify {
      if active == ActiveBlock::TrackTable
        && (app.is_playlist_track_table_context()
          || app.track_table.context == Some(TrackTableContext::SavedTracks))
      {
        super::handle_app(Key::Ctrl('f'), app);
      } else {
        app.set_status_message(
          format!("No list filter here. {} searches Spotify", k.page_search),
          3,
        );
      }
      return true;
    }
    if key == k.previous_page || key == k.next_page {
      let step = isize::try_from(app.view.size.height / 2)
        .unwrap_or(1)
        .max(1);
      let delta = if key == k.previous_page { -step } else { step };
      match active {
        ActiveBlock::Settings => move_setting(app, delta),
        ActiveBlock::SearchResultBlock => move_search_selection(app, delta),
        ActiveBlock::MyPlaylists => {
          let last = super::playlist::total_display_count(app).checked_sub(1);
          let i = app
            .view
            .selected_playlist_index
            .unwrap_or(0)
            .saturating_add_signed(delta);
          app.view.selected_playlist_index = last.map(|last| i.min(last));
        }
        ActiveBlock::Library => {
          let i = app.library_cursor().saturating_add_signed(delta);
          super::library::select_row(app, i.min(app.library_rows().len().saturating_sub(1)));
        }
        _ => return false,
      }
      return true;
    }
    return false;
  }
  for panel in Panel::ALL {
    let (toggle, full) = panel_keys(app, panel);
    if key == toggle || key == full {
      panel_action(app, panel, key == full);
      return true;
    }
  }
  let a = player_areas(app);
  if key == k.search {
    if !a.queue.is_empty() || (app.view.player.full.is_none() && app.inline_panel(Panel::Queue)) {
      let previous = app.view.player.focus;
      if app.view.player.full.is_none() {
        app.view.player.focus = Panel::Queue;
      }
      // On narrow screens moving focus can make the queue visible.
      if filter_fits(app) {
        app.view.player.editing = true;
      } else {
        app.view.player.focus = previous;
      }
    }
    return true;
  }
  if key == Key::Char('w') {
    return playbar::handle_action_key(key, app);
  }
  let lyrics = app.view.player.focused() == Panel::Lyrics && !a.lyrics.is_empty();
  let height = if lyrics {
    a.lyrics.height
  } else {
    a.queue.height
  };
  let half = (height.saturating_sub(2) / 2).max(1) as isize;
  let delta = if key == k.next_page {
    half
  } else if key == k.previous_page {
    -half
  } else if nav::up_event(key, k) {
    -1
  } else if nav::down_event(key, k) {
    1
  } else {
    0
  };
  if delta != 0 {
    if lyrics {
      if lyrics_current(app) {
        lyrics_view::scroll_by(app, delta as i64);
      }
    } else if !a.queue.is_empty() {
      browse(app, delta);
    }
  } else if key == k.jump_to_start || key == k.jump_to_end {
    jump(app, key == k.jump_to_end);
  } else if nav::left_event(key, k) || nav::right_event(key, k) {
    if lyrics {
      lyrics_view::handler(key, app);
    } else {
      change_focus(app, nav::left_event(key, k));
    }
  } else if key == k.submit || key == Key::Enter {
    if lyrics {
      if lyrics_current(app) {
        lyrics_view::handler(key, app);
      }
    } else {
      app.view.player.filter.clear();
      app.view.player.follow();
    }
  } else {
    return false;
  }
  true
}

pub(super) fn mouse(event: MouseEvent, app: &mut App) -> bool {
  use MouseEventKind::*;
  if !app.view.player.started {
    return false;
  }
  if !matches!(event.kind, Moved) {
    app.view.player.prefix = None;
  }
  let left = matches!(event.kind, Down(MouseButton::Left));
  if matches!(event.kind, Up(_) | Down(_)) {
    app.view.player.dragging = false;
  }
  if app.get_current_route().active_block == ActiveBlock::Settings && settings_busy(app) {
    return event.row == 0;
  }
  let hit = target(app, event.column, event.row);
  if event.row == 0 && strip_visible(app) {
    if left && !app.view.player.editing {
      match hit {
        Some(Hit::Page(page)) => visit(app, page),
        Some(Hit::Key(key)) if key == app.user_config.keys.back => quit(app),
        Some(Hit::Key(key))
          if key == app.user_config.keys.help || key == app.user_config.keys.manage_devices =>
        {
          super::handle_app(key, app)
        }
        _ => {}
      }
    }
    return true;
  }
  if !app.player_visible() {
    return false;
  }
  if app.view.player.editing {
    return true;
  }
  let wheel = match event.kind {
    ScrollDown => 1,
    ScrollUp => -1,
    _ => 0,
  };
  if matches!(event.kind, Drag(MouseButton::Left)) {
    app.view.player.dragging = true;
  }
  match hit {
    Some(Hit::Panel(panel, expand)) if left => panel_action(app, panel, expand),
    Some(Hit::QueueKey(key)) if left => {
      let k = &app.user_config.keys;
      if [k.search, k.submit, k.move_up, k.move_down].contains(&key) {
        if app.view.player.full.is_none() {
          app.view.player.focus = Panel::Queue;
        }
        handle(key, app);
      }
    }
    Some(Hit::Bar(area)) if area == player_areas(app).bar => {
      super::mouse::handle_playbar_mouse(event, area, None, app);
    }
    Some(Hit::Lyrics) => {
      if app.view.player.full.is_none() && (wheel != 0 || left) {
        app.view.player.focus = Panel::Lyrics;
      }
      if wheel != 0 && lyrics_current(app) {
        lyrics_view::scroll_by(app, wheel);
      }
    }
    Some(hit @ (Hit::Queue | Hit::Row(_))) if wheel != 0 || left => {
      if app.player_item() != app.view.player.current {
        return true;
      }
      if app.view.player.full.is_none() {
        app.view.player.focus = Panel::Queue;
      }
      if wheel != 0 {
        browse(app, wheel as isize);
      } else if let Hit::Row(index) = hit {
        app.view.player.browse(index, Instant::now());
      }
    }
    _ => {}
  }
  true
}
