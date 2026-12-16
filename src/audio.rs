//! rodio の薄いラッパー。

use std::{error::Error, fs::File, path::Path, time::Duration};

use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source};

/// PipeWireの既定値と同じ48kHzで出力し、rodioの簡易リサンプリングを避ける。
/// デバイスが対応していなければ rodio が別の設定に切り替える。
const SAMPLE_RATE: SampleRate = SampleRate::new(48_000).unwrap();

pub struct Audio {
    device: MixerDeviceSink,
    player: Option<Player>,
    duration: Option<Duration>,
    volume: u8,
}

impl Audio {
    pub fn new(volume: u8) -> Result<Self, Box<dyn Error>> {
        // 既定のエラーコールバックはstderrに書いて画面を壊すので黙らせる
        let mut device = DeviceSinkBuilder::from_default_device()?
            .with_sample_rate(SAMPLE_RATE)
            .with_error_callback(|_| {})
            .open_sink_or_fallback()?;
        device.log_on_drop(false);
        Ok(Self {
            device,
            player: None,
            duration: None,
            volume,
        })
    }

    pub fn play(&mut self, path: &Path) -> Result<(), Box<dyn Error>> {
        self.stop();
        let source = Decoder::try_from(File::open(path)?)?;
        self.duration = source.total_duration();
        let player = Player::connect_new(self.device.mixer());
        player.set_volume(gain(self.volume));
        player.append(source);
        self.player = Some(player);
        Ok(())
    }

    pub fn stop(&mut self) {
        // Player は drop 時に再生を止める
        self.player = None;
        self.duration = None;
    }

    pub fn toggle_pause(&self) {
        if let Some(p) = &self.player {
            if p.is_paused() { p.play() } else { p.pause() }
        }
    }

    pub fn is_playing(&self) -> bool {
        self.player.as_ref().is_some_and(|p| !p.is_paused())
    }

    /// 曲が最後まで再生されたか。
    pub fn finished(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.empty())
    }

    pub fn position(&self) -> Duration {
        self.player.as_ref().map_or(Duration::ZERO, |p| p.get_pos())
    }

    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    pub fn seek_by(&self, secs: i64) -> Result<(), Box<dyn Error>> {
        let Some(p) = &self.player else { return Ok(()) };
        let step = Duration::from_secs(secs.unsigned_abs());
        let target = if secs < 0 {
            p.get_pos().saturating_sub(step)
        } else {
            let t = p.get_pos() + step;
            self.duration.map_or(t, |d| t.min(d))
        };
        Ok(p.try_seek(target)?)
    }

    pub fn volume(&self) -> u8 {
        self.volume
    }

    pub fn change_volume(&mut self, delta: i8) {
        self.volume = self.volume.saturating_add_signed(delta).min(100);
        if let Some(p) = &self.player {
            p.set_volume(gain(self.volume));
        }
    }
}

/// 聴感に近づけるため音量は2乗カーブにする。
fn gain(volume: u8) -> f32 {
    (f32::from(volume) / 100.0).powi(2)
}
