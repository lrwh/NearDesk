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
        if !accel.is_empty() {
            c.args(["-vf", &format!("hwdownload,format={pix}")]);
        }
        c.args([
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

fn verified(profile: Profile, device: Device, cfg: EncoderConfig) -> bool {
    let mut c = Codec::new(profile, device, cfg);
    let n = (cfg.width * cfg.height) as usize;
    let planar = profile.1 == PixelFormat::Yuv444;
    let raw = vec![128; if planar { n * 3 } else { n * 3 / 2 }];
    let Some(data) = c.compress(vec![128; n * 4].into()) else {
        return false;
    };
    c.pipe = None;
    let mut probe = Command::new(resolve_binary("ffprobe"));
    probe.args([
        "-v",
        "error",
        "-f",
        c.format().0,
        "-show_entries",
        "stream=pix_fmt",
        "-of",
        "csv=p=0",
        "pipe:0",
    ]);
    let Some(fmt) = run(probe, &data, 64) else {
        return false;
    };
    let expected = if planar { "yuv444p" } else { "yuv420p" };
    String::from_utf8_lossy(&fmt).trim() == expected && c.expand(&data, raw.len()).is_some()
}
pub(super) fn probe(w: u32, h: u32) -> Vec<(Profile, Device)> {
    let cfg = EncoderConfig::low_latency_default(w, h);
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
    neardesk_protocol::handshake::PROFILES
        .into_iter()
        .filter_map(|profile| {
            let device = devices
                .iter()
                .copied()
                .find(|&d| verified(profile, d, cfg))?;
            tracing::info!(?device, ?profile, "verified video profile");
            Some((profile, device))
        })
        .collect()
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
