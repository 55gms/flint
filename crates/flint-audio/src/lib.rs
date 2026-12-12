//! Flint audio: SWF sound formats, the codecs decoded in Rust (PCM, ADPCM,
//! Nellymoser), timeline-stream assembly and the backend trait the page
//! implements (WebAudio in flint-web). The player keeps the timing state
//! (which instances play, their positions and completion) itself, on its
//! own clock, so scripts see the same results with or without a backend.

pub mod decode;
mod nelly_tables;
pub mod nellymoser;
pub mod stream;

/// A sound registered with the backend.
pub type SoundHandle = u32;
/// A playing instance in the backend.
pub type InstanceId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    PcmNative,
    Adpcm,
    Mp3,
    PcmLe,
    Nellymoser16k,
    Nellymoser8k,
    Nellymoser,
    Speex,
    Unknown,
}

/// A DefineSound or SoundStreamHead format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundFormat {
    pub codec: Codec,
    /// Samples per second.
    pub rate: u32,
    pub is_16bit: bool,
    pub stereo: bool,
}

impl SoundFormat {
    /// From the SWF's format (0-15) and rate (0-3) fields.
    pub fn from_swf(format: u8, rate: u8, is_16bit: bool, stereo: bool) -> SoundFormat {
        let codec = match format {
            0 => Codec::PcmNative,
            1 => Codec::Adpcm,
            2 => Codec::Mp3,
            3 => Codec::PcmLe,
            4 => Codec::Nellymoser16k,
            5 => Codec::Nellymoser8k,
            6 => Codec::Nellymoser,
            11 => Codec::Speex,
            _ => Codec::Unknown,
        };
        let rate = match rate {
            0 => 5512,
            1 => 11025,
            2 => 22050,
            _ => 44100,
        };
        SoundFormat { codec, rate, is_16bit, stereo }
    }
}

/// Decoded samples, interleaved, in [-1, 1].
#[derive(Debug, Clone, Default)]
pub struct Pcm {
    pub rate: u32,
    pub channels: u8,
    pub samples: Vec<f32>,
}

impl Pcm {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
}

/// What the backend is given to play.
#[derive(Debug, Clone)]
pub enum Decodable {
    Pcm(Pcm),
    /// Raw MP3 frames (seek prefixes already stripped), for the page's
    /// decoder.
    Mp3(Vec<u8>),
    /// Nothing playable (an unsupported codec or bad data).
    Silent,
}

impl Decodable {
    /// An event sound (DefineSound data).
    pub fn event(format: &SoundFormat, data: &[u8]) -> Decodable {
        match format.codec {
            // DefineSound MP3 data opens with a 2-byte SeekSamples.
            Codec::Mp3 => Decodable::Mp3(data.get(2..).unwrap_or(&[]).to_vec()),
            _ => match decode::decode(format, data) {
                Some(p) if !p.samples.is_empty() => Decodable::Pcm(p),
                _ => Decodable::Silent,
            },
        }
    }
}

/// One envelope point: where (ms from the start) and the levels (0-1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvPoint {
    pub ms: f64,
    pub left: f32,
    pub right: f32,
}

/// How an instance plays.
#[derive(Debug, Clone, PartialEq)]
pub struct StartOpts {
    /// Where in the sound playback starts (and each loop restarts).
    pub in_ms: f64,
    /// Where each pass ends (`None`: the end of the sound).
    pub out_ms: Option<f64>,
    /// Passes, at least 1.
    pub loops: u32,
    pub envelope: Vec<EnvPoint>,
    /// 1 is full volume (it can exceed 1).
    pub volume: f32,
    /// -1 left, 0 centre, 1 right.
    pub pan: f32,
}

impl Default for StartOpts {
    fn default() -> Self {
        StartOpts { in_ms: 0.0, out_ms: None, loops: 1, envelope: Vec::new(), volume: 1.0, pan: 0.0 }
    }
}

/// The page's audio output. Registration may finish asynchronously (MP3
/// decoding in the browser); an instance started before its sound is
/// ready starts late, from the offset it would have reached.
pub trait AudioBackend {
    fn register_sound(&mut self, sound: Decodable) -> SoundHandle;
    fn start(&mut self, sound: SoundHandle, opts: &StartOpts) -> InstanceId;
    fn stop(&mut self, id: InstanceId);
    fn stop_all(&mut self);
    fn set_volume_pan(&mut self, id: InstanceId, volume: f32, pan: f32);
    /// Mutes or unmutes everything (the shell's mute button).
    fn set_muted(&mut self, _muted: bool) {}
}
