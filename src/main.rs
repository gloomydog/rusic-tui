mod audio;
mod input;
mod library;
mod queue;
mod ui;

use std::{env, error::Error, path::PathBuf, process::ExitCode, time::Duration};

use audio::Audio;
use input::Input;
use library::Track;
use queue::Queue;
use ratatui::{
    crossterm::{
        event::{
            self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent,
            KeyEventKind, KeyModifiers,
        },
        execute,
    },
    widgets::ListState,
};

const TICK: Duration = Duration::from_millis(250);

const USAGE: &str = "\
Usage: rusic-tui [OPTIONS] [FOLDER]

Without FOLDER, opens the folder last chosen with the 'o' key,
then ~/Musics, then ~/Music.

Options:
  -v, --volume <0-100>  Initial volume (default: 70)
  -h, --help            Show this help

Keys:
  Enter       play              Space       pause / resume
  n / p       next / previous   Left/Right  seek 5s (H / L: 30s)
  + / -       volume            s / r       shuffle / repeat
  /           search by name or artist (space-separated words must all match)
  a           set artist tag    e           rename file
  d / Delete  move file to trash (asks first)
  c           jump to current   o           open another folder
  q           quit";

#[derive(Clone, Copy)]
pub enum PromptKind {
    /// 曲番号。入力中に曲が進んでも対象が変わらないよう覚えておく
    Rename(usize),
    Artist(usize),
    Open,
}

pub struct Prompt {
    pub kind: PromptKind,
    pub input: Input,
}

pub struct App {
    pub dir: PathBuf,
    pub tracks: Vec<Track>,
    /// 検索で絞り込んだ曲番号
    pub view: Vec<usize>,
    pub list: ListState,
    pub current: Option<usize>,
    pub queue: Queue,
    pub audio: Audio,
    pub query: String,
    pub searching: bool,
    pub prompt: Option<Prompt>,
    /// 削除の確認待ちの曲番号
    pub confirm_delete: Option<usize>,
    pub message: Option<String>,
    quit: bool,
}

impl App {
    fn new(dir: PathBuf, tracks: Vec<Track>, audio: Audio) -> Self {
        Self {
            dir,
            view: (0..tracks.len()).collect(),
            list: ListState::default().with_selected(Some(0)),
            current: None,
            queue: Queue::new(tracks.len()),
            audio,
            query: String::new(),
            searching: false,
            prompt: None,
            confirm_delete: None,
            message: None,
            quit: false,
            tracks,
        }
    }

    /// `track` を再生する。壊れたファイルは飛ばし、`step` が返す曲へ進む。
    fn play(&mut self, mut track: usize, step: fn(&mut Queue) -> Option<usize>) {
        self.message = None;
        if let Err(e) = self.audio.reconnect() {
            self.audio.stop();
            self.current = None;
            self.message = Some(format!("Cannot open audio device: {e}"));
            return;
        }
        for _ in 0..self.tracks.len() {
            let t = &self.tracks[track];
            match self.audio.play(&t.path) {
                Ok(()) => {
                    // 再生中の曲にカーソルがあったなら、次の曲にも追従させる
                    if self.selected().is_some() && self.selected() == self.current {
                        self.reveal(track);
                    }
                    self.current = Some(track);
                    return;
                }
                Err(e) => self.message = Some(format!("Cannot play {}: {e}", t.name)),
            }
            match step(&mut self.queue) {
                Some(t) => track = t,
                None => break,
            }
        }
        self.current = None;
    }

    fn selected(&self) -> Option<usize> {
        self.view.get(self.list.selected()?).copied()
    }

    /// `track` が一覧に見えていればカーソルを合わせる。
    fn reveal(&mut self, track: usize) {
        if let Some(i) = self.view.iter().position(|&t| t == track) {
            self.list.select(Some(i));
        }
    }

    fn filter(&mut self) {
        let keep = self.selected();
        let q = self.query.to_lowercase();
        self.view = (0..self.tracks.len())
            .filter(|&i| self.tracks[i].matches(&q))
            .collect();
        self.list = ListState::default().with_selected((!self.view.is_empty()).then_some(0));
        if let Some(t) = keep {
            self.reveal(t);
        }
    }

    fn move_by(&mut self, delta: isize) {
        if let Some(last) = self.view.len().checked_sub(1) {
            let i = self.list.selected().unwrap_or(0);
            self.list
                .select(Some(i.saturating_add_signed(delta).min(last)));
        }
    }

    fn play_selected(&mut self) {
        if let Some(t) = self.selected() {
            self.queue.select(t);
            self.play(t, Queue::skip);
        }
    }

    fn seek(&mut self, secs: i64) {
        if let Err(e) = self.audio.seek_by(secs) {
            self.message = Some(format!("Cannot seek: {e}"));
        }
    }

    fn open_prompt(&mut self, kind: PromptKind, text: String) {
        self.message = None;
        self.prompt = Some(Prompt {
            kind,
            input: Input::new(text),
        });
    }

    fn on_prompt_key(&mut self, key: KeyEvent) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        self.message = None;
        let input = &mut prompt.input;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('a') => input.home(),
                KeyCode::Char('e') => input.end(),
                KeyCode::Char('u') => input.clear_before(),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Esc => self.prompt = None,
            KeyCode::Enter => self.submit(),
            KeyCode::Left => input.left(),
            KeyCode::Right => input.right(),
            KeyCode::Home => input.home(),
            KeyCode::End => input.end(),
            KeyCode::Backspace => input.backspace(),
            KeyCode::Delete => input.delete(),
            KeyCode::Char(c) => input.insert(c.encode_utf8(&mut [0; 4])),
            _ => {}
        }
    }

    /// 入力を確定する。失敗したら直せるように入力欄を開いたままにする。
    fn submit(&mut self) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        let text = prompt.input.text();
        let result = match prompt.kind {
            PromptKind::Rename(t) => self.rename(t, text),
            PromptKind::Artist(t) => self.set_artist(t, text),
            PromptKind::Open => self.open_dir(text),
        };
        if let Err(e) = result {
            self.message = Some(e);
            self.prompt = Some(prompt);
        }
    }

    /// 曲番号を保つため、並べ替えは次にフォルダを開くときまでしない。
    fn rename(&mut self, track: usize, stem: &str) -> Result<(), String> {
        self.tracks[track].rename(&self.dir, stem)?;
        if !self.query.is_empty() {
            self.filter();
        }
        Ok(())
    }

    fn set_artist(&mut self, track: usize, artist: &str) -> Result<(), String> {
        self.tracks[track].set_artist(artist)?;
        if !self.query.is_empty() {
            self.filter();
        }
        Ok(())
    }

    /// ファイルをゴミ箱に移し、一覧から外す。再生中の曲なら次の曲へ進む。
    fn delete(&mut self, track: usize) {
        if let Err(e) = self.tracks[track].trash() {
            self.message = Some(e);
            return;
        }
        let was_current = self.current == Some(track);
        let was_playing = self.audio.is_playing();
        let follow = was_current && self.selected() == Some(track);

        // 以降の曲番号が1つずつ詰まるので、番号を持つものをすべて合わせる
        self.tracks.remove(track);
        let next = self.queue.remove(track);
        let cursor = self.list.selected().unwrap_or(0);
        let before = self.view.iter().take(cursor).any(|&t| t == track);
        self.view.retain(|&t| t != track);
        for t in self.view.iter_mut().chain(&mut self.current) {
            if *t > track {
                *t -= 1;
            }
        }
        let last = self.view.len().checked_sub(1);
        self.list
            .select(last.map(|last| (cursor - usize::from(before)).min(last)));

        if was_current {
            self.audio.stop();
            self.current = None;
            if let Some(t) = next.filter(|_| was_playing) {
                self.play(t, Queue::skip);
                if let Some(t) = self.current.filter(|_| follow) {
                    self.reveal(t);
                }
            }
        }
    }

    /// 別のフォルダに切り替え、次回の起動用に記憶する。再生は止まる。
    fn open_dir(&mut self, text: &str) -> Result<(), String> {
        let (dir, tracks) = library::open(&library::expand_home(text.trim()))?;
        self.audio.stop();
        self.current = None;
        let mut queue = Queue::new(tracks.len());
        queue.repeat = self.queue.repeat;
        if self.queue.shuffle() {
            queue.toggle_shuffle();
        }
        self.queue = queue;
        self.tracks = tracks;
        self.query.clear();
        self.view = (0..self.tracks.len()).collect();
        self.list = ListState::default().with_selected(Some(0));
        if let Err(e) = library::save_dir(&dir) {
            self.message = Some(format!("Cannot remember this folder: {e}"));
        }
        self.dir = dir;
        Ok(())
    }

    fn on_paste(&mut self, text: &str) {
        if let Some(prompt) = &mut self.prompt {
            prompt.input.insert(text);
        } else if self.searching {
            self.query.extend(text.chars().filter(|c| !c.is_control()));
            self.filter();
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.prompt.is_some() {
            return self.on_prompt_key(key);
        }
        if let Some(t) = self.confirm_delete.take() {
            // y 以外はすべて取り消し
            if !ctrl && matches!(key.code, KeyCode::Char('y' | 'Y')) {
                self.delete(t);
            }
            return;
        }
        if ctrl {
            match key.code {
                KeyCode::Char('d') => self.move_by(10),
                KeyCode::Char('u') => self.move_by(-10),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Down => return self.move_by(1),
            KeyCode::Up => return self.move_by(-1),
            KeyCode::PageDown => return self.move_by(10),
            KeyCode::PageUp => return self.move_by(-10),
            KeyCode::Esc => {
                self.searching = false;
                self.query.clear();
                return self.filter();
            }
            _ => {}
        }
        if self.searching {
            match key.code {
                KeyCode::Enter => {
                    self.searching = false;
                    self.play_selected();
                }
                KeyCode::Backspace => {
                    self.query.pop();
                    self.filter();
                }
                KeyCode::Char(c) => {
                    self.query.push(c);
                    self.filter();
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('j') => self.move_by(1),
            KeyCode::Char('k') => self.move_by(-1),
            KeyCode::Char('g') | KeyCode::Home => self.move_by(isize::MIN),
            KeyCode::Char('G') | KeyCode::End => self.move_by(isize::MAX),
            KeyCode::Enter => self.play_selected(),
            KeyCode::Char(' ') => match self.current {
                Some(_) => self.audio.toggle_pause(),
                None => self.play_selected(),
            },
            KeyCode::Char('n') if !self.tracks.is_empty() => {
                let t = self.queue.next();
                self.play(t, |q| Some(q.next()));
            }
            KeyCode::Char('p') if !self.tracks.is_empty() => {
                let t = self.queue.prev();
                self.play(t, |q| Some(q.prev()));
            }
            KeyCode::Char('l') | KeyCode::Right => self.seek(5),
            KeyCode::Char('h') | KeyCode::Left => self.seek(-5),
            KeyCode::Char('L') => self.seek(30),
            KeyCode::Char('H') => self.seek(-30),
            KeyCode::Char('+' | '=') => self.audio.change_volume(5),
            KeyCode::Char('-') => self.audio.change_volume(-5),
            KeyCode::Char('s') => self.queue.toggle_shuffle(),
            KeyCode::Char('r') => self.queue.repeat = self.queue.repeat.cycle(),
            KeyCode::Char('c') => {
                if let Some(t) = self.current {
                    self.reveal(t);
                }
            }
            KeyCode::Char('e') => {
                if let Some(t) = self.selected() {
                    self.open_prompt(PromptKind::Rename(t), self.tracks[t].stem());
                }
            }
            KeyCode::Char('a') => {
                if let Some(t) = self.selected() {
                    self.open_prompt(PromptKind::Artist(t), self.tracks[t].artist.to_string());
                }
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                self.message = None;
                self.confirm_delete = self.selected();
            }
            KeyCode::Char('o') => {
                self.open_prompt(PromptKind::Open, library::shorten_home(&self.dir));
            }
            KeyCode::Char('/') => self.searching = true,
            _ => {}
        }
    }

    fn run(&mut self, terminal: &mut ratatui::DefaultTerminal) -> std::io::Result<()> {
        let mut dirty = true;
        let mut shown_sec = 0;
        while !self.quit {
            if self.audio.is_playing() && self.audio.disconnected() {
                self.audio.stop();
                self.current = None;
                self.message = Some("Audio device disconnected".into());
                dirty = true;
            }
            if self.audio.finished() {
                match self.queue.advance() {
                    Some(t) => self.play(t, Queue::skip),
                    None => {
                        self.audio.stop();
                        self.current = None;
                    }
                }
                dirty = true;
            }
            let pos = self.audio.position();
            if dirty || pos.as_secs() != shown_sec {
                shown_sec = pos.as_secs();
                terminal.draw(|f| ui::draw(f, self))?;
                dirty = false;
            }
            // 再生中だけ定期的に起き、停止中は入力が来るまで完全に眠る
            if self.audio.is_playing() {
                let left = self.audio.duration().map(|d| d.saturating_sub(pos));
                let wait = left.map_or(TICK, |l| l.clamp(Duration::from_millis(10), TICK));
                if !event::poll(wait)? {
                    continue;
                }
            }
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    self.on_key(k);
                    dirty = true;
                }
                Event::Paste(text) => {
                    self.on_paste(&text);
                    dirty = true;
                }
                Event::Resize(..) => dirty = true,
                _ => {}
            }
        }
        Ok(())
    }
}

/// 起動時のフォルダを開く。記憶したフォルダが使えなければ既定に戻り、理由も返す。
fn open_initial(arg: Option<PathBuf>) -> Result<(PathBuf, Vec<Track>, Option<String>), String> {
    let mut warning = None;
    if let Some(dir) = arg {
        let (dir, tracks) = library::open(&dir)?;
        return Ok((dir, tracks, None));
    }
    if let Some(dir) = library::saved_dir() {
        match library::open(&dir) {
            Ok((dir, tracks)) => return Ok((dir, tracks, None)),
            Err(e) => warning = Some(e),
        }
    }
    let (dir, tracks) = library::open(&library::default_dir()?)?;
    Ok((dir, tracks, warning))
}

fn start() -> Result<(), Box<dyn Error>> {
    let mut dir = None;
    let mut volume = 70;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("-v" | "--volume") => {
                volume = args
                    .next()
                    .and_then(|v| v.to_str()?.parse().ok())
                    .filter(|v| *v <= 100)
                    .ok_or("--volume must be between 0 and 100")?;
            }
            Some(s) if s.starts_with('-') => {
                return Err(format!("Unknown option: {s}\n\n{USAGE}").into());
            }
            _ => dir = Some(PathBuf::from(arg)),
        }
    }
    let (dir, tracks, warning) = open_initial(dir)?;
    let audio = Audio::new(volume).map_err(|e| format!("Cannot open audio device: {e}"))?;
    let mut app = App::new(dir, tracks, audio);
    app.message = warning;

    let mut terminal = ratatui::init();
    // 貼り付けた改行を Enter と区別するため。非対応の端末では無視される
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    let result = app.run(&mut terminal);
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    Ok(result?)
}

fn main() -> ExitCode {
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rusic-tui: {e}");
            ExitCode::FAILURE
        }
    }
}
