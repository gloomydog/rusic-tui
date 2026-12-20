//! 再生順(通常 / シャッフル / リピート)の管理。

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Repeat {
    Off,
    All,
    One,
}

impl Repeat {
    pub fn cycle(self) -> Self {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

/// `order` は曲番号の並び、`pos` はその中の現在位置。
pub struct Queue {
    order: Vec<usize>,
    pos: usize,
    shuffle: bool,
    pub repeat: Repeat,
    rng: u64,
}

impl Queue {
    pub fn new(len: usize) -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64);
        Self {
            order: (0..len).collect(),
            pos: 0,
            shuffle: false,
            repeat: Repeat::All,
            rng: seed | 1,
        }
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// `track` を現在の曲にする。シャッフル中は残りを並べ直す。
    pub fn select(&mut self, track: usize) {
        if self.shuffle {
            self.reshuffle(track);
        } else {
            self.pos = track;
        }
    }

    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        // 全曲削除したあとは空になる
        let Some(&current) = self.order.get(self.pos) else {
            return;
        };
        if self.shuffle {
            self.reshuffle(current);
        } else {
            self.order.sort_unstable();
            self.pos = current;
        }
    }

    /// 手動の「次へ」。末尾なら先頭に戻る。
    pub fn next(&mut self) -> usize {
        self.pos = (self.pos + 1) % self.order.len();
        self.order[self.pos]
    }

    /// 手動の「前へ」。先頭なら末尾に戻る。
    pub fn prev(&mut self) -> usize {
        self.pos = (self.pos + self.order.len() - 1) % self.order.len();
        self.order[self.pos]
    }

    /// 曲が最後まで再生されたときの次の曲。`None` なら再生終了。
    pub fn advance(&mut self) -> Option<usize> {
        match self.repeat {
            Repeat::One => Some(self.order[self.pos]),
            _ => self.skip(),
        }
    }

    /// 再生できない曲を飛ばした次の曲。1曲リピート中でも先へ進む。
    pub fn skip(&mut self) -> Option<usize> {
        match self.repeat {
            Repeat::Off if self.pos + 1 == self.order.len() => None,
            _ => Some(self.next()),
        }
    }

    /// `track` を外し、それより後の曲番号を1つ詰める。
    /// 現在の曲を外したときは次の曲に移ってその番号を返す。`None` なら再生終了。
    pub fn remove(&mut self, track: usize) -> Option<usize> {
        let at = self.order.iter().position(|&t| t == track)?;
        self.order.remove(at);
        for t in &mut self.order {
            if *t > track {
                *t -= 1;
            }
        }
        if at < self.pos {
            self.pos -= 1;
        }
        if self.pos == self.order.len() {
            self.pos = 0;
            if self.repeat == Repeat::Off {
                return None;
            }
        }
        self.order.get(self.pos).copied()
    }

    /// `first` を先頭に置き、残りをFisher–Yatesで並べ替える。
    fn reshuffle(&mut self, first: usize) {
        let at = self.order.iter().position(|&t| t == first).unwrap_or(0);
        self.order.swap(0, at);
        for i in (2..self.order.len()).rev() {
            let j = 1 + (self.random() % i as u64) as usize;
            self.order.swap(i, j);
        }
        self.pos = 0;
    }

    fn random(&mut self) -> u64 {
        // xorshift64
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_both_ways() {
        let mut q = Queue::new(3);
        assert_eq!(q.prev(), 2);
        assert_eq!(q.next(), 0);
    }

    #[test]
    fn advance_follows_repeat_mode() {
        let mut q = Queue::new(2);
        q.select(1);
        q.repeat = Repeat::One;
        assert_eq!(q.advance(), Some(1));
        assert_eq!(q.skip(), Some(0));
        q.select(1);
        q.repeat = Repeat::Off;
        assert_eq!(q.advance(), None);
        assert_eq!(q.skip(), None);
        q.repeat = Repeat::All;
        assert_eq!(q.advance(), Some(0));
    }

    #[test]
    fn shuffle_plays_every_track_once_starting_from_current() {
        let mut q = Queue::new(20);
        q.select(7);
        q.toggle_shuffle();
        let mut seen = vec![7];
        seen.extend((1..20).map(|_| q.next()));
        assert_ne!(seen, (0..20).collect::<Vec<_>>());
        let last = *seen.last().unwrap();
        seen.sort_unstable();
        assert_eq!(seen, (0..20).collect::<Vec<_>>());
        // 解除しても現在の曲は変わらず、以降は通常の並びに戻る
        q.toggle_shuffle();
        assert_eq!(q.next(), (last + 1) % 20);
    }

    #[test]
    fn remove_renumbers_and_keeps_position() {
        let mut q = Queue::new(4);
        q.select(2);
        // 前の曲を外しても現在の曲は同じ(番号は 2 → 1)
        assert_eq!(q.remove(0), Some(1));
        // 現在の曲を外すと次の曲へ
        assert_eq!(q.remove(1), Some(1));
        // 末尾の曲を外すと先頭へ。リピートなしなら終了
        assert_eq!(q.remove(1), Some(0));
        q.repeat = Repeat::Off;
        assert_eq!(q.remove(0), None);
        q.toggle_shuffle();
        q.toggle_shuffle();
    }

    #[test]
    fn remove_while_shuffled_keeps_every_other_track() {
        let mut q = Queue::new(10);
        q.toggle_shuffle();
        q.next();
        q.remove(4);
        let mut seen: Vec<_> = (0..9).map(|_| q.next()).collect();
        seen.sort_unstable();
        assert_eq!(seen, (0..9).collect::<Vec<_>>());
    }

    #[test]
    fn single_track() {
        let mut q = Queue::new(1);
        q.toggle_shuffle();
        assert_eq!(q.next(), 0);
        assert_eq!(q.prev(), 0);
    }
}
