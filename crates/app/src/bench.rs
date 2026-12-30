use std::time::{Duration, Instant};

use anyhow::Result;
use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
use neardesk_codec::{EncoderConfig, OpenH264Decoder, OpenH264Encoder, VideoDecoder, VideoEncoder};
use neardesk_protocol::{
    CodecKind, ColorSpace, ConnectionTicket, ControlMessage, PixelFormat, VideoFrameHeader,
};
use neardesk_transport::{RelaySelection, TransportConfig, TransportEndpoint};

use crate::latest_frame::LatestFrameSlot;

/// Options for the headless end-to-end loopback benchmark.
#[derive(Debug, Clone)]
pub struct BenchOptions {
    pub frames: u32,
    pub width: u32,
    pub height: u32,
    pub bitrate_kbps: u32,
    pub relay_url: Option<String>,
}

/// Summary metrics reported by [`run_headless_loopback_bench`].
#[derive(Debug, Clone)]
pub struct BenchReport {
    pub frames_sent: u32,
    pub frames_decoded: u32,
    pub total_bytes: u64,
    pub avg_fps: f64,
    pub pure_encode_p50_ms: f64,
    pub pure_encode_p95_ms: f64,
    pub encode_p50_ms: f64,
    pub encode_p95_ms: f64,
    pub e2e_p50_ms: f64,
    pub e2e_p95_ms: f64,
    pub e2e_max_ms: f64,
    pub decode_p50_ms: f64,
    pub transport_dropped_stale: u64,
    pub path_label: String,
    pub quic_rtt_ms: Option<f32>,
}

/// Runs a complete headless pipeline:
/// `SyntheticCapturer -> OpenH264Encoder -> iroh QUIC (open_uni per frame) -> OpenH264Decoder -> LatestFrameSlot`.
pub async fn run_headless_loopback_bench(opts: BenchOptions) -> Result<BenchReport> {
    let relay = match &opts.relay_url {
        Some(url) => RelaySelection::RelayOnly(vec![url.clone()]),
        None => RelaySelection::Disabled,
    };

    let cfg = TransportConfig {
        relay,
        max_inflight_video_streams: 16,
        video_frame_timeout: Duration::from_millis(500),
    };

    let host_ep = TransportEndpoint::bind(cfg.clone()).await?;
    let client_ep = TransportEndpoint::bind(cfg).await?;

    let token = rand::random();
    let ticket_str = host_ep.create_ticket(token).encode_string()?;
    let ticket = ConnectionTicket::decode_string(&ticket_str)?;

    let frames = opts.frames.max(5);
    let width = (opts.width & !1).max(64);
    let height = (opts.height & !1).max(64);
    let bitrate_bps = opts.bitrate_kbps.saturating_mul(1000).max(250_000);

    let origin = Instant::now();

    let host_handle = tokio::spawn(async move {
        let mut session = host_ep.accept_session().await?;
        let (mut ctrl_tx, mut ctrl_rx) = session
            .take_control()
            .ok_or_else(|| anyhow::anyhow!("missing host control stream"))?;
        let ControlMessage::Ping { sent_us, seq } = ctrl_rx.recv().await? else {
            anyhow::bail!("missing bench ping")
        };

        let mut capturer = SyntheticCapturer::new(width, height);
        let mut enc_cfg = EncoderConfig::low_latency_default(width, height);
        enc_cfg.bitrate_bps = bitrate_bps;
        let mut encoder = OpenH264Encoder::new(enc_cfg)?;
        let mut video_tx = session.video_sender();

        let mut pure = Vec::new();
        let mut encode_ms_samples = Vec::with_capacity(frames as usize);
        let mut total_bytes = 0u64;

        let mut attempts = 0;
        while encode_ms_samples.len() < frames as usize {
            attempts += 1;
            anyhow::ensure!(attempts <= frames * 20, "too many encoder skips");
            let cap_t0 = Instant::now();
            let (cap, codec, enc) = tokio::task::spawn_blocking(move || {
                let mut frame = capturer.capture_frame()?;
                frame.timestamp_us =
                    u64::try_from(cap_t0.duration_since(origin).as_micros()).unwrap_or(0);
                let enc = encoder.encode(&frame)?;
                Ok::<_, anyhow::Error>((capturer, encoder, enc))
            })
            .await??;
            capturer = cap;
            encoder = codec;
            let Some(enc) = enc else { continue };
            pure.push(encoder.last_encode.as_secs_f64() * 1000.);
            encode_ms_samples.push(cap_t0.elapsed().as_secs_f64() * 1000.0);

            total_bytes += enc.data.len() as u64;
            let header = VideoFrameHeader {
                seq: enc.seq,
                timestamp_us: enc.timestamp_us,
                width: enc.width,
                height: enc.height,
                pixel_format: PixelFormat::Nv12,
                codec: CodecKind::H264,
                is_keyframe: enc.is_keyframe,
                payload_len: enc.data.len() as u32,
            };
            video_tx.send_frame(&header, &enc.data).await?;
            tokio::task::yield_now().await;
        }

        video_tx.flush().await;
        let send_stats = video_tx.stats();
        let _ = ctrl_tx.send(&ControlMessage::Pong { seq, sent_us }).await;
        let _ = tokio::time::timeout(Duration::from_secs(1), ctrl_rx.recv()).await;
        session.close(b"bench done");
        host_ep.close().await;
        Ok::<_, anyhow::Error>((
            percentile(&pure, 50.0),
            percentile(&pure, 95.0),
            encode_ms_samples,
            total_bytes,
            send_stats.frames_dropped_stale,
        ))
    });

    let mut client_session = client_ep.connect_ticket(&ticket).await?;
    let (mut ctrl_tx, mut ctrl_rx) = client_session
        .take_control()
        .ok_or_else(|| anyhow::anyhow!("missing client control stream"))?;
    let mut video_rx = client_session.video_receiver();
    ctrl_tx
        .send(&ControlMessage::Ping { seq: 0, sent_us: 0 })
        .await?;

    let mut decoder = OpenH264Decoder::new(ColorSpace::Bt709Limited)?;
    let latest_slot = LatestFrameSlot::new();

    let mut decode_ms_samples = Vec::with_capacity(frames as usize);
    let mut e2e_ms_samples = Vec::with_capacity(frames as usize);
    let bench_start = Instant::now();
    let mut frames_decoded = 0u32;

    while frames_decoded < frames {
        let maybe_frame = tokio::time::timeout(Duration::from_secs(3), video_rx.recv()).await;
        let Ok(Some(pkt)) = maybe_frame else {
            break;
        };
        let dec_t0 = Instant::now();
        let encoded = neardesk_codec::EncodedFrame {
            seq: pkt.header.seq,
            timestamp_us: pkt.header.timestamp_us,
            width: pkt.header.width,
            height: pkt.header.height,
            codec: pkt.header.codec,
            pixel_format: pkt.header.pixel_format,
            is_keyframe: pkt.header.is_keyframe,
            data: pkt.payload,
        };
        if let Some(decoded) = decoder.decode(&encoded)? {
            decode_ms_samples.push(dec_t0.elapsed().as_secs_f64() * 1000.0);
            let now_us = u64::try_from(origin.elapsed().as_micros()).unwrap_or(0);
            let e2e_us = now_us.saturating_sub(decoded.timestamp_us);
            e2e_ms_samples.push(e2e_us as f64 / 1000.0);
            latest_slot.publish(decoded);
            frames_decoded += 1;
        }
    }

    let elapsed = bench_start.elapsed().as_secs_f64().max(0.001);
    let stats = client_session.stats();
    let _ = tokio::time::timeout(Duration::from_secs(1), ctrl_rx.recv()).await;
    client_session.close(b"bench done");
    client_ep.close().await;

    let (
        pure_encode_p50_ms,
        pure_encode_p95_ms,
        encode_ms_samples,
        total_bytes,
        transport_dropped_stale,
    ) = host_handle.await??;

    Ok(BenchReport {
        frames_sent: frames,
        frames_decoded,
        total_bytes,
        avg_fps: f64::from(frames_decoded) / elapsed,
        pure_encode_p50_ms,
        pure_encode_p95_ms,
        encode_p50_ms: percentile(&encode_ms_samples, 50.0),
        encode_p95_ms: percentile(&encode_ms_samples, 95.0),
        decode_p50_ms: percentile(&decode_ms_samples, 50.0),
        e2e_p50_ms: percentile(&e2e_ms_samples, 50.0),
        e2e_p95_ms: percentile(&e2e_ms_samples, 95.0),
        e2e_max_ms: percentile(&e2e_ms_samples, 100.0),
        transport_dropped_stale,
        path_label: stats.path_kind.to_string(),
        quic_rtt_ms: stats.rtt_ms,
    })
}

fn percentile(samples: &[f64], pct: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = ((pct / 100.0) * ((sorted.len() - 1) as f64)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn synthetic_quic_decode_latency() -> anyhow::Result<()> {
    let report = tokio::time::timeout(
        Duration::from_secs(20),
        run_headless_loopback_bench(BenchOptions {
            width: 320,
            height: 180,
            frames: 8,
            bitrate_kbps: 1000,
            relay_url: None,
        }),
    )
    .await??;
    assert_eq!(report.frames_decoded, report.frames_sent, "{report:?}");
    assert!(
        report.e2e_p50_ms > 0. && report.e2e_p95_ms >= report.e2e_p50_ms && report.avg_fps > 0.
    );
    Ok(())
}
