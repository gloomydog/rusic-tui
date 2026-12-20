//! 曲ファイルの検索・名前変更・削除・アーティストのタグ付けと、前回開いたフォルダの記憶。

use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, BufReader, Cursor, Read, Seek},
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use id3::{ErrorKind, Tag, TagLike};

/// 曲数分だけ常駐するので、余分な容量を持たない Box にする。
pub struct Track {
    pub name: Box<str>,
    /// ID3 タグのアーティスト。なければ空
    pub artist: Box<str>,
    pub path: Box<Path>,
}

impl Track {
    fn new(root: &Path, path: PathBuf) -> Self {
        let name = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .with_extension("")
            .to_string_lossy()
            .into();
        Self {
            name,
            artist: read_artist(&path).unwrap_or_default().into(),
            path: path.into(),
        }
    }

    /// 空白で区切った語がすべて名前かアーティストに含まれるか。`query` は小文字で渡す。
    pub fn matches(&self, query: &str) -> bool {
        let key = self.key();
        query.split_whitespace().all(|word| key.contains(word))
    }

    /// 並べ替え・検索用に小文字化した「名前 + 改行 + アーティスト」。
    fn key(&self) -> String {
        format!("{}\n{}", self.name, self.artist).to_lowercase()
    }

    /// アーティストを ID3 タグに書き込む。空ならアーティストだけ消す。
    pub fn set_artist(&mut self, artist: &str) -> Result<(), String> {
        let artist = artist.trim();
        if artist == &*self.artist {
            return Ok(());
        }
        let mut tag = match Tag::read_from_path(&self.path) {
            Ok(tag) => tag,
            Err(e) if matches!(e.kind, ErrorKind::NoTag) => Tag::new(),
            // 読めないタグを上書きすると他の情報まで失うのでやめる
            Err(e) => return Err(format!("Cannot read tag: {e}")),
        };
        if artist.is_empty() {
            tag.remove_artist();
        } else {
            tag.set_artist(artist);
        }
        write_tag(&self.path, &tag).map_err(|e| format!("Cannot write tag: {e}"))?;
        self.artist = artist.into();
        Ok(())
    }

    /// フォルダと拡張子を除いたファイル名。
    pub fn stem(&self) -> String {
        self.path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    /// ファイル名を変える。拡張子とフォルダはそのまま。
    pub fn rename(&mut self, root: &Path, stem: &str) -> Result<(), String> {
        let stem = stem.trim();
        if stem.is_empty() {
            return Err("Name cannot be empty".into());
        }
        if stem.contains('/') {
            return Err("Name cannot contain '/'".into());
        }
        if stem == self.stem() {
            return Ok(());
        }
        let mut file = OsString::from(stem);
        if let Some(ext) = self.path.extension() {
            file.push(".");
            file.push(ext);
        }
        let to = self.path.with_file_name(file);
        // fs::rename は既存ファイルを黙って上書きするので先に確かめる
        if to.symlink_metadata().is_ok() {
            return Err(format!("\"{stem}\" already exists"));
        }
        fs::rename(&self.path, &to).map_err(|e| format!("Cannot rename: {e}"))?;
        *self = Self::new(root, to);
        Ok(())
    }

    /// ファイルをゴミ箱に移す。
    pub fn trash(&self) -> Result<(), String> {
        trash::delete(&self.path).map_err(|e| format!("Cannot move to trash: {e}"))
    }
}

/// アーティストだけを読む。壊れたタグでも、読めた部分にあれば使う。
fn read_artist(path: &Path) -> Option<String> {
    let mut file = BufReader::new(File::open(path).ok()?);
    let tag = match artist_only_tag(&mut file) {
        Ok(Some(small)) => Tag::read_from2(Cursor::new(small)),
        // 特殊な形式のタグは全体を読む
        _ => {
            file.rewind().ok()?;
            Tag::read_from2(file)
        }
    };
    let tag = tag.or_else(|e| e.partial_tag.ok_or(())).ok()?;
    Some(artist_of(&tag))
}

/// アーティストのフレームだけを残したタグを作る。ジャケット画像などは読まずに飛ばすので、
/// 起動が速く、巨大なタグや圧縮で膨らむタグにもメモリを取られない。
/// `None` ならこの方法では読めない形式。
fn artist_only_tag(file: &mut (impl Read + Seek)) -> io::Result<Option<Vec<u8>>> {
    const MAX_FRAME: u64 = 64 * 1024;

    let mut header = [0; 10];
    file.read_exact(&mut header)?;
    let version = header[3];
    // 全体の非同期化(v2.4 ではフレームごとなので無関係)と拡張ヘッダーは扱わない
    let special = if version == 4 { 0x40 } else { 0xC0 };
    if &header[..3] != b"ID3" || !(2..=4).contains(&version) || header[5] & special != 0 {
        return Ok(None);
    }
    let synchsafe = |b: &[u8]| b.iter().fold(0, |n, b| n << 7 | u64::from(b & 0x7F));
    let plain = |b: &[u8]| b.iter().fold(0, |n, b| n << 8 | u64::from(*b));

    let mut left = synchsafe(&header[6..]);
    let mut small = b"ID3".to_vec();
    small.extend([version, 0, 0, 0, 0, 0, 0]);
    let (frame_header, id_len) = if version == 2 { (6, 3) } else { (10, 4) };
    while left >= frame_header as u64 {
        let mut frame = [0; 10];
        let frame = &mut frame[..frame_header];
        // 途中で切れたタグにはもうアーティストはない
        if file.read_exact(frame).is_err() || frame[0] == 0 {
            break;
        }
        left -= frame_header as u64;
        let size = match version {
            2 => plain(&frame[3..6]),
            3 => plain(&frame[4..8]),
            _ => synchsafe(&frame[4..8]),
        };
        if size > left {
            break;
        }
        left -= size;
        if matches!(&frame[..id_len], b"TP1" | b"TPE1") {
            if size <= MAX_FRAME {
                small.extend_from_slice(frame);
                file.take(size).read_to_end(&mut small)?;
            }
            break;
        }
        file.seek_relative(size as i64)?;
    }
    let len = small.len() - 10;
    for (i, b) in small[6..10].iter_mut().enumerate() {
        *b = (len >> (7 * (3 - i)) & 0x7F) as u8;
    }
    Ok(Some(small))
}

/// 複数のアーティストは NUL 区切りで入っているので `/` でつなぐ。
fn artist_of(tag: &Tag) -> String {
    tag.artist().unwrap_or_default().trim().replace('\0', "/")
}

/// コピーに書き込んでから置き換える。再生中の曲や、途中で失敗したときの元ファイルを壊さない。
fn write_tag(path: &Path, tag: &Tag) -> Result<(), Box<dyn std::error::Error>> {
    // リンクそのものではなくリンク先を置き換える
    let path = path.canonicalize()?;
    let temp = path.with_file_name(format!(".rusic-tui-{}.tmp", std::process::id()));
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        // 同じ名前のリンクが置かれていても、その先には書き込まない
        let _ = fs::remove_file(&temp);
        let mut from = File::open(&path)?;
        let mut to = File::create_new(&temp)?;
        io::copy(&mut from, &mut to)?;
        to.set_permissions(from.metadata()?.permissions())?;
        drop(to);
        tag.write_to_path(&temp, tag.version())?;
        File::open(&temp)?.sync_all()?;
        fs::rename(&temp, &path)?;
        Ok(())
    };
    let result = write();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// フォルダを開く。絶対パスにしたフォルダと、1曲以上の一覧を返す。
pub fn open(dir: &Path) -> Result<(PathBuf, Vec<Track>), String> {
    let fail = |e: io::Error| format!("Cannot open {}: {e}", dir.display());
    let root = dir.canonicalize().map_err(fail)?;
    let tracks = scan(&root).map_err(fail)?;
    if tracks.is_empty() {
        return Err(format!("No mp3 files in {}", dir.display()));
    }
    Ok((root, tracks))
}

/// フォルダ以下の mp3 を再帰的に集める。
fn scan(root: &Path) -> io::Result<Vec<Track>> {
    let mut tracks = Vec::new();
    let mut dirs = Vec::new();
    let mut read = fs::read_dir(root)?;
    loop {
        for entry in read.by_ref().flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            // ループを避けるため、リンク先のフォルダには入らない
            if kind.is_dir() {
                dirs.push(path);
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mp3"))
                && path.is_file()
            {
                tracks.push(Track::new(root, path));
            }
        }
        // 読めないサブフォルダは無視する
        read = loop {
            let Some(dir) = dirs.pop() else {
                tracks.sort_by_cached_key(Track::key);
                tracks.shrink_to_fit();
                return Ok(tracks);
            };
            if let Ok(r) = fs::read_dir(dir) {
                break r;
            }
        };
    }
}

pub fn default_dir() -> Result<PathBuf, String> {
    let home = env::home_dir().ok_or("Cannot determine home directory")?;
    let musics = home.join("Musics");
    Ok(if musics.is_dir() {
        musics
    } else {
        home.join("Music")
    })
}

/// 先頭の `~` をホームフォルダに置き換える。
pub fn expand_home(text: &str) -> PathBuf {
    match (text.strip_prefix('~'), env::home_dir()) {
        (Some(""), Some(home)) => home,
        (Some(rest), Some(home)) if rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(text),
    }
}

/// 表示用にホームフォルダを `~` に縮める。
pub fn shorten_home(path: &Path) -> String {
    match env::home_dir().and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// 前回開いたフォルダを書いておくファイル。
fn saved_file() -> Option<PathBuf> {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(env::home_dir()?.join(".config")))?;
    Some(config.join("rusic-tui").join("folder"))
}

pub fn saved_dir() -> Option<PathBuf> {
    // フォルダ名は UTF-8 とは限らないのでバイト列のまま扱う
    let mut bytes = fs::read(saved_file()?).ok()?;
    if bytes.ends_with(b"\n") {
        bytes.pop();
    }
    (!bytes.is_empty()).then(|| OsString::from_vec(bytes).into())
}

pub fn save_dir(dir: &Path) -> io::Result<()> {
    let file = saved_file().ok_or(io::ErrorKind::NotFound)?;
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(file, dir.as_os_str().as_encoded_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_artist_and_searches_it() {
        let root = env::temp_dir().join(format!("rusic-tui-tag-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let file = root.join("Yukitoki.mp3");
        fs::write(&file, "audio").unwrap();

        let (root, mut tracks) = open(&root).unwrap();
        let t = &mut tracks[0];
        assert_eq!(&*t.artist, "");
        t.set_artist(" やなぎなぎ Nagi ").unwrap();
        assert!(t.matches("nagi yuki"));
        assert!(t.matches("やなぎ"));
        assert!(!t.matches("yuki kalafina"));

        // 他のタグと音声データは残る
        let mut tag = Tag::read_from_path(&file).unwrap();
        tag.set_title("ユキトキ");
        tag.write_to_path(&file, tag.version()).unwrap();
        let (_, mut tracks) = open(&root).unwrap();
        assert_eq!(&*tracks[0].artist, "やなぎなぎ Nagi");
        tracks[0].set_artist("").unwrap();
        let tag = Tag::read_from_path(&file).unwrap();
        assert_eq!((tag.artist(), tag.title()), (None, Some("ユキトキ")));
        assert!(fs::read(&file).unwrap().ends_with(b"audio"));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_artist_without_reading_other_frames() {
        use id3::{Version, frame::Picture, frame::PictureType};

        for version in [Version::Id3v22, Version::Id3v23, Version::Id3v24] {
            let mut tag = Tag::with_version(version);
            tag.add_frame(Picture {
                mime_type: "image/jpeg".into(),
                picture_type: PictureType::CoverFront,
                description: String::new(),
                data: vec![0xFF; 100_000],
            });
            tag.set_title("ユキトキ");
            tag.set_artist("やなぎなぎ");
            let mut file = Vec::new();
            tag.write_to(&mut file, version).unwrap();

            let small = artist_only_tag(&mut Cursor::new(&file)).unwrap().unwrap();
            assert!(small.len() < 100);
            let small = Tag::read_from2(Cursor::new(small)).unwrap();
            assert_eq!(artist_of(&small), "やなぎなぎ");

            // 途中で切れていても落ちない
            for len in 0..200 {
                let _ = artist_only_tag(&mut Cursor::new(&file[..len]));
            }
        }
        assert!(
            artist_only_tag(&mut Cursor::new([0; 64]))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn renames_without_overwriting() {
        let root = env::temp_dir().join(format!("rusic-tui-test-{}", std::process::id()));
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a.b.MP3"), "a").unwrap();
        fs::write(sub.join("taken.MP3"), "t").unwrap();

        let (root, mut tracks) = open(&root).unwrap();
        let t = &mut tracks[0];
        assert_eq!(t.stem(), "a.b");
        assert!(t.rename(&root, "taken").is_err());
        assert!(t.rename(&root, " ").is_err());
        assert!(t.rename(&root, "../x").is_err());
        t.rename(&root, "夜に駆ける vol.2").unwrap();
        assert_eq!(&*t.name, "sub/夜に駆ける vol.2");
        assert_eq!(
            fs::read(root.join("sub/夜に駆ける vol.2.MP3")).unwrap(),
            b"a"
        );
        assert_eq!(fs::read(root.join("sub/taken.MP3")).unwrap(), b"t");
        fs::remove_dir_all(&root).unwrap();
    }
}
