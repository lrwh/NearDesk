use neardesk_capture::CapturedFrame;
use neardesk_protocol::{CodecKind, ColorSpace, PixelFormat};
use openh264::OpenH264API;
use openh264::decoder::{Decoder, DecoderConfig};
use openh264::encoder::{
    BitRate, Complexity, Encoder, EncoderConfig as Oh264Config, FrameRate, FrameType,
    IntraFramePeriod, QpRange, RateControlMode, SpsPpsStrategy, UsageType, VuiConfig,
};
use openh264::formats::{YUVSlices, YUVSource};

use crate::color::{bgra_to_i420_bt709, strided_i420_to_nv12};
use crate::{CodecError, DecodedFrame, EncodedFrame, EncoderConfig, VideoDecoder, VideoEncoder};

/// Low-latency OpenH264 software encoder configured for screen sharing:
/// - Zero B-frames (OpenH264 baseline/constrained profile emits only I/P frames)
/// - Four-thread CameraVideoRealTime by default, optional ScreenContentRealTime
/// - BT.709 VUI color signaling
/// - On-demand IDR keyframe (`request_keyframe`) and dynamic bitrate control
pub struct OpenH264Encoder {
    settings: EncoderConfig,
    encoder: Encoder,
    /// Time spent inside encode_at, excluding capture, color conversion and packing.
    pub last_encode: std::time::Duration,
    seq: u64,
    force_keyframe_next: bool,
    y_buf: Vec<u8>,
    u_buf: Vec<u8>,
    v_buf: Vec<u8>,
}

impl OpenH264Encoder {
    pub fn new(settings: EncoderConfig) -> Result<Self, CodecError> {
        validate_dimensions(settings.width, settings.height)?;
        let encoder = build_oh264_encoder(settings)?;
        Ok(Self {
            settings,
            encoder,
            last_encode: Default::default(),
            seq: 0,
            force_keyframe_next: true,
            y_buf: Vec::new(),
            u_buf: Vec::new(),
            v_buf: Vec::new(),
        })
    }
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), CodecError> {
    if width < 16 || height < 16 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err(CodecError::InvalidDimensions {
            width,
            height,
            reason: "H.264 requires even dimensions >= 16x16",
        });
    }
    Ok(())
}

fn build_oh264_encoder(settings: EncoderConfig) -> Result<Encoder, CodecError> {
    let vui = match settings.color_space {
        ColorSpace::Bt709Limited => VuiConfig::bt709(),
        ColorSpace::Bt709Full => VuiConfig::bt709_full(),
    };
    let cfg = Oh264Config::new()
        .usage_type(if crate::setting!("OPENH264").as_deref() == Ok("screen") {
            UsageType::ScreenContentRealTime
        } else {
            UsageType::CameraVideoRealTime
        })
        .num_threads(
            crate::setting!("THREADS")
                .ok()
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(4)
                .clamp(1, 16),
        )
        .bitrate(BitRate::from_bps(settings.bitrate_bps.max(200_000)))
        .max_frame_rate(FrameRate::from_hz(f32::from(settings.target_fps.max(1))))
        .rate_control_mode(RateControlMode::Bitrate)
        .sps_pps_strategy(SpsPpsStrategy::ConstantId)
        .skip_frames(true)
        .adaptive_quantization(true)
        .background_detection(false)
        .complexity(if settings.smooth {
            Complexity::Low
        } else {
            Complexity::Medium
        })
        .qp(if settings.smooth {
            QpRange::new(14, 32)
        } else {
            QpRange::new(12, 30)
        })
        .intra_frame_period(IntraFramePeriod::from_num_frames(settings.intra_period))
        .vui(vui)
        .debug(false);

    Encoder::with_api_config(OpenH264API::from_source(), cfg)
        .map_err(|e| CodecError::Encode(format!("OpenH264 encoder init failed: {e}")))
}

impl VideoEncoder for OpenH264Encoder {
    fn codec_kind(&self) -> CodecKind {
        CodecKind::H264
    }

    fn pixel_format(&self) -> PixelFormat {
        PixelFormat::Nv12
    }

    fn encode(&mut self, frame: &CapturedFrame) -> Result<Option<EncodedFrame>, CodecError> {
        validate_dimensions(frame.width, frame.height)?;
        if (frame.width, frame.height) != (self.settings.width, self.settings.height) {
            return Err(CodecError::InvalidDimensions {
                width: frame.width,
                height: frame.height,
                reason: "capture does not match negotiated size",
            });
        }
        let w = frame.width as usize;
        let h = frame.height as usize;

        match frame.pixel_format {
            PixelFormat::Bgra => {
                let expected = w * h * 4;
                if frame.data.len() < expected {
                    return Err(CodecError::Encode(format!(
                        "BGRA buffer too small: {} < {}",
                        frame.data.len(),
                        expected
                    )));
                }
                bgra_to_i420_bt709(
                    &frame.data[..expected],
                    w,
                    h,
                    &mut self.y_buf,
                    &mut self.u_buf,
                    &mut self.v_buf,
                );
            }
            PixelFormat::I420 => {
                let y_len = w * h;
                let c_len = (w / 2) * (h / 2);
                if frame.data.len() < y_len + c_len * 2 {
                    return Err(CodecError::Encode("I420 buffer too small".into()));
                }
                self.y_buf.clear();
                self.y_buf.extend_from_slice(&frame.data[..y_len]);
                self.u_buf.clear();
                self.u_buf
                    .extend_from_slice(&frame.data[y_len..y_len + c_len]);
                self.v_buf.clear();
                self.v_buf
                    .extend_from_slice(&frame.data[y_len + c_len..y_len + c_len * 2]);
            }
            other => return Err(CodecError::UnsupportedPixelFormat(other)),
        }

        if self.force_keyframe_next {
            self.encoder.force_intra_frame();
            self.force_keyframe_next = false;
        }

        let yuv = YUVSlices::new(
            (&self.y_buf, &self.u_buf, &self.v_buf),
            (w, h),
            (w, w / 2, w / 2),
        );
        let started = std::time::Instant::now();
        let bitstream = self
            .encoder
            .encode_at(
                &yuv,
                openh264::Timestamp::from_millis(frame.timestamp_us / 1000),
            )
            .map_err(|e| CodecError::Encode(format!("OpenH264 encode failed: {e}")))?;

        self.last_encode = started.elapsed();
        if matches!(bitstream.frame_type(), FrameType::Skip) {
            return Ok(None);
        }
        let is_keyframe = matches!(bitstream.frame_type(), FrameType::IDR);
        let data = bitstream.to_vec();
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);

        Ok(Some(EncodedFrame {
            seq,
            timestamp_us: frame.timestamp_us,
            width: frame.width,
            height: frame.height,
            codec: CodecKind::H264,
            pixel_format: PixelFormat::Nv12,
            is_keyframe,
            data,
        }))
    }

    fn request_keyframe(&mut self) {
        self.force_keyframe_next = true;
    }

    fn set_bitrate_bps(&mut self, bitrate_bps: u32) -> Result<(), CodecError> {
        let clamped = bitrate_bps.clamp(250_000, 50_000_000);
        if self.settings.bitrate_bps == clamped {
            return Ok(());
        }
        let next = EncoderConfig {
            bitrate_bps: clamped,
            ..self.settings
        };
        self.encoder = build_oh264_encoder(next)?;
        self.settings = next;
        self.force_keyframe_next = true;
        Ok(())
    }
}

/// Low-latency OpenH264 software decoder emitting tightly-packed `NV12` planes for direct GPU upload.
pub struct OpenH264Decoder {
    decoder: Decoder,
    color_space: ColorSpace,
}

impl OpenH264Decoder {
    pub fn new(color_space: ColorSpace) -> Result<Self, CodecError> {
        let cfg = DecoderConfig::new().debug(false);
        let decoder = Decoder::with_api_config(OpenH264API::from_source(), cfg)
            .map_err(|e| CodecError::Decode(format!("OpenH264 decoder init failed: {e}")))?;
        Ok(Self {
            decoder,
            color_space,
        })
    }
}

impl VideoDecoder for OpenH264Decoder {
    fn backend(&self) -> &'static str {
        "OpenH264"
    }
    fn codec_kind(&self) -> CodecKind {
        CodecKind::H264
    }

    fn decode(&mut self, encoded: &EncodedFrame) -> Result<Option<DecodedFrame>, CodecError> {
        if encoded.data.is_empty() {
            return Ok(None);
        }

        let Some(yuv) = self
            .decoder
            .decode(&encoded.data)
            .map_err(|e| CodecError::Decode(format!("OpenH264 decode failed: {e}")))?
        else {
            return Ok(None);
        };

        let (width, height) = yuv.dimensions();

        let (y_plane, uv_plane) =
            strided_i420_to_nv12(yuv.y(), yuv.u(), yuv.v(), yuv.strides(), width, height);

        Ok(Some(DecodedFrame {
            seq: encoded.seq,
            timestamp_us: encoded.timestamp_us,
            width: width as u32,
            height: height as u32,
            pixel_format: PixelFormat::Nv12,
            color_space: self.color_space,
            y_plane,
            uv_plane,
            u_plane: Vec::new(),
            v_plane: Vec::new(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
    use neardesk_protocol::{ColorSpace, PixelFormat};

    use crate::{EncoderConfig, OpenH264Decoder, OpenH264Encoder, VideoDecoder, VideoEncoder};

    #[test]
    fn openh264_encode_decode_loopback_and_keyframe_control() {
        let mut cap = SyntheticCapturer::new(640, 360);
        let cfg = EncoderConfig::low_latency_default(640, 360);
        let mut encoder = OpenH264Encoder::new(cfg).expect("init encoder");
        let mut decoder = OpenH264Decoder::new(ColorSpace::Bt709Limited).expect("init decoder");

        // Frame 0 must be a keyframe
        let f0 = cap.capture_frame().expect("capture 0");
        let e0 = encoder.encode(&f0).expect("encode 0").expect("frame 0");
        assert!(e0.is_keyframe);
        assert!(!e0.data.is_empty());
        let d0 = decoder
            .decode(&e0)
            .expect("decode 0")
            .expect("decoded frame 0");
        assert_eq!(d0.width, 640);
        assert_eq!(d0.height, 360);
        assert_eq!(d0.pixel_format, PixelFormat::Nv12);
        assert_eq!(d0.y_plane.len(), 640 * 360);
        assert_eq!(d0.uv_plane.len(), 320 * 180 * 2);

        // Frame 1 is a P-frame
        let f1 = cap.capture_frame().expect("capture 1");
        let e1 = encoder.encode(&f1).expect("encode 1").expect("frame 1");
        assert!(!e1.is_keyframe);
        let d1 = decoder
            .decode(&e1)
            .expect("decode 1")
            .expect("decoded frame 1");
        assert_eq!(d1.seq, 1);

        // Request PLI keyframe + dynamic bitrate update
        encoder.set_bitrate_bps(2_000_000).expect("set bitrate");
        encoder.request_keyframe();
        let f2 = cap.capture_frame().expect("capture 2");
        let e2 = encoder.encode(&f2).expect("encode 2").expect("frame 2");
        assert!(e2.is_keyframe);
        let d2 = decoder
            .decode(&e2)
            .expect("decode 2")
            .expect("decoded frame 2");
        assert_eq!(d2.seq, 2);
    }
}

#[test]
fn native_encoder_settings_after_first_frame() {
    use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
    use openh264_sys2::{ENCODER_OPTION_SVC_ENCODE_PARAM_EXT, MEDIUM_COMPLEXITY, SEncParamExt};
    for smooth in [true, false] {
        let mut cfg = EncoderConfig::low_latency_default(320, 180);
        cfg.smooth = smooth;
        let mut encoder = OpenH264Encoder::new(cfg).unwrap();
        encoder
            .set_bitrate_bps(if smooth { 10_000_000 } else { 3_000_000 })
            .unwrap();
        let frame = SyntheticCapturer::new(320, 180).capture_frame().unwrap();
        assert!(encoder.encode(&frame).unwrap().unwrap().is_keyframe);
        let mut params = SEncParamExt::default();
        // SAFETY: the initialized encoder copies exactly one SEncParamExt into
        // this aligned, writable buffer for the duration of GetOption.
        let status = unsafe {
            encoder.encoder.raw_api().get_option(
                ENCODER_OPTION_SVC_ENCODE_PARAM_EXT,
                (&raw mut params).cast(),
            )
        };
        assert_eq!(status, 0);
        eprintln!(
            "OpenH264 native QP {}..{}, complexity {}, AQ {}",
            params.iMinQp, params.iMaxQp, params.iComplexityMode, params.bEnableAdaptiveQuant
        );
        if smooth {
            assert_eq!(params.iComplexityMode, openh264_sys2::LOW_COMPLEXITY);
            assert_eq!((params.iMinQp, params.iMaxQp), (14, 32));
        } else {
            assert_eq!(params.iComplexityMode, MEDIUM_COMPLEXITY);
            assert_eq!((params.iMinQp, params.iMaxQp), (12, 30));
        }
    }
}
