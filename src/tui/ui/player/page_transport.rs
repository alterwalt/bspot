//! Player uses the same ownership checks, hit store, compact fallback and
//! seek line as the bottom bar. Only the space around them is different.
use super::*;
#[cfg(feature = "cover-art")]
use crate::core::app::Panel;
use crate::core::user_config::key_to_config_string;

fn paint_button(f: &mut Frame<'_>, control: PlaybarControl, area: Rect, label: Line<'_>) {
  PAINTED.with_borrow_mut(|bars| {
    if let Some(bar) = bars.last_mut() {
      bar.buttons.push((control, area));
    }
  });
  f.render_widget(label, area);
}

fn buttons(f: &mut Frame<'_>, app: &App, area: Rect, playing: bool) {
  use PlaybarControl::*;
  let keys = &app.user_config.keys;
  let theme = app.user_config.theme;
  let controls = playbar_supported_controls(app);
  let hint = Style::default().fg(theme.hint.into());
  let normal = Style::default().fg(theme.text.into());
  let custom = &app.user_config.behavior.playbar_control_labels;
  let ctx = app.spotify_controls_context();
  let button = |control: PlaybarControl| {
    let mut name = control.label(app, true);
    let key = match control {
      Shuffle => {
        if !custom.contains_key("shuffle") {
          name = name.trim_matches(['[', ']']).to_lowercase();
        }
        if let Some(c) = ctx {
          name.push_str(if c.shuffle_state { " on" } else { " off" });
        }
        keys.shuffle
      }
      Repeat => {
        if !custom.contains_key("repeat") {
          name = name.trim_matches(['[', ']']).to_lowercase();
        }
        if let Some(c) = ctx {
          name.push_str(match c.repeat_state {
            RepeatState::Off => " off",
            RepeatState::Track => " one",
            RepeatState::Context => " all",
          });
        }
        keys.repeat
      }
      VolumeDown => {
        if !custom.contains_key("vol_down") {
          name = "vol".into();
        }
        keys.decrease_volume
      }
      VolumeUp => {
        if !custom.contains_key("vol_up") {
          name.clear();
        }
        keys.increase_volume
      }
      _ => {
        if control == PlayPause && !custom.contains_key("play_pause") {
          name = if playing { "Ⅱ" } else { "▶" }.into();
        }
        control.transport_key(app)?
      }
    };
    if !name.is_empty() {
      name.push(' ');
    }
    let shortcut = match key {
      crate::tui::event::Key::Ctrl(c) => format!("^{c}"),
      _ => key_to_config_string(&key),
    };
    let mut spans = vec![Span::styled(name, normal), Span::styled(shortcut, hint)];
    if control == VolumeUp {
      let volume = ctx
        .and_then(|c| c.device.volume_percent)
        .unwrap_or(u32::from(app.runtime_state.volume_percent));
      spans.push(Span::styled(format!(" {volume}%"), normal));
    }
    Some((control, Line::from(spans)))
  };
  let mut labels: Vec<_> = controls.into_iter().filter_map(button).collect();
  for pass in 0..3 {
    let used: usize = labels.iter().map(|(_, line)| line.width()).sum();
    let gaps = labels.len().saturating_sub(1);
    if used + gaps <= usize::from(area.width) {
      let space = usize::from(area.width) - used;
      let gap = (space / gaps.max(1)).min(4);
      let mut x = area.x + ((space - gap * gaps) / 2) as u16;
      for (control, line) in labels {
        let rect = Rect::new(x, area.y, line.width() as u16, 1);
        paint_button(f, control, rect, line);
        x = rect.right().saturating_add(gap as u16);
      }
      return;
    }
    labels.retain(|(c, _)| {
      c.transport_key(app).is_some() || (pass == 0 && matches!(c, VolumeDown | VolumeUp))
    });
  }
  draw_playbar_controls(f, app, area);
}

fn text_area(f: &mut Frame<'_>, app: &App, area: Rect) -> Rect {
  #[cfg(not(feature = "cover-art"))]
  let _ = (f, app);
  #[cfg(feature = "cover-art")]
  if app.inline_panel(Panel::Art)
    && area.height >= 4
    && area.width >= 68
    && app
      .user_config
      .do_draw_cover_art(crate::tui::cover_art::full_image_support())
  {
    let cover = playbar_cover_layout(
      area,
      app.user_config.behavior.playbar_cover_art_size_percent,
      crate::tui::cover_art::cell_ratio().unwrap_or(COVER_ART_CELL_RATIO),
    );
    if let Some(size) = crate::tui::cover_art::size_for(cover.image_area, &app.cover_art) {
      let cover = cover.with_rendered_size(size);
      crate::tui::cover_art::render(f, cover.image_area, &app.cover_art, &app.user_config);
      return cover.text_area;
    }
  }
  area
}

pub(crate) fn draw(f: &mut Frame<'_>, app: &App, bar: Rect, inner: Rect) {
  if inner.is_empty() {
    return;
  }
  let theme = app.user_config.theme;
  let keys = &app.user_config.keys;
  let padding = if inner.width >= 90 { 2 } else { 0 };
  let inner = inner.inner(ratatui::layout::Margin::new(padding, 0));
  let base = Style::default().fg(theme.text.into());
  let accent = Style::default()
    .fg(theme.active.into())
    .add_modifier(Modifier::BOLD);
  let Some(item) = &app.view.player.current else {
    let idle = format!(
      "Choose a device ({}) or browse Library ({})",
      keys.manage_devices, keys.page_library
    );
    let mut lines = vec![Line::styled(idle, base)];
    if inner.height > 1 {
      lines.push(Line::styled(
        format!("{} Spotify Search   {} Help", keys.page_search, keys.help),
        accent,
      ));
    }
    f.render_widget(Paragraph::new(lines), inner);
    return;
  };
  begin_bar(app, bar);
  let area = text_area(f, app, inner);
  let row = |i| Rect::new(area.x, area.y + i, area.width, 1);
  let snapshot = crate::infra::media_metadata::current_playback_snapshot(app);
  let playing = app.spotify_controls_context().map_or_else(
    || snapshot.as_ref().is_some_and(|s| s.is_playing),
    |ctx| app.spotify_toggle_will_pause().unwrap_or(ctx.is_playing),
  );
  if area.height == 1 {
    buttons(f, app, area, playing);
    return;
  }
  let first = u16::from(area.height >= 8);
  let mut title = row(first);
  if playbar_supported_controls(app).contains(&PlaybarControl::Like) {
    let liked = app
      .current_save_uri()
      .as_deref()
      // The library cache stores bare IDs for both typed targets.
      .and_then(|uri| uri.rsplit_once(':'))
      .is_some_and(|(_, id)| app.liked_song_ids_set().contains(id));
    let icon = if app
      .user_config
      .behavior
      .playbar_control_labels
      .contains_key("like")
    {
      PlaybarControl::Like.label(app, true)
    } else if liked {
      "♥".into()
    } else {
      "♡".into()
    };
    let line = Line::from(vec![
      Span::styled(format!("{icon} "), if liked { accent } else { base }),
      Span::styled(
        key_to_config_string(&keys.like_track),
        Style::default().fg(theme.hint.into()),
      ),
    ]);
    if line.width() + 6 <= usize::from(title.width) {
      let w = line.width() as u16;
      paint_button(
        f,
        PlaybarControl::Like,
        Rect::new(title.right() - w, title.y, w, 1),
        line,
      );
      title.width -= w + 2;
    }
  }
  if title.width >= 26 {
    let state = if playing { "● playing" } else { "Ⅱ paused" };
    let w = state.width() as u16;
    f.render_widget(
      Span::styled(state, accent),
      Rect::new(title.right() - w, title.y, w, 1),
    );
    title.width -= w + 2;
  }
  f.render_widget(Span::styled(&item.title, accent), title);
  if area.height >= 4 {
    f.render_widget(
      Span::styled(&item.artist, base.add_modifier(Modifier::BOLD)),
      row(first + 1),
    );
  }
  if area.height >= 5 {
    f.render_widget(Span::styled(&item.album, base), row(first + 2));
  }
  let last = area.height - 1;
  buttons(
    f,
    app,
    row(if last >= 6 {
      last - 2
    } else {
      last.saturating_sub(1).max(1)
    }),
    playing,
  );
  if area.height >= 3 {
    draw_playbar_progress(
      f,
      app,
      row(last),
      app.playback_position_ms().unwrap_or_default(),
      item.duration,
      snapshot.is_some_and(|s| s.is_live),
    );
  }
}
