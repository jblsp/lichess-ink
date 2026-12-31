//! Private preview protocol. A length-prefixed JSON message precedes the raw
//! premultiplied RGBA bytes of each patch in order. Bump MAGIC on incompatible changes.
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::time::Duration;
pub const MAX_HEIGHT: usize = 4096;
pub const WIDTH_RANGE: std::ops::RangeInclusive<usize> = 320..=MAX_HEIGHT - 1;

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub enum Work {
    Input,
    Cold,
    Board,
    Drag,
    FirstPromotion,
    Promotion,
    Copy,
}
#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Samples {
    pub workloads: [(Work, Duration); 7],
    pub overshoot: Duration,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Panel {
    Monochrome,
    Color,
}
impl Panel {
    pub fn supports_color(self) -> bool {
        self == Self::Color
    }
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Custom,
    Libra2,
    Colour,
    Clara,
    Sage,
}
pub const DEVICES: [Device; 5] = [
    Device::Custom,
    Device::Clara,
    Device::Libra2,
    Device::Colour,
    Device::Sage,
];
impl Device {
    pub fn spec(self, custom: (usize, usize)) -> (&'static str, usize, usize) {
        match self {
            Self::Custom => ("Custom", custom.0, custom.1),
            Self::Libra2 => ("Libra 2", 1264, 1680),
            Self::Colour => ("Libra Colour", 1264, 1680),
            Self::Clara => ("Clara BW", 1072, 1448),
            Self::Sage => ("Sage", 1440, 1920),
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Native,
    Libra2,
    Colour,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub struct Performance {
    pub clock_mhz: u16,
    pub workers: usize,
    pub fps: u64,
    pub input: u64,
}

impl Performance {
    // One extra 10 MHz stop past 2000 MHz removes the CPU budget entirely.
    pub const UNLIMITED: u16 = 2010;
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
pub struct EInk {
    pub partial: u64,
    pub full: u64,
    pub ghost: u8,
    pub levels: u16,
    pub panel: Panel,
    pub interval: u16,
    pub flash: bool,
}

impl Preset {
    pub fn performance(self) -> Performance {
        let (clock_mhz, workers, fps) = match self {
            Self::Native => (Performance::UNLIMITED, 1, 0),
            Self::Libra2 => (1000, 1, 4),
            Self::Colour => (2000, 2, 4),
        };
        Performance {
            clock_mhz,
            workers,
            fps,
            input: 0,
        }
    }

    pub fn eink(self) -> EInk {
        let native = self == Self::Native;
        EInk {
            partial: if native { 0 } else { 300 },
            full: if native { 0 } else { 1000 },
            ghost: match self {
                Self::Native => 0,
                Self::Libra2 => 8,
                Self::Colour => 10,
            },
            levels: if native { 256 } else { 16 },
            panel: if self == Self::Libra2 {
                Panel::Monochrome
            } else {
                Panel::Color
            },
            interval: if native { 0 } else { 3 },
            flash: false,
        }
    }
}

impl Default for Performance {
    fn default() -> Self {
        Preset::Native.performance()
    }
}
impl Default for EInk {
    fn default() -> Self {
        Preset::Native.eink()
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub device: Device,
    pub custom: (usize, usize),
    pub status: bool,
    pub clock: bool,
    pub levels: [Option<u8>; 3],
    pub offline: bool,
    pub performance: Performance,
    pub eink: EInk,
    pub highlight: bool,
    pub chart: bool,
    pub animate: bool,
    pub paused: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            device: Device::Custom,
            custom: (1264, 1680),
            status: true,
            clock: true,
            levels: [Some(75), Some(90), Some(87)],
            offline: false,
            performance: Performance::default(),
            eink: EInk::default(),
            highlight: false,
            chart: false,
            animate: false,
            paused: false,
        }
    }
}
#[derive(Serialize, Deserialize)]
pub enum Input {
    Move([f32; 2]),
    Button([f32; 2], bool),
    Gone,
    Arrow(bool),
    Escape,
    Mock(bool),
    Clean,
    Export,
}
#[derive(Serialize, Deserialize)]
pub struct Request {
    pub settings: Settings,
    pub size: [f32; 2],
    pub events: Vec<Input>,
    pub focused: bool,
    pub samples: Option<Samples>,
    pub revision: u64,
}
#[derive(Serialize, Deserialize, Default)]
pub struct Frame {
    pub free: Vec<u64>,
    pub samples: Option<Samples>,
    pub revision: u64,
    pub patches: Vec<Patch>,
    pub images: Vec<Image>,
    pub flash: Option<[f32; 4]>,
    pub grip: Option<[f32; 4]>,
    pub message: Option<String>,
    pub log: Vec<String>,
    pub signed_in: bool,
    pub exporting: bool,
    pub quit: bool,
    pub stats: Vec<String>,
    pub intervals: Vec<f32>,
    pub resolution: Option<(Device, (usize, usize))>,
    pub calibration: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Patch {
    pub id: u64,
    pub size: [usize; 2],
    pub pos: Option<[usize; 2]>,
}
#[derive(Serialize, Deserialize, PartialEq)]
pub struct Image {
    pub id: u64,
    pub rect: [f32; 4],
    pub clip: [f32; 4],
}
const MAGIC: [u8; 4] = *b"INK1";
pub fn send(w: &mut impl Write, msg: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(msg)?;
    w.write_all(&MAGIC)?;
    w.write_all(&(bytes.len() as u32).to_le_bytes())?;
    w.write_all(&bytes)
}
pub fn read<T: serde::de::DeserializeOwned>(r: &mut impl Read) -> io::Result<T> {
    let mut header = [0; 8];
    r.read_exact(&mut header)?;
    let n = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    if header[..4] != MAGIC || n > 1024 * 1024 {
        return Err(io::Error::other(
            "Incompatible preview protocol. Relaunch Developer Tools.",
        ));
    }
    let mut bytes = vec![0; n];
    r.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}
#[test]
fn rejects_invalid_header() {
    assert!(read::<Frame>(&mut &b"INK0abcd"[..]).is_err());
}
