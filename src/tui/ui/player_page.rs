//! The page strip and Player. Hit regions are a receipt for one painted frame,
//! not a second calculation of where a label or a queue entry might be.
use crate::core::app::{ActiveBlock, App, MainPage as Page, Panel, PlayerRow, RouteId};
use crate::core::user_config::key_to_config_string;
use crate::tui::event::Key;
use crate::tui::fuzzy::fuzzy_match;
use crate::tui::layout::player_areas;
use ratatui::layout::{Margin, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};
use ratatui::Frame;
use std::cell::RefCell;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy)]
pub(crate) enum Hit {
  Page(Page),
  Panel(Panel, bool),
  Key(Key),
  QueueKey(Key),
  Row(usize),
  Bar(Rect),
  Lyrics,
  Queue,
}

struct Painted {
  viewport: Rect,
  page: Page,
  route: RouteId,
  active: ActiveBlock,
  focus: Panel,
  full: Option<Panel>,
  panels: [bool; 4],
  regions: Vec<(Rect, Hit)>,
}

thread_local! {
  static PAINTED: RefCell<Option<Painted>> = const { RefCell::new(None) };
}

pub(crate) fn begin_frame(app: &App, viewport: Rect) {
  PAINTED.set(Some(Painted {
    viewport,
    page: app.view.player.page,
    route: app.get_current_route().id.clone(),
    active: app.get_current_route().active_block,
    focus: app.view.player.focus,
    full: app.view.player.full,
    panels: app.runtime_state.player_panels,
    regions: Vec::new(),
  }));
}

fn record(area: Rect, target: Hit) {
  PAINTED.with_borrow_mut(|frame| {
    if let Some(frame) = frame {
      frame.regions.push((area, target));
    }
  });
}

pub(crate) fn target(app: &App, x: u16, y: u16) -> Option<Hit> {
  PAINTED.with_borrow(|painted| {
    let frame = painted.as_ref()?;
    let size = app.view.size;
    if frame.viewport != Rect::new(0, 0, size.width, size.height)
      || frame.page != app.view.player.page
      || frame.route != app.get_current_route().id
      || frame.active != app.get_current_route().active_block
      || frame.focus != app.view.player.focus
      || frame.full != app.view.player.full
      || frame.panels != app.runtime_state.player_panels
    {
      return None;
    }
    frame
      .regions
      .iter()
      .rev()
      .find(|(rect, _)| rect.contains(Position { x, y }))
      .map(|(_, hit)| *hit)
  })
}

pub(crate) fn strip_visible(app: &App) -> bool {
  app.view.size.height > 3 && page_active(app)
}

pub(crate) fn page_active(app: &App) -> bool {
  use ActiveBlock::*;
  app.view.player.started
    && matches!(
      app.get_current_route().active_block,
      Empty
        | Home
        | Library
        | MyPlaylists
        | PlayBar
        | AlbumTracks
        | AlbumList
        | ArtistBlock
        | Input
        | Podcasts
        | EpisodeTable
        | RecentlyPlayed
        | SearchResultBlock
        | TrackTable
        | Discover
        | Artists
        | Settings
        | LocalBrowser
        | Stats
        | PlaylistSync
        | Friends
    )
}

pub(crate) fn pages(app: &App) -> [(Page, Key); 4] {
  let k = &app.user_config.keys;
  [
    (Page::Player, k.page_player),
    (Page::Library, k.page_library),
    (Page::Search, k.page_search),
    (Page::Settings, k.page_settings),
  ]
}

pub(crate) fn panel_keys(app: &App, panel: Panel) -> (Key, Key) {
  let k = &app.user_config.keys;
  match panel {
    Panel::Art => (k.player_art, k.player_art_full),
    Panel::Queue => (k.player_queue, k.player_queue_full),
    Panel::Spectrum => (k.player_visualizer, k.player_visualizer_full),
    Panel::Lyrics => (k.player_lyrics, k.player_lyrics_full),
  }
}

fn label(app: &App, key: Key, text: &str, active: bool) -> Line<'static> {
  let t = app.user_config.theme;
  let style = if active {
    Style::default()
      .fg(t.active.into())
      .add_modifier(Modifier::BOLD)
  } else {
    Style::default().fg(t.text.into())
  };
  Line::from(vec![
    Span::styled(
      key_to_config_string(&key),
      Style::default().fg(t.hint.into()),
    ),
    Span::styled(text.to_owned(), style),
  ])
}

pub(crate) fn strip(f: &mut Frame<'_>, app: &App) {
  let w = f.area().width;
  let keys = &app.user_config.keys;
  let gap = if w >= 90 { 4 } else { 1 };
  let mut x = u16::from(w > 60);
  let shortcuts: usize = pages(app)
    .iter()
    .map(|(_, key)| key_to_config_string(key).width())
    .sum();
  let names = [
    [" Player", " Library", " Spotify Search", " Settings"],
    [" Player", " Library", " Search", " Settings"],
    [" Play", " Lib", " Find", " Set"],
  ]
  .into_iter()
  .find(|names| {
    shortcuts + names.iter().map(|name| name.width()).sum::<usize>() + usize::from(3 * gap + x)
      <= usize::from(w)
  })
  .unwrap_or(["P", "L", "S", "⚙"]);
  for ((page, key), name) in pages(app).into_iter().zip(names) {
    let line = label(app, key, name, app.view.player.page == page);
    if line.width() > usize::from(w.saturating_sub(x)) {
      break;
    }
    let rect = Rect::new(x, 0, line.width() as u16, 1);
    f.render_widget(line, rect);
    record(rect, Hit::Page(page));
    x = rect.right().saturating_add(gap);
  }
  let device = app
    .spotify_controls_context()
    .map(|ctx| ctx.device.name.as_str())
    .filter(|name| !name.is_empty())
    .unwrap_or("Devices");
  let mut end = w.saturating_sub(1);
  for (key, text) in [
    (keys.back, " Quit"),
    (keys.help, " Help"),
    (keys.manage_devices, format!(" {device}").as_str()),
  ] {
    let line = label(app, key, text, false);
    if line.width() > usize::from(end.saturating_sub(x)) {
      continue;
    }
    let width = line.width() as u16;
    let rect = Rect::new(end - width, 0, width, 1);
    f.render_widget(line, rect);
    record(rect, Hit::Key(key));
    end = rect.x.saturating_sub(gap);
  }
}

fn toggles(f: &mut Frame<'_>, app: &App, area: Rect) {
  let mut x = area.right().saturating_sub(2);
  let compact = area.width < 76;
  for (panel, name) in Panel::ALL
    .into_iter()
    .zip(["art", "up next", "visualizer", "lyrics"])
    .rev()
  {
    if !panel.supported() {
      continue;
    }
    let (toggle, expand) = panel_keys(app, panel);
    let left = key_to_config_string(&toggle);
    let right = key_to_config_string(&expand);
    let text = if compact {
      String::new()
    } else {
      format!(" {name}")
    };
    let w = left.width() + right.width() + text.width() + 3;
    if w > usize::from(x.saturating_sub(area.x + 15)) {
      continue;
    }
    x -= w as u16;
    let theme = app.user_config.theme;
    let color = if app.inline_panel(panel) {
      theme.text
    } else {
      theme.inactive
    };
    let key = Style::default().fg(theme.hint.into());
    let full = Rect::new(x + 2 + left.width() as u16, area.y, right.width() as u16, 1);
    let rect = Rect::new(x, area.y, w as u16, 1);
    let line = Line::from(vec![
      Span::styled(format!(" {left}"), key),
      Span::raw("/"),
      Span::styled(right, key),
      Span::styled(format!("{text} "), Style::default().fg(color.into())),
    ]);
    f.render_widget(line, rect);
    record(rect, Hit::Panel(panel, false));
    record(full, Hit::Panel(panel, true));
  }
}

pub(super) fn frame<'a>(title: impl Into<Line<'a>>, color: crate::core::theme::Color) -> Block<'a> {
  Block::bordered()
    .border_type(BorderType::Rounded)
    .border_style(Style::default().fg(color.into()))
    .title(title)
    .title_style(
      Style::default()
        .fg(color.into())
        .add_modifier(Modifier::BOLD),
    )
}

pub(crate) fn filtered(app: &App) -> Vec<(usize, &PlayerRow)> {
  let view = &app.view.player;
  view
    .rows()
    .enumerate()
    .filter(|(_, row)| {
      view.filter.is_empty()
        || [&row.title, &row.artist, &row.album]
          .into_iter()
          .any(|field| fuzzy_match(field, &view.filter).is_some())
    })
    .collect()
}

/// Pack complete shortcuts from the right. Only visible labels are targets.
fn panel_hints(f: &mut Frame<'_>, app: &App, area: Rect, panel: Panel) {
  let keys = &app.user_config.keys;
  let full = panel_keys(app, panel).1;
  let mut right = area.right().saturating_sub(2);
  let hint = if app.view.player.full == Some(panel) {
    " restore "
  } else {
    " full "
  };
  for (key, name) in [
    (full, hint),
    (keys.search, " filter "),
    (keys.submit, " follow "),
    (keys.move_up, " browse "),
    (keys.move_down, " "),
  ] {
    let line = label(app, key, name, false);
    if line.width() + 1 > usize::from(right.saturating_sub(area.x + 16)) {
      break;
    }
    let w = line.width() as u16;
    let rect = Rect::new(right - w, area.y, w, 1);
    f.render_widget(line, rect);
    right = rect.x - 1;
    f.render_widget(Span::raw(" "), Rect::new(right, area.y, 1, 1));
    if key == full {
      record(rect, Hit::Panel(panel, true));
      if panel != Panel::Queue {
        break;
      }
    } else {
      record(rect, Hit::QueueKey(key));
    }
  }
}

fn queue(f: &mut Frame<'_>, app: &App, area: Rect) {
  let t = app.user_config.theme;
  let view = &app.view.player;
  let k = &app.user_config.keys;
  let mut title = " up next ".to_string();
  if view.editing || !view.filter.is_empty() {
    title.push_str(&format!("{}{} ", k.search, view.filter));
  }
  let color = if view.focused() == Panel::Queue {
    t.header
  } else {
    t.inactive
  };
  let block = frame(title, color);
  let inner = block.inner(area);
  f.render_widget(block, area);
  if !view.editing && view.filter.is_empty() {
    panel_hints(f, app, area, Panel::Queue);
  }
  if inner.is_empty() {
    return;
  }
  record(inner, Hit::Queue);
  let w = inner.width;
  let time = if w >= 28 { 8 } else { 0 };
  let album = if w >= 88 { w / 4 } else { 0 };
  let artist = if w >= 47 { w / 3 - album / 4 } else { 0 };
  let prefix = w.min(4);
  let track = w - time - album - artist - prefix;
  let mut columns = |y: u16, values: [&str; 5], style: Style| {
    let mut x = inner.x;
    for (value, width) in values.into_iter().zip([prefix, track, artist, album, time]) {
      if width > 0 {
        let rect = Rect::new(x, y, width - 1, 1);
        f.render_widget(Span::styled(value, style), rect);
        x += width;
      }
    }
  };
  let mut y = inner.y;
  if inner.height > 3 {
    columns(
      y,
      [" #", "TRACK", "ARTIST / SHOW", "ALBUM", "TIME"],
      Style::default().fg(t.header.into()),
    );
    y += 1;
  }
  let rows = filtered(app);
  let height = usize::from(inner.bottom() - y);
  let current = view.history.len();
  let selected = view.cursor.unwrap_or(current);
  let index = rows.iter().position(|(i, _)| *i == selected).unwrap_or(0);
  let mut start = index.saturating_sub(height / 4);
  if view.cursor.is_some() {
    start = start.min(rows.len().saturating_sub(height));
  }
  for &(i, item) in rows.iter().skip(start).take(height) {
    let now = i == current && view.current.is_some();
    let mut style = if now {
      Style::default()
        .fg(t.active.into())
        .add_modifier(Modifier::BOLD)
    } else if i < current {
      Style::default()
        .fg(t.inactive.into())
        .add_modifier(Modifier::DIM)
    } else {
      Style::default().fg(t.text.into())
    };
    let mut mark = if now {
      " ▶".to_string()
    } else {
      format!("{:02}", i + 1)
    };
    if view.cursor == Some(i) {
      style = style.add_modifier(Modifier::UNDERLINED);
      mark = if now { "›▶" } else { "›" }.to_string();
    }
    let s = item.duration / 1000;
    let clock = if s >= 3600 {
      format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else if s > 0 {
      format!("{}:{:02}", s / 60, s % 60)
    } else {
      String::new()
    };
    columns(
      y,
      [&mark, &item.title, &item.artist, &item.album, &clock],
      style,
    );
    record(Rect::new(inner.x, y, w, 1), Hit::Row(i));
    y += 1;
  }
  if y < inner.bottom() && (rows.is_empty() || view.future.is_empty()) {
    let note = if !view.filter.is_empty() {
      "No further matches"
    } else {
      "Next tracks unknown"
    };
    f.render_widget(
      Span::styled(note, Style::default().fg(t.inactive.into())),
      Rect::new(inner.x, y, w, 1),
    );
  }
}

pub(crate) fn lyrics_current(app: &App) -> bool {
  let (Some(row), Some(track)) = (&app.view.player.current, &app.desired_lyrics_identity) else {
    return false;
  };
  row.uri == track.uri
    && app.lyrics_status() != crate::core::app::LyricsStatus::NotStarted
    && app.player_item() == app.view.player.current
    && app.accepts_lyrics(track)
}

pub(crate) fn draw(f: &mut Frame<'_>, app: &App) {
  let a = player_areas(app);
  let t = app.user_config.theme;
  if !a.bar.is_empty() {
    let mut inner = a.bar;
    if inner.height >= 5 {
      let mut block = frame(" now playing ", t.active);
      if let Some(message) = app.status_message() {
        block = block.title_bottom(Line::from(message));
      }
      inner = block.inner(a.bar);
      f.render_widget(block, a.bar);
    }
    record(a.bar, Hit::Bar(a.bar));
    super::player::page_transport::draw(f, app, a.bar, inner);
    if inner != a.bar {
      toggles(f, app, a.bar);
    }
  }
  if !a.queue.is_empty() {
    queue(f, app, a.queue);
  }
  if !a.lyrics.is_empty() {
    record(a.lyrics, Hit::Lyrics);
    if lyrics_current(app) {
      super::lyrics::draw_lyrics(f, app, a.lyrics);
    } else {
      let note = if !app.user_config.behavior.enable_lyrics {
        "Lyrics disabled in Settings"
      } else if app.view.player.current.is_none() {
        "Nothing playing"
      } else {
        "Waiting for lyrics…"
      };
      f.render_widget(
        Paragraph::new(note)
          .style(Style::default().fg(t.text.into()))
          .block(frame(
            " lyrics ",
            if app.view.player.focused() == Panel::Lyrics {
              t.header
            } else {
              t.inactive
            },
          )),
        a.lyrics,
      );
    }
  }
  if !a.spectrum.is_empty() {
    let block = frame(" visualizer ", t.analysis_bar);
    let inner = block.inner(a.spectrum);
    f.render_widget(block, a.spectrum);
    panel_hints(f, app, a.spectrum, Panel::Spectrum);
    super::audio_analysis::draw_spectrum(f, app, inner);
  }
  #[cfg(feature = "cover-art")]
  if app.view.player.full == Some(Panel::Art) {
    super::player::draw_cover_art_content(f, app, crate::tui::layout::page_body(app, f.area()));
  }
}

pub(crate) fn library(f: &mut Frame<'_>, app: &App, area: Rect) {
  let keys = &app.user_config.keys;
  let t = app.user_config.theme;
  let body = format!(
    "{}\n\n{} / {}   Browse collections\n{}   Open selection\n\n{}   Spotify Search\n{}   Devices and sources\n{}   Player",
    app.strings().sidebar.source_label(app.active_source), keys.move_up, keys.move_down,
    keys.submit, keys.page_search, keys.manage_devices, keys.page_player
  );
  f.render_widget(frame(" Library ", t.header), area);
  f.render_widget(
    Paragraph::new(body).style(Style::default().fg(t.text.into())),
    area.inner(Margin::new(2, 1)),
  );
}
