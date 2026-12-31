use super::*;
use crate::{DecodedFrame, EncodedFrame};
use neardesk_capture::CapturedFrame;
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

fn resolve_binary(name: &str) -> PathBuf {
    let override_path =
        std::env::var_os(format!("NEARDESK_{}", name.to_ascii_uppercase())).map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&path).filter(|p| !p.as_os_str().is_empty());
    let fallback = if cfg!(target_os = "macos") {
        &["/opt/homebrew/bin", "/usr/local/bin"][..]
    } else {
        &[]
    };
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    find_binary(&file, override_path, dirs, fallback, |p| {
        let Ok(meta) = p.metadata() else { return false };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                return false;
            }
        }
        meta.is_file()
    })
    .unwrap_or_else(|| PathBuf::from(file))
}

fn find_binary(
    file: &str,
    override_path: Option<PathBuf>,
    dirs: impl Iterator<Item = PathBuf>,
    fallback: &[&str],
    available: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    override_path
        .into_iter()
        .chain(
            dirs.chain(fallback.iter().map(PathBuf::from))
                .map(|d| d.join(file)),
        )
        .find(|p| available(p))
}

#[test]
fn binary_precedence_and_fallback() {
    for file in ["ffmpeg", "ffprobe"] {
        let paths = [
            "/custom",
            "/path1",
            "/path2",
            "/opt/homebrew/bin",
            "/usr/local/bin",
        ]
        .map(|dir| Path::new(dir).join(file));
        for i in 0..=paths.len() {
            let result = find_binary(
                file,
                Some(paths[0].clone()),
                ["/path1", "/path2"].into_iter().map(PathBuf::from),
                &["/opt/homebrew/bin", "/usr/local/bin"],
                |p| paths[i..].iter().any(|x| x == p),
            );
            assert_eq!(result.as_ref(), paths.get(i));
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Device {
    Vaapi(u16),
    Nvidia,
    Apple,
    Reference,
}

fn run(mut cmd: Command, bytes: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let output = child.stdout.take()?;
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || input.write_all(bytes));
        let reader = scope.spawn(move || {
            let mut out = vec![];
            output.take(limit as u64 + 1).read_to_end(&mut out).ok()?;
            (!out.is_empty() && out.len() <= limit).then_some(out)
        });
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        return None;
                    }
                    break;
                }
                Ok(None) if start.elapsed() < Duration::from_secs(4) => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        writer.join().ok()?.ok()?;
        reader.join().ok()?
    })
}

// Independent bounded reader and writer per child. The caller can kill a hung child even if
// its stdin or stdout blocks. FFmpeg's framecrc tee reports one packet size
// per access unit before the elementary stream is flushed to stdout.
struct Pipe {
    child: std::process::Child,
    tx: mpsc::SyncSender<std::sync::Arc<Vec<u8>>>,
    rx: mpsc::Receiver<Vec<u8>>,
    written: mpsc::Receiver<()>,
}
impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Pipe {
    fn start(mut cmd: Command, decoded_size: Option<usize>) -> Option<Self> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if decoded_size.is_some() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .spawn()
            .ok()?;
        let mut input = child.stdin.take()?;
        let mut output = child.stdout.take()?;
        let mut meta = child.stderr.take().map(BufReader::new);
        let (tx, requests) = mpsc::sync_channel::<std::sync::Arc<Vec<u8>>>(1);
        let (ack, written) = mpsc::sync_channel(1);
        let (results, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || -> Option<()> {
            for bytes in requests {
                input.write_all(&bytes).ok()?;
                ack.send(()).ok()?;
            }
            Some(())
        });
        std::thread::spawn(move || -> Option<()> {
            loop {
                let size = if let Some(lines) = meta.as_mut() {
                    loop {
                        let mut line = String::new();
                        if lines.read_line(&mut line).ok()? == 0 {
                            return None;
                        }
                        if line.starts_with('#') {
                            continue;
                        }
                        let n = line.split(',').nth(4)?.trim().parse::<usize>().ok()?;
                        if !(1..=neardesk_protocol::MAX_VIDEO_FRAME_BYTES).contains(&n) {
                            return None;
                        }
                        break n;
                    }
                } else {
                    decoded_size?
                };
                let mut packet = vec![0; size];
                output.read_exact(&mut packet).ok()?;
                results.send(packet).ok()?;
            }
        });
        Some(Self {
            child,
            tx,
            rx,
            written,
        })
    }
    fn exchange(slot: &mut Option<Self>, bytes: std::sync::Arc<Vec<u8>>) -> Option<Vec<u8>> {
        let pipe = slot.as_ref()?;
        let deadline = Instant::now() + Duration::from_secs(4);
        let remaining = || deadline.saturating_duration_since(Instant::now());
        let result = pipe
            .tx
            .try_send(bytes)
            .ok()
            .and_then(|_| pipe.written.recv_timeout(remaining()).ok())
            .and_then(|_| pipe.rx.recv_timeout(remaining()).ok());
        if result.is_none() {
            *slot = None;
        }
        result
    }
}

fn random_access(data: &[u8], kind: CodecKind) -> bool {
    data.windows(4).any(|w| {
        w[..3] == [0, 0, 1]
            && match kind {
                CodecKind::H264 => w[3] & 31 == 5,
                CodecKind::Hevc => matches!((w[3] >> 1) & 63, 16..=21),
            }
    })
}
pub(super) struct Codec {
    profile: Profile,
    device: Device,
    cfg: EncoderConfig,
    seq: u64,
    pipe: Option<Pipe>,
}
impl Codec {
    pub(super) fn new(profile: Profile, device: Device, cfg: EncoderConfig) -> Self {
        Self {
            profile,
            device,
            cfg,
            seq: 0,
            pipe: None,
        }
    }
    fn format(&self) -> (&'static str, &'static str) {
        (
            if self.profile.0 == CodecKind::Hevc {
                "hevc"
            } else {
                "h264"
            },
            if self.profile.1 == PixelFormat::Yuv444 {
                "yuv444p"
            } else {
                "nv12"
            },
        )
    }
    fn command(&self) -> Command {
        let mut c = Command::new(resolve_binary("ffmpeg"));
        c.args([
            "-v",
            "error",
            "-nostdin",
            "-xerror",
            "-threads",
            "1",
            "-filter_threads",
            "3",
        ]);
        if let Device::Vaapi(id) = self.device {
            c.arg("-vaapi_device")
                .arg(crate::setting!("DRI").unwrap_or_else(|_| format!("/dev/dri/renderD{id}")));
        }
        c
    }
    fn compress(&mut self, raw: std::sync::Arc<Vec<u8>>) -> Option<Vec<u8>> {
        if self.pipe.is_some() {
            return Pipe::exchange(&mut self.pipe, raw);
        }
        let c = self.encoder_command();
        self.pipe = Some(Pipe::start(c, None)?);
        Pipe::exchange(&mut self.pipe, raw)
    }
    fn encoder_command(&self) -> Command {
        let (codec, pix) = self.format();
        let mut c = self.command();
        c.args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-s",
            &format!("{}x{}", self.cfg.width, self.cfg.height),
            "-r",
            &self.cfg.target_fps.to_string(),
            "-i",
            "pipe:0",
            "-bf",
            "0",
            "-g",
            "120",
            "-colorspace",
            "bt709",
            "-color_range",
            "tv",
            "-b:v",
            &self.cfg.bitrate_bps.to_string(),
        ]);
        if codec == "h264" && pix == "nv12" {
            let baseline = if matches!(self.device, Device::Vaapi(_)) {
                "constrained_baseline"
            } else {
                "baseline"
            };
            c.args(["-profile:v", baseline]);
        }
        if matches!(self.device, Device::Reference) && codec == "hevc" {
            c.args(["-x265-params", "log-level=error:pools=none"]);
        }
        let upload = if matches!(self.device, Device::Vaapi(_)) {
            ",hwupload"
        } else {
            ""
        };
        c.args([
            "-vf",
            &format!("scale=out_color_matrix=bt709:out_range=tv,format={pix}{upload}"),
        ]);
        match self.device {
            Device::Vaapi(_) => c.args(["-async_depth", "1", "-c:v", &format!("{codec}_vaapi")]),
            Device::Apple => c.args([
                "-c:v",
                &format!("{codec}_videotoolbox"),
                "-allow_sw",
                "0",
                "-realtime",
                "1",
                "-maxrate",
                &self.cfg.bitrate_bps.to_string(),
                "-bufsize",
                &(self.cfg.bitrate_bps / 2).to_string(),
            ]),
            Device::Nvidia => c.args([
                "-c:v",
                &format!("{codec}_nvenc"),
                "-tune",
                "ull",
                "-zerolatency",
                "1",
            ]),
            Device::Reference => c.args([
                "-c:v",
                if codec == "hevc" {
                    "libx265"
                } else {
                    "libx264"
                },
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-threads",
                "1",
            ]),
        };
        c.args([
            "-map",
            "0:v",
            "-f",
            "tee",
            &format!("[f=framecrc:flush_packets=1]pipe:2|[f={codec}:flush_packets=1]pipe:1"),
        ]);
        c
    }
    fn decoder_command(&self) -> Command {
        let (codec, pix) = self.format();
        let mut c = self.command();
        c.args([
            "-flags",
            "low_delay",
            "-probesize",
            "32",
            "-analyzeduration",
            "1",
        ]);
        let accel = match self.device {
            Device::Vaapi(_) => "vaapi",
            Device::Nvidia => "cuda",
            Device::Apple => "videotoolbox",
            Device::Reference => "",
        };
        if !accel.is_empty() {
            c.args([
                "-hwaccel",
                accel,
                "-hwaccel_output_format",
                if accel == "videotoolbox" {
                    "videotoolbox_vld"
                } else {
                    accel
                },
            ]);
        }
        c.args(["-f", codec, "-i", "pipe:0"]);
        let crop = format!("crop={}:{}:0:0", self.cfg.width, self.cfg.height);
        let filter = if !accel.is_empty() {
            format!("hwdownload,format={pix},{crop}")
        } else {
            format!("format={pix},{crop}")
        };
        c.args([
            "-vf",
            &filter,
            "-threads",
            "1",
            "-pix_fmt",
            pix,
            "-flush_packets",
            "1",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        c
    }
    fn expand(&mut self, data: &[u8], size: usize) -> Option<Vec<u8>> {
        // An AUD ends this AU in the parser. A local filler NAL spans FFmpeg's
        // 32 KiB AVIO read buffer, so no future video frame is needed at idle.
        let mut bytes = Vec::with_capacity(data.len() + 32800);
        bytes.extend_from_slice(data);
        bytes.extend_from_slice(match self.profile.0 {
            CodecKind::Hevc => &[0, 0, 1, 70, 1, 0x50, 0, 0, 1, 76, 1],
            CodecKind::H264 => &[0, 0, 1, 9, 0xf0, 0, 0, 1, 12],
        });
        bytes.resize(bytes.len() + 32768, 255);
        bytes.push(128);
        if self.pipe.is_some() {
            return Pipe::exchange(&mut self.pipe, bytes.into());
        }
        let c = self.decoder_command();
        self.pipe = Some(Pipe::start(c, Some(size))?);
        Pipe::exchange(&mut self.pipe, bytes.into())
    }
}

impl VideoEncoder for Codec {
    fn codec_kind(&self) -> CodecKind {
        self.profile.0
    }
    fn pixel_format(&self) -> PixelFormat {
        self.profile.1
    }
    fn keyframe_restarts_pipeline(&self) -> bool {
        true
    }
    fn request_keyframe(&mut self) {
        self.pipe = None;
    }
    fn set_bitrate_bps(&mut self, bps: u32) -> Result<(), CodecError> {
        if self.cfg.bitrate_bps != bps {
            self.pipe = None;
            self.cfg.bitrate_bps = bps;
        }
        Ok(())
    }
    fn encode(&mut self, f: &CapturedFrame) -> Result<Option<EncodedFrame>, CodecError> {
        let (w, h) = (f.width as usize, f.height as usize);
        if f.pixel_format != PixelFormat::Bgra
            || f.data.len() != w * h * 4
            || (f.width, f.height) != (self.cfg.width, self.cfg.height)
        {
            return Err(CodecError::Encode("unexpected capture format".into()));
        }
        let data = self
            .compress(f.data.clone())
            .ok_or_else(|| CodecError::Encode(format!("{:?} encoder failed", self.device)))?;
        let seq = self.seq;
        self.seq += 1;
        Ok(Some(EncodedFrame {
            seq,
            timestamp_us: f.timestamp_us,
            width: f.width,
            height: f.height,
            codec: self.profile.0,
            pixel_format: self.profile.1,
            is_keyframe: random_access(&data, self.profile.0),
            data,
        }))
    }
}

impl VideoDecoder for Codec {
    fn backend(&self) -> &'static str {
        match self.device {
            Device::Vaapi(_) => "FFmpeg VAAPI",
            Device::Apple => "FFmpeg VideoToolbox",
            Device::Nvidia => "FFmpeg CUDA",
            Device::Reference => "FFmpeg CPU",
        }
    }
    fn codec_kind(&self) -> CodecKind {
        self.profile.0
    }
    fn decode(&mut self, f: &EncodedFrame) -> Result<Option<DecodedFrame>, CodecError> {
        let n = f.width as usize * f.height as usize;
        let planar = self.profile.1 == PixelFormat::Yuv444;
        if n > 3840 * 2160 || (f.codec, f.pixel_format) != self.profile {
            return Err(CodecError::Decode("invalid profile".into()));
        }
        if (self.cfg.width, self.cfg.height) != (f.width, f.height) {
            self.cfg.width = f.width;
            self.cfg.height = f.height;
            self.pipe = None;
        }
        if self.pipe.is_none() && !f.is_keyframe {
            return Err(CodecError::Decode("missing IDR".into()));
        }
        let mut y = self
            .expand(&f.data, if planar { n * 3 } else { n * 3 / 2 })
            .ok_or_else(|| CodecError::Decode(format!("{:?} decoder failed", self.device)))?;
        let mut chroma = y.split_off(n);
        let (uv_plane, u_plane, v_plane) = if planar {
            let v = chroma.split_off(n);
            (vec![], chroma, v)
        } else {
            (chroma, vec![], vec![])
        };
        Ok(Some(DecodedFrame {
            seq: f.seq,
            timestamp_us: f.timestamp_us,
            width: f.width,
            height: f.height,
            pixel_format: self.profile.1,
            color_space: self.cfg.color_space,
            y_plane: y,
            uv_plane,
            u_plane,
            v_plane,
        }))
    }
}

fn matches_stream_probe(output: &str, width: u32, height: u32, expected_pix: &str) -> bool {
    let mut got_width = None;
    let mut got_height = None;
    let mut got_pix = None;
    for line in output.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "width" if got_width.is_none() => got_width = value.parse::<u32>().ok(),
            "height" if got_height.is_none() => got_height = value.parse::<u32>().ok(),
            "pix_fmt" if got_pix.is_none() => got_pix = Some(value),
            _ => {}
        }
    }
    got_width == Some(width) && got_height == Some(height) && got_pix == Some(expected_pix)
}

fn solid_bgra_frame(w: u32, h: u32, bgra: [u8; 4]) -> std::sync::Arc<Vec<u8>> {
    let pixels = (w as usize) * (h as usize);
    let mut buf = Vec::with_capacity(pixels * 4);
    for _ in 0..pixels {
        buf.extend_from_slice(&bgra);
    }
    buf.into()
}

fn mean_u8(slice: &[u8]) -> u32 {
    if slice.is_empty() {
        return 0;
    }
    let sum: u64 = slice.iter().map(|&b| u64::from(b)).sum();
    (sum / slice.len() as u64) as u32
}

fn probe_frame_aligned(raw: &[u8], w: u32, h: u32, planar: bool, bright: bool) -> bool {
    let (w, h) = (w as usize, h as usize);
    let n = w * h;
    let expected_len = if planar { n * 3 } else { n * 3 / 2 };
    if raw.len() != expected_len || w == 0 || h == 0 {
        return false;
    }
    let top_y = mean_u8(&raw[..w]);
    let bottom_y = mean_u8(&raw[n - w..n]);
    let chroma = mean_u8(&raw[n..]);
    let luma_ok = if bright {
        top_y >= 170 && bottom_y >= 170
    } else {
        top_y <= 80 && bottom_y <= 80
    };
    luma_ok && (96..=160).contains(&chroma)
}

pub(super) fn verified(profile: Profile, device: Device, cfg: EncoderConfig) -> bool {
    let dark = solid_bgra_frame(cfg.width, cfg.height, [16, 16, 16, 255]);
    let bright = solid_bgra_frame(cfg.width, cfg.height, [235, 235, 235, 255]);
    verified_with_frames(profile, device, cfg, &dark, &bright)
}

fn verified_with_frames(
    profile: Profile,
    device: Device,
    cfg: EncoderConfig,
    dark: &std::sync::Arc<Vec<u8>>,
    bright: &std::sync::Arc<Vec<u8>>,
) -> bool {
    let mut c = Codec::new(profile, device, cfg);
    let n = (cfg.width as usize) * (cfg.height as usize);
    let planar = profile.1 == PixelFormat::Yuv444;
    let raw_len = if planar { n * 3 } else { n * 3 / 2 };
    let Some(pkt0) = c.compress(dark.clone()) else {
        return false;
    };
    let mut probe = Command::new(resolve_binary("ffprobe"));
    probe.args([
        "-v",
        "error",
        "-f",
        c.format().0,
        "-show_entries",
        "stream=width,height,pix_fmt",
        "-of",
        "default=noprint_wrappers=1",
        "pipe:0",
    ]);
    let Some(info) = run(probe, &pkt0, 256) else {
        return false;
    };
    let expected = if planar { "yuv444p" } else { "yuv420p" };
    if !matches_stream_probe(
        &String::from_utf8_lossy(&info),
        cfg.width,
        cfg.height,
        expected,
    ) {
        return false;
    }
    let Some(pkt1) = c.compress(bright.clone()) else {
        return false;
    };
    c.pipe = None;
    let Some(raw0) = c.expand(&pkt0, raw_len) else {
        return false;
    };
    let Some(raw1) = c.expand(&pkt1, raw_len) else {
        return false;
    };
    probe_frame_aligned(&raw0, cfg.width, cfg.height, planar, false)
        && probe_frame_aligned(&raw1, cfg.width, cfg.height, planar, true)
}
pub(super) fn probe(w: u32, h: u32) -> Vec<(Profile, Device)> {
    let cfg = EncoderConfig::low_latency_default(w, h);
    let dark = solid_bgra_frame(cfg.width, cfg.height, [16, 16, 16, 255]);
    let bright = solid_bgra_frame(cfg.width, cfg.height, [235, 235, 235, 255]);
    let devices = if crate::setting!("HW").as_deref() == Ok("reference") {
        vec![Device::Reference]
    } else if cfg!(target_os = "macos") {
        vec![Device::Apple]
    } else if cfg!(windows) {
        vec![Device::Nvidia]
    } else {
        let mut list = Vec::new();
        if let Ok(path) = crate::setting!("DRI") {
            let node = path
                .strip_prefix("/dev/dri/renderD")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            list.push(Device::Vaapi(node));
        } else {
            for id in 128..132 {
                if std::path::Path::new(&format!("/dev/dri/renderD{id}")).exists() {
                    list.push(Device::Vaapi(id));
                }
            }
        }
        if !cfg!(target_os = "linux") || std::path::Path::new("/dev/nvidiactl").exists() {
            list.push(Device::Nvidia);
        }
        list
    };
    std::thread::scope(|scope| {
        let handles: Vec<_> = neardesk_protocol::handshake::PROFILES
            .into_iter()
            .map(|profile| {
                let devices = &devices;
                let dark = &dark;
                let bright = &bright;
                scope.spawn(move || {
                    let device = devices
                        .iter()
                        .copied()
                        .find(|&d| verified_with_frames(profile, d, cfg, dark, bright))?;
                    tracing::info!(?device, ?profile, "verified video profile");
                    Some((profile, device))
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    })
}

#[test]
#[ignore = "requires hardware device and matching system FFmpeg"]
fn hardware_round_trip() {
    let profiles = probe(1280, 720);
    eprintln!("verified {profiles:?}");
    assert!(
        profiles
            .iter()
            .any(|(_, device)| !matches!(device, Device::Reference))
    );
}

#[test]
#[ignore = "requires VAAPI HEVC on renderD129"]
fn sustained_vaapi() {
    use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
    if std::env::var_os("NEARDESK_PREPROBE")
        .or_else(|| std::env::var_os("RA_PREPROBE"))
        .is_some()
    {
        let before = Instant::now();
        let registry = Registry::probe(1280, 720);
        assert!(
            registry
                .capabilities()
                .profiles
                .contains(&(CodecKind::Hevc, PixelFormat::Nv12))
        );
        eprintln!("registry probe {:?}", before.elapsed());
    }
    let mut cap = SyntheticCapturer::new(1280, 720);
    let make = || {
        Codec::new(
            (CodecKind::Hevc, PixelFormat::Nv12),
            Device::Vaapi(129),
            EncoderConfig::low_latency_default(1280, 720),
        )
    };
    let (mut enc, mut dec) = (make(), make());
    let mut stream = Vec::new();
    let mut stats = vec![];
    let mut keys = vec![];
    let start = Instant::now();
    for i in 0..60 {
        let f = cap.capture_frame().unwrap();
        let t = Instant::now();
        let packet = enc.encode(&f).unwrap().unwrap();
        let encode = t.elapsed();
        if packet.is_keyframe {
            keys.push(i);
        }
        let d = Instant::now();
        let out = dec.decode(&packet).unwrap().unwrap();
        let m = [encode, d.elapsed(), t.elapsed()].map(|v| v.as_secs_f64() * 1000.);
        assert_eq!(out.seq, i);
        assert_eq!(out.y_plane.len(), 1280 * 720);
        stats.push(m);
        stream.extend_from_slice(&packet.data);
    }
    eprintln!(
        "60/60 keys={keys:?} cold={:?} FPS={:.2}",
        stats[0],
        60. / start.elapsed().as_secs_f64()
    );
    assert_eq!(keys, [0]);
    let mut probe = Command::new(resolve_binary("ffprobe"));
    probe.args([
        "-v",
        "error",
        "-f",
        "hevc",
        "-show_entries",
        "frame=pict_type",
        "-of",
        "csv=p=0",
        "pipe:0",
    ]);
    let frames = run(probe, &stream, 4096).unwrap();
    let types = String::from_utf8(frames).unwrap();
    assert_eq!(types.lines().filter(|l| l.starts_with('I')).count(), 1);
    assert_eq!(types.lines().filter(|l| l.starts_with('P')).count(), 59);
    eprintln!("ffprobe: 1 I + 59 P");
    for j in 0..3 {
        let mut v = stats[1..].iter().map(|m| m[j]).collect::<Vec<_>>();
        v.sort_by(f64::total_cmp);
        eprintln!(
            "stage {j} p50 {:.2} p95 {:.2} steady {:.2} fps",
            v[29],
            v[55],
            59000. / v.iter().sum::<f64>()
        );
    }
    for i in 0..2 {
        if i == 0 {
            enc.request_keyframe()
        } else {
            enc.set_bitrate_bps(2000000).unwrap()
        }
        let k = enc.encode(&cap.capture_frame().unwrap()).unwrap().unwrap();
        assert!(k.is_keyframe);
        assert!(dec.decode(&k).unwrap().is_some());
    }
}

#[test]
#[ignore = "requires VAAPI H.264 on renderD129"]
fn interoperate_with_openh264() {
    use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
    let mut cap = SyntheticCapturer::new(1280, 720);
    let cfg = EncoderConfig::low_latency_default(1280, 720);
    let make = || {
        Codec::new(
            (CodecKind::H264, PixelFormat::Nv12),
            Device::Vaapi(129),
            cfg,
        )
    };
    let (mut hw_enc, mut hw_dec) = (make(), make());
    let mut sw_enc = OpenH264Encoder::new(cfg).unwrap();
    let mut sw_dec = OpenH264Decoder::new(cfg.color_space).unwrap();
    for i in 0..4 {
        let frame = cap.capture_frame().unwrap();
        let h = hw_enc.encode(&frame).unwrap().unwrap();
        assert_eq!(h.is_keyframe, i == 0);
        assert!(sw_dec.decode(&h).unwrap().is_some());
        let s = sw_enc.encode(&frame).unwrap().unwrap();
        assert!(hw_dec.decode(&s).unwrap().is_some());
    }
    hw_enc.pipe.as_mut().unwrap().child.kill().unwrap();
    assert!(hw_enc.encode(&cap.capture_frame().unwrap()).is_err());
}

#[cfg(all(test, unix))]
#[test]
fn drains_output_before_stdin_and_discards_failed_pipe() {
    let mut cmd = Command::new("python3");
    cmd.args(["-c","import sys; sys.stdout.buffer.write(bytes(1048576)); sys.stdout.flush(); sys.stdin.buffer.read(1048576)"]);
    let mut pipe = Pipe::start(cmd, Some(1048576));
    assert_eq!(
        Pipe::exchange(&mut pipe, vec![42; 1048576].into())
            .unwrap()
            .len(),
        1048576
    );
    assert!(Pipe::exchange(&mut pipe, vec![42].into()).is_none());
    assert!(pipe.is_none());
}

#[cfg(all(test, unix))]
#[test]
fn blocked_writer_shares_four_second_deadline() {
    let mut cmd = Command::new("python3");
    cmd.args(["-c", "import time; time.sleep(20)"]);
    let mut pipe = Pipe::start(cmd, Some(1));
    assert!(pipe.is_some());
    let start = Instant::now();
    assert!(Pipe::exchange(&mut pipe, vec![1; 1048576].into()).is_none());
    assert!(pipe.is_none());
    assert!((Duration::from_secs(4)..Duration::from_secs(7)).contains(&start.elapsed()));
}

#[test]
fn videotoolbox_low_latency_arguments() {
    for (kind, name) in [
        (CodecKind::Hevc, "hevc_videotoolbox"),
        (CodecKind::H264, "h264_videotoolbox"),
    ] {
        let mut cfg = EncoderConfig::low_latency_default(1280, 720);
        cfg.bitrate_bps = 6_000_000;
        let codec = Codec::new((kind, PixelFormat::Nv12), Device::Apple, cfg);
        assert!(codec.keyframe_restarts_pipeline());
        let command = codec.encoder_command();
        let args = command
            .get_args()
            .map(|a| a.to_str().unwrap())
            .collect::<Vec<_>>();
        for pair in [
            ["-c:v", name],
            ["-bf", "0"],
            ["-allow_sw", "0"],
            ["-realtime", "1"],
            ["-b:v", "6000000"],
            ["-maxrate", "6000000"],
            ["-bufsize", "3000000"],
        ] {
            assert!(args.windows(2).any(|a| a == pair), "{pair:?}");
        }
        assert_eq!(codec.backend(), "FFmpeg VideoToolbox");
    }
}

#[test]
fn ffprobe_stream_matches_exact_dimensions_and_rejects_padding() {
    assert!(matches_stream_probe(
        "width=1920\nheight=1080\npix_fmt=yuv420p\n",
        1920,
        1080,
        "yuv420p"
    ));
    assert!(matches_stream_probe(
        "pix_fmt=yuv444p\nheight=1200\nwidth=1848\n",
        1848,
        1200,
        "yuv444p"
    ));
    // AMD hevc_vaapi pads 1080 -> 1088 and 1848 -> 1856 without conformance crop.
    assert!(!matches_stream_probe(
        "width=1920\nheight=1088\npix_fmt=yuv420p\n",
        1920,
        1080,
        "yuv420p"
    ));
    assert!(!matches_stream_probe(
        "width=1856\nheight=1200\npix_fmt=yuv420p\n",
        1848,
        1200,
        "yuv420p"
    ));
    assert!(!matches_stream_probe(
        "width=1920\nheight=1080\npix_fmt=yuv444p\n",
        1920,
        1080,
        "yuv420p"
    ));
    assert!(!matches_stream_probe(
        "width=1920\npix_fmt=yuv420p\n",
        1920,
        1080,
        "yuv420p"
    ));
    assert!(!matches_stream_probe("", 1920, 1080, "yuv420p"));
}

#[test]
fn probe_frame_alignment_catches_cross_frame_shift() {
    let (w, h) = (1920u32, 1080u32);
    let n = (w * h) as usize;
    let nv12_len = n * 3 / 2;

    let mut dark = vec![29u8; nv12_len];
    dark[n..].fill(128);
    let mut bright = vec![219u8; nv12_len];
    bright[n..].fill(128);

    assert!(probe_frame_aligned(&dark, w, h, false, false));
    assert!(probe_frame_aligned(&bright, w, h, false, true));
    assert!(!probe_frame_aligned(
        &bright[..nv12_len - 1],
        w,
        h,
        false,
        true
    ));

    // Simulate 1920x1088 rawvideo (23,040 trailing chroma bytes from frame 0
    // leaking into the top rows of frame 1's Y plane).
    let shift = 1920 * 8 * 3 / 2;
    let mut shifted_bright = Vec::with_capacity(nv12_len);
    shifted_bright.resize(shift, 128);
    shifted_bright.extend_from_slice(&bright[..nv12_len - shift]);
    assert!(!probe_frame_aligned(&shifted_bright, w, h, false, true));
}

#[test]
fn decoder_command_enforces_crop_for_all_backends() {
    let cases = [
        (Device::Apple, Some(("videotoolbox", "videotoolbox_vld"))),
        (Device::Nvidia, Some(("cuda", "cuda"))),
        (Device::Vaapi(129), Some(("vaapi", "vaapi"))),
        (Device::Reference, None),
    ];
    for (device, hwaccel) in cases {
        for (codec, pix_fmt, expected_codec, expected_pix) in [
            (CodecKind::Hevc, PixelFormat::Nv12, "hevc", "nv12"),
            (CodecKind::H264, PixelFormat::Nv12, "h264", "nv12"),
            (CodecKind::Hevc, PixelFormat::Yuv444, "hevc", "yuv444p"),
            (CodecKind::H264, PixelFormat::Yuv444, "h264", "yuv444p"),
        ] {
            for (w, h) in [(1920, 1080), (1848, 1200)] {
                let cfg = EncoderConfig::low_latency_default(w, h);
                let dec = Codec::new((codec, pix_fmt), device, cfg);
                let cmd = dec.decoder_command();
                let args = cmd
                    .get_args()
                    .map(|a| a.to_str().unwrap())
                    .collect::<Vec<_>>();
                let expected_vf = if hwaccel.is_some() {
                    format!("hwdownload,format={expected_pix},crop={w}:{h}:0:0")
                } else {
                    format!("format={expected_pix},crop={w}:{h}:0:0")
                };
                for pair in [
                    ["-f", expected_codec],
                    ["-vf", expected_vf.as_str()],
                    ["-pix_fmt", expected_pix],
                    ["-flush_packets", "1"],
                    ["-f", "rawvideo"],
                ] {
                    assert!(
                        args.windows(2).any(|a| a == pair),
                        "missing {pair:?} for {device:?} {codec:?}/{pix_fmt:?} {w}x{h}: {args:?}"
                    );
                }
                if let Some((accel, out_fmt)) = hwaccel {
                    assert!(args.windows(2).any(|a| a == ["-hwaccel", accel]));
                    assert!(
                        args.windows(2)
                            .any(|a| a == ["-hwaccel_output_format", out_fmt])
                    );
                } else {
                    assert!(!args.contains(&"-hwaccel"));
                }
            }
        }
    }
}

#[test]
#[ignore = "requires VAAPI on renderD129"]
fn vaapi_1080p_and_1848x1200_probe_and_alignment() {
    for (w, h) in [(1920, 1080), (1848, 1200)] {
        let cfg = EncoderConfig::low_latency_default(w, h);
        // AMD renderD129 pads HEVC to 1920x1088 and 1856x1200 -> must be rejected!
        assert!(
            !verified(
                (CodecKind::Hevc, PixelFormat::Nv12),
                Device::Vaapi(129),
                cfg
            ),
            "hevc_vaapi must be rejected when output dimensions are padded at {w}x{h}"
        );
        // h264_vaapi preserves exact dimensions -> must pass 2-frame verification!
        assert!(
            verified(
                (CodecKind::H264, PixelFormat::Nv12),
                Device::Vaapi(129),
                cfg
            ),
            "h264_vaapi should pass 2-frame verification at {w}x{h}"
        );

        let registry = Registry::probe(w, h);
        let caps = registry.capabilities();
        assert!(
            !caps
                .profiles
                .contains(&(CodecKind::Hevc, PixelFormat::Nv12)),
            "registry must not advertise padded hevc_vaapi at {w}x{h}"
        );
        assert_eq!(
            registry
                .decoder((CodecKind::H264, PixelFormat::Nv12), cfg)
                .unwrap()
                .backend(),
            "OpenH264"
        );

        // Even if a remote peer sends a padded hevc_vaapi bitstream (1920x1088 or 1856x1200),
        // the decoder crop filter keeps 10 consecutive alternating frames aligned with zero drift.
        let mut raw_hevc_enc = Codec::new(
            (CodecKind::Hevc, PixelFormat::Nv12),
            Device::Vaapi(129),
            cfg,
        );
        let mut cropped_hevc_dec = Codec::new(
            (CodecKind::Hevc, PixelFormat::Nv12),
            Device::Vaapi(129),
            cfg,
        );
        let dark_bgra = solid_bgra_frame(w, h, [16, 16, 16, 255]);
        let bright_bgra = solid_bgra_frame(w, h, [235, 235, 235, 255]);
        let n = (w * h) as usize;
        for i in 0..10u64 {
            let bright = i % 2 == 1;
            let frame = CapturedFrame {
                width: w,
                height: h,
                stride: w as usize * 4,
                timestamp_us: i * 16_667,
                changed: true,
                pixel_format: PixelFormat::Bgra,
                data: if bright {
                    bright_bgra.clone()
                } else {
                    dark_bgra.clone()
                },
            };
            let pkt = raw_hevc_enc.encode(&frame).unwrap().unwrap();
            let decoded = cropped_hevc_dec.decode(&pkt).unwrap().unwrap();
            assert_eq!((decoded.width, decoded.height), (w, h));
            assert_eq!(decoded.y_plane.len(), n);
            assert_eq!(decoded.uv_plane.len(), n / 2);
            let top_y = mean_u8(&decoded.y_plane[..w as usize]);
            let bot_y = mean_u8(&decoded.y_plane[n - w as usize..n]);
            let chroma = mean_u8(&decoded.uv_plane);
            if bright {
                assert!(
                    top_y >= 170 && bot_y >= 170,
                    "frame {i} bright drift: top={top_y} bot={bot_y}"
                );
            } else {
                assert!(
                    top_y <= 80 && bot_y <= 80,
                    "frame {i} dark drift: top={top_y} bot={bot_y}"
                );
            }
            assert!(
                (96..=160).contains(&chroma),
                "frame {i} chroma drift: {chroma}"
            );
        }
        eprintln!(
            "{w}x{h}: hevc_vaapi rejected by probe; h264_vaapi verified; 10-frame cropped HEVC decode zero-drift ok"
        );
    }
}

#[test]
#[ignore = "requires VAAPI on renderD129"]
fn benchmark_vaapi_vs_openh264() {
    use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
    fn pct(mut v: Vec<f64>, p: f64) -> f64 {
        v.sort_by(f64::total_cmp);
        let idx = ((p / 100.0) * ((v.len() - 1) as f64)).round() as usize;
        v[idx.min(v.len() - 1)]
    }
    for (w, h) in [(1920, 1080), (1848, 1200)] {
        let cfg = EncoderConfig::low_latency_default(w, h);
        let mut cap = SyntheticCapturer::new(w, h);
        let frames: Vec<_> = (0..60).map(|_| cap.capture_frame().unwrap()).collect();

        // 1. OpenH264 encode + OpenH264 decode
        let mut sw_enc = OpenH264Encoder::new(cfg).unwrap();
        let mut sw_dec = OpenH264Decoder::new(cfg.color_space).unwrap();
        let mut sw_pkts = Vec::with_capacity(60);
        let (mut enc_ms, mut dec_ms) = (vec![], vec![]);
        for (i, f) in frames.iter().enumerate() {
            let t = Instant::now();
            let pkt = sw_enc.encode(f).unwrap().unwrap();
            let e = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            let out = sw_dec.decode(&pkt).unwrap().unwrap();
            let d = t.elapsed().as_secs_f64() * 1000.0;
            assert_eq!((out.width, out.height), (w, h));
            if i > 0 {
                enc_ms.push(e);
                dec_ms.push(d);
            }
            sw_pkts.push(pkt);
        }
        eprintln!(
            "{w}x{h} OpenH264:               enc p50={:.2}ms p95={:.2}ms | dec p50={:.2}ms p95={:.2}ms",
            pct(enc_ms.clone(), 50.0),
            pct(enc_ms, 95.0),
            pct(dec_ms.clone(), 50.0),
            pct(dec_ms, 95.0),
        );

        // 2. VAAPI H.264 decode of OpenH264 stream (client receiving H.264 NV12)
        let mut va_h264_dec = Codec::new(
            (CodecKind::H264, PixelFormat::Nv12),
            Device::Vaapi(129),
            cfg,
        );
        let mut va_dec_ms = vec![];
        for (i, pkt) in sw_pkts.iter().enumerate() {
            let t = Instant::now();
            let out = va_h264_dec.decode(pkt).unwrap().unwrap();
            let d = t.elapsed().as_secs_f64() * 1000.0;
            assert_eq!((out.width, out.height), (w, h));
            if i > 0 {
                va_dec_ms.push(d);
            }
        }
        eprintln!(
            "{w}x{h} VAAPI(129) H264 dec:    dec p50={:.2}ms p95={:.2}ms (OpenH264 stream)",
            pct(va_dec_ms.clone(), 50.0),
            pct(va_dec_ms, 95.0),
        );

        // 3. VAAPI H.264 encode + OpenH264 decode & VAAPI decode
        let mut va_h264_enc = Codec::new(
            (CodecKind::H264, PixelFormat::Nv12),
            Device::Vaapi(129),
            cfg,
        );
        let mut sw_dec2 = OpenH264Decoder::new(cfg.color_space).unwrap();
        let mut va_h264_dec2 = Codec::new(
            (CodecKind::H264, PixelFormat::Nv12),
            Device::Vaapi(129),
            cfg,
        );
        let (mut va_enc_ms, mut sw_d2_ms, mut va_d2_ms) = (vec![], vec![], vec![]);
        for (i, f) in frames.iter().enumerate() {
            let t = Instant::now();
            let pkt = va_h264_enc.encode(f).unwrap().unwrap();
            let e = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            let _ = sw_dec2.decode(&pkt).unwrap().unwrap();
            let ds = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            let _ = va_h264_dec2.decode(&pkt).unwrap().unwrap();
            let dv = t.elapsed().as_secs_f64() * 1000.0;
            if i > 0 {
                va_enc_ms.push(e);
                sw_d2_ms.push(ds);
                va_d2_ms.push(dv);
            }
        }
        eprintln!(
            "{w}x{h} VAAPI(129) H264 enc:    enc p50={:.2}ms p95={:.2}ms | sw_dec p50={:.2}ms p95={:.2}ms | va_dec p50={:.2}ms p95={:.2}ms",
            pct(va_enc_ms.clone(), 50.0),
            pct(va_enc_ms, 95.0),
            pct(sw_d2_ms.clone(), 50.0),
            pct(sw_d2_ms, 95.0),
            pct(va_d2_ms.clone(), 50.0),
            pct(va_d2_ms, 95.0),
        );

        // 4. VAAPI HEVC encode only (timing)
        let mut va_hevc_enc = Codec::new(
            (CodecKind::Hevc, PixelFormat::Nv12),
            Device::Vaapi(129),
            cfg,
        );
        let mut hevc_enc_ms = vec![];
        for (i, f) in frames.iter().enumerate() {
            let t = Instant::now();
            let _ = va_hevc_enc.encode(f).unwrap().unwrap();
            let e = t.elapsed().as_secs_f64() * 1000.0;
            if i > 0 {
                hevc_enc_ms.push(e);
            }
        }
        eprintln!(
            "{w}x{h} VAAPI(129) HEVC enc:    enc p50={:.2}ms p95={:.2}ms",
            pct(hevc_enc_ms.clone(), 50.0),
            pct(hevc_enc_ms, 95.0),
        );
    }
}
