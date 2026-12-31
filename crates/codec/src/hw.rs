//! Optional system FFmpeg backend. Only a successful elementary-stream round
//! trip can register a profile.
use crate::{
    CodecError, EncoderConfig, OpenH264Decoder, OpenH264Encoder, VideoDecoder, VideoEncoder,
};
use neardesk_protocol::{Capabilities, CodecKind, PixelFormat};
type Profile = (CodecKind, PixelFormat);

#[cfg(feature = "hwcodec")]
mod ffmpeg;

#[derive(Default, Clone)]
pub struct Registry {
    #[cfg(feature = "hwcodec")]
    devices: Vec<(Profile, ffmpeg::Device)>,
    #[cfg(feature = "hwcodec")]
    hw_h264_decode: bool,
}

impl Registry {
    pub fn probe(width: u32, height: u32) -> Self {
        #[cfg(feature = "hwcodec")]
        if crate::setting!("HW").as_deref() != Ok("off") {
            use std::{
                sync::{Arc, Mutex, OnceLock},
                time::Instant,
            };
            type Entry = (
                (u32, u32),
                Instant,
                Arc<OnceLock<Vec<(Profile, ffmpeg::Device)>>>,
            );
            static CACHE: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();
            let mut cache = CACHE
                .get_or_init(Default::default)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            cache.retain(|(_, t, _)| t.elapsed().as_secs() < 60);
            // Serialize duplicate probes only. A slow driver at one size
            // must not block every unrelated session or cached lookup.
            let slot = if let Some((_, _, r)) = cache.iter().find(|(k, _, _)| *k == (width, height))
            {
                r.clone()
            } else {
                if cache.len() >= 8 {
                    cache.remove(0);
                }
                let slot = Arc::new(OnceLock::new());
                cache.push(((width, height), Instant::now(), slot.clone()));
                slot
            };
            drop(cache);
            static PROBE_GATE: OnceLock<Mutex<()>> = OnceLock::new();
            let devices = slot
                .get_or_init(|| {
                    let _guard = PROBE_GATE
                        .get_or_init(Default::default)
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    ffmpeg::probe(width, height)
                })
                .clone();
            let hw_h264_decode = crate::setting!("HW_DECODE").as_deref() == Ok("ffmpeg");
            return Self {
                devices,
                hw_h264_decode,
            };
        }
        let _ = (width, height);
        Self::default()
    }

    #[cfg(feature = "hwcodec")]
    #[must_use]
    pub fn with_hw_h264_decoder(mut self) -> Self {
        self.hw_h264_decode = true;
        self
    }

    pub fn capabilities(&self) -> Capabilities {
        #[cfg(feature = "hwcodec")]
        {
            let mut caps = Capabilities::software();
            for &(profile, _) in &self.devices {
                if !caps.profiles.contains(&profile) {
                    caps.profiles.push(profile);
                }
            }
            caps
        }
        #[cfg(not(feature = "hwcodec"))]
        Capabilities::software()
    }

    pub fn supports(&self, profile: Profile) -> bool {
        self.capabilities().profiles.contains(&profile)
    }

    pub fn verify_profile(&self, profile: Profile, width: u32, height: u32) -> bool {
        #[cfg(feature = "hwcodec")]
        if let Some(&(_, device)) = self.devices.iter().find(|(p, _)| *p == profile) {
            return ffmpeg::verified(
                profile,
                device,
                EncoderConfig::low_latency_default(width, height),
            );
        }
        let _ = (width, height);
        profile == (CodecKind::H264, PixelFormat::Nv12)
    }

    pub fn has_hw_decoder(&self, profile: Profile) -> bool {
        #[cfg(feature = "hwcodec")]
        {
            if profile == (CodecKind::H264, PixelFormat::Nv12) && !self.hw_h264_decode {
                return false;
            }
            self.devices.iter().any(|(p, _)| *p == profile)
        }
        #[cfg(not(feature = "hwcodec"))]
        {
            let _ = profile;
            false
        }
    }

    pub fn encoder(
        &self,
        profile: Profile,
        cfg: EncoderConfig,
    ) -> Result<Box<dyn VideoEncoder>, CodecError> {
        #[cfg(feature = "hwcodec")]
        if let Some(&(_, device)) = self.devices.iter().find(|(p, _)| *p == profile) {
            return Ok(Box::new(ffmpeg::Codec::new(profile, device, cfg)));
        }
        if profile != (CodecKind::H264, PixelFormat::Nv12) {
            return Err(CodecError::UnsupportedPixelFormat(profile.1));
        }
        Ok(Box::new(OpenH264Encoder::new(cfg)?))
    }

    pub fn decoder(
        &self,
        profile: Profile,
        cfg: EncoderConfig,
    ) -> Result<Box<dyn VideoDecoder>, CodecError> {
        #[cfg(feature = "hwcodec")]
        if self.has_hw_decoder(profile)
            && let Some(&(_, device)) = self.devices.iter().find(|(p, _)| *p == profile)
        {
            return Ok(Box::new(ffmpeg::Codec::new(profile, device, cfg)));
        }
        if profile != (CodecKind::H264, PixelFormat::Nv12) {
            return Err(CodecError::UnsupportedPixelFormat(profile.1));
        }
        Ok(Box::new(OpenH264Decoder::new(cfg.color_space)?))
    }
}

#[cfg(all(test, feature = "hwcodec"))]
mod tests {
    use super::*;

    #[test]
    fn h264_nv12_decoder_prefers_openh264_while_keeping_hw_for_encoder_and_hevc() {
        let registry = Registry {
            devices: vec![
                (
                    (CodecKind::Hevc, PixelFormat::Nv12),
                    ffmpeg::Device::Reference,
                ),
                (
                    (CodecKind::H264, PixelFormat::Nv12),
                    ffmpeg::Device::Reference,
                ),
            ],
            hw_h264_decode: false,
        };
        let cfg = EncoderConfig::low_latency_default(1920, 1080);

        assert!(!registry.has_hw_decoder((CodecKind::H264, PixelFormat::Nv12)));
        assert!(registry.has_hw_decoder((CodecKind::Hevc, PixelFormat::Nv12)));

        let h264_dec = registry
            .decoder((CodecKind::H264, PixelFormat::Nv12), cfg)
            .unwrap();
        assert_eq!(h264_dec.backend(), "OpenH264");

        let hevc_dec = registry
            .decoder((CodecKind::Hevc, PixelFormat::Nv12), cfg)
            .unwrap();
        assert_eq!(hevc_dec.backend(), "FFmpeg CPU");

        let h264_enc = registry
            .encoder((CodecKind::H264, PixelFormat::Nv12), cfg)
            .unwrap();
        assert!(h264_enc.keyframe_restarts_pipeline());

        let forced = registry.with_hw_h264_decoder();
        assert!(forced.has_hw_decoder((CodecKind::H264, PixelFormat::Nv12)));
        assert_eq!(
            forced
                .decoder((CodecKind::H264, PixelFormat::Nv12), cfg)
                .unwrap()
                .backend(),
            "FFmpeg CPU"
        );
    }
}
