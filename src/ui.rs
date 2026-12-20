use std::time::Duration;

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Position},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, LineGauge, List, ListItem, ListState, Paragraph},
};
use unicode_width::UnicodeWidthStr;

use crate::{App, PromptKind, library::shorten_home, queue::Repeat};

const ACCENT: Color = Color::Cyan;
const DIM: Color = Color::DarkGray;

pub fn draw(f: &mut Frame, app: &mut App) {
    let [list, now, bar, help] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(f.area());

    draw_list(f, app, list);

    // 再生中の曲と設定
    let state = match (app.current, app.audio.is_playing()) {
        (None, _) => "■",
        (_, true) => "▶",
        (_, false) => "⏸",
    };
    let (name, artist) = app.current.map_or(("Stopped", ""), |t| {
        (&*app.tracks[t].name, &*app.tracks[t].artist)
    });
    let repeat = match app.queue.repeat {
        Repeat::Off => "Off",
        Repeat::All => "All",
        Repeat::One => "One",
    };
    let shuffle = if app.queue.shuffle() { "On" } else { "Off" };
    let status = format!(
        "Shuffle:{shuffle}  Repeat:{repeat}  Vol:{:>3}% ",
        app.audio.volume()
    );
    // 狭い端末では曲名を優先して設定表示を省く
    let width = status.width() as u16;
    let width = if now.width >= width + 24 { width } else { 0 };
    let [left, right] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(width)]).areas(now);
    f.render_widget(
        Line::from(vec![
            format!(" {state} ").fg(ACCENT),
            Span::from(name).bold(),
            artist_span(artist),
        ]),
        left,
    );
    f.render_widget(Line::from(status).fg(DIM), right);

    // 進捗バー
    let pos = app.audio.position();
    let total = app.audio.duration();
    let ratio = total.map_or(0.0, |d| {
        (pos.as_secs_f64() / d.as_secs_f64().max(0.001)).clamp(0.0, 1.0)
    });
    let time = format!(" {} / {}", clock(pos), total.map_or("--:--".into(), clock));
    f.render_widget(
        LineGauge::default()
            .ratio(ratio)
            .label(time)
            .filled_symbol("━")
            .unfilled_symbol("─")
            .filled_style(Style::new().fg(ACCENT))
            .unfilled_style(Style::new().fg(DIM)),
        bar,
    );

    // 最下行: 入力欄 > 削除の確認 > 検索 > エラー > キー一覧
    if let Some(prompt) = &app.prompt {
        let label = match prompt.kind {
            PromptKind::Rename(_) => " Rename: ",
            PromptKind::Artist(_) => " Artist: ",
            PromptKind::Open => " Open folder: ",
        };
        let room = (help.width as usize).saturating_sub(label.width());
        let (text, cursor) = prompt.input.visible(room);
        let x = (label.width() + cursor).min(help.width.saturating_sub(1) as usize) as u16;
        f.render_widget(Line::from(vec![label.fg(ACCENT), text.into()]), help);
        // 日本語変換中の文字もここに表示されるので、必ず実際の位置に置く
        f.set_cursor_position(Position::new(help.x + x, help.y));
    } else if let Some(t) = app.confirm_delete {
        // 狭い端末でもキーが見えるよう、曲名は最後に置く
        let line = Line::from(vec![
            " Move to trash? [y/N] ".fg(Color::Red),
            (&*app.tracks[t].name).into(),
        ]);
        f.render_widget(line, help);
    } else if app.searching {
        let text = format!(" /{}", app.query);
        let x = help.x + (text.width() as u16).min(help.width.saturating_sub(1));
        f.render_widget(Line::from(text), help);
        f.set_cursor_position(Position::new(x, help.y));
    } else if let Some(m) = &app.message {
        f.render_widget(Line::from(format!(" {m}")).fg(Color::Red), help);
    } else {
        let keys = " Enter play  Space pause  / search  a artist  e rename  d delete  o folder  q quit  n/p next/prev  ←/→ seek  +/- vol  s shuffle  r repeat";
        f.render_widget(Paragraph::new(keys).fg(DIM), help);
    }
}

fn draw_list(f: &mut Frame, app: &mut App, area: ratatui::layout::Rect) {
    let dir = shorten_home(&app.dir);
    let total = app.tracks.len();
    let title = if app.query.is_empty() {
        let unit = if total == 1 { "track" } else { "tracks" };
        format!(" ♪ {dir} · {total} {unit} ")
    } else {
        format!(
            " ♪ {dir} · {}/{total} matching \"{}\" ",
            app.view.len(),
            app.query
        )
    };
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(DIM))
        .title(title.fg(ACCENT));
    // 入力中は最下行が埋まっているので、エラーは枠の下辺に出す
    if let (Some(_), Some(m)) = (&app.prompt, &app.message) {
        block = block.title_bottom(format!(" {m} ").fg(Color::Red));
    }

    // 見えている行だけ作る。全曲分を毎回作ると曲数に比例してメモリを使う
    let height = block.inner(area).height as usize;
    let selected = app.list.selected();
    let start = scroll(app.list.offset(), selected, app.view.len(), height);
    *app.list.offset_mut() = start;
    let mut state = ListState::default().with_selected(selected.map(|i| i - start));

    let items = app.view.iter().skip(start).take(height).map(|&t| {
        let name = &*app.tracks[t].name;
        let artist = artist_span(&app.tracks[t].artist);
        if app.current == Some(t) {
            ListItem::new(Line::from(vec!["♪ ".into(), name.into(), artist]))
                .fg(ACCENT)
                .bold()
        } else {
            ListItem::new(Line::from(vec!["  ".into(), name.into(), artist]))
        }
    });
    let list = List::new(items)
        .block(block)
        .highlight_style(Style::new().reversed());
    f.render_stateful_widget(list, area, &mut state);
}

/// 一覧の先頭に表示する行。選択行の上下に2行の余裕を残し、必要な分だけ動かす。
fn scroll(offset: usize, selected: Option<usize>, len: usize, height: usize) -> usize {
    let offset = selected.map_or(offset, |i| {
        let pad = 2.min(height.saturating_sub(1) / 2);
        offset
            .max((i + pad + 1).saturating_sub(height))
            .min(i.saturating_sub(pad))
    });
    offset.min(len.saturating_sub(height))
}

/// 曲名の後ろに薄く添えるアーティスト。
fn artist_span(artist: &str) -> Span<'static> {
    if artist.is_empty() {
        Span::default()
    } else {
        format!("  {artist}").fg(DIM)
    }
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_keeps_selection_visible() {
        for len in 0..12 {
            for height in 0..8 {
                for offset in 0..14 {
                    for i in 0..len {
                        let start = scroll(offset, Some(i), len, height);
                        assert!(start <= i && (height == 0 || i < start + height));
                    }
                    assert!(scroll(offset, None, len, height) <= len);
                }
            }
        }
        assert_eq!(scroll(0, Some(7), 20, 10), 0);
        assert_eq!(scroll(0, Some(8), 20, 10), 1);
        assert_eq!(scroll(5, Some(6), 20, 10), 4);
        assert_eq!(scroll(0, Some(19), 20, 10), 10);
    }
}
