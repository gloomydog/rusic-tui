//! 1行入力欄。日本語(全角)でもカーソル位置がずれないように表示幅で計算する。

use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub struct Input {
    text: String,
    /// カーソル位置(バイト)。常に文字境界にある。
    cursor: usize,
}

impl Input {
    pub fn new(text: String) -> Self {
        let cursor = text.len();
        Self { text, cursor }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// 文字列を挿入する。貼り付けに含まれる改行などの制御文字は捨てる。
    pub fn insert(&mut self, s: &str) {
        for c in s.chars().filter(|c| !c.is_control()) {
            self.text.insert(self.cursor, c);
            self.cursor += c.len_utf8();
        }
    }

    pub fn left(&mut self) {
        if let Some(c) = self.text[..self.cursor].chars().next_back() {
            self.cursor -= c.len_utf8();
        }
    }

    pub fn right(&mut self) {
        if let Some(c) = self.text[self.cursor..].chars().next() {
            self.cursor += c.len_utf8();
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.text.len();
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.left();
            self.text.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    /// カーソルより前をすべて消す。
    pub fn clear_before(&mut self) {
        self.text.drain(..self.cursor);
        self.cursor = 0;
    }

    /// 幅 `width` に収まるよう左側を省いた文字列と、その中でのカーソルの桁。
    pub fn visible(&self, width: usize) -> (&str, usize) {
        // カーソルから左へたどる。長い文字列を貼り付けても画面の幅の分しか調べない
        let mut start = self.cursor;
        for (i, _) in self.text[..self.cursor].char_indices().rev() {
            if self.text[i..self.cursor].width() >= width {
                break;
            }
            start = i;
        }
        (&self.text[start..], self.text[start..self.cursor].width())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_japanese() {
        let mut i = Input::new("夜に駆る".into());
        i.left();
        i.insert("け\n");
        assert_eq!(i.text(), "夜に駆ける");
        assert_eq!(i.visible(80), ("夜に駆ける", 8));
        i.backspace();
        i.delete();
        i.delete();
        assert_eq!(i.text(), "夜に駆");
        i.clear_before();
        i.backspace();
        assert_eq!(i.visible(80), ("", 0));
    }

    #[test]
    fn scrolls_to_keep_cursor_visible() {
        let i = Input::new("あいうえお".into());
        assert_eq!(i.visible(5), ("えお", 4));
    }
}
