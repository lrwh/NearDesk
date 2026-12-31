//! Sampling continues at the negotiated clock even when video goes silent.
use neardesk_transport::ConnectionStats;
use std::time::{Duration, Instant};

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, PartialEq, Eq)]
pub enum FramePlan {
    Encode,
    Force,
    Refine,
}

#[derive(Default)]
pub struct Activity {
    last: Option<Instant>,
    written: Arc<AtomicBool>,
}

impl Activity {
    pub fn transmit(&mut self, now: Instant, changed: bool, input: bool) -> bool {
        if changed || input {
            if self
                .last
                .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(200))
            {
                // Late completions from the previous burst cannot arm this one.
                self.written = Arc::default();
            }
            self.last = Some(now);
        }
        self.last
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(100))
    }
    pub fn batch(&self) -> Arc<AtomicBool> {
        self.written.clone()
    }
    fn refine(&self, now: Instant) -> bool {
        self.last
            .is_some_and(|t| now.duration_since(t) >= Duration::from_millis(200))
            && self.written.load(Ordering::Acquire)
    }
    pub fn plan(
        &mut self,
        now: Instant,
        transmit: bool,
        force: bool,
        restarts_pipeline: bool,
    ) -> Option<FramePlan> {
        if force {
            if self.refine(now) {
                self.refined();
            }
            return Some(FramePlan::Force);
        }
        if transmit {
            return Some(FramePlan::Encode);
        }
        if !self.refine(now) {
            return None;
        }
        if restarts_pipeline {
            self.refined();
            return None;
        }
        Some(FramePlan::Refine)
    }
    pub fn refined(&mut self) {
        self.last = None;
    }
}

/// Sample once per half second. EWMA congestion and hysteresis bound the cost
/// of software encoders which must restart on a bitrate change.
pub struct Abr {
    ceiling: u32,
    current: u32,
    last: (u64, u64, u64),
    rtt: Option<f32>,
    pressure: f32,
    elapsed: u8,
}
impl Abr {
    pub fn new(ceiling: u32) -> Self {
        Self {
            ceiling,
            current: ceiling,
            last: (0, 0, 0),
            rtt: None,
            pressure: 0.,
            elapsed: 0,
        }
    }
    pub fn sample(&mut self, s: &ConnectionStats, stale: u64) -> Option<u32> {
        let sent = s.sent.saturating_sub(self.last.0);
        let lost = s.lost.saturating_sub(self.last.1);
        let dropped = stale.saturating_sub(self.last.2);
        self.last = (s.sent, s.lost, stale);
        let jitter = match (self.rtt, s.rtt_ms) {
            (Some(old), Some(rtt)) => {
                self.rtt = Some(old * 0.8 + rtt * 0.2);
                (rtt - old).abs() / (old * 0.25 + 10.)
            }
            _ => {
                self.rtt = s.rtt_ms;
                0.
            }
        };
        let loss = lost as f32 / sent.max(1) as f32;
        let stale_score = (dropped as f32 * 0.55).min(1.);
        let score = (loss * 33.).max(jitter).max(stale_score).min(1.);
        self.pressure = 0.7 * self.pressure + 0.3 * score;
        self.elapsed = self.elapsed.saturating_add(1);
        if self.elapsed < 6 {
            return None;
        }
        let next = if self.pressure > 0.45 {
            (self.current * 3 / 4).max(800_000.min(self.ceiling))
        } else if self.pressure < 0.08 && self.elapsed >= 10 && sent > 10 {
            (self.current * 5 / 4).min(self.ceiling)
        } else {
            return None;
        };
        if next == self.current {
            return None;
        }
        self.current = next;
        self.elapsed = 0;
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
    use neardesk_codec::{EncoderConfig, OpenH264Encoder, VideoEncoder};
    #[test]
    fn static_payload_and_instant_wakeup() {
        let mut cap = SyntheticCapturer::new(1280, 720).with_static_mode(true);
        let mut encoder =
            OpenH264Encoder::new(EncoderConfig::low_latency_default(1280, 720)).unwrap();
        let mut gate = Activity::default();
        let start = Instant::now();
        let (mut bytes, mut count) = (0, 0);
        for i in 0..660 {
            let mut f = cap.capture_frame().unwrap();
            f.timestamp_us = i * 1_000_000 / 60;
            if gate.transmit(
                start + Duration::from_micros(f.timestamp_us),
                f.changed,
                false,
            ) && let Some(packet) = encoder.encode(&f).unwrap()
                && i >= 60
            {
                bytes += packet.data.len();
                count += 1;
            }
        }
        assert!(bytes * 8 / 10 < 100_000 && count <= 20);
        assert!(gate.transmit(start + Duration::from_secs(12), false, true));
        assert!(gate.transmit(start + Duration::from_secs(13), true, false));
    }
    #[test]
    fn idle_refinement_skips_restart_only_encoders() {
        let mut gate = Activity::default();
        let now = Instant::now();
        assert!(gate.transmit(now, true, false));
        gate.batch().store(true, Ordering::Release);
        let idle = now + Duration::from_millis(200);
        assert!(!gate.transmit(idle, false, false));
        assert_eq!(gate.plan(idle, false, false, true), None);
        assert_eq!(gate.plan(idle, false, true, true), Some(FramePlan::Force));
        assert_eq!(gate.plan(idle, true, true, false), Some(FramePlan::Force));
        assert!(!gate.refine(idle));
    }

    #[test]
    fn one_idle_idr_only_after_a_written_burst() {
        let mut gate = Activity::default();
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        assert!(gate.transmit(t, true, false));
        let stale = gate.batch();
        assert!(!gate.refine(at(200)));
        assert!(gate.transmit(at(300), false, true));
        stale.store(true, Ordering::Release);
        assert!(!gate.refine(at(500)));
        let mut cap = SyntheticCapturer::new(320, 180).with_static_mode(true);
        let mut enc = OpenH264Encoder::new(EncoderConfig::low_latency_default(320, 180)).unwrap();
        let frame = cap.capture_frame().unwrap();
        assert!(gate.transmit(at(600), true, false));
        assert!(enc.encode(&frame).unwrap().is_some());
        gate.batch().store(true, Ordering::Release);
        assert!(gate.transmit(at(670), false, true));
        assert!(!gate.refine(at(869)));
        assert_eq!(
            gate.plan(at(870), false, false, enc.keyframe_restarts_pipeline()),
            Some(FramePlan::Refine)
        );
        enc.request_keyframe();
        assert!(enc.encode(&frame).unwrap().unwrap().is_keyframe);
        gate.refined();
        for i in 871..60_000 {
            assert!(!gate.transmit(at(i), false, false) && !gate.refine(at(i)));
        }
    }

    #[test]
    fn abr_floor_and_fast_recovery() {
        for ceiling in [250_000, 700_000, 4_000_000] {
            let mut abr = Abr::new(ceiling);
            let mut s = ConnectionStats {
                bytes: 0,
                sent: 0,
                lost: 0,
                path_kind: neardesk_transport::ConnectionPathKind::Direct,
                rtt_ms: None,
            };
            for i in 1..=60 {
                s.sent += 100;
                abr.sample(&s, i);
            }
            let floor = ceiling.min(800_000);
            assert_eq!(abr.current, floor);
            for _ in 0..10 {
                s.sent += 100;
                abr.sample(&s, 60);
            }
            assert_eq!(abr.current, (floor * 5 / 4).min(ceiling));
        }
    }
    #[test]
    fn sustained_congestion_then_recovery() {
        let mut abr = Abr::new(4_000_000);
        let mut s = ConnectionStats {
            bytes: 0,
            sent: 0,
            lost: 0,
            path_kind: neardesk_transport::ConnectionPathKind::Direct,
            rtt_ms: Some(20.),
        };
        let mut changes = vec![];
        for i in 1..=30 {
            s.sent += 100;
            if i <= 6 {
                s.lost += 5;
            }
            if let Some(rate) = abr.sample(&s, i.min(6)) {
                changes.push((i, rate))
            }
        }
        assert_eq!(changes[0], (6, 3_000_000));
        assert!(changes[1].0 >= 16 && changes[1].1 > changes[0].1);
    }
}

/// A gap invalidates the reference chain until a new random-access unit.
#[derive(Default)]
pub struct FrameOrder {
    next: Option<u64>,
    last_request: Option<Instant>,
}
impl FrameOrder {
    pub fn accept(&mut self, seq: u64, key: bool) -> bool {
        if key || self.next == Some(seq) {
            self.next = Some(seq.wrapping_add(1));
            true
        } else {
            self.next = None;
            false
        }
    }
    pub fn request(&mut self, now: Instant) -> bool {
        self.next = None;
        if self
            .last_request
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(500))
        {
            return false;
        }
        self.last_request = Some(now);
        true
    }
}

#[test]
fn delayed_fin_ack_at_sixty_hz() {
    use neardesk_transport::{
        ConnectionPathKind,
        video::{AckWindow, admission},
    };
    for rtt in [50u64, 100] {
        let mut window = AckWindow::default();
        let mut abr = Abr::new(4_000_000);
        let period = Duration::from_secs_f64(1. / 60.);
        let mut pending = std::collections::VecDeque::<(Duration, bool)>::new();
        let mut stale = 0;
        let mut pli = 0;
        let mut order = FrameOrder::default();
        let origin = Instant::now();
        for i in 0..1200u32 {
            let now = period * i;
            let sample = (i >= 10).then_some(rtt as f32);
            window.update(sample, period);
            while pending.front().is_some_and(|(at, _)| *at <= now) {
                pending.pop_front();
            }
            let key = i % 120 == 0;
            let ack = Duration::from_millis(rtt + 25);
            if ack > window.timeout
                || admission(window.limit, pending.iter().map(|p| p.1), key).is_some()
            {
                stale += 1;
            } else {
                pending.push_back((now + ack, key));
                if !order.accept(i.into(), key) && order.request(origin + now) {
                    pli += 1;
                }
            }
            if i % 30 == 29 {
                let stats = ConnectionStats {
                    sent: u64::from(i) * 10,
                    lost: 0,
                    bytes: 0,
                    rtt_ms: sample,
                    path_kind: ConnectionPathKind::Relay,
                };
                assert_eq!(abr.sample(&stats, stale), None);
            }
        }
        assert_eq!(window.limit, if rtt == 50 { 7 } else { 10 });
        assert_eq!(window.timeout, Duration::from_millis(3 * rtt));
        assert_eq!((stale, pli, abr.current), (0, 0, 4_000_000));
        assert_eq!(
            admission(window.limit, (0..window.limit).map(|i| i == 0), false),
            Some(Some(1))
        );
    }
}

#[test]
fn packet_loss_limits_pli_until_idr() {
    let mut order = FrameOrder::default();
    let now = Instant::now();
    assert!(order.accept(0, true));
    assert!(!order.accept(2, false));
    assert!(order.request(now));
    assert!(!order.accept(3, false));
    assert!(!order.request(now + Duration::from_millis(16)));
    assert!(order.accept(4, true));
    assert!(order.accept(5, false));
}

#[test]
fn low_rtt_wifi_tolerates_sporadic_stale_without_avalanche() {
    use neardesk_transport::{ConnectionPathKind, video::AckWindow};
    let mut window = AckWindow::default();
    let period = Duration::from_secs_f64(1. / 60.);
    window.update(Some(4.5), period);
    assert_eq!(window.limit, 6);
    assert_eq!(window.timeout, Duration::from_millis(150));

    // Sporadic single stale frames on a clean 4.5 ms Wi-Fi link must not collapse bitrate.
    let mut abr = Abr::new(6_000_000);
    let mut stats = ConnectionStats {
        bytes: 0,
        sent: 0,
        lost: 0,
        path_kind: ConnectionPathKind::Direct,
        rtt_ms: Some(4.5),
    };
    let mut stale = 0;
    for tick in 1..=30 {
        stats.sent += 120;
        if tick % 2 == 1 {
            stale += 1;
        }
        assert_eq!(
            abr.sample(&stats, stale),
            None,
            "unexpected bitrate slash on tick {tick}"
        );
    }
    assert_eq!(abr.current, 6_000_000);

    // Burst stale frames (>= 2 per window) still trigger prompt backoff.
    let mut reduced = None;
    for _ in 0..6 {
        stats.sent += 120;
        stale += 2;
        if let Some(bps) = abr.sample(&stats, stale) {
            reduced = Some(bps);
        }
    }
    assert_eq!(reduced, Some(4_500_000));
}
