const MAX_READERS: usize = 16;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use iroh::endpoint::{Connection, VarInt};
use neardesk_protocol::{
    MAX_CONTROL_MESSAGE_BYTES, MAX_VIDEO_FRAME_BYTES, VideoFrameHeader, encode_video_frame,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::TransportError;

/// QUIC application error code passed to `SendStream::reset` when evicting a stale video frame.
pub const RESET_CODE_STALE_FRAME: u32 = 0x57A1_E001;

/// Snapshot of video stream scheduler counters.
#[derive(Debug, Clone, Copy, Default)]
pub struct VideoSendStats {
    pub frames_scheduled: u64,
    pub frames_completed: u64,
    pub frames_dropped_stale: u64,
    pub bytes_sent: u64,
}

struct InflightStream {
    key: bool,
    seq: u64,
    cancel_tx: Option<oneshot::Sender<()>>,
    handle: JoinHandle<()>,
}

struct SharedCounters {
    frames_scheduled: AtomicU64,
    frames_completed: AtomicU64,
    frames_dropped_stale: AtomicU64,
    bytes_sent: AtomicU64,
}

/// Sends each encoded video frame over its own independent unidirectional QUIC stream (`open_uni`).
///
/// Guarantees low latency with zero Head-of-Line blocking:
/// - Never uses `send_datagram`.
/// - Enforces `max_inflight` concurrent streams; if a new frame arrives while saturated,
///   the oldest non-key stream is actively cancelled via QUIC `RESET_STREAM`.
/// - Enforces `frame_timeout`; any frame stuck longer than `frame_timeout` is reset cleanly.
pub struct VideoStreamSender {
    conn: Connection,
    max_inflight: usize,
    frame_timeout: Duration,
    inflight: VecDeque<InflightStream>,
    counters: Arc<SharedCounters>,
}

impl VideoStreamSender {
    #[must_use]
    pub fn new(conn: Connection, max_inflight: usize, frame_timeout: Duration) -> Self {
        Self {
            conn,
            max_inflight: max_inflight.max(1),
            frame_timeout,
            inflight: VecDeque::new(),
            counters: Arc::new(SharedCounters {
                frames_scheduled: AtomicU64::new(0),
                frames_completed: AtomicU64::new(0),
                frames_dropped_stale: AtomicU64::new(0),
                bytes_sent: AtomicU64::new(0),
            }),
        }
    }

    pub fn tune(&mut self, window: AckWindow) {
        self.max_inflight = window.limit;
        self.frame_timeout = window.timeout;
    }
    fn prune_finished(&mut self) {
        self.inflight.retain(|item| !item.handle.is_finished());
    }

    /// Schedules a video frame onto a fresh unidirectional QUIC stream.
    /// Evicts the oldest non-key frame via QUIC `RESET_STREAM` if `max_inflight` is reached.
    pub async fn send_frame(
        &mut self,
        header: &VideoFrameHeader,
        payload: &[u8],
    ) -> Result<(), TransportError> {
        self.send_tracked(header, payload, None).await
    }

    /// Set the optional batch flag only after the complete frame and FIN
    /// have been queued to QUIC. Admission alone does not imply a write.
    pub async fn send_tracked(
        &mut self,
        header: &VideoFrameHeader,
        payload: &[u8],
        written: Option<Arc<AtomicBool>>,
    ) -> Result<(), TransportError> {
        let wire = encode_video_frame(header, payload)?;
        self.prune_finished();

        self.counters
            .frames_scheduled
            .fetch_add(1, Ordering::Relaxed);
        while let Some(decision) = admission(
            self.max_inflight,
            self.inflight.iter().map(|f| f.key),
            header.is_keyframe,
        ) {
            let Some(index) = decision else {
                self.counters
                    .frames_dropped_stale
                    .fetch_add(1, Ordering::Relaxed);
                return Ok(());
            };
            if let Some(mut oldest) = self.inflight.remove(index) {
                if let Some(cancel) = oldest.cancel_tx.take() {
                    let _ = cancel.send(());
                }
                let _ = oldest.handle.await;
                tracing::debug!(
                    evicted_seq = oldest.seq,
                    new_seq = header.seq,
                    "evicting stale in-flight video uni-stream via RESET_STREAM"
                );
            }
        }

        let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
        let conn = self.conn.clone();
        let deadline = tokio::time::Instant::now() + self.frame_timeout;
        let counters = Arc::clone(&self.counters);
        let seq = header.seq;

        let handle = tokio::spawn(async move {
            let open_res = tokio::select! {
                biased;
                _ = &mut cancel_rx => {
                    counters.frames_dropped_stale.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                res = tokio::time::timeout_at(deadline, conn.open_uni()) => res,
            };

            let Ok(Ok(mut send_stream)) = open_res else {
                counters
                    .frames_dropped_stale
                    .fetch_add(1, Ordering::Relaxed);
                return;
            };

            let write_future = async {
                send_stream.write_all(&wire).await.ok()?;
                send_stream.finish().ok()?;
                if let Some(flag) = written {
                    flag.store(true, Ordering::Release);
                }
                // finish only queues FIN. Retain the stream until ACK so congestion
                // can still trigger a RESET_STREAM after the write was buffered.
                match send_stream.stopped().await {
                    Ok(None) => Some(wire.len()),
                    _ => None,
                }
            };

            tokio::select! {
                biased;
                _ = &mut cancel_rx => {
                    let _ = send_stream.reset(VarInt::from_u32(RESET_CODE_STALE_FRAME));
                    counters.frames_dropped_stale.fetch_add(1, Ordering::Relaxed);
                }
                res = tokio::time::timeout_at(deadline, write_future) => {
                    match res {
                        Ok(Some(bytes)) => {
                            counters.frames_completed.fetch_add(1, Ordering::Relaxed);
                            counters.bytes_sent.fetch_add(bytes as u64, Ordering::Relaxed);
                        }
                        _ => {
                            let _ = send_stream.reset(VarInt::from_u32(RESET_CODE_STALE_FRAME));
                            counters.frames_dropped_stale.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
        });

        self.inflight.push_back(InflightStream {
            key: header.is_keyframe,
            seq,
            cancel_tx: Some(cancel_tx),
            handle,
        });
        Ok(())
    }

    /// Waits for all currently scheduled in-flight video streams to complete or time out.
    pub async fn flush(&mut self) {
        while let Some(item) = self.inflight.pop_front() {
            let _ = item.handle.await;
        }
    }

    /// Returns a snapshot of sent / dropped counters.
    #[must_use]
    pub fn stats(&self) -> VideoSendStats {
        VideoSendStats {
            frames_scheduled: self.counters.frames_scheduled.load(Ordering::Relaxed),
            frames_completed: self.counters.frames_completed.load(Ordering::Relaxed),
            frames_dropped_stale: self.counters.frames_dropped_stale.load(Ordering::Relaxed),
            bytes_sent: self.counters.bytes_sent.load(Ordering::Relaxed),
        }
    }
}

/// A complete video frame received from an independent unidirectional QUIC stream.
#[derive(Debug, Clone)]
pub struct ReceivedVideoFrame {
    pub header: VideoFrameHeader,
    pub payload: Vec<u8>,
}

/// Accepts concurrent unidirectional QUIC video streams and delivers non-stale frames.
pub struct VideoStreamReceiver {
    rx: mpsc::Receiver<ReceivedVideoFrame>,
    acceptor: JoinHandle<()>,
}

impl VideoStreamReceiver {
    #[must_use]
    pub fn spawn(conn: Connection) -> Self {
        let (tx, rx) = mpsc::channel(2);
        let acceptor = tokio::spawn(async move {
            let mut readers = tokio::task::JoinSet::new();
            let mut pending = Reorder::default();
            loop {
                while let Some(frame) = pending.ready(tokio::time::Instant::now()) {
                    if tx.send(frame).await.is_err() {
                        return;
                    }
                }
                tokio::select! {
                    _ = tokio::time::sleep_until(pending.deadline()), if !pending.frames.is_empty() => {}
                    Some(result)=readers.join_next(), if !readers.is_empty()=>{
                        if let Ok(Ok(Ok(frame)))=result {
                            pending.insert(frame);
                        }
                    }
                    result=conn.accept_uni(), if readers.len()<MAX_READERS=>{
                        let Ok(mut stream)=result else {break};
                        readers.spawn(async move{
                            tokio::time::timeout(Duration::from_secs(2),read_video_uni_stream(&mut stream)).await
                        });
                    }
                }
            }
        });

        Self { rx, acceptor }
    }

    pub async fn recv(&mut self) -> Option<ReceivedVideoFrame> {
        self.rx.recv().await
    }
}

impl Drop for VideoStreamReceiver {
    fn drop(&mut self) {
        self.acceptor.abort();
    }
}

async fn read_video_uni_stream(
    recv: &mut iroh::endpoint::RecvStream,
) -> Result<ReceivedVideoFrame, TransportError> {
    let mut hdr_len_buf = [0u8; 4];
    recv.read_exact(&mut hdr_len_buf)
        .await
        .map_err(|e| TransportError::StreamIo(format!("read video hdr len: {e}")))?;
    let hdr_len = u32::from_be_bytes(hdr_len_buf) as usize;
    if hdr_len > MAX_CONTROL_MESSAGE_BYTES {
        return Err(TransportError::StreamIo("video header too large".into()));
    }

    let mut hdr_buf = vec![0u8; hdr_len];
    recv.read_exact(&mut hdr_buf)
        .await
        .map_err(|e| TransportError::StreamIo(format!("read video hdr: {e}")))?;
    let header: VideoFrameHeader = postcard_decode_header(&hdr_buf)?;

    let payload_len = header.payload_len as usize;
    if payload_len > MAX_VIDEO_FRAME_BYTES {
        return Err(TransportError::StreamIo("video payload too large".into()));
    }

    let mut payload = vec![0u8; payload_len];
    recv.read_exact(&mut payload)
        .await
        .map_err(|e| TransportError::StreamIo(format!("read video payload: {e}")))?;

    // Consume FIN as well. Dropping a partially read stream sends STOP_SENDING.
    if recv
        .read(&mut [0])
        .await
        .map_err(|e| TransportError::StreamIo(e.to_string()))?
        .is_some()
    {
        return Err(TransportError::StreamIo("trailing frame data".into()));
    }
    Ok(ReceivedVideoFrame { header, payload })
}

fn postcard_decode_header(bytes: &[u8]) -> Result<VideoFrameHeader, TransportError> {
    neardesk_protocol::framing::decode_video_header(bytes).map_err(TransportError::Protocol)
}

fn victim(mut keys: impl Iterator<Item = bool>, incoming_key: bool) -> Option<usize> {
    keys.position(|k| !k).or(incoming_key.then_some(0))
}

#[test]
fn preserve_idr_under_pressure() {
    assert_eq!(victim([true, false, false].into_iter(), false), Some(1));
    assert_eq!(victim([true].into_iter(), false), None);
    assert_eq!(victim([true].into_iter(), true), Some(0));
}

// Independent streams may complete in reverse order. A small delta must
// not advance the receive cursor past the IDR that it depends on. Bound
// the wait for missing/reset streams to one frame at 60 Hz and four slots.
#[derive(Default)]
struct Reorder {
    next: u64,
    frames: BTreeMap<u64, (tokio::time::Instant, ReceivedVideoFrame)>,
}
impl Reorder {
    fn insert(&mut self, frame: ReceivedVideoFrame) {
        let seq = frame.header.seq;
        if seq >= self.next {
            if frame.header.is_keyframe
                && self
                    .frames
                    .first_key_value()
                    .is_some_and(|(&old, _)| old > self.next && old < seq)
            {
                self.frames = self.frames.split_off(&seq);
                self.next = seq;
            }
            self.frames
                .entry(seq)
                .or_insert_with(|| (tokio::time::Instant::now(), frame));
        }
    }
    fn deadline(&self) -> tokio::time::Instant {
        self.frames
            .values()
            .map(|(at, _)| *at)
            .min()
            .unwrap_or_else(tokio::time::Instant::now)
            + Duration::from_millis(16)
    }
    fn ready(&mut self, now: tokio::time::Instant) -> Option<ReceivedVideoFrame> {
        let (&seq, (_, frame)) = self.frames.first_key_value()?;
        if seq != self.next
            && !frame.header.is_keyframe
            && self.frames.len() < 4
            && now < self.deadline()
        {
            return None;
        }
        self.next = seq.saturating_add(1);
        self.frames.pop_first().map(|(_, (_, frame))| frame)
    }
}

#[test]
fn reordered_delta_waits_for_idr_and_skips_reset_after_deadline() {
    use neardesk_protocol::{CodecKind, PixelFormat};
    let frame = |seq| ReceivedVideoFrame {
        header: VideoFrameHeader {
            seq,
            timestamp_us: 0,
            width: 320,
            height: 180,
            pixel_format: PixelFormat::Nv12,
            codec: CodecKind::H264,
            is_keyframe: seq == 0,
            payload_len: 0,
        },
        payload: vec![],
    };
    let mut buffer = Reorder::default();
    let now = tokio::time::Instant::now();
    buffer.insert(frame(1));
    assert!(buffer.ready(now).is_none());
    buffer.insert(frame(0));
    assert_eq!(buffer.ready(now).unwrap().header.seq, 0);
    assert_eq!(buffer.ready(now).unwrap().header.seq, 1);
    buffer.insert(frame(3));
    assert!(buffer.ready(now).is_none());
    assert_eq!(buffer.ready(buffer.deadline()).unwrap().header.seq, 3);
    buffer.insert(frame(2));
    assert!(buffer.ready(now).is_none());
    buffer.insert(frame(6));
    let mut key = frame(7);
    key.header.is_keyframe = true;
    buffer.insert(key);
    assert_eq!(buffer.ready(now).unwrap().header.seq, 7);
}

/// FIN remains in flight until acknowledged. Include peer ACK delay and
/// two scheduler ticks. Unknown paths get the conservative startup budget.
#[derive(Clone, Copy)]
pub struct AckWindow {
    pub limit: usize,
    pub timeout: Duration,
    smoothed: Option<f32>,
}
impl Default for AckWindow {
    fn default() -> Self {
        Self {
            limit: MAX_READERS,
            timeout: Duration::from_millis(500),
            smoothed: None,
        }
    }
}
impl AckWindow {
    pub fn update(&mut self, rtt: Option<f32>, period: Duration) {
        let Some(sample) = rtt.filter(|v| v.is_finite() && *v > 0.) else {
            *self = Self::default();
            return;
        };
        let smooth = self.smoothed.map_or(sample, |old| old * 0.8 + sample * 0.2);
        self.smoothed = Some(smooth);
        let budget = smooth.max(sample).min(10000.);
        self.limit = (((budget + 25.) / (period.as_secs_f32() * 1000.).max(1.)).ceil() as usize
            + 2)
        .clamp(4, MAX_READERS);
        self.timeout = Duration::from_millis((budget * 3.).ceil().max(150.) as u64);
    }
}
/// None admits immediately. Otherwise evict the selected stream or reject
/// the incoming delta when only protected keyframes remain.
pub fn admission(
    limit: usize,
    keys: impl ExactSizeIterator<Item = bool>,
    key: bool,
) -> Option<Option<usize>> {
    (keys.len() >= limit).then(|| victim(keys, key))
}
