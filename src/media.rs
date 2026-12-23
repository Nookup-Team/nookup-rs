//! Sounds and videos. Files and addresses are read with ffmpeg, which must be installed next to the bot.
use std::{path::PathBuf, process::Stdio};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdout, Command},
    sync::mpsc,
};
use unsafe_libopus as opus;

use crate::{Error, Result};

/// Samples per second of every sound: 48,000, on one channel.
pub const SAMPLE_RATE: u32 = 48_000;
/// Samples sent every 20 milliseconds.
pub const FRAME: usize = 960;

/// A sound to play in a call.
///
/// `call.play("song.mp3")` is enough for a file. Use [`Audio::url`] for a link given by someone: it never reads the disk.
pub struct Audio(pub(crate) Source);

pub(crate) enum Source {
    File(PathBuf),
    Url(String),
    Samples(Vec<i16>),
    Stream(mpsc::Receiver<Vec<i16>>),
}

impl Audio {
    /// Any sound or video file that ffmpeg can read.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Audio(Source::File(path.into()))
    }
    /// A direct link to a sound, or an online radio.
    pub fn url(url: impl Into<String>) -> Self {
        Audio(Source::Url(url.into()))
    }
    /// Samples made by the bot: 48,000 per second, one channel, 16 bits.
    pub fn samples(samples: impl Into<Vec<i16>>) -> Self {
        Audio(Source::Samples(samples.into()))
    }
    /// Samples received little by little, for example from a synthetic voice. The sound ends when the sender is dropped.
    pub fn stream(samples: mpsc::Receiver<Vec<i16>>) -> Self {
        Audio(Source::Stream(samples))
    }
}
impl From<&str> for Audio {
    fn from(s: &str) -> Self {
        if s.starts_with("https://") || s.starts_with("http://") { Audio::url(s) } else { Audio::file(s) }
    }
}
impl From<String> for Audio {
    fn from(s: String) -> Self {
        s.as_str().into()
    }
}
impl From<PathBuf> for Audio {
    fn from(p: PathBuf) -> Self {
        Audio::file(p)
    }
}

fn ffmpeg() -> Command {
    let mut c = Command::new(std::env::var("NOOKUP_FFMPEG").unwrap_or("ffmpeg".into()));
    c.args(["-hide_banner", "-loglevel", "error", "-nostdin"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    c
}
fn launch(mut c: Command) -> Result<Child> {
    c.spawn().map_err(|e| {
        Error::Media(if e.kind() == std::io::ErrorKind::NotFound { "ffmpeg was not found. Install it, or give its path in the NOOKUP_FFMPEG variable.".into() } else { format!("ffmpeg could not start: {e}") })
    })
}
/// `-i` with only the protocols this kind of source needs: a link can never open a local file.
fn input(c: &mut Command, s: &Source) -> Result {
    match s {
        Source::File(p) => {
            if !p.exists() {
                return Err(Error::Media(format!("{}: file not found", p.display())));
            }
            let mut name = std::ffi::OsString::from("file:");
            name.push(p);
            c.args(["-protocol_whitelist", "file"]).arg("-i").arg(name);
        }
        Source::Url(u) => {
            if !(u.starts_with("https://") || u.starts_with("http://")) {
                return Err(Error::Media("A link must start with https:// or http://".into()));
            }
            c.args(["-protocol_whitelist", "http,https,tcp,tls,crypto,httpproxy", "-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "5", "-i", u]);
        }
        _ => {}
    }
    Ok(())
}
async fn complaint(child: &mut Child) -> Error {
    let mut text = String::new();
    if let Some(e) = child.stderr.take() {
        let _ = e.take(4000).read_to_string(&mut text).await;
    }
    Error::Media(format!("ffmpeg could not read this source. {}", text.lines().last().unwrap_or("It contains nothing to play.")))
}

/// Gives a sound 20 milliseconds at a time.
pub(crate) enum Pcm {
    Ffmpeg { child: Child, out: ChildStdout, started: bool },
    Samples { all: Vec<i16>, at: usize },
    Stream { from: mpsc::Receiver<Vec<i16>>, rest: Vec<i16> },
}
impl Pcm {
    pub fn open(a: Audio) -> Result<Pcm> {
        Ok(match a.0 {
            Source::Samples(all) => Pcm::Samples { all, at: 0 },
            Source::Stream(from) => Pcm::Stream { from, rest: Vec::new() },
            s => {
                let mut c = ffmpeg();
                input(&mut c, &s)?;
                c.args(["-vn", "-ac", "1", "-ar", "48000", "-f", "s16le", "pipe:1"]);
                let mut child = launch(c)?;
                Pcm::Ffmpeg { out: child.stdout.take().expect("piped"), child, started: false }
            }
        })
    }
    /// The next frame, completed with silence at the end; `None` once finished.
    pub async fn next(&mut self) -> Result<Option<Vec<i16>>> {
        let mut f = match self {
            Pcm::Samples { all, at } => {
                let f = all[*at..(*at + FRAME).min(all.len())].to_vec();
                *at += f.len();
                f
            }
            Pcm::Stream { from, rest } => {
                while rest.len() < FRAME {
                    match from.recv().await {
                        Some(s) => rest.extend(s),
                        None => break,
                    }
                }
                rest.drain(..FRAME.min(rest.len())).collect()
            }
            Pcm::Ffmpeg { child, out, started } => {
                let mut b = vec![0u8; FRAME * 2];
                let mut n = 0;
                while n < b.len() {
                    match out.read(&mut b[n..]).await? {
                        0 => break,
                        k => n += k,
                    }
                }
                if n == 0 && !*started {
                    return Err(complaint(child).await);
                }
                *started = true;
                b[..n].chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]])).collect()
            }
        };
        if f.is_empty() {
            return Ok(None);
        }
        f.resize(FRAME, 0);
        Ok(Some(f))
    }
}

/// Loudness written in front of each sound, on the same scale as the app.
pub(crate) fn level(f: &[i16]) -> u8 {
    let mean = f.iter().map(|s| (*s as f32 / 32768.0).powi(2)).sum::<f32>() / f.len().max(1) as f32;
    ((20.0 * (mean.sqrt() + 1e-6).log10() + 60.0) * 4.25).round().clamp(0.0, 255.0) as u8
}

pub(crate) struct Encoder(*mut opus::OpusEncoder);
// SAFETY: the pointer is owned by this value alone, and used through `&mut self`.
unsafe impl Send for Encoder {}
impl Encoder {
    pub fn new(bitrate: i32) -> Result<Encoder> {
        let mut e = 0;
        // SAFETY: valid constants; the result is checked before use.
        let p = unsafe { opus::opus_encoder_create(SAMPLE_RATE as i32, 1, opus::OPUS_APPLICATION_AUDIO, &mut e) };
        if p.is_null() || e != 0 {
            return Err(Error::Media("The sound encoder could not start.".into()));
        }
        // SAFETY: `p` was just created.
        unsafe { opus::opus_encoder_ctl!(p, opus::OPUS_SET_BITRATE_REQUEST, bitrate) };
        Ok(Encoder(p))
    }
    pub fn encode(&mut self, f: &[i16]) -> Vec<u8> {
        assert_eq!(f.len(), FRAME);
        let mut out = vec![0u8; 1400];
        // SAFETY: both buffers have the sizes given.
        let n = unsafe { opus::opus_encode(self.0, f.as_ptr(), FRAME as i32, out.as_mut_ptr(), out.len() as i32) };
        out.truncate(n.max(0) as usize);
        out
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: created by `new`, destroyed once.
        unsafe { opus::opus_encoder_destroy(self.0) }
    }
}

pub(crate) struct Decoder(*mut opus::OpusDecoder);
// SAFETY: same as `Encoder`.
unsafe impl Send for Decoder {}
impl Decoder {
    pub fn new() -> Option<Decoder> {
        let mut e = 0;
        // SAFETY: valid constants; the result is checked before use.
        let p = unsafe { opus::opus_decoder_create(SAMPLE_RATE as i32, 1, &mut e) };
        (!p.is_null() && e == 0).then_some(Decoder(p))
    }
    pub fn decode(&mut self, data: &[u8]) -> Option<Vec<i16>> {
        let mut out = vec![0i16; 5760];
        // SAFETY: both buffers have the sizes given; 5760 samples is the longest possible packet.
        let n = unsafe { opus::opus_decode(self.0, data.as_ptr(), data.len() as i32, out.as_mut_ptr(), out.len() as i32, 0) };
        (n > 0).then(|| {
            out.truncate(n as usize);
            out
        })
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: created by `new`, destroyed once.
        unsafe { opus::opus_decoder_destroy(self.0) }
    }
}

/// Something to show in a call as a shared screen.
pub struct Video {
    pub(crate) source: VideoSource,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) fps: u32,
    pub(crate) kbps: u32,
}
pub(crate) enum VideoSource {
    Media(Source),
    Screen,
    Pictures(mpsc::Receiver<Vec<u8>>),
}
impl Video {
    fn new(source: VideoSource) -> Self {
        Video { source, width: 1280, height: 720, fps: 30, kbps: 2500 }
    }
    /// A video file, with its sound.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Video::new(VideoSource::Media(Source::File(path.into())))
    }
    /// A direct link to a video, with its sound.
    pub fn url(url: impl Into<String>) -> Self {
        Video::new(VideoSource::Media(Source::Url(url.into())))
    }
    /// The screen of the machine that runs the bot.
    pub fn screen() -> Self {
        Video::new(VideoSource::Screen)
    }
    /// Pictures drawn by the bot, in RGBA (`width * height * 4` bytes each). The sharing ends when the sender is dropped.
    pub fn pictures(width: u32, height: u32, fps: u32, pictures: mpsc::Receiver<Vec<u8>>) -> Self {
        Video { width, height, fps, ..Video::new(VideoSource::Pictures(pictures)) }
    }
    /// 1280 × 720 unless told otherwise. The picture keeps its proportions.
    pub fn size(mut self, width: u32, height: u32) -> Self {
        (self.width, self.height) = (width.clamp(64, 1920) & !1, height.clamp(64, 1920) & !1);
        self
    }
    pub fn fps(mut self, fps: u32) -> Self {
        self.fps = fps.clamp(1, 60);
        self
    }
    /// Kilobits per second, 2,500 unless told otherwise.
    pub fn bitrate(mut self, kbps: u32) -> Self {
        self.kbps = kbps.clamp(100, 8000);
        self
    }
    /// The sound of the same source.
    pub(crate) fn sound(&self) -> Option<Audio> {
        match &self.source {
            VideoSource::Media(Source::File(p)) => Some(Audio::file(p.clone())),
            VideoSource::Media(Source::Url(u)) => Some(Audio::url(u.clone())),
            _ => None,
        }
    }
}
impl From<&str> for Video {
    fn from(s: &str) -> Self {
        if s.starts_with("https://") || s.starts_with("http://") { Video::url(s) } else { Video::file(s) }
    }
}
impl From<String> for Video {
    fn from(s: String) -> Self {
        s.as_str().into()
    }
}
impl From<PathBuf> for Video {
    fn from(p: PathBuf) -> Self {
        Video::file(p)
    }
}

/// Encoded pictures (VP8), read from ffmpeg.
pub(crate) struct Vp8 {
    child: Child,
    out: ChildStdout,
    rate: f64,
}
pub(crate) struct Picture {
    pub seconds: f64,
    pub key: bool,
    pub data: Vec<u8>,
}
impl Vp8 {
    pub async fn open(v: Video) -> Result<Vp8> {
        let (w, h, fps) = (v.width & !1, v.height & !1, v.fps);
        let mut c = ffmpeg();
        let mut pictures = None;
        match v.source {
            VideoSource::Media(s) => input(&mut c, &s)?,
            VideoSource::Screen => {
                let rate = fps.to_string();
                if cfg!(target_os = "windows") {
                    c.args(["-f", "gdigrab", "-framerate", &rate, "-i", "desktop"]);
                } else if cfg!(target_os = "macos") {
                    c.args(["-f", "avfoundation", "-framerate", &rate, "-i", "Capture screen 0:none"]);
                } else {
                    c.args(["-f", "x11grab", "-framerate", &rate, "-i", &std::env::var("DISPLAY").map_err(|_| Error::Media("This machine has no screen (DISPLAY is not set).".into()))?]);
                }
            }
            VideoSource::Pictures(p) => {
                c.args(["-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", v.width, v.height), "-r", &fps.to_string(), "-i", "pipe:0"]).stdin(Stdio::piped());
                pictures = Some(p);
            }
        }
        let rate = format!("{}k", v.kbps);
        c.args(["-an", "-vf", &format!("fps={fps},scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,format=yuv420p")])
            // A full picture every two seconds: someone who starts watching never waits longer.
            .args(["-c:v", "libvpx", "-deadline", "realtime", "-cpu-used", "8", "-lag-in-frames", "0", "-auto-alt-ref", "0", "-g", &(fps * 2).to_string()])
            .args(["-b:v", &rate, "-maxrate", &rate, "-bufsize", &rate, "-threads", "4", "-flush_packets", "1", "-f", "ivf", "pipe:1"]);
        let mut child = launch(c)?;
        if let (Some(mut from), Some(mut to)) = (pictures, child.stdin.take()) {
            let size = v.width as usize * v.height as usize * 4;
            tokio::spawn(async move {
                while let Some(p) = from.recv().await {
                    if p.len() == size && to.write_all(&p).await.is_err() {
                        break;
                    }
                }
            });
        }
        let mut out = child.stdout.take().expect("piped");
        let mut head = [0u8; 32];
        if out.read_exact(&mut head).await.is_err() || &head[..4] != b"DKIF" {
            return Err(complaint(&mut child).await);
        }
        let n = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]) as f64;
        Ok(Vp8 { child, out, rate: n(20).max(1.0) / n(16).max(1.0) })
    }
    pub async fn next(&mut self) -> Option<Picture> {
        let mut h = [0u8; 12];
        self.out.read_exact(&mut h).await.ok()?;
        let mut data = vec![0u8; u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize];
        self.out.read_exact(&mut data).await.ok()?;
        let pts = u64::from_le_bytes(h[4..12].try_into().expect("8 bytes"));
        Some(Picture { seconds: pts as f64 * self.rate, key: data.first().is_some_and(|b| b & 1 == 0), data })
    }
    pub async fn stop(mut self) {
        let _ = self.child.kill().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_survives_encoding() {
        let tone: Vec<i16> = (0..FRAME * 10).map(|i| ((i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 12000.0) as i16).collect();
        let (mut e, mut d) = (Encoder::new(64_000).unwrap(), Decoder::new().unwrap());
        let mut last = Vec::new();
        for f in tone.chunks(FRAME) {
            last = d.decode(&e.encode(f)).unwrap();
        }
        assert_eq!(last.len(), FRAME);
        assert!(level(&last).abs_diff(level(&tone[..FRAME])) < 12, "{} {}", level(&last), level(&tone[..FRAME]));
        assert_eq!(level(&[0; FRAME]), 0);
    }

    #[test]
    fn a_link_never_reads_the_disk() {
        assert!(input(&mut ffmpeg(), &Source::Url("/etc/passwd".into())).is_err());
        assert!(input(&mut ffmpeg(), &Source::Url("file:///etc/passwd".into())).is_err());
    }
}
