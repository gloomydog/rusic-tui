//! 曲ファイルの検索・名前変更と、前回開いたフォルダの記憶。

use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

pub struct Track {
    pub name: String,
    /// 検索用に小文字化した名前
    pub key: String,
    pub path: PathBuf,
}

impl Track {
    fn new(root: &Path, path: PathBuf) -> Self {
        let name = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .with_extension("")
            .to_string_lossy()
            .into_owned();
        let key = name.to_lowercase();
        Self { name, key, path }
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
        let mut file = std::ffi::OsString::from(stem);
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
                tracks.sort_unstable_by(|a, b| a.key.cmp(&b.key));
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
    Some(config.join("music-tui").join("folder"))
}

pub fn saved_dir() -> Option<PathBuf> {
    let text = fs::read_to_string(saved_file()?).ok()?;
    let text = text.trim_end_matches('\n');
    (!text.is_empty()).then(|| PathBuf::from(text))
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
    fn renames_without_overwriting() {
        let root = env::temp_dir().join(format!("music-tui-test-{}", std::process::id()));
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
        assert_eq!(t.name, "sub/夜に駆ける vol.2");
        assert_eq!(
            fs::read(root.join("sub/夜に駆ける vol.2.MP3")).unwrap(),
            b"a"
        );
        assert_eq!(fs::read(root.join("sub/taken.MP3")).unwrap(), b"t");
        fs::remove_dir_all(&root).unwrap();
    }
}
