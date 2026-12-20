//! rodio の薄いラッパー。

use std::{
    error::Error,
    fs::File,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use rodio::{
    Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source, cpal::ErrorKind,
};

/// PipeWireの既定値と同じ48kHzで出力し、rodioの簡易リサンプリングを避ける。
/// デバイスが対応していなければ rodio が別の設定に切り替える。
const SAMPLE_RATE: SampleRate = SampleRate::new(48_000).unwrap();

pub struct Audio {
    device: MixerDeviceSink,
    /// 出力デバイスが外れて、開き直す必要があるか
    lost: Arc<AtomicBool>,
    player: Option<Player>,
    duration: Option<Duration>,
    volume: u8,
}

impl Audio {
    pub fn new(volume: u8) -> Result<Self, Box<dyn Error>> {
        let (device, lost) = open_device()?;
        Ok(Self {
            device,
            lost,
            player: None,
            duration: None,
            volume,
        })
    }

    pub fn disconnected(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    /// 出力デバイスが外れていたら、今の既定のデバイスを開き直す。
    pub fn reconnect(&mut self) -> Result<(), Box<dyn Error>> {
        if self.disconnected() {
            (self.device, self.lost) = open_device()?;
        }
        Ok(())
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
        // try_seek は再生スレッドの返事を待つので、止まっていると固まる
        if self.disconnected() {
            return Err("audio device disconnected".into());
        }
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

fn open_device() -> Result<(MixerDeviceSink, Arc<AtomicBool>), Box<dyn Error>> {
    let lost = Arc::new(AtomicBool::new(false));
    let flag = lost.clone();
    // 既定のエラーコールバックはstderrに書いて画面を壊すので置き換える
    let mut device = DeviceSinkBuilder::from_default_device()?
        .with_sample_rate(SAMPLE_RATE)
        .with_error_callback(move |e| {
            if matches!(
                e.kind(),
                ErrorKind::DeviceNotAvailable
                    | ErrorKind::HostUnavailable
                    | ErrorKind::StreamInvalidated
            ) {
                flag.store(true, Ordering::Relaxed);
            }
        })
        .open_sink_or_fallback()?;
    device.log_on_drop(false);
    Ok((device, lost))
}

/// 聴感に近づけるため音量は2乗カーブにする。
fn gain(volume: u8) -> f32 {
    (f32::from(volume) / 100.0).powi(2)
}
