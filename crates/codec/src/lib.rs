//! Low-latency video encoding and decoding abstraction for `neardesk`.
//!
//! - Default out-of-the-box backend: Cisco OpenH264 compiled from source via `openh264` crate
//!   (zero B-frames, `CameraVideoRealTime`, BT.709 VUI, on-demand IDR keyframes, dynamic bitrate).
//! - Planar GPU-ready decoded output (`NV12` / `YUV444`) so `wgpu` renders directly via WGSL shader.
//! - Optional `hwcodec` system FFmpeg hardware acceleration (VideoToolbox / NVENC / VAAPI).

use neardesk_capture::CapturedFrame;
use neardesk_protocol::{CodecKind, ColorSpace, PixelFormat};

// Prefer NearDesk settings, including explicit empty values.
macro_rules! setting {
    ($key:literal) => {
        match std::env::var(concat!("NEARDESK_", $key)) {
            Err(std::env::VarError::NotPresent) => std::env::var(concat!("RA_", $key)),
            value => value,
        }
    };
}
pub(crate) use setting;

pub mod color;
pub mod hw;
pub mod openh264_backend;

pub use openh264_backend::{OpenH264Decoder, OpenH264Encoder};

/// Codec errors.
#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    #[error("invalid dimensions ({width}x{height}): {reason}")]
    InvalidDimensions {
        width: u32,
        height: u32,
        reason: &'static str,
    },

    #[error("unsupported pixel format: {0}")]
    UnsupportedPixelFormat(PixelFormat),

    #[error("encoder error: {0}")]
    Encode(String),

    #[error("decoder error: {0}")]
    Decode(String),
}

/// Configuration for initializing a [`VideoEncoder`].
#[derive(Debug, Clone, Copy)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub target_fps: u16,
    pub bitrate_bps: u32,
    /// Fixed at negotiation, independent of ABR and host bitrate overrides.
    pub smooth: bool,
    pub pixel_format: PixelFormat,
    pub color_space: ColorSpace,
    /// Periodic keyframe interval in frames (`0` means only initial + explicit PLI keyframes).
    pub intra_period: u32,
}

impl EncoderConfig {
    #[must_use]
    pub fn low_latency_default(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            target_fps: 60,
            bitrate_bps: 6_000_000,
            smooth: true,
            pixel_format: PixelFormat::Nv12,
            color_space: ColorSpace::Bt709Limited,
            intra_period: 120,
        }
    }
}

/// Compressed video frame ready to be sent over an independent QUIC uni-stream.
#[derive(Debug, Clone)]
pub struct EncodedFrame {
    pub seq: u64,
    pub timestamp_us: u64,
    pub width: u32,
    pub height: u32,
    pub codec: CodecKind,
    pub pixel_format: PixelFormat,
    pub is_keyframe: bool,
    pub data: Vec<u8>,
}

/// Planar decoded frame ready for direct zero-CPU-RGB upload to `wgpu` textures.
///
/// - For `PixelFormat::Nv12`: `y_plane` (`width * height` `R8Unorm`) and `uv_plane`
///   (`(width/2) * (height/2) * 2` interleaved UV `Rg8Unorm`).
/// - For `PixelFormat::Yuv444`: `y_plane`, `u_plane`, and `v_plane` (each `width * height` `R8Unorm`).
#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub seq: u64,
    pub timestamp_us: u64,
    pub width: u32,
    pub height: u32,
    pub pixel_format: PixelFormat,
    pub color_space: ColorSpace,
    pub y_plane: Vec<u8>,
    /// Used for `PixelFormat::Nv12` (interleaved U, V pairs).
    pub uv_plane: Vec<u8>,
    /// Used for `PixelFormat::Yuv444` (full-resolution U plane).
    pub u_plane: Vec<u8>,
    /// Used for `PixelFormat::Yuv444` (full-resolution V plane).
    pub v_plane: Vec<u8>,
}

impl DecodedFrame {
    /// Creates a synthetic `YUV444` decoded frame directly from a BGRA [`CapturedFrame`]
    /// (useful for verifying the YUV444 GPU fragment shader path without chroma subsampling).
    #[must_use]
    pub fn from_bgra_as_yuv444(frame: &CapturedFrame, seq: u64) -> Self {
        let (y_plane, u_plane, v_plane) =
            color::bgra_to_yuv444_bt709(&frame.data, frame.width as usize, frame.height as usize);
        Self {
            seq,
            timestamp_us: frame.timestamp_us,
            width: frame.width,
            height: frame.height,
            pixel_format: PixelFormat::Yuv444,
            color_space: ColorSpace::Bt709Limited,
            y_plane,
            uv_plane: Vec::new(),
            u_plane,
            v_plane,
        }
    }
}

/// Low-latency video encoder trait (zero B-frames, PLI IDR, dynamic bitrate).
pub trait VideoEncoder: Send {
    fn codec_kind(&self) -> CodecKind;
    fn pixel_format(&self) -> PixelFormat;
    /// None means the bitrate controller skipped this capture.
    fn encode(&mut self, frame: &CapturedFrame) -> Result<Option<EncodedFrame>, CodecError>;
    fn request_keyframe(&mut self);
    /// Restarting a hardware pipeline is too expensive for idle refinement.
    fn keyframe_restarts_pipeline(&self) -> bool {
        false
    }
    fn set_bitrate_bps(&mut self, bitrate_bps: u32) -> Result<(), CodecError>;
}

/// Low-latency video decoder trait outputting GPU-uploadable planar frames.
pub trait VideoDecoder: Send {
    fn backend(&self) -> &'static str;
    fn codec_kind(&self) -> CodecKind;
    fn decode(&mut self, encoded: &EncodedFrame) -> Result<Option<DecodedFrame>, CodecError>;
}
