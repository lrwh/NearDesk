use crate::language::Msg;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::access_password::{AccessPasswordStore, VerifyOutcome};
use crate::flow::{Abr, Activity};
use crate::identity::Identity;
use neardesk_capture::create_capturer;
use neardesk_codec::{EncoderConfig, hw::Registry};
use neardesk_input::{DisplayGeometry, NativeInjector, SafeInputInjector};
use neardesk_protocol::{
    CodecKind, ConnectionTicket, ControlMessage, HandshakeRequest, HandshakeResponse, InputEvent,
    KeyframeReason, PROTOCOL_VERSION, PixelFormat, VideoFrameHeader, is_valid_wire_access_password,
    negotiate_session,
};
use neardesk_transport::{ConnectionPathKind, RelaySelection, TransportConfig, TransportEndpoint};
use parking_lot::{Condvar, Mutex};
use tokio::sync::{mpsc, watch};

use crate::latest_frame::LatestFrameSlot;

/// Live connection state displayed in the GUI top status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Idle,
    HostingWaiting,
    Connecting,
    SendingRequest,
    VerifyingPassword,
    AwaitingApproval,
    Connected,
    Error(String),
}

impl std::fmt::Display for ConnectionState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Idle => write!(f, "Idle"),
            Self::HostingWaiting => write!(f, "Waiting for peer"),
            Self::Connecting => write!(f, "Connecting..."),
            Self::SendingRequest => write!(f, "Sending request"),
            Self::VerifyingPassword => write!(f, "Verifying password"),
            Self::AwaitingApproval => write!(f, "Waiting for approval"),
            Self::Connected => write!(f, "Connected"),
            Self::Error(msg) => write!(f, "Error: {msg}"),
        }
    }
}

/// Thread-safe snapshot of live session telemetry for the GUI HUD.
#[derive(Clone)]
pub struct SessionTelemetry {
    pub state: ConnectionState,
    pub deadline: Option<Instant>,
    #[cfg(test)]
    rejected_token: bool,
    #[cfg(test)]
    test_input: Arc<Mutex<Option<SafeInputInjector<neardesk_input::MockInjector>>>>,
    receive_limit: (u32, u32),
    pub received_video: u64,
    pub pending: Option<(u64, String)>,
    pub control: bool,
    pub clipboard: bool,
    pub peer_clipboard: bool,
    pub mapping: bool,
    pub embedded_cursor: bool,
    pub host_epoch: u64,
    client_epoch: u64,
    decision: Option<Option<bool>>,
    changed: Arc<tokio::sync::Notify>,
    pub session_nonce: u64,
    redaction_counter: u64,
    pub redaction_required: Option<(u64, u64)>,
    redaction_acked: Option<(u64, u64)>,
    redact_notify: Arc<tokio::sync::Notify>,
    #[cfg(test)]
    pub redaction_timeout: Duration,
    #[cfg(test)]
    pub capturer_created: bool,
    stopped: bool,
    pub local_id: String,
    #[cfg(test)]
    pub fake: Arc<Mutex<String>>,
    pub path_kind: ConnectionPathKind,
    pub rtt_ms: Option<f32>,
    pub fps: f32,
    pub codec: CodecKind,
    pub kbps: f32,
    pub encode_ms: f32,
    pub decode_ms: f32,
    pub decoder: &'static str,
    pub decoder_fallback: bool,
    pub decode_note: Msg,
    pub decode_errors: u32,
    pub retries: u8,
    pub last_idr: Option<u64>,
    pub first_decoder: &'static str,
    #[cfg(test)]
    refinements: u32,
    #[cfg(test)]
    keyframe_restarts_pipeline: bool,
    pub displays: Vec<(u32, String)>,
    pub selected: u32,
    pub skipped: u64,
    pub sent_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub pixel_format: PixelFormat,
    pub ticket: Option<String>,
    pub relay_ready: bool,
    pub relay_enabled: bool,
    pub relay_only: bool,
    pub dropped_stale_frames: u64,
}

impl Default for SessionTelemetry {
    fn default() -> Self {
        Self {
            state: ConnectionState::Idle,
            deadline: None,
            #[cfg(test)]
            rejected_token: false,
            #[cfg(test)]
            test_input: Default::default(),
            receive_limit: (0, 0),
            received_video: 0,
            pending: None,
            control: false,
            clipboard: true,
            peer_clipboard: false,
            mapping: false,
            embedded_cursor: false,
            host_epoch: 0,
            client_epoch: 1,
            decision: None,
            changed: Default::default(),
            session_nonce: 0,
            redaction_counter: 0,
            redaction_required: None,
            redaction_acked: None,
            redact_notify: Default::default(),
            #[cfg(test)]
            redaction_timeout: Duration::from_secs(2),
            #[cfg(test)]
            capturer_created: false,
            stopped: false,
            local_id: String::new(),
            #[cfg(test)]
            fake: Default::default(),
            path_kind: ConnectionPathKind::Unknown,
            rtt_ms: None,
            fps: 0.0,
            codec: CodecKind::H264,
            kbps: 0.,
            encode_ms: 0.,
            decode_ms: 0.,
            decoder: "",
            decoder_fallback: false,
            decode_note: Msg::Keyframe,
            decode_errors: 0,
            retries: 0,
            last_idr: None,
            first_decoder: "",
            #[cfg(test)]
            refinements: 0,
            #[cfg(test)]
            keyframe_restarts_pipeline: false,
            displays: vec![],
            selected: 0,
            skipped: 0,
            sent_bytes: 0,
            width: 0,
            height: 0,
            pixel_format: PixelFormat::Nv12,
            ticket: None,
            relay_ready: false,
            relay_enabled: false,
            relay_only: false,
            dropped_stale_frames: 0,
        }
    }
}

/// Configuration for launching a Host (screen-sharing) session.
#[derive(Clone)]
pub struct HostOptions {
    pub identity: Arc<Identity>,
    pub access_password: Arc<AccessPasswordStore>,
    pub require_ui_redaction: bool,
    pub clipboard: bool,
    pub relay: RelaySelection,
    pub force_synthetic: bool,
    pub static_pattern: bool,
    pub synthetic_width: u32,
    pub synthetic_height: u32,
    pub target_fps: u16,
    pub bitrate_kbps: Option<u32>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    #[default]
    Balanced,
    Hd,
    Ultra,
}

impl Quality {
    pub fn limits(self) -> (u32, u32, u32) {
        match self {
            Self::Balanced => (1920, 1200, 6000),
            Self::Hd => (2560, 1600, 10000),
            Self::Ultra => (3840, 2160, 16000),
        }
    }

    // Match advertised caps, never the actual desktop size or orientation.
    fn from_caps(caps: &neardesk_protocol::Capabilities) -> Self {
        [Self::Balanced, Self::Hd, Self::Ultra]
            .into_iter()
            .find(|q| {
                let (w, h, _) = q.limits();
                (w, h) == (caps.max_width, caps.max_height)
            })
            .unwrap_or_default()
    }

    fn ceiling(caps: &neardesk_protocol::Capabilities, override_kbps: Option<u32>) -> u32 {
        let preset = Self::from_caps(caps);
        override_kbps
            .unwrap_or(preset.limits().2)
            .saturating_mul(1000)
    }

    fn limit(self, mut caps: neardesk_protocol::Capabilities) -> neardesk_protocol::Capabilities {
        let (w, h, _) = self.limits();
        caps.max_width = caps.max_width.min(w);
        caps.max_height = caps.max_height.min(h);
        caps
    }
}

/// Configuration for launching a Client (controller) session.
#[derive(Clone)]
pub struct ClientOptions {
    pub quality: Quality,
    pub lifecycle: Arc<tokio::sync::Mutex<()>>,
    pub clipboard: bool,
    pub mapping: Option<bool>,
    pub ticket: String,
    pub password: Option<String>,
    pub relay: RelaySelection,
}

/// Handle to control a running Host or Client session from the GUI / CLI thread.
pub struct ActiveSession {
    pub telemetry: Arc<Mutex<SessionTelemetry>>,
    control_tx: Option<mpsc::UnboundedSender<ControlMessage>>,
    shutdown_tx: watch::Sender<bool>,
}

impl SessionTelemetry {
    pub fn sync_epoch(&self) -> Option<(u64, u64)> {
        (self.authorized(self.host_epoch) && self.clipboard && self.peer_clipboard)
            .then_some((self.host_epoch, self.client_epoch))
    }
    fn authorized(&self, epoch: u64) -> bool {
        !self.stopped
            && self.state == ConnectionState::Connected
            && self.control
            && self.host_epoch == epoch
    }
    // Check the grant under the same lock as native injection. A revoked
    // grant cannot be reused even after the host re-enables control.
    fn inject<I: neardesk_input::InputInjector>(
        &self,
        epoch: u64,
        backend: &mut SafeInputInjector<I>,
        ev: &InputEvent,
    ) -> Result<(), neardesk_input::InputError> {
        if self.authorized(epoch) {
            backend.handle_event(ev)
        } else {
            backend.release_all_modifiers()
        }
    }
    fn access(&self) -> ControlMessage {
        ControlMessage::Access {
            epoch: self.host_epoch,
            control: self.control,
            clipboard: self.clipboard,
        }
    }
}

impl ActiveSession {
    pub fn ack_redaction(&self, nonce: u64, seq: u64) {
        let mut t = self.telemetry.lock();
        if t.session_nonce == nonce
            && t.redaction_required == Some((nonce, seq))
            && t.redaction_acked != Some((nonce, seq))
        {
            t.redaction_acked = Some((nonce, seq));
            t.redact_notify.notify_waiters();
        }
    }
    #[cfg(test)]
    pub fn is_redaction_acked(&self, nonce: u64, seq: u64) -> bool {
        self.telemetry.lock().redaction_acked == Some((nonce, seq))
    }
    pub fn answer(&self, id: u64, allow: Option<bool>) {
        let mut t = self.telemetry.lock();
        if t.pending.as_ref().is_some_and(|p| p.0 == id) {
            t.pending = None;
            t.decision = Some(if t.deadline.is_some_and(|end| Instant::now() >= end) {
                None
            } else {
                allow
            });
            t.changed.notify_one();
        }
    }
    pub fn set_control(&self, enabled: bool) {
        let mut t = self.telemetry.lock();
        if t.ticket.is_some() && t.state == ConnectionState::Connected {
            t.control = enabled;
            t.host_epoch = rand::random();
            t.changed.notify_one();
        }
    }
    pub fn set_clipboard(&self, enabled: bool) {
        let mut t = self.telemetry.lock();
        t.clipboard = enabled;
        if let Some(tx) = &self.control_tx {
            t.client_epoch += 1;
            let _ = tx.send(ControlMessage::ClipboardPreference {
                epoch: t.client_epoch,
                enabled,
            });
        } else {
            t.host_epoch = rand::random();
            t.changed.notify_one();
        }
    }
    pub fn set_mapping(&self, enabled: bool) {
        self.send_input(InputEvent::ReleaseAllModifiers);
        self.telemetry.lock().mapping = enabled;
    }

    pub fn set_quality(&self, quality: Quality) -> bool {
        let (max_width, max_height, bitrate_kbps) = quality.limits();
        let mut t = self.telemetry.lock();
        if self.control_tx.as_ref().is_some_and(|tx| {
            tx.send(ControlMessage::SetQuality {
                max_width,
                max_height,
                bitrate_kbps,
            })
            .is_ok()
        }) {
            // Older streams can arrive after the new IDR, including on a downgrade.
            t.receive_limit = (
                t.receive_limit.0.max(max_width),
                t.receive_limit.1.max(max_height),
            );
            true
        } else {
            false
        }
    }

    pub fn select_display(&self, id: u32) {
        if let Some(tx) = &self.control_tx {
            let _ = tx.send(ControlMessage::SelectDisplay(id));
        }
    }
    pub fn display_id(&self) -> u32 {
        self.telemetry.lock().selected
    }

    /// Queues an [`InputEvent`] to be sent over the reliable control stream (Client mode).
    pub fn send_input(&self, event: InputEvent) {
        if let Some(tx) = &self.control_tx {
            let t = self.telemetry.lock();
            if t.authorized(t.host_epoch) {
                let event = match event {
                    InputEvent::Key { code, pressed } if t.mapping => InputEvent::Key {
                        code: neardesk_input::ModifierTracker::new(true).process_key(code, pressed),
                        pressed,
                    },
                    other => other,
                };
                let _ = tx.send(ControlMessage::Input(t.host_epoch, event));
            }
        }
    }

    /// Requests an immediate IDR keyframe (PLI) from the host (Client mode).
    pub fn request_keyframe(&self, reason: KeyframeReason) {
        if let Some(tx) = &self.control_tx {
            let _ = tx.send(ControlMessage::RequestKeyframe { reason });
        }
    }

    fn standby(&self, t: &SessionTelemetry) -> bool {
        self.control_tx.is_none()
            && !t.stopped
            && t.pending.is_none()
            && (t.state == ConnectionState::HostingWaiting
                || (t.state == ConnectionState::Connecting && t.ticket.is_none()))
    }

    pub fn can_suspend(&self) -> bool {
        self.standby(&self.telemetry.lock())
    }

    pub fn suspend(&self) -> bool {
        // Claim standby under the same lock that publishes an incoming peer.
        let mut t = self.telemetry.lock();
        if !self.standby(&t) {
            return false;
        }
        t.stopped = true;
        let _ = self.shutdown_tx.send(true);
        true
    }

    /// Gracefully disconnects the active session and releases all remote modifiers.
    pub fn disconnect(&self) {
        let mut t = self.telemetry.lock();
        t.stopped = true;
        t.pending = None;
        t.decision = None;
        t.control = false;
        t.ticket = None;
        t.relay_ready = false;
        t.changed.notify_one();
        t.redact_notify.notify_waiters();
        drop(t);
        let _ = self.shutdown_tx.send(true);
    }

    #[must_use]
    pub fn snapshot(&self) -> SessionTelemetry {
        self.telemetry.lock().clone()
    }
}

impl Drop for ActiveSession {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Starts a Host (controlled / screen-sharing) session on the provided Tokio runtime.
pub fn start_host_session(
    rt: &tokio::runtime::Handle,
    opts: HostOptions,
    on_repaint: Arc<dyn Fn() + Send + Sync>,
) -> ActiveSession {
    let session_nonce = loop {
        let n: u64 = rand::random();
        if n != 0 {
            break n;
        }
    };
    let telemetry = Arc::new(Mutex::new(SessionTelemetry {
        state: ConnectionState::Connecting,
        session_nonce,
        relay_enabled: !matches!(opts.relay, RelaySelection::Disabled),
        relay_only: matches!(opts.relay, RelaySelection::RelayOnly(_)),
        clipboard: opts.clipboard,
        ..Default::default()
    }));
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let tel_clone = Arc::clone(&telemetry);

    rt.spawn(async move {
        // Drop the host identity (including its file lock) before waking
        // anyone waiting for listener teardown.
        let _listener = opts.identity.listener.clone().lock_owned().await;
        let opts = opts;
        if *shutdown_rx.borrow() {
            return;
        }
        let (key, port, session_token) = opts.identity.credentials();

        let transport_cfg = TransportConfig {
            relay: opts.relay.clone(),
            max_inflight_video_streams: 16,
            video_frame_timeout: Duration::from_millis(500),
        };

        let bound = tokio::select! {
            biased;
            _=shutdown_rx.changed()=>return,
            result=TransportEndpoint::bind_host(transport_cfg,key,port)=>result,
        };
        let endpoint = match bound {
            Ok(ep) => ep,
            Err(e) => {
                tel_clone.lock().state = ConnectionState::Error(format!("bind failed: {e}"));
                on_repaint();
                return;
            }
        };

        if *shutdown_rx.borrow() {
            endpoint.close().await;
            return;
        }
        if let Some(port) = endpoint.local_port()
            && opts.identity.update_port(port).is_err()
        {
            tel_clone.lock().state = ConnectionState::Error("identity write".into());
            on_repaint();
            endpoint.close().await;
            return;
        }
        tokio::select! {
            biased;
            _=shutdown_rx.changed()=>{endpoint.close().await;return;}
            _=endpoint.wait_discovery()=>{}
        }
        let routes = endpoint.watch_routes(session_token, |ticket, ready| {
            let encoded = ticket.encode_string();
            let mut t = tel_clone.lock();
            if t.stopped || matches!(t.state, ConnectionState::Error(_)) {
                return;
            }
            let Ok(encoded) = encoded else {
                t.ticket = None;
                t.state = ConnectionState::Error("ticket encode".into());
                drop(t);
                on_repaint();
                return;
            };
            if t.ticket.as_ref() == Some(&encoded) && t.relay_ready == ready {
                return;
            }
            if t.ticket.is_none() {
                t.local_id = opts.identity.fingerprint.clone();
                t.state = ConnectionState::HostingWaiting;
            }
            t.ticket = Some(encoded);
            t.relay_ready = ready;
            drop(t);
            on_repaint();
        });
        let peers = async {
            loop {
                let accept_res = tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                        continue;
                    }
                    res = endpoint.accept_session() => res,
                };

                let mut session = match accept_res {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::warn!("accept failed: {e}");
                        continue;
                    }
                };

                {
                    let mut t = tel_clone.lock();
                    if t.stopped {
                        break;
                    }
                    t.state = ConnectionState::Connecting;
                }
                on_repaint();
                if let Err(e) = run_host_peer_loop(
                    &mut session,
                    session_token,
                    &opts,
                    Arc::clone(&tel_clone),
                    &mut shutdown_rx,
                    Arc::clone(&on_repaint),
                )
                .await
                {
                    tracing::warn!("host peer session ended: {e}");
                    if e.is::<neardesk_capture::CaptureError>()
                        || e.is::<neardesk_input::InputError>()
                    {
                        let mut t = tel_clone.lock();
                        t.ticket = None;
                        t.state = ConnectionState::Error(e.to_string());
                        drop(t);
                        on_repaint();
                        break;
                    }
                }

                session.close(b"session ended");
                if *shutdown_rx.borrow() {
                    break;
                }
                {
                    let mut t = tel_clone.lock();
                    t.state = ConnectionState::HostingWaiting;
                    t.pending = None;
                    t.control = false;
                    t.peer_clipboard = false;
                    t.redaction_required = None;
                    t.redaction_acked = None;
                    t.fps = 0.0;
                    t.rtt_ms = None;
                }
                on_repaint();
            }
        };
        tokio::select! {
            biased;
            _=routes=>{},
            _=peers=>{},
        }
        endpoint.close().await;
    });

    ActiveSession {
        telemetry,
        control_tx: None,
        shutdown_tx,
    }
}

async fn await_consent(telemetry: &Mutex<SessionTelemetry>, limit: Duration) -> Option<bool> {
    let changed = telemetry.lock().changed.clone();
    tokio::time::timeout(limit, async {
        loop {
            {
                let mut t = telemetry.lock();
                if t.stopped {
                    return None;
                }
                if let Some(d) = t.decision.take() {
                    return d;
                }
            }
            changed.notified().await;
        }
    })
    .await
    .ok()
    .flatten()
}

/// Waits for the desktop UI to confirm that a redacted frame (hiding sensitive
/// password fields, drafts, and ticket modals) has been presented before capture starts.
async fn wait_for_ui_redaction(
    telemetry: &Mutex<SessionTelemetry>,
    nonce: u64,
    seq: u64,
    limit: Duration,
) -> bool {
    let notify = telemetry.lock().redact_notify.clone();
    tokio::time::timeout(limit, async {
        loop {
            let notified = notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let t = telemetry.lock();
                if t.stopped {
                    return false;
                }
                if t.session_nonce == nonce && t.redaction_acked == Some((nonce, seq)) {
                    return true;
                }
            }
            notified.await;
        }
    })
    .await
    .unwrap_or(false)
}

fn release_input<I: neardesk_input::InputInjector>(injector: Option<&mut SafeInputInjector<I>>) {
    if let Some(inj) = injector
        && inj.release_all_modifiers().is_err()
    {
        tracing::warn!("无法释放全部修饰键");
    }
}

async fn reject_handshake(tx: &mut neardesk_transport::ControlSender, reason: &str) {
    let _ = tokio::time::timeout(Duration::from_millis(250), async {
        tx.send(&ControlMessage::HandshakeResp(HandshakeResponse {
            protocol_version: PROTOCOL_VERSION,
            accepted: false,
            reject_reason: Some(reason.into()),
            negotiated: None,
            host_capabilities: neardesk_protocol::Capabilities::software(),
        }))
        .await?;
        tx.finish_and_wait().await
    })
    .await;
}

fn probe_dimensions(
    display_width: u32,
    display_height: u32,
    peer_max_width: u32,
    peer_max_height: u32,
) -> (u32, u32) {
    if display_width == 0 || display_height == 0 {
        return (16, 16);
    }
    let max_w = peer_max_width.clamp(16, 3840);
    let max_h = peer_max_height.clamp(16, 2160);
    let scale = (f64::from(max_w) / f64::from(display_width))
        .min(f64::from(max_h) / f64::from(display_height))
        .min(1.);
    let width = ((f64::from(display_width) * scale).round() as u32 & !1).max(16);
    let height = ((f64::from(display_height) * scale).round() as u32 & !1).max(16);
    (width, height)
}

fn client_probe_dimensions(quality: Quality) -> (u32, u32) {
    let (max_w, max_h, _) = quality.limits();
    // Non-16-aligned in both width and height (648 % 16 == 8, 360 % 16 == 8) so
    // connect-time probing stays fast while catching padded hardware outputs.
    (max_w.min(648), max_h.min(360))
}

fn valid_quality(w: u32, h: u32, kbps: u32) -> bool {
    (64..=3840).contains(&w) && (64..=2160).contains(&h) && (250..=50000).contains(&kbps)
}

async fn run_host_peer_loop(
    session: &mut neardesk_transport::TransportSession,
    expected_token: [u8; 16],
    opts: &HostOptions,
    telemetry: Arc<Mutex<SessionTelemetry>>,
    shutdown_rx: &mut watch::Receiver<bool>,
    on_repaint: Arc<dyn Fn() + Send + Sync>,
) -> anyhow::Result<()> {
    let (mut ctrl_tx, mut ctrl_rx) = session
        .take_control()
        .ok_or_else(|| anyhow::anyhow!("control stream unavailable"))?;

    // 1. Handshake
    let first_msg = tokio::select! {
        _=shutdown_rx.changed()=>return Ok(()),
        result=tokio::time::timeout(Duration::from_secs(10), ctrl_rx.recv())=>result??,
    };
    let (mut req, supplied_password) = match first_msg {
        ControlMessage::HandshakeReq(req) => (req, None),
        ControlMessage::HandshakeWithPassword { request, password } => (request, Some(password)),
        _ => anyhow::bail!("expected handshake as first control message"),
    };

    #[cfg(test)]
    if req.session_token != expected_token {
        telemetry.lock().rejected_token = true;
    }
    if req.session_token != expected_token || req.protocol_version != PROTOCOL_VERSION {
        reject_handshake(&mut ctrl_tx, "invalid ticket").await;
        anyhow::bail!("invalid ticket or protocol version")
    }
    let conn = session.connection();
    let (changed, control) = if let Some(password) = supplied_password {
        let changed = {
            let mut t = telemetry.lock();
            anyhow::ensure!(!t.stopped, "stopped");
            t.state = ConnectionState::Connecting;
            t.deadline = None;
            t.pending = None;
            t.decision = None;
            t.changed.clone()
        };
        let store = opts.access_password.clone();
        let outcome = if let Some(fast) = store.precheck(&password) {
            fast
        } else {
            let permit = tokio::select! {
                _ = shutdown_rx.changed() => return Ok(()),
                _ = conn.closed() => return Ok(()),
                res = tokio::time::timeout(
                    Duration::from_secs(5),
                    store.verify_permits.clone().acquire_owned(),
                ) => match res {
                    Ok(Ok(permit)) => permit,
                    _ => {
                        reject_handshake(&mut ctrl_tx, "too many attempts").await;
                        anyhow::bail!("password verification saturated");
                    }
                }
            };
            if *shutdown_rx.borrow() || conn.close_reason().is_some() {
                drop(permit);
                return Ok(());
            }
            tokio::select! {
                _ = shutdown_rx.changed() => return Ok(()),
                _ = conn.closed() => return Ok(()),
                result = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    store.verify(&password)
                }) => result?,
            }
        };
        match outcome {
            VerifyOutcome::Accepted => (changed, true),
            VerifyOutcome::Disabled => {
                reject_handshake(&mut ctrl_tx, "password disabled").await;
                anyhow::bail!("access password disabled");
            }
            VerifyOutcome::RateLimited => {
                reject_handshake(&mut ctrl_tx, "too many attempts").await;
                anyhow::bail!("too many password attempts");
            }
            VerifyOutcome::WrongPassword => {
                reject_handshake(&mut ctrl_tx, "wrong password").await;
                anyhow::bail!("wrong access password");
            }
        }
    } else {
        let changed = {
            let mut t = telemetry.lock();
            anyhow::ensure!(!t.stopped, "stopped");
            t.state = ConnectionState::Connecting;
            t.deadline = Some(Instant::now() + Duration::from_secs(30));
            t.pending = Some((
                rand::random(),
                conn.remote_id().to_string().chars().take(12).collect(),
            ));
            t.decision = None;
            t.changed.clone()
        };
        on_repaint();
        let decision = tokio::select! {
            _=shutdown_rx.changed()=>return Ok(()),
            _=conn.closed()=>return Ok(()),
            result=await_consent(&telemetry,Duration::from_secs(30))=>result,
        };
        let Some(control) = decision else {
            reject_handshake(&mut ctrl_tx, "access denied").await;
            anyhow::bail!("access denied or timed out")
        };
        (changed, control)
    };
    let (nonce, redact_seq, redact_timeout) = {
        let mut t = telemetry.lock();
        anyhow::ensure!(!t.stopped, "stopped");
        t.control = control;
        t.host_epoch = rand::random();
        t.redaction_counter = t.redaction_counter.wrapping_add(1).max(1);
        let next_seq = t.redaction_counter;
        let nonce = t.session_nonce;
        t.redaction_required = Some((nonce, next_seq));
        t.redaction_acked = None;
        #[cfg(test)]
        let limit = t.redaction_timeout;
        #[cfg(not(test))]
        let limit = Duration::from_secs(2);
        (nonce, next_seq, limit)
    };
    on_repaint();
    if opts.require_ui_redaction {
        let acked = tokio::select! {
            _ = shutdown_rx.changed() => return Ok(()),
            _ = conn.closed() => return Ok(()),
            ok = wait_for_ui_redaction(&telemetry, nonce, redact_seq, redact_timeout) => ok,
        };
        if !acked {
            reject_handshake(&mut ctrl_tx, "ui redaction timeout").await;
            anyhow::bail!("ui redaction timed out before capture");
        }
    }
    #[cfg(test)]
    {
        telemetry.lock().capturer_created = true;
    }
    let options = opts.clone();
    let peer = req.capabilities.clone();
    let (mut capturer, registry) = tokio::task::spawn_blocking(move || {
        let cap: Box<dyn neardesk_capture::ScreenCapturer> =
            if options.static_pattern && options.force_synthetic {
                Box::new(
                    neardesk_capture::SyntheticCapturer::new(
                        options.synthetic_width,
                        options.synthetic_height,
                    )
                    .with_static_mode(true),
                )
            } else {
                create_capturer(
                    options.force_synthetic,
                    options.synthetic_width,
                    options.synthetic_height,
                )?
            };
        let d = cap.selected_display();
        let (probe_w, probe_h) =
            probe_dimensions(d.width, d.height, peer.max_width, peer.max_height);
        let registry = Registry::probe(probe_w, probe_h);
        Ok::<_, anyhow::Error>((cap, registry))
    })
    .await??;
    anyhow::ensure!(
        !*shutdown_rx.borrow() && conn.close_reason().is_none(),
        "session ended during setup"
    );
    let display = capturer.selected_display().clone();
    let mut host_caps = registry.capabilities();
    host_caps.max_fps = opts.target_fps;

    let mut negotiated = match negotiate_session(
        &req,
        &host_caps,
        &expected_token,
        display.width,
        display.height,
    ) {
        Ok(neg) => {
            capturer = tokio::task::spawn_blocking(move || {
                capturer.configure(display.id, neg.width, neg.height, neg.target_fps)?;
                Ok::<_, anyhow::Error>(capturer)
            })
            .await??;
            ctrl_tx
                .send(&ControlMessage::HandshakeResp(HandshakeResponse {
                    protocol_version: PROTOCOL_VERSION,
                    accepted: true,
                    reject_reason: None,
                    negotiated: Some(neg.clone()),
                    host_capabilities: host_caps.clone(),
                }))
                .await?;
            neg
        }
        Err(e) => {
            let _ = ctrl_tx
                .send(&ControlMessage::HandshakeResp(HandshakeResponse {
                    protocol_version: PROTOCOL_VERSION,
                    accepted: false,
                    reject_reason: Some(e.to_string()),
                    negotiated: None,
                    host_capabilities: host_caps.clone(),
                }))
                .await;
            return Err(e.into());
        }
    };

    {
        let mut t = telemetry.lock();
        anyhow::ensure!(!t.stopped, "stopped");
        t.state = ConnectionState::Connected;
        t.width = negotiated.width;
        t.height = negotiated.height;
        t.pixel_format = negotiated.pixel_format;
        t.codec = negotiated.codec;
        t.selected = display.id;
        t.displays = capturer
            .displays()
            .iter()
            .map(|d| (d.id, d.name.clone()))
            .collect();
    }
    on_repaint();

    let _clipboard = crate::clipboard::start(conn, telemetry.clone(), true);
    let access = telemetry.lock().access();
    ctrl_tx.send(&access).await?;
    let items = telemetry.lock().displays.clone();
    ctrl_tx
        .send(&ControlMessage::Displays {
            items: items.clone(),
            selected: display.id,
        })
        .await?;
    let (updates, mut reports) = mpsc::channel(4);
    // Coalesce each kind independently so changing quality never loses a display selection.
    let (quality_tx, mut quality_rx) = watch::channel((0, 0, 0));
    let (switch, mut requested) = watch::channel(display.id);
    let geom = geometry_for(capturer.input_bounds());
    let (geometry, geom_rx) = watch::channel((display.id, geom));
    let activity = Arc::new(AtomicBool::new(false));
    let input_seen = activity.clone();
    // Synthetic sources never inject or retain remote input.
    let swap_cmd_ctrl = false; // mapped by the client before transmission
    let portal = capturer.portal_input();
    let native = !opts.force_synthetic && portal.is_none();
    let mut injector = if !native || !control {
        None
    } else {
        Some(SafeInputInjector::new(
            NativeInjector::new()?,
            geom,
            swap_cmd_ctrl,
        ))
    };

    // 3. Spawn control message receiver loop (input + ping-pong + PLI)
    let software = Arc::new(AtomicBool::new(false));
    let remote_switch = software.clone();
    let pli_flag = Arc::new(AtomicBool::new(true));
    let peer_disconnected = Arc::new(AtomicBool::new(false));

    let pli_clone = Arc::clone(&pli_flag);
    let disc_clone = Arc::clone(&peer_disconnected);
    let mut ctrl_task = tokio::task::JoinSet::new();
    let permissions = telemetry.clone();
    let refresh = on_repaint.clone();
    let mut stop_input = shutdown_rx.clone();
    #[cfg(test)]
    let test_input = permissions.lock().test_input.clone();
    ctrl_task.spawn(async move {
        let mut pointer_display = None;
        let mut portal_keys = neardesk_input::ModifierTracker::new(swap_cmd_ctrl);
        let mut reader = tokio::task::JoinSet::new();
        let (incoming, mut messages) = mpsc::channel(16);
        reader.spawn(async move {
            while let Ok(msg) = ctrl_rx.recv().await {
                if incoming.send(msg).await.is_err() {
                    break;
                }
            }
        });
        let (write, mut outgoing) = mpsc::channel(16);
        reader.spawn(async move {
            while let Some(msg) = outgoing.recv().await {
                if ctrl_tx.send(&msg).await.is_err() {
                    break;
                }
            }
        });
        loop {
            let msg = tokio::select! {
                biased;
                _ = stop_input.changed() => break,
                _ = changed.notified() => {
                    if let Some(inj) = injector.as_mut() {
                        let _ = inj.release_all_modifiers();
                    }
                    #[cfg(test)]
                    release_input(test_input.lock().as_mut());
                    let _ = portal_keys.drain_held();
                    if let Some(p) = &portal {
                        let tx = p.clone();
                        let release = tokio::task::spawn_blocking(move || {
                            tx.send(InputEvent::ReleaseAllModifiers)
                        });
                        if !matches!(release.await, Ok(Ok(()))) { break }
                    }
                    // A view-only session does not need native accessibility.
                    if native && injector.is_none() && permissions.lock().control {
                        match NativeInjector::new() {
                            Ok(backend) => injector = Some(SafeInputInjector::new(backend, geom, false)),
                            Err(e) => {
                                tracing::warn!("unable to enable remote input: {e}");
                                permissions.lock().control = false;
                                refresh();
                            }
                        }
                    }
                    if write.try_send(permissions.lock().access()).is_err() { break }
                    continue
                }
                Some(update) = reports.recv() => {
                    if write.try_send(update).is_err() { break }
                    continue
                }
                msg = messages.recv() => {
                    let Some(m) = msg else { break };
                    m
                }
            };

            match msg {
                ControlMessage::UseSoftware => {
                    remote_switch.store(true, Ordering::Release);
                    pli_clone.store(true, Ordering::Release);
                }
                ControlMessage::SetQuality { max_width, max_height, bitrate_kbps }
                    if valid_quality(max_width, max_height, bitrate_kbps) => {
                    quality_tx.send_replace((max_width, max_height, bitrate_kbps));
                }
                ControlMessage::SelectDisplay(id) => {
                    switch.send_replace(id);
                }
                ControlMessage::ClipboardPreference { epoch, enabled } => {
                    let mut t = permissions.lock();
                    t.peer_clipboard = enabled;
                    t.client_epoch = epoch;
                    drop(t);
                    refresh();
                }
                ControlMessage::Input(epoch, ev) => {
                    if !permissions.lock().authorized(epoch) { continue; }
                    input_seen.store(true, Ordering::Release);
                    let (id, geom) = *geom_rx.borrow();
                    if !pointer_on_display(&mut pointer_display, id, &ev) {
                        continue;
                    }
                    if let Some(p) = &portal {
                        let ev = match ev {
                            InputEvent::Key { code, pressed } => InputEvent::Key {
                                code: portal_keys.process_key(code, pressed),
                                pressed,
                            },
                            InputEvent::ReleaseAllModifiers => {
                                let _ = portal_keys.drain_held();
                                InputEvent::ReleaseAllModifiers
                            }
                            other => other,
                        };
                        match p.try_send(ev) {
                            Ok(()) => {}
                            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => break,
                            Err(std::sync::mpsc::TrySendError::Full(event)) => {
                                // Preserve key/button releases without blocking the async worker.
                                let tx = p.clone();
                                if !matches!(
                                    tokio::task::spawn_blocking(move || tx.send(event)).await,
                                    Ok(Ok(()))
                                ) {
                                    break;
                                }
                            }
                        }
                        continue;
                    }
                    #[cfg(test)]
                    if let Some(mock)=test_input.lock().as_mut(){
                        mock.set_geometry(geom);
                        let _=permissions.lock().inject(epoch,mock,&ev);
                    }
                    if let Some(inj) = injector.as_mut() {
                        inj.set_geometry(geom);
                        if let Err(e) = permissions.lock().inject(epoch, inj, &ev) {
                            tracing::debug!("input inject error: {e}");
                        }
                    }
                }
                ControlMessage::RequestKeyframe { .. } => {
                    pli_clone.store(true, Ordering::Release);
                }
                ControlMessage::Ping { seq, sent_us } => {
                    if write.try_send(ControlMessage::Pong { seq, sent_us })
                        .is_err()
                    {
                        break;
                    }
                }
                ControlMessage::Disconnect { .. } => {
                    tracing::info!("peer requested disconnect");
                    break;
                }
                _ => {}
            }
        }
        // Always release modifiers when control channel ends!
        if let Some(p) = portal {
            let _ = tokio::task::spawn_blocking(move || p.send(InputEvent::ReleaseAllModifiers)).await;
        }
        permissions.lock().control = false;
        release_input(injector.as_mut());
        #[cfg(test)]
        release_input(test_input.lock().as_mut());
        drop(injector);
        disc_clone.store(true, Ordering::Release);
    });

    // 4. Capture -> Encode -> QUIC uni-stream loop
    let mut enc_cfg = EncoderConfig::low_latency_default(negotiated.width, negotiated.height);
    enc_cfg.target_fps = negotiated.target_fps;
    enc_cfg.smooth = Quality::from_caps(&req.capabilities) == Quality::Balanced;
    enc_cfg.bitrate_bps = Quality::ceiling(&req.capabilities, opts.bitrate_kbps);
    enc_cfg.pixel_format = negotiated.pixel_format;
    let mut profile = (negotiated.codec, negotiated.pixel_format);
    let mut software_active = false;
    let mut encoder = registry.encoder(profile, enc_cfg)?;
    let mut gate = Activity::default();
    let mut window = neardesk_transport::video::AckWindow::default();
    let mut bitrate = None;
    let mut abr = Abr::new(enc_cfg.bitrate_bps);
    let mut seq = 0;
    let mut bytes = 0usize;
    let mut encode_ms = 0.;
    let mut next = tokio::time::Instant::now();
    let mut video_tx = session.video_sender();
    let stats_handle = session.stats_handle();

    let frame_interval = Duration::from_secs_f64(1.0 / f64::from(negotiated.target_fps.max(1)));
    let mut fps_window_start = Instant::now();
    let mut fps_frames = 0u32;

    loop {
        if *shutdown_rx.borrow() || peer_disconnected.load(Ordering::Acquire) {
            break;
        }

        let display_change = requested.has_changed().unwrap_or(false);
        let quality_change = !display_change && quality_rx.has_changed().unwrap_or(false);
        if display_change || quality_change {
            let current = capturer.selected_display().id;
            let id = if display_change {
                *requested.borrow_and_update()
            } else {
                current
            };
            let mut candidate_req = req.clone();
            let mut next_cfg = enc_cfg;
            if quality_change {
                let (w, h, kbps) = *quality_rx.borrow_and_update();
                candidate_req.capabilities.max_width = w;
                candidate_req.capabilities.max_height = h;
                next_cfg.bitrate_bps = opts.bitrate_kbps.unwrap_or(kbps) * 1000;
                next_cfg.smooth =
                    Quality::from_caps(&candidate_req.capabilities) == Quality::Balanced;
            }
            if (id != current || quality_change)
                && let Some(d) = capturer.displays().iter().find(|d| d.id == id).cloned()
                && let Ok(params) = negotiate_session(
                    &candidate_req,
                    &host_caps,
                    &expected_token,
                    d.width,
                    d.height,
                )
            {
                next_cfg.width = params.width;
                next_cfg.height = params.height;
                let current_registry = registry.clone();
                // Verify the active profile at the switched dimensions before touching the old capture.
                let result = tokio::task::spawn_blocking(move || {
                    let (next_registry, next_profile, next_sw) = if software_active {
                        (Registry::default(), SOFTWARE, true)
                    } else if current_registry.verify_profile(
                        profile,
                        next_cfg.width,
                        next_cfg.height,
                    ) {
                        (current_registry, profile, false)
                    } else {
                        tracing::warn!(
                            ?profile,
                            width = next_cfg.width,
                            height = next_cfg.height,
                            "hardware profile unavailable at switched resolution; falling back to OpenH264"
                        );
                        (Registry::default(), SOFTWARE, true)
                    };
                    let mut candidate_cfg = next_cfg;
                    candidate_cfg.pixel_format = next_profile.1;
                    if next_sw {
                        let mut candidate = next_registry.encoder(next_profile, candidate_cfg)?;
                        // A scaled dimension may be below the synthetic desktop's 64 px minimum.
                        let stride = candidate_cfg.width as usize * 4;
                        let probe = neardesk_capture::CapturedFrame {
                            width: candidate_cfg.width,
                            height: candidate_cfg.height,
                            stride,
                            timestamp_us: 0,
                            changed: true,
                            pixel_format: PixelFormat::Bgra,
                            data: Arc::new(vec![0; stride * candidate_cfg.height as usize]),
                        };
                        anyhow::ensure!(
                            candidate
                                .encode(&probe)?
                                .is_some_and(|frame| frame.is_keyframe),
                            "missing switch IDR"
                        );
                    }
                    let fresh = next_registry.encoder(next_profile, candidate_cfg)?;
                    Ok::<_, anyhow::Error>((fresh, next_profile, next_sw, candidate_cfg))
                })
                .await;
                let Ok(Ok((new_encoder, next_profile, next_sw, candidate_cfg))) = result else {
                    tracing::warn!(id, "display encoder probe failed; keeping old display");
                    continue;
                };
                let (returned, configured) = tokio::task::spawn_blocking(move || {
                    let result =
                        capturer.configure(id, params.width, params.height, params.target_fps);
                    (capturer, result)
                })
                .await?;
                capturer = returned;
                if let Err(error) = configured {
                    tracing::warn!(id, %error, "display configuration failed; keeping old display");
                    continue;
                }
                gate = Activity::default();
                req = candidate_req;
                if quality_change {
                    abr = Abr::new(candidate_cfg.bitrate_bps);
                }
                bitrate = None;
                negotiated = params;
                profile = next_profile;
                software_active = next_sw;
                enc_cfg = candidate_cfg;
                encoder = new_encoder;
                geometry.send_replace((id, geometry_for(capturer.input_bounds())));
                pli_flag.store(true, Ordering::Release);
                {
                    let mut t = telemetry.lock();
                    t.selected = id;
                    t.width = negotiated.width;
                    t.height = negotiated.height;
                    t.codec = profile.0;
                    t.pixel_format = profile.1;
                }
                updates
                    .send(ControlMessage::Displays {
                        items: items.clone(),
                        selected: id,
                    })
                    .await?;
            }
        }
        let force = pli_flag.swap(false, Ordering::AcqRel);
        let active = activity.swap(false, Ordering::AcqRel);
        let adjustment = bitrate.take();
        let downgrade = software.load(Ordering::Acquire) && !software_active;
        let (cap, codec, output, new_gate, downgraded) = tokio::task::spawn_blocking(move || {
            if let Some(bps) = adjustment {
                encoder.set_bitrate_bps(bps)?;
            }
            let frame = capturer.capture_frame()?;
            // Static capturers return the last buffer with changed=false.
            let now = Instant::now();
            let dynamic = gate.transmit(now, frame.changed, active);
            let plan = gate.plan(
                now,
                dynamic || downgrade,
                force,
                encoder.keyframe_restarts_pipeline(),
            );
            let output = if let Some(plan) = plan {
                let refine = plan == crate::flow::FramePlan::Refine;
                let frame = fit_frame(frame, enc_cfg.width, enc_cfg.height)?;
                if plan != crate::flow::FramePlan::Encode {
                    encoder.request_keyframe();
                }
                let start = Instant::now();
                let result = encode_with_fallback(
                    &mut encoder,
                    &frame,
                    enc_cfg,
                    downgrade,
                    &mut software_active,
                )?;
                result.map(|e| (e, start.elapsed().as_secs_f32() * 1000., dynamic, refine))
            } else {
                None
            };
            Ok::<_, anyhow::Error>((capturer, encoder, output, gate, software_active))
        })
        .await??;
        capturer = cap;
        encoder = codec;
        gate = new_gate;
        if downgraded && !software_active {
            software_active = true;
            profile = SOFTWARE;
            enc_cfg.pixel_format = profile.1;
            let mut t = telemetry.lock();
            t.codec = profile.0;
            t.pixel_format = profile.1;
        }
        if let Some((encoded, ms, dynamic, refine)) = output {
            encode_ms = ms;
            bytes += encoded.data.len();
            let header = VideoFrameHeader {
                seq,
                timestamp_us: encoded.timestamp_us,
                width: encoded.width,
                height: encoded.height,
                pixel_format: encoded.pixel_format,
                codec: encoded.codec,
                is_keyframe: encoded.is_keyframe,
                payload_len: encoded.data.len() as u32,
            };
            window.update(stats_handle.stats().rtt_ms, frame_interval);
            video_tx.tune(window);
            video_tx
                .send_tracked(&header, &encoded.data, dynamic.then(|| gate.batch()))
                .await?;
            #[cfg(test)]
            {
                telemetry.lock().keyframe_restarts_pipeline = encoder.keyframe_restarts_pipeline();
            }
            if refine {
                #[cfg(test)]
                {
                    assert!(encoded.is_keyframe);
                    telemetry.lock().refinements += 1;
                }
                gate.refined();
            }

            seq += 1;
            fps_frames += 1;
        }
        let elapsed = fps_window_start.elapsed();
        if elapsed >= Duration::from_millis(500) {
            let fps = fps_frames as f32 / elapsed.as_secs_f32();
            let cstats = stats_handle.stats();
            let vstats = video_tx.stats();
            if let Some(bps) = abr.sample(&cstats, vstats.frames_dropped_stale) {
                enc_cfg.bitrate_bps = bps;
                // Both encoders emit an IDR on the next frame after a rate
                // change. Control-only RTT jitter must not wake an idle screen.
                bitrate = Some(bps);
            }
            if fps_frames > 0 {
                let _ = updates.try_send(ControlMessage::VideoStats {
                    encode_ms,
                    dropped: vstats.frames_dropped_stale,
                });
            }
            {
                let mut t = telemetry.lock();
                t.fps = fps;
                t.path_kind = cstats.path_kind;
                t.rtt_ms = cstats.rtt_ms;
                t.dropped_stale_frames = vstats.frames_dropped_stale;
                t.sent_bytes = cstats.bytes;
                t.encode_ms = encode_ms;
                t.kbps = bytes as f32 * 0.008 / elapsed.as_secs_f32();
                bytes = 0;
            }
            on_repaint();
            fps_frames = 0;
            fps_window_start = Instant::now();
        }

        next += frame_interval;
        next = next.max(tokio::time::Instant::now());
        tokio::select! {
        _=shutdown_rx.changed()=>break,
        _=tokio::time::sleep_until(next)=>{}
        }
    }
    // Let the input worker finish releasing native and portal modifiers before rebinding.
    let _ = ctrl_task.join_next().await;
    Ok(())
}

/// Starts a Client (controller / viewer) session on the provided Tokio runtime.
pub fn start_client_session(
    rt: &tokio::runtime::Handle,
    opts: ClientOptions,
    latest_frame: LatestFrameSlot,
    on_repaint: Arc<dyn Fn() + Send + Sync>,
) -> ActiveSession {
    let telemetry = Arc::new(Mutex::new(SessionTelemetry {
        state: ConnectionState::Connecting,
        clipboard: opts.clipboard,
        ..Default::default()
    }));
    let (control_tx, mut control_rx) = mpsc::unbounded_channel::<ControlMessage>();
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

    let recovery_tx = control_tx.clone();
    let ingress_pli_tx = control_tx.clone();
    let preferences = control_tx.clone();
    let tel_clone = Arc::clone(&telemetry);
    let client_loop = async move {
        // The desktop serializes roles through close(), without sharing credentials.
        let _guard = opts.lifecycle.lock().await;
        if *shutdown_rx.borrow() {
            return;
        }
        let ticket = match ConnectionTicket::decode_string(&opts.ticket) {
            Ok(t) => t,
            Err(e) => {
                tel_clone.lock().state = ConnectionState::Error(format!("invalid ticket: {e}"));
                on_repaint();
                return;
            }
        };

        // If the user didn't pass an explicit custom relay, adopt any relay embedded in the ticket.
        let relay = match opts.relay.clone() {
            RelaySelection::DefaultPublic if !ticket.relay_urls.is_empty() => {
                RelaySelection::Custom(ticket.relay_urls.clone())
            }
            other => other,
        };

        let transport_cfg = TransportConfig {
            relay,
            max_inflight_video_streams: 16,
            video_frame_timeout: Duration::from_millis(500),
        };

        let bound = tokio::select! {
            biased;
            _=shutdown_rx.changed()=>return,
            result=TransportEndpoint::bind_client(transport_cfg)=>result,
        };
        let endpoint = match bound {
            Ok(ep) => ep,
            Err(e) => {
                tel_clone.lock().state = ConnectionState::Error(format!("bind failed: {e}"));
                on_repaint();
                return;
            }
        };

        let local_id = iroh::EndpointId::from_bytes(&endpoint.endpoint_id_bytes())
            .expect("local identity")
            .to_string()
            .chars()
            .take(12)
            .collect();
        tel_clone.lock().local_id = local_id;
        on_repaint();
        tokio::select! {
            biased;
            _=shutdown_rx.changed()=>{endpoint.close().await;return;}
            _=endpoint.wait_discovery()=>{}
        }
        let (probe_w, probe_h) = client_probe_dimensions(opts.quality);
        let registry = tokio::select! {
            _=shutdown_rx.changed()=>{endpoint.close().await;return;}
            result=tokio::task::spawn_blocking(move || Registry::probe(probe_w, probe_h))=>result.unwrap_or_default(),
        };
        let missing_relay = ticket.relay_urls.is_empty()
            && !matches!(
                opts.relay,
                RelaySelection::Custom(_) | RelaySelection::RelayOnly(_)
            );
        let connected = tokio::select! {
            _=shutdown_rx.changed()=>{endpoint.close().await;return;}
            result=endpoint.connect_ticket(&ticket)=>result,
        };
        let mut session = match connected {
            Ok(s) => s,
            Err(e) => {
                tel_clone.lock().state = ConnectionState::Error(if missing_relay {
                    "missing relay".into()
                } else {
                    format!("connect failed: {e}")
                });
                on_repaint();
                endpoint.close().await;
                return;
            }
        };

        let Some((mut ctrl_send, mut ctrl_recv)) = session.take_control() else {
            tel_clone.lock().state = ConnectionState::Error("missing control stream".into());
            on_repaint();
            endpoint.close().await;
            return;
        };

        tel_clone.lock().state = ConnectionState::SendingRequest;
        on_repaint();
        let password = opts.password.filter(|p| !p.is_empty());
        if let Some(pwd) = &password
            && !is_valid_wire_access_password(pwd)
        {
            tel_clone.lock().state = ConnectionState::Error("wrong password".into());
            on_repaint();
            endpoint.close().await;
            return;
        }
        // Perform handshake
        let req = HandshakeRequest {
            protocol_version: PROTOCOL_VERSION,
            session_token: ticket.session_token,
            client_name: "neardesk-client".to_string(),
            capabilities: opts.quality.limit(registry.capabilities()),
        };
        let used_password = password.is_some();
        let request = match password {
            Some(password) => ControlMessage::HandshakeWithPassword {
                request: req.clone(),
                password,
            },
            None => ControlMessage::HandshakeReq(req.clone()),
        };
        let sent = tokio::select! {
            _=shutdown_rx.changed()=>{endpoint.close().await;return;}
            result=ctrl_send.send(&request)=>result,
        };
        if let Err(e) = sent {
            tel_clone.lock().state = ConnectionState::Error(format!("handshake send: {e}"));
            on_repaint();
            endpoint.close().await;
            return;
        }

        tel_clone.lock().state = if used_password {
            ConnectionState::VerifyingPassword
        } else {
            ConnectionState::AwaitingApproval
        };
        on_repaint();
        let response = tokio::select! {
            _=shutdown_rx.changed()=>{endpoint.close().await;return;}
            result=tokio::time::timeout(Duration::from_secs(90), ctrl_recv.recv())=>result,
        };
        let resp = match response {
            Ok(Ok(ControlMessage::HandshakeResp(r)))
                if r.accepted
                    && r.protocol_version == PROTOCOL_VERSION
                    && r.negotiated.as_ref().is_some_and(|n| {
                        n.width <= 3840
                            && n.height <= 2160
                            && negotiate_session(
                                &req,
                                &r.host_capabilities,
                                &ticket.session_token,
                                n.width,
                                n.height,
                            )
                            .is_ok_and(|expected| expected == *n)
                    }) =>
            {
                r
            }
            Ok(Ok(ControlMessage::HandshakeResp(r))) => {
                tel_clone.lock().state = ConnectionState::Error(
                    match r.reject_reason.as_deref() {
                        Some("invalid ticket") => "expired ticket",
                        Some("access denied") => "access denied",
                        Some("wrong password") => "wrong password",
                        Some("password disabled") => "password disabled",
                        Some("too many attempts") => "too many attempts",
                        _ => "handshake rejected",
                    }
                    .into(),
                );
                on_repaint();
                endpoint.close().await;
                return;
            }
            other => {
                tel_clone.lock().state =
                    ConnectionState::Error(if missing_relay && other.is_err() {
                        "missing relay".into()
                    } else if used_password {
                        "password unsupported".into()
                    } else {
                        "handshake failed".into()
                    });
                on_repaint();
                endpoint.close().await;
                return;
            }
        };

        let params = resp.negotiated.as_ref().expect("checked handshake").clone();
        let mut profile = (params.codec, params.pixel_format);
        {
            let mut t = tel_clone.lock();
            t.state = ConnectionState::Connected;
            // X11 GetImage omits the hardware cursor. The protocol has no
            // cursor flag, so keep the local pointer on Linux/unknown hosts.
            t.embedded_cursor = matches!(
                params.host_os,
                neardesk_protocol::HostOs::MacOs | neardesk_protocol::HostOs::Windows
            );
            t.mapping = opts.mapping.unwrap_or(
                (params.host_os == neardesk_protocol::HostOs::MacOs) != cfg!(target_os = "macos"),
            );
            let _ = preferences.send(ControlMessage::ClipboardPreference {
                epoch: t.client_epoch,
                enabled: t.clipboard,
            });
            if let Some(neg) = &resp.negotiated {
                t.receive_limit = (req.capabilities.max_width, req.capabilities.max_height);
                t.width = neg.width;
                t.height = neg.height;
                t.pixel_format = neg.pixel_format;
                t.codec = neg.codec;
            }
        }
        on_repaint();

        let _clipboard = crate::clipboard::start(session.connection(), tel_clone.clone(), false);
        // Host starts with an IDR. A second initial PLI would restart the encoder.
        let stats_handle = session.stats_handle();
        let mut video_rx = session.video_receiver();
        let origin = Instant::now();

        // Spawn outgoing control + periodic RTT ping writer
        let mut ping_interval = tokio::time::interval(Duration::from_secs(1));
        let mut ping_seq = 1u64;
        let mut shut_ctrl = shutdown_rx.clone();
        let send_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shut_ctrl.changed() => {
                        let _ = ctrl_send.finish_and_wait().await;
                        break;
                    }
                    maybe_msg = control_rx.recv() => {
                        let Some(msg) = maybe_msg else { break; };
                        if ctrl_send.send(&msg).await.is_err() {
                            break;
                        }
                    }
                    _ = ping_interval.tick() => {
                        let sent_us = u64::try_from(origin.elapsed().as_micros()).unwrap_or(0);
                        let msg = ControlMessage::Ping { seq: ping_seq, sent_us };
                        ping_seq = ping_seq.wrapping_add(1);
                        if ctrl_send.send(&msg).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

        // Spawn incoming control reader (Pong RTT measurement)
        let tel_pong = Arc::clone(&tel_clone);
        let repaint = on_repaint.clone();
        let recv_ctrl_task = tokio::spawn(async move {
            while let Ok(msg) = ctrl_recv.recv().await {
                match msg {
                    ControlMessage::Access {
                        epoch,
                        control,
                        clipboard,
                    } => {
                        let mut t = tel_pong.lock();
                        t.host_epoch = epoch;
                        t.control = control;
                        t.peer_clipboard = clipboard;
                        drop(t);
                        repaint();
                    }
                    ControlMessage::Displays { items, selected } => {
                        let mut t = tel_pong.lock();
                        t.displays = items;
                        t.selected = selected;
                        drop(t);
                        repaint();
                    }
                    ControlMessage::VideoStats { encode_ms, dropped } => {
                        let mut t = tel_pong.lock();
                        t.encode_ms = encode_ms;
                        t.dropped_stale_frames = dropped;
                    }
                    ControlMessage::Pong { sent_us, .. } => {
                        let now_us = u64::try_from(origin.elapsed().as_micros()).unwrap_or(0);
                        let rtt_ms = now_us.saturating_sub(sent_us) as f32 / 1000.0;
                        tel_pong.lock().rtt_ms = Some(rtt_ms);
                    }
                    ControlMessage::Disconnect { .. } => break,
                    _ => {}
                }
            }
            tel_pong.lock().control = false;
            repaint();
        });

        // Video decode loop -> LatestFrameSlot (bounded len = 1, overwrite on new frame)
        let decoder = match registry.decoder(
            profile,
            EncoderConfig::low_latency_default(params.width, params.height),
        ) {
            Ok(d) => d,
            Err(e) => {
                tel_clone.lock().state = ConnectionState::Error(format!("decoder init: {e}"));
                on_repaint();
                send_task.abort();
                recv_ctrl_task.abort();
                session.close(b"decoder init failed");
                endpoint.close().await;
                return;
            }
        };

        let (mut queue, packets) = decode_queue(DECODE_QUEUE_CAPACITY, DECODE_QUEUE_GRACE);
        let metrics = tel_clone.clone();
        let repaint = on_repaint.clone();
        let worker = tokio::task::spawn_blocking(move || {
            decode_loop(
                packets,
                decoder,
                registry,
                metrics,
                latest_frame,
                recovery_tx,
                repaint,
            )
        });
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        let mut start = Instant::now();
        let mut frames = 0;
        let mut bytes = 0;
        loop {
            let pkt = tokio::select! {
                _ = shutdown_rx.changed() => break,
                _ = interval.tick() => {
                    let stats=stats_handle.stats();
                    let elapsed=start.elapsed().as_secs_f32().max(0.001);
                    {
                        let mut t=tel_clone.lock();
                        t.fps=frames as f32/elapsed;
                        t.kbps=bytes as f32*0.008/elapsed;
                        t.sent_bytes=stats.bytes;
                        t.received_video+=bytes as u64;
                        t.path_kind=stats.path_kind;
                        if t.rtt_ms.is_none() { t.rtt_ms=stats.rtt_ms; }
                    }
                    frames=0;
                    bytes=0;
                    start=Instant::now();
                    on_repaint();
                    continue;
                }
                pkt = video_rx.recv() => pkt,
            };
            let Some(pkt) = pkt else { break };
            let h = &pkt.header;
            if h.is_keyframe && (h.codec, h.pixel_format) == SOFTWARE {
                profile = SOFTWARE;
            }
            let (max_width, max_height) = tel_clone.lock().receive_limit;
            if ((h.codec, h.pixel_format) != profile && (h.codec, h.pixel_format) != SOFTWARE)
                || !(16..=max_width).contains(&h.width)
                || !(16..=max_height).contains(&h.height)
                || !h.width.is_multiple_of(2)
                || !h.height.is_multiple_of(2)
            {
                break;
            }
            frames += 1;
            bytes += pkt.payload.len();
            match queue.enqueue(pkt, &mut shutdown_rx).await {
                EnqueueOutcome::Enqueued { skipped } => {
                    if skipped > 0 {
                        tel_clone.lock().skipped += skipped;
                    }
                }
                EnqueueOutcome::Skipped {
                    skipped,
                    request_pli,
                } => {
                    tel_clone.lock().skipped += skipped;
                    if request_pli {
                        let _ = ingress_pli_tx.send(ControlMessage::RequestKeyframe {
                            reason: KeyframeReason::PacketLoss,
                        });
                    }
                }
                EnqueueOutcome::Closed | EnqueueOutcome::Shutdown => break,
            }
        }
        drop(queue);
        let _ = worker.await;
        if *shutdown_rx.borrow() {
            let _ = tokio::time::timeout(Duration::from_millis(250), send_task).await;
        } else {
            send_task.abort();
        }
        recv_ctrl_task.abort();
        session.close(b"client closed");
        endpoint.close().await;
        tel_clone.lock().state = ConnectionState::Idle;
        on_repaint();
    };
    rt.spawn(client_loop);

    ActiveSession {
        telemetry,
        control_tx: Some(control_tx),
        shutdown_tx,
    }
}

fn encode_with_fallback(
    encoder: &mut Box<dyn neardesk_codec::VideoEncoder>,
    frame: &neardesk_capture::CapturedFrame,
    mut cfg: EncoderConfig,
    downgrade: bool,
    software_active: &mut bool,
) -> Result<Option<neardesk_codec::EncodedFrame>, neardesk_codec::CodecError> {
    if !downgrade {
        match encoder.encode(frame) {
            Ok(packet) => return Ok(packet),
            Err(error) if *software_active => return Err(error),
            Err(error) => tracing::warn!("encoder failed, switching to OpenH264: {error}"),
        }
    }
    cfg.pixel_format = PixelFormat::Nv12;
    *encoder = Registry::default().encoder(SOFTWARE, cfg)?;
    *software_active = true;
    encoder.encode(frame)
}

const SOFTWARE: (CodecKind, PixelFormat) = (CodecKind::H264, PixelFormat::Nv12);
const DECODE_QUEUE_CAPACITY: usize = 4;
const DECODE_QUEUE_GRACE: Duration = Duration::from_millis(64);
const DECODE_QUEUE_PLI_COOLDOWN: Duration = Duration::from_millis(500);

#[derive(Debug, PartialEq, Eq)]
enum EnqueueOutcome {
    Enqueued { skipped: u64 },
    Skipped { skipped: u64, request_pli: bool },
    Closed,
    Shutdown,
}

struct DecodeQueueInner {
    frames: std::collections::VecDeque<neardesk_transport::ReceivedVideoFrame>,
    closed: bool,
}

struct DecodeQueueShared {
    inner: Mutex<DecodeQueueInner>,
    space: tokio::sync::Notify,
    item: Condvar,
    capacity: usize,
}

struct DecodeQueueSender {
    shared: Arc<DecodeQueueShared>,
    grace: Duration,
    awaiting_keyframe: bool,
    last_pli: Option<Instant>,
}

struct DecodeQueueReceiver {
    shared: Arc<DecodeQueueShared>,
}

fn decode_queue(capacity: usize, grace: Duration) -> (DecodeQueueSender, DecodeQueueReceiver) {
    let shared = Arc::new(DecodeQueueShared {
        inner: Mutex::new(DecodeQueueInner {
            frames: std::collections::VecDeque::with_capacity(capacity.max(1)),
            closed: false,
        }),
        space: tokio::sync::Notify::new(),
        item: Condvar::new(),
        capacity: capacity.max(1),
    });
    (
        DecodeQueueSender {
            shared: Arc::clone(&shared),
            grace,
            awaiting_keyframe: false,
            last_pli: None,
        },
        DecodeQueueReceiver { shared },
    )
}

impl Drop for DecodeQueueSender {
    fn drop(&mut self) {
        self.shared.inner.lock().closed = true;
        self.shared.item.notify_all();
    }
}

impl Drop for DecodeQueueReceiver {
    fn drop(&mut self) {
        self.shared.inner.lock().closed = true;
        self.shared.space.notify_waiters();
    }
}

impl DecodeQueueReceiver {
    fn recv_blocking(&self) -> Option<neardesk_transport::ReceivedVideoFrame> {
        let mut inner = self.shared.inner.lock();
        loop {
            if let Some(frame) = inner.frames.pop_front() {
                drop(inner);
                self.shared.space.notify_one();
                return Some(frame);
            }
            if inner.closed {
                return None;
            }
            self.shared.item.wait(&mut inner);
        }
    }
}

impl DecodeQueueSender {
    fn request_pli_if_due(&mut self, now: Instant) -> bool {
        if self
            .last_pli
            .is_some_and(|t| now.duration_since(t) < DECODE_QUEUE_PLI_COOLDOWN)
        {
            return false;
        }
        self.last_pli = Some(now);
        true
    }

    async fn enqueue(
        &mut self,
        pkt: neardesk_transport::ReceivedVideoFrame,
        shutdown_rx: &mut watch::Receiver<bool>,
    ) -> EnqueueOutcome {
        if *shutdown_rx.borrow() {
            return EnqueueOutcome::Shutdown;
        }
        if pkt.header.is_keyframe {
            let mut inner = self.shared.inner.lock();
            if inner.closed {
                return EnqueueOutcome::Closed;
            }
            let mut skipped = 0;
            if self.awaiting_keyframe || inner.frames.len() >= self.shared.capacity {
                skipped = inner.frames.len() as u64;
                inner.frames.clear();
            }
            self.awaiting_keyframe = false;
            inner.frames.push_back(pkt);
            drop(inner);
            self.shared.item.notify_one();
            return EnqueueOutcome::Enqueued { skipped };
        }
        if self.awaiting_keyframe {
            if self.shared.inner.lock().closed {
                return EnqueueOutcome::Closed;
            }
            let request_pli = self.request_pli_if_due(Instant::now());
            return EnqueueOutcome::Skipped {
                skipped: 1,
                request_pli,
            };
        }

        let deadline = tokio::time::Instant::now() + self.grace;
        let timed_out = loop {
            let notified = self.shared.space.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut inner = self.shared.inner.lock();
                if inner.closed {
                    return EnqueueOutcome::Closed;
                }
                if inner.frames.len() < self.shared.capacity {
                    inner.frames.push_back(pkt);
                    drop(inner);
                    self.shared.item.notify_one();
                    return EnqueueOutcome::Enqueued { skipped: 0 };
                }
            }
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => return EnqueueOutcome::Shutdown,
                _ = notified => continue,
                _ = tokio::time::sleep_until(deadline) => break true,
            }
        };
        debug_assert!(timed_out);
        // Sustained decoder backlog: drop the broken GOP cleanly so QUIC
        // streams keep draining and request a fresh IDR immediately.
        self.awaiting_keyframe = true;
        let request_pli = self.request_pli_if_due(Instant::now());
        EnqueueOutcome::Skipped {
            skipped: 1,
            request_pli,
        }
    }
}

#[derive(Default)]
struct Recovery {
    due: Option<Instant>,
    attempts: u8,
    requested: bool,
}
impl Recovery {
    fn schedule(&mut self, now: Instant) {
        self.requested = false;
        self.due = [5, 20]
            .get(self.attempts as usize)
            .map(|delay| now + Duration::from_secs(*delay));
    }
    fn ready(
        &mut self,
        now: Instant,
        key: bool,
        tx: &mpsc::UnboundedSender<ControlMessage>,
    ) -> bool {
        if self.due.is_none_or(|due| now < due) {
            return false;
        }
        if !key {
            if !self.requested {
                self.requested = true;
                let _ = tx.send(ControlMessage::RequestKeyframe {
                    reason: KeyframeReason::DecoderRecovery,
                });
            }
            return false;
        }
        self.attempts += 1;
        self.due = None;
        true
    }
}

fn decode_loop(
    packets: DecodeQueueReceiver,
    mut decoder: Box<dyn neardesk_codec::VideoDecoder>,
    registry: Registry,
    metrics: Arc<Mutex<SessionTelemetry>>,
    latest_frame: LatestFrameSlot,
    recovery_tx: mpsc::UnboundedSender<ControlMessage>,
    repaint: Arc<dyn Fn() + Send + Sync>,
) {
    let mut order = crate::flow::FrameOrder::default();
    let mut retry = Recovery::default();
    let mut current = {
        let mut t = metrics.lock();
        t.first_decoder = decoder.backend();
        t.decode_note = if decoder.backend() == "OpenH264" {
            Msg::Software
        } else {
            Msg::Ffmpeg
        };
        (t.codec, t.pixel_format)
    };
    let mut fallback = false;
    while let Some(pkt) = packets.recv_blocking() {
        let h = pkt.header;
        let profile = (h.codec, h.pixel_format);
        let cfg = EncoderConfig::low_latency_default(h.width, h.height);
        if profile != current && profile == SOFTWARE && h.is_keyframe {
            let Ok(next) = registry.decoder(profile, cfg) else {
                break;
            };
            decoder = next;
            current = profile;
            fallback = decoder.backend() == "OpenH264";
            metrics.lock().decode_note = Msg::Format;
        }
        if profile != current || !order.accept(h.seq, h.is_keyframe) {
            if order.request(Instant::now()) {
                let _ = recovery_tx.send(ControlMessage::RequestKeyframe {
                    reason: KeyframeReason::PacketLoss,
                });
            }
            continue;
        }
        let encoded = neardesk_codec::EncodedFrame {
            seq: h.seq,
            timestamp_us: h.timestamp_us,
            width: h.width,
            height: h.height,
            codec: h.codec,
            pixel_format: h.pixel_format,
            is_keyframe: h.is_keyframe,
            data: pkt.payload,
        };
        let started = Instant::now();
        // Keep the working software decoder until a fresh FFmpeg instance
        // actually decodes the IDR. On failure reuse that very IDR locally.
        let mut recovered = None;
        if retry.ready(started, h.is_keyframe, &recovery_tx) {
            metrics.lock().retries = retry.attempts;
            if let Ok(mut candidate) = registry.decoder(profile, cfg)
                && candidate.backend() != "OpenH264"
                && let Ok(Some(frame)) = candidate.decode(&encoded)
            {
                decoder = candidate;
                recovered = Some(frame);
                fallback = false;
                metrics.lock().decode_note = Msg::Recovered;
            } else {
                retry.schedule(Instant::now());
                let mut t = metrics.lock();
                t.decode_errors += 1;
                t.decode_note = Msg::RecoveryFailed;
            }
        }
        let mut result = match recovered {
            Some(frame) => Ok(Some(frame)),
            None => decoder.decode(&encoded),
        };
        if result.is_err() {
            let accelerated = decoder.backend() != "OpenH264";
            {
                let mut t = metrics.lock();
                t.decode_errors += 1;
                t.decode_note = if accelerated {
                    Msg::FfmpegFailed
                } else {
                    Msg::SoftwareFailed
                };
            }
            if accelerated {
                let Ok(sw) = Registry::default().decoder(SOFTWARE, cfg) else {
                    break;
                };
                decoder = sw;
                current = SOFTWARE;
                fallback = true;
                if profile == SOFTWARE && registry.has_hw_decoder(SOFTWARE) {
                    retry.schedule(Instant::now());
                }
                if profile != SOFTWARE {
                    let _ = order.request(Instant::now());
                    let _ = recovery_tx.send(ControlMessage::UseSoftware);
                    continue;
                }
                if h.is_keyframe {
                    result = decoder.decode(&encoded);
                }
            }
        }
        match result {
            Ok(Some(decoded)) => {
                let mut t = metrics.lock();
                t.codec = profile.0;
                if h.is_keyframe {
                    t.last_idr = Some(h.seq);
                }
                t.decoder = decoder.backend();
                t.decoder_fallback = fallback;
                t.decode_ms = started.elapsed().as_secs_f32() * 1000.;
                t.width = decoded.width;
                t.height = decoded.height;
                t.pixel_format = decoded.pixel_format;
                drop(t);
                latest_frame.publish(decoded);
                repaint();
            }
            Ok(None) if !h.is_keyframe => (),
            _ => {
                if order.request(Instant::now()) {
                    let _ = recovery_tx.send(ControlMessage::RequestKeyframe {
                        reason: KeyframeReason::DecoderRecovery,
                    });
                }
            }
        }
    }
}

#[test]
fn recovery_is_keyframe_only_and_bounded() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut r = Recovery::default();
    let now = Instant::now();
    for delay in [5, 20] {
        r.schedule(now);
        assert!(!r.ready(now, true, &tx));
        let due = now + Duration::from_secs(delay);
        for _ in 0..10 {
            assert!(!r.ready(due, false, &tx));
        }
        assert!(rx.try_recv().is_ok() && rx.try_recv().is_err());
        assert!(r.ready(due, true, &tx));
    }
    r.schedule(now);
    assert!(!r.ready(now + Duration::from_secs(600), true, &tx));
}
// Only moves carry a display ID. A delayed old-screen move must not leave
// its following click targeting the new display or Quartz's fallback point.
fn pointer_on_display(last: &mut Option<u32>, selected: u32, event: &InputEvent) -> bool {
    match event {
        InputEvent::MouseMove { display_id, .. } => {
            *last = Some(*display_id);
            *display_id == selected
        }
        InputEvent::MouseButton { pressed: true, .. } | InputEvent::MouseWheel { .. } => {
            last.is_none_or(|id| id == selected)
        }
        // Always let releases through to avoid leaving a drag held.
        _ => true,
    }
}

fn geometry_for((x, y, width, height): (i32, i32, u32, u32)) -> DisplayGeometry {
    DisplayGeometry::new(x, y, width, height)
}

// Native capture sources deliver BGRA. Respect the negotiated display size
// and the platform stride even when the encoder cannot consume either directly.
fn fit_frame(
    mut f: neardesk_capture::CapturedFrame,
    w: u32,
    h: u32,
) -> anyhow::Result<neardesk_capture::CapturedFrame> {
    let stride = w as usize * 4;
    if (f.width, f.height, f.stride) == (w, h, stride) {
        return Ok(f);
    }
    anyhow::ensure!(
        f.pixel_format == PixelFormat::Bgra
            && f.width > 0
            && f.height > 0
            && f.stride >= f.width as usize * 4
            && f.data.len() >= f.stride.saturating_mul(f.height as usize),
        "invalid capture buffer"
    );
    let mut scaled = vec![0; stride * h as usize];
    for (row, out) in scaled.chunks_exact_mut(stride).enumerate() {
        let start = row * f.height as usize / h as usize * f.stride;
        for (col, px) in out.chunks_exact_mut(4).enumerate() {
            let off = start + col * f.width as usize / w as usize * 4;
            px.copy_from_slice(&f.data[off..off + 4]);
        }
    }
    f.width = w;
    f.height = h;
    f.stride = stride;
    f.data = scaled.into();
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listen(identity: Arc<Identity>) -> ActiveSession {
        listen_with(identity, RelaySelection::Disabled)
    }

    fn listen_with(identity: Arc<Identity>, relay: RelaySelection) -> ActiveSession {
        listen_with_password(identity, relay, Default::default(), false)
    }

    fn listen_with_password(
        identity: Arc<Identity>,
        relay: RelaySelection,
        access_password: Arc<AccessPasswordStore>,
        clipboard: bool,
    ) -> ActiveSession {
        start_host_session(
            &tokio::runtime::Handle::current(),
            HostOptions {
                identity,
                access_password,
                require_ui_redaction: false,
                clipboard,
                relay,
                force_synthetic: true,
                static_pattern: true,
                synthetic_width: 320,
                synthetic_height: 180,
                target_fps: 15,
                bitrate_kbps: Some(2000),
            },
            Arc::new(|| {}),
        )
    }

    fn dial(ticket: String) -> ActiveSession {
        dial_with_password(ticket, None, false)
    }

    fn dial_with_password(
        ticket: String,
        password: Option<String>,
        clipboard: bool,
    ) -> ActiveSession {
        start_client_session(
            &tokio::runtime::Handle::current(),
            ClientOptions {
                quality: Default::default(),
                lifecycle: Default::default(),
                ticket,
                password,
                clipboard,
                mapping: None,
                relay: RelaySelection::Disabled,
            },
            Default::default(),
            Arc::new(|| {}),
        )
    }

    #[track_caller]
    fn until(ready: impl Fn() -> bool) -> impl std::future::Future<Output = ()> {
        let location = std::panic::Location::caller();
        async move {
            tokio::time::timeout(Duration::from_secs(12), async {
                while !ready() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("session timeout at {location}"))
        }
    }

    #[tokio::test]
    async fn offline_relay_shutdown_and_rotation() -> anyhow::Result<()> {
        let id = Identity::desktop()?;
        let old = listen_with(
            id.clone(),
            RelaySelection::Custom(vec!["http://127.0.0.1:1".into()]),
        );
        until(|| id.credentials().1.is_some()).await;
        assert!(!old.snapshot().relay_ready);
        let old_port = id.credentials().1;

        old.disconnect();
        id.refresh()?;
        drop(tokio::time::timeout(Duration::from_millis(500), id.listener.lock()).await?);
        let next = listen(id.clone());
        let new = code(&next).await;
        assert_eq!(id.credentials().1, old_port);

        assert!(ConnectionTicket::decode_string(&new)?.session_token == id.credentials().2);
        assert!(old.snapshot().ticket.is_none() && !old.snapshot().relay_ready);
        Ok(())
    }

    async fn code(host: &ActiveSession) -> String {
        until(|| host.snapshot().ticket.is_some()).await;
        host.snapshot().ticket.unwrap()
    }

    #[test]
    fn reject_out_of_range_quality() {
        assert!(valid_quality(64, 64, 250));
        assert!(valid_quality(3840, 2160, 50000));
        for (w, h, kbps) in [
            (63, 720, 6000),
            (3841, 720, 6000),
            (1280, 63, 6000),
            (1280, 2161, 6000),
            (1280, 720, 249),
            (1280, 720, 50001),
        ] {
            assert!(!valid_quality(w, h, kbps));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn live_quality_changes_decode_and_keep_full_input_bounds() -> anyhow::Result<()> {
        use neardesk_input::{MockInjector, RecordedAction};
        let rt = tokio::runtime::Handle::current();
        let host = start_host_session(
            &rt,
            HostOptions {
                identity: Identity::desktop()?,
                access_password: Default::default(),
                require_ui_redaction: false,
                clipboard: false,
                relay: RelaySelection::Disabled,
                force_synthetic: true,
                static_pattern: true,
                synthetic_width: 2560,
                synthetic_height: 1600,
                target_fps: 15,
                bitrate_kbps: None,
            },
            Arc::new(|| {}),
        );
        let slot = LatestFrameSlot::new();
        let client = start_client_session(
            &rt,
            ClientOptions {
                ticket: code(&host).await,
                password: None,
                clipboard: false,
                relay: RelaySelection::Disabled,
                mapping: None,
                lifecycle: Default::default(),
                quality: Quality::Balanced,
            },
            slot.clone(),
            Arc::new(|| {}),
        );
        until(|| host.snapshot().pending.is_some()).await;
        let (id, node) = host.snapshot().pending.unwrap();
        assert_eq!(node, client.snapshot().local_id);
        host.answer(id, Some(true));
        until(|| client.snapshot().control).await;
        let mock = host.snapshot().test_input;
        *mock.lock() = Some(SafeInputInjector::new(
            MockInjector::default(),
            DisplayGeometry::new(0, 0, 1, 1),
            false,
        ));
        for (i, q) in [Quality::Balanced, Quality::Hd, Quality::Balanced]
            .into_iter()
            .enumerate()
        {
            if i > 0 {
                assert!(client.set_quality(q));
            }
            let (w, h, _) = q.limits();
            until(|| {
                slot.take_latest()
                    .is_some_and(|(_, f)| (f.width, f.height) == (w, h))
            })
            .await;
            assert_eq!(client.snapshot().state, ConnectionState::Connected);
            assert_eq!(host.snapshot().state, ConnectionState::Connected);
            assert_eq!(host.snapshot().selected, 0);
            client.send_input(InputEvent::MouseMove {
                x: 1.,
                y: 1.,
                display_id: 0,
            });
            until(|| mock.lock().as_ref().unwrap().backend().actions().len() > i).await;
            assert_eq!(
                mock.lock().as_ref().unwrap().backend().actions()[i],
                RecordedAction::MouseMove(2559, 1599)
            );
        }
        client
            .control_tx
            .as_ref()
            .unwrap()
            .send(ControlMessage::SetQuality {
                max_width: 2560,
                max_height: 1600,
                bitrate_kbps: u32::MAX,
            })?;
        let generation = slot.generation();
        client.request_keyframe(KeyframeReason::Manual);
        until(|| slot.generation() > generation).await;
        assert_eq!(host.snapshot().width, 1920);
        client.disconnect();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn stable_toggle_restart_and_port_fallback() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let open = || Identity::open(Some(dir.path().join("host_identity.json")));
        let identity = open()?;
        let host = listen(identity.clone());
        let first = code(&host).await;
        drop(host);
        for _ in 0..3 {
            let host = listen(identity.clone());
            assert!(code(&host).await == first);
        }
        let port = identity.credentials().1.unwrap();
        drop(identity.listener.lock().await);
        drop(identity);
        let identity = open()?;
        let host = listen(identity.clone());
        assert!(code(&host).await == first);
        drop(host);
        drop(identity.listener.lock().await);
        // iroh can retain the socket briefly after close (the same race
        // handled by bind_host). Require a real competing owner before
        // testing the fallback, without relying on teardown scheduling.
        let _occupied = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match std::net::UdpSocket::bind(("0.0.0.0", port)) {
                    Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                        tokio::time::sleep(Duration::from_millis(20)).await
                    }
                    result => break result,
                }
            }
        })
        .await??;
        let host = listen(identity.clone());
        let changed = code(&host).await;
        let new_port = identity.credentials().1.unwrap();
        assert_ne!(new_port, port);
        assert!(
            ConnectionTicket::decode_string(&changed)?
                .direct_addrs
                .iter()
                .any(|a| a.port() == new_port)
        );
        drop(host);
        drop(identity.listener.lock().await);
        drop(identity);
        assert_eq!(open()?.credentials().1, Some(new_port));
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn refresh_revokes_pending_and_connected_and_rejects_old_handshake() -> anyhow::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let open = || Identity::open(Some(dir.path().join("host_identity.json")));
        let identity = open()?;
        let old = listen(identity.clone());
        let first = code(&old).await;
        let mut variant = ConnectionTicket::decode_string(&first)?;
        variant.direct_addrs.push(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            identity.credentials().1.unwrap(),
        )));
        variant.direct_addrs.reverse();
        variant.relay_urls = vec!["https://a.invalid/".into(), "https://b.invalid/".into()];
        let alternate = variant.encode_string()?;
        let before = dial(alternate.clone());
        until(|| old.snapshot().pending.is_some()).await;
        old.answer(old.snapshot().pending.unwrap().0, None);
        until(|| before.snapshot().state == ConnectionState::Error("access denied".into())).await;
        drop(before);
        until(|| old.snapshot().pending.is_none()).await;
        let waiting = dial(first.clone());
        until(|| old.snapshot().pending.is_some()).await;
        let pending = old.snapshot().pending.unwrap().0;
        old.disconnect();
        identity.refresh()?;
        old.answer(pending, Some(true));
        assert!(old.snapshot().pending.is_none() && old.snapshot().decision.is_none());
        drop(waiting);
        let host = listen(identity.clone());
        let second = code(&host).await;
        let mut a = ConnectionTicket::decode_string(&first)?;
        let b = ConnectionTicket::decode_string(&second)?;
        assert!(a.session_token != b.session_token);
        a.session_token = b.session_token;
        assert!(a == b);
        // Observe token comparison on the live replacement listener, not just a client timeout.
        variant.relay_urls.reverse();
        let variants = [first, alternate, variant.encode_string()?];
        for raw in &variants {
            let denied = dial(raw.clone());
            until(|| host.snapshot().rejected_token).await;
            until(|| denied.snapshot().state == ConnectionState::Error("expired ticket".into()))
                .await;
            assert!(host.snapshot().pending.is_none());
            drop(denied);
        }
        drop(host);
        drop(identity.listener.lock().await);
        drop(identity);
        let identity = open()?;
        let host = listen(identity.clone());
        assert!(code(&host).await == second);
        for raw in variants {
            let denied = dial(raw);
            until(|| denied.snapshot().state == ConnectionState::Error("expired ticket".into()))
                .await;
            assert!(host.snapshot().pending.is_none());
        }
        let client = dial(second);
        until(|| host.snapshot().pending.is_some()).await;
        host.answer(host.snapshot().pending.unwrap().0, Some(true));
        until(|| {
            client.snapshot().state == ConnectionState::Connected && client.snapshot().control
        })
        .await;
        use neardesk_input::{MockInjector, RecordedAction};
        use neardesk_protocol::PhysicalKey::ControlLeft;
        let mock = host.snapshot().test_input;
        *mock.lock() = Some(SafeInputInjector::new(
            MockInjector::default(),
            DisplayGeometry::new(0, 0, 320, 180),
            false,
        ));
        client.send_input(InputEvent::Key {
            code: ControlLeft,
            pressed: true,
        });
        until(|| !mock.lock().as_ref().unwrap().backend().actions().is_empty()).await;
        let epoch = host.snapshot().host_epoch;
        host.disconnect();
        identity.refresh()?;
        let next = listen(identity);
        let _ = code(&next).await;
        assert_eq!(
            mock.lock().as_ref().unwrap().backend().actions(),
            &[
                RecordedAction::Key(ControlLeft, true),
                RecordedAction::Key(ControlLeft, false)
            ]
        );
        assert!(!host.snapshot().authorized(epoch));
        assert!(!next.snapshot().control && next.snapshot().pending.is_none());
        until(|| client.snapshot().state != ConnectionState::Connected).await;
        Ok(())
    }

    #[test]
    fn revoked_epoch_drops_keys_and_pointer_and_releases() {
        use neardesk_input::{MockInjector, RecordedAction};
        use neardesk_protocol::PhysicalKey::ControlLeft;
        let mut backend = SafeInputInjector::new(
            MockInjector::default(),
            DisplayGeometry::new(0, 0, 100, 100),
            false,
        );
        let mut t = SessionTelemetry {
            state: ConnectionState::Connected,
            control: true,
            ..Default::default()
        };
        let key = InputEvent::Key {
            code: ControlLeft,
            pressed: true,
        };
        t.inject(0, &mut backend, &key).unwrap();
        t.control = false;
        t.inject(
            0,
            &mut backend,
            &InputEvent::MouseMove {
                x: 0.2,
                y: 0.3,
                display_id: 0,
            },
        )
        .unwrap();
        t.control = true;
        t.host_epoch = 1;
        t.inject(0, &mut backend, &key).unwrap();
        assert_eq!(
            backend.backend().actions(),
            &[
                RecordedAction::Key(ControlLeft, true),
                RecordedAction::Key(ControlLeft, false)
            ]
        );
    }

    #[tokio::test]
    async fn ui_redaction_gate_waits_for_ack_and_bounds_timeout() {
        let active = ActiveSession {
            telemetry: Arc::new(Mutex::new(SessionTelemetry {
                session_nonce: 42,
                redaction_required: Some((42, 1)),
                ..Default::default()
            })),
            control_tx: None,
            shutdown_tx: watch::channel(false).0,
        };
        // Timeout path returns false (fail-closed) when UI never confirms.
        assert!(!wait_for_ui_redaction(&active.telemetry, 42, 1, Duration::from_millis(20)).await);

        // Wrong session_nonce or seq must never satisfy the gate; exact (nonce, seq) wakes it.
        active.telemetry.lock().redaction_required = Some((42, 2));
        let tel = active.telemetry.clone();
        let waiter = tokio::spawn(async move {
            wait_for_ui_redaction(&tel, 42, 2, Duration::from_secs(2)).await
        });
        tokio::time::sleep(Duration::from_millis(15)).await;
        active.ack_redaction(99, 2); // wrong nonce
        active.ack_redaction(42, 1); // stale seq
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(!waiter.is_finished());
        active.ack_redaction(42, 2);
        assert!(waiter.await.unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn require_ui_redaction_fails_closed_on_timeout_and_enforces_session_nonce()
    -> anyhow::Result<()> {
        let rt = tokio::runtime::Handle::current();
        let identity = Identity::desktop()?;
        let store = AccessPasswordStore::in_memory_with_params(10_000, Duration::from_secs(60));
        store.set_password("GatePass!9", true)?;
        let host = start_host_session(
            &rt,
            HostOptions {
                identity,
                access_password: store,
                require_ui_redaction: true,
                clipboard: false,
                relay: RelaySelection::Disabled,
                force_synthetic: true,
                static_pattern: true,
                synthetic_width: 320,
                synthetic_height: 180,
                target_fps: 15,
                bitrate_kbps: Some(2000),
            },
            Arc::new(|| {}),
        );
        host.telemetry.lock().redaction_timeout = Duration::from_millis(120);
        let ticket = code(&host).await;

        // 1. No UI ack -> fail-closed: handshake rejected, capturer NEVER created!
        let rejected = dial_with_password(ticket.clone(), Some("GatePass!9".into()), false);
        until(|| matches!(rejected.snapshot().state, ConnectionState::Error(_))).await;
        assert!(!host.snapshot().capturer_created);
        drop(rejected);
        until(|| host.snapshot().state == ConnectionState::HostingWaiting).await;

        // 2. Wrong session_nonce ack is ignored; matching (session_nonce, seq) lets session proceed.
        host.telemetry.lock().redaction_timeout = Duration::from_secs(2);
        let client = dial_with_password(ticket.clone(), Some("GatePass!9".into()), false);
        until(|| host.snapshot().redaction_required.is_some()).await;
        let (nonce, seq1) = host.snapshot().redaction_required.unwrap();
        assert_eq!(nonce, host.snapshot().session_nonce);
        assert!(seq1 >= 2); // monotonic across prior rejected handshake #1
        host.ack_redaction(nonce ^ 1, seq1);
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(!host.snapshot().capturer_created);
        host.ack_redaction(nonce, seq1);
        until(|| {
            client.snapshot().state == ConnectionState::Connected && client.snapshot().control
        })
        .await;
        assert!(host.snapshot().capturer_created);
        client.disconnect();
        until(|| host.snapshot().state == ConnectionState::HostingWaiting).await;

        // 3. Rapid reconnect on the same listener gets a strictly higher seq (never resets to 1);
        // a delayed ack for seq1 must never satisfy handshake #3.
        host.telemetry.lock().capturer_created = false;
        let client2 = dial_with_password(ticket, Some("GatePass!9".into()), false);
        until(|| host.snapshot().redaction_required.is_some()).await;
        let (nonce2, seq2) = host.snapshot().redaction_required.unwrap();
        assert_eq!(nonce2, nonce);
        assert!(seq2 > seq1);
        host.ack_redaction(nonce, seq1); // stale delayed ack from previous peer
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(!host.snapshot().capturer_created);
        host.ack_redaction(nonce, seq2);
        until(|| {
            client2.snapshot().state == ConnectionState::Connected && client2.snapshot().control
        })
        .await;
        assert!(host.snapshot().capturer_created);
        client2.disconnect();
        host.disconnect();
        Ok(())
    }

    #[tokio::test]
    async fn decisions_and_mapping_order() {
        use neardesk_protocol::PhysicalKey;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let active = ActiveSession {
            telemetry: Default::default(),
            control_tx: Some(tx),
            shutdown_tx: watch::channel(false).0,
        };
        for answer in [Some(true), Some(false), None] {
            active.telemetry.lock().pending = Some((5, "peer".into()));
            active.answer(4, Some(true));
            assert!(active.snapshot().pending.is_some());
            active.answer(5, answer);
            assert_eq!(
                await_consent(&active.telemetry, Duration::from_millis(10)).await,
                answer
            );
        }
        assert_eq!(
            await_consent(&active.telemetry, Duration::from_millis(5)).await,
            None
        );
        {
            let mut t = active.telemetry.lock();
            t.pending = Some((6, "peer".into()));
            t.deadline = Some(Instant::now());
        }
        active.answer(6, Some(true));
        assert_eq!(active.snapshot().decision, Some(None));
        let key = InputEvent::Key {
            code: PhysicalKey::ControlLeft,
            pressed: true,
        };
        active.send_input(key.clone());
        assert!(rx.try_recv().is_err());
        {
            let mut t = active.telemetry.lock();
            t.state = ConnectionState::Connected;
            t.control = true;
        }
        active.send_input(key.clone());
        active.set_mapping(true);
        active.send_input(key.clone());
        for expected in [
            key,
            InputEvent::ReleaseAllModifiers,
            InputEvent::Key {
                code: PhysicalKey::MetaLeft,
                pressed: true,
            },
        ] {
            assert_eq!(rx.try_recv().unwrap(), ControlMessage::Input(0, expected));
        }
        let mut remote = crate::input_map::RemoteInput::default();
        let mut input = eframe::egui::InputState::default();
        input.focused = true;
        remote.forward(&input, eframe::egui::Rect::NOTHING, &active, &[], 0);
        input.focused = false;
        remote.forward(&input, eframe::egui::Rect::NOTHING, &active, &[], 0);
        let mut last = None;
        while let Ok(msg) = rx.try_recv() {
            last = Some(msg);
        }
        assert_eq!(
            last,
            Some(ControlMessage::Input(0, InputEvent::ReleaseAllModifiers))
        );
        active.disconnect();
        assert!(!active.snapshot().authorized(0));
    }

    #[test]
    fn encoder_failure_retries_same_capture_as_software_idr() -> anyhow::Result<()> {
        use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
        let mut frame = SyntheticCapturer::new(320, 180).capture_frame()?;
        frame.timestamp_us = 9876;
        // A stale encoder with the old dimensions deterministically fails.
        let mut encoder =
            Registry::default().encoder(SOFTWARE, EncoderConfig::low_latency_default(640, 360))?;
        let mut active = false;
        let packet = encode_with_fallback(
            &mut encoder,
            &frame,
            EncoderConfig::low_latency_default(320, 180),
            false,
            &mut active,
        )?
        .unwrap();
        assert!(active && packet.is_keyframe);
        assert_eq!((packet.codec, packet.pixel_format), SOFTWARE);
        assert_eq!(packet.timestamp_us, frame.timestamp_us);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn idle_quic_bandwidth_and_input_wakeup() -> anyhow::Result<()> {
        let rt = tokio::runtime::Handle::current();
        let host = start_host_session(
            &rt,
            HostOptions {
                identity: Identity::desktop()?,
                access_password: Default::default(),
                require_ui_redaction: false,
                clipboard: true,
                relay: RelaySelection::Disabled,
                force_synthetic: true,
                static_pattern: true,
                synthetic_width: 1280,
                synthetic_height: 720,
                target_fps: 60,
                bitrate_kbps: Some(2000),
            },
            Arc::new(|| {}),
        );
        tokio::time::timeout(Duration::from_secs(30), async {
            let ticket = loop {
                if let Some(t) = host.snapshot().ticket {
                    break t;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            let slot = LatestFrameSlot::new();
            let client = start_client_session(
                &rt,
                ClientOptions {
                    quality: Default::default(),
                    lifecycle: Default::default(),
                    clipboard: true,
                    mapping: None,
                    ticket,
                    password: None,
                    relay: RelaySelection::Disabled,
                },
                slot.clone(),
                Arc::new(|| {}),
            );

            while slot.generation() == 0 {
                if let Some((id, _)) = host.snapshot().pending {
                    host.answer(id, Some(false));
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            // Allow initial path discovery and MTU probes to settle before
            // taking the idle sample. The counter includes all QUIC traffic.
            tokio::time::sleep(Duration::from_secs(2)).await;
            let initial = host.snapshot().sent_bytes;
            let frames = slot.generation();
            tokio::time::sleep(Duration::from_secs(3)).await;
            eprintln!(
                "initial QUIC (2–5 s) {} bit/s",
                (host.snapshot().sent_bytes - initial) * 8 / 3
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
            let before = host.snapshot().sent_bytes;
            assert!(before > 0);
            tokio::time::sleep(Duration::from_secs(3)).await;
            let end = host.snapshot().sent_bytes;
            eprintln!(
                "QUIC (2–9 s) {} bit/s, {} frames",
                (end - initial) * 8 / 7,
                slot.generation() - frames
            );
            let bits_per_sec = (end - before) * 8 / 3;
            eprintln!(
                "idle QUIC (6–9 s) {bits_per_sec} bit/s, {} frames since 2 s",
                slot.generation() - frames
            );
            let idle = host.snapshot();
            eprintln!(
                "restart on PLI: {}, idle IDRs before wakeup: {}",
                idle.keyframe_restarts_pipeline, idle.refinements
            );
            assert_eq!(
                idle.refinements,
                u32::from(!idle.keyframe_restarts_pipeline)
            );
            assert!(bits_per_sec < 100_000);
            assert_eq!(slot.generation(), frames);
            // Bypass the client's UI guard. Even a current epoch must not
            // wake the host while the grant only permits viewing.
            client
                .control_tx
                .as_ref()
                .unwrap()
                .send(ControlMessage::Input(
                    host.snapshot().host_epoch,
                    InputEvent::MouseMove {
                        x: 0.5,
                        y: 0.5,
                        display_id: 0,
                    },
                ))?;
            tokio::time::sleep(Duration::from_millis(250)).await;
            assert_eq!(slot.generation(), frames);
            host.set_control(true);
            while !client.snapshot().control {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            client.send_input(InputEvent::MouseMove {
                x: 0.5,
                y: 0.5,
                display_id: 0,
            });
            while slot.generation() == frames {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            client.disconnect();
            Ok::<(), anyhow::Error>(())
        })
        .await??;
        Ok(())
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn host_client_handshake_video_ping_and_disconnect() -> anyhow::Result<()> {
        let rt = tokio::runtime::Handle::current();
        let host = start_host_session(
            &rt,
            HostOptions {
                identity: Identity::desktop()?,
                access_password: Default::default(),
                require_ui_redaction: false,
                clipboard: true,
                relay: RelaySelection::Disabled,
                force_synthetic: true,
                static_pattern: false,
                synthetic_width: 320,
                synthetic_height: 180,
                target_fps: 15,
                bitrate_kbps: Some(2000),
            },
            Arc::new(|| {}),
        );
        tokio::time::timeout(Duration::from_secs(15), async {
            let ticket = loop {
                if let Some(t) = host.snapshot().ticket {
                    break t;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            let slot = LatestFrameSlot::new();
            let client = start_client_session(
                &rt,
                ClientOptions {
                    quality: Default::default(),
                    lifecycle: Default::default(),
                    clipboard: true,
                    mapping: None,
                    ticket,
                    password: None,
                    relay: RelaySelection::Disabled,
                },
                slot.clone(),
                Arc::new(|| {}),
            );
            while host.snapshot().pending.is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(slot.generation(), 0);
            let (id, node) = host.snapshot().pending.unwrap();
            assert_eq!(node.len(), 12);
            assert_eq!(client.snapshot().local_id, node);
            host.answer(id, Some(false));
            while slot.generation() < 2 || client.snapshot().rtt_ms.is_none() {
                if let ConnectionState::Error(err) = client.snapshot().state {
                    anyhow::bail!("{err}")
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let (_, frame) = slot.take_latest().expect("decoded frame");
            assert_eq!((frame.width, frame.height), (320, 180));
            assert_eq!(host.snapshot().state, ConnectionState::Connected);
            assert_eq!(client.snapshot().displays.len(), 2);
            client.select_display(999);
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(host.snapshot().selected, 0);
            client.select_display(1);
            while client.snapshot().selected != 1 || client.snapshot().width != 180 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(host.snapshot().selected, 1);
            let before = slot.generation();
            client
                .control_tx
                .as_ref()
                .unwrap()
                .send(ControlMessage::UseSoftware)?;
            while client.snapshot().codec != CodecKind::H264
                || client.snapshot().pixel_format != PixelFormat::Nv12
                || slot.generation() == before
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(!client.snapshot().control);
            let left = host.snapshot().fake;
            let right = client.snapshot().fake;
            *left.lock() = "private".into();
            host.set_control(true);
            while client.snapshot().sync_epoch().is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
            assert!(right.lock().is_empty());
            *left.lock() = "你好".into();
            while *right.lock() != "你好" {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            *right.lock() = "🙂".into();
            while *left.lock() != "🙂" {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            client.set_clipboard(false);
            while host.snapshot().sync_epoch().is_some() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            *left.lock() = "private again".into();
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!(*right.lock(), "🙂");
            host.set_clipboard(false);
            host.set_control(true);
            while !client.snapshot().control {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(client.snapshot().sync_epoch().is_none());
            let old = client.snapshot().host_epoch;
            host.set_control(false);
            assert!(!host.snapshot().authorized(old));
            while client.snapshot().control {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            host.set_control(true);
            assert!(!host.snapshot().authorized(old));
            client.send_input(InputEvent::Key {
                code: neardesk_protocol::PhysicalKey::ControlLeft,
                pressed: true,
            });
            client.request_keyframe(KeyframeReason::Manual);
            client.disconnect();
            while host.snapshot().state != ConnectionState::HostingWaiting {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<(), anyhow::Error>(())
        })
        .await??;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn access_password_e2e_direct_control_downgrade_release_and_clipboard()
    -> anyhow::Result<()> {
        use neardesk_input::{MockInjector, RecordedAction};
        use neardesk_protocol::PhysicalKey::ControlLeft;

        let rt = tokio::runtime::Handle::current();
        let identity = Identity::desktop()?;
        let store = AccessPasswordStore::in_memory_with_params(10_000, Duration::from_secs(60));
        store.set_password("DeskPass!88", true)?;
        let host = listen_with_password(
            identity.clone(),
            RelaySelection::Disabled,
            store.clone(),
            true,
        );
        let ticket = code(&host).await;

        let slot = LatestFrameSlot::new();
        let client = start_client_session(
            &rt,
            ClientOptions {
                quality: Default::default(),
                lifecycle: Default::default(),
                clipboard: true,
                mapping: None,
                ticket: ticket.clone(),
                password: Some("DeskPass!88".into()),
                relay: RelaySelection::Disabled,
            },
            slot.clone(),
            Arc::new(|| {}),
        );

        // Skips 30s approval completely and grants control immediately.
        until(|| {
            client.snapshot().state == ConnectionState::Connected && client.snapshot().control
        })
        .await;
        assert!(host.snapshot().pending.is_none());
        assert!(host.snapshot().control);
        until(|| slot.generation() >= 1).await;

        // Changing password or disabling while connected keeps the current session alive.
        store.set_password("Rotated#99", true)?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(client.snapshot().state, ConnectionState::Connected);
        assert!(client.snapshot().control);
        store.set_enabled(false)?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(client.snapshot().state, ConnectionState::Connected);
        assert!(client.snapshot().control);

        // Clipboard sync obeys both toggles and view-only downgrade.
        let left = host.snapshot().fake;
        let right = client.snapshot().fake;
        until(|| client.snapshot().sync_epoch().is_some()).await;
        tokio::time::sleep(Duration::from_millis(350)).await;
        *left.lock() = "pw-sync".into();
        until(|| *right.lock() == "pw-sync").await;
        client.set_clipboard(false);
        until(|| host.snapshot().sync_epoch().is_none()).await;
        *left.lock() = "blocked-clip".into();
        tokio::time::sleep(Duration::from_millis(350)).await;
        assert_eq!(*right.lock(), "pw-sync");

        // Downgrading to view-only blocks input and releases held modifiers.
        let mock = host.snapshot().test_input;
        *mock.lock() = Some(SafeInputInjector::new(
            MockInjector::default(),
            DisplayGeometry::new(0, 0, 320, 180),
            false,
        ));
        client.send_input(InputEvent::Key {
            code: ControlLeft,
            pressed: true,
        });
        until(|| !mock.lock().as_ref().unwrap().backend().actions().is_empty()).await;
        host.set_control(false);
        until(|| !client.snapshot().control).await;
        until(|| mock.lock().as_ref().unwrap().backend().actions().len() >= 2).await;
        assert_eq!(
            mock.lock().as_ref().unwrap().backend().actions(),
            &[
                RecordedAction::Key(ControlLeft, true),
                RecordedAction::Key(ControlLeft, false),
            ]
        );
        // Bypass client UI check: view-only host rejects injected input.
        client
            .control_tx
            .as_ref()
            .unwrap()
            .send(ControlMessage::Input(
                host.snapshot().host_epoch,
                InputEvent::MouseMove {
                    x: 0.5,
                    y: 0.5,
                    display_id: 0,
                },
            ))?;
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(mock.lock().as_ref().unwrap().backend().actions().len(), 2);

        // Re-enable control, hold modifier, then disconnect and verify modifier release.
        host.set_control(true);
        until(|| client.snapshot().control).await;
        client.send_input(InputEvent::Key {
            code: ControlLeft,
            pressed: true,
        });
        until(|| mock.lock().as_ref().unwrap().backend().actions().len() >= 3).await;
        client.disconnect();
        until(|| host.snapshot().state == ConnectionState::HostingWaiting).await;
        assert_eq!(
            mock.lock().as_ref().unwrap().backend().actions(),
            &[
                RecordedAction::Key(ControlLeft, true),
                RecordedAction::Key(ControlLeft, false),
                RecordedAction::Key(ControlLeft, true),
                RecordedAction::Key(ControlLeft, false),
            ]
        );

        // Next connection observes the disabled state and then the rotated password.
        let disabled = dial_with_password(ticket.clone(), Some("Rotated#99".into()), false);
        until(|| disabled.snapshot().state == ConnectionState::Error("password disabled".into()))
            .await;
        assert!(host.snapshot().pending.is_none());
        drop(disabled);

        store.set_enabled(true)?;
        let stale = dial_with_password(ticket.clone(), Some("DeskPass!88".into()), false);
        until(|| stale.snapshot().state == ConnectionState::Error("wrong password".into())).await;
        assert!(host.snapshot().pending.is_none());
        drop(stale);

        let fresh = dial_with_password(ticket, Some("Rotated#99".into()), false);
        until(|| fresh.snapshot().state == ConnectionState::Connected && fresh.snapshot().control)
            .await;
        assert!(host.snapshot().pending.is_none());
        fresh.disconnect();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn access_password_e2e_rejection_rate_limit_revocation_and_legacy() -> anyhow::Result<()>
    {
        let identity = Identity::desktop()?;
        let store = AccessPasswordStore::in_memory_with_params(10_000, Duration::from_secs(60));
        let host = listen_with_password(
            identity.clone(),
            RelaySelection::Disabled,
            store.clone(),
            false,
        );
        let ticket = code(&host).await;

        // 1. Disabled password rejects without popping up consent.
        let disabled = dial_with_password(ticket.clone(), Some("AnyPass12".into()), false);
        until(|| disabled.snapshot().state == ConnectionState::Error("password disabled".into()))
            .await;
        assert!(host.snapshot().pending.is_none());
        drop(disabled);
        until(|| host.snapshot().state == ConnectionState::HostingWaiting).await;

        // 2. Passwordless client still enters 30s approval path.
        let manual = dial(ticket.clone());
        until(|| host.snapshot().pending.is_some()).await;
        host.answer(host.snapshot().pending.unwrap().0, None);
        until(|| manual.snapshot().state == ConnectionState::Error("access denied".into())).await;
        drop(manual);
        until(|| host.snapshot().state == ConnectionState::HostingWaiting).await;

        // 3. 5 consecutive wrong passwords trigger lockout on the 6th (even with right password).
        store.set_password("RightPass!7", true)?;
        for _ in 0..5 {
            let bad = dial_with_password(ticket.clone(), Some("WrongPass!1".into()), false);
            until(|| bad.snapshot().state == ConnectionState::Error("wrong password".into())).await;
            assert!(host.snapshot().pending.is_none());
            drop(bad);
            until(|| host.snapshot().state == ConnectionState::HostingWaiting).await;
        }
        let locked = dial_with_password(ticket.clone(), Some("RightPass!7".into()), false);
        until(|| locked.snapshot().state == ConnectionState::Error("too many attempts".into()))
            .await;
        assert!(host.snapshot().pending.is_none());
        drop(locked);
        until(|| host.snapshot().state == ConnectionState::HostingWaiting).await;

        // 4. Bounded PBKDF2 permits: disconnecting while permits are saturated does not
        // queue or leak permits, and subsequent valid logins succeed once permits return.
        store.set_password("RightPass!7", true)?;
        let p1 = store.verify_permits.clone().acquire_owned().await?;
        let p2 = store.verify_permits.clone().acquire_owned().await?;
        assert_eq!(store.verify_permits.available_permits(), 0);
        let dropped = dial_with_password(ticket.clone(), Some("RightPass!7".into()), false);
        until(|| dropped.snapshot().state == ConnectionState::VerifyingPassword).await;
        dropped.disconnect();
        until(|| host.snapshot().state == ConnectionState::HostingWaiting).await;
        drop((p1, p2));
        assert_eq!(
            store.verify_permits.available_permits(),
            crate::access_password::MAX_CONCURRENT_PBKDF2
        );
        let ok_client = dial_with_password(ticket.clone(), Some("RightPass!7".into()), false);
        until(|| {
            ok_client.snapshot().state == ConnectionState::Connected && ok_client.snapshot().control
        })
        .await;
        ok_client.disconnect();
        until(|| host.snapshot().state == ConnectionState::HostingWaiting).await;

        // 5. Refresh & revoke invalidates old ticket even with valid password.
        store.set_password("RightPass!7", true)?;
        host.disconnect();
        identity.refresh()?;
        drop(tokio::time::timeout(Duration::from_millis(500), identity.listener.lock()).await?);
        let host = listen_with_password(
            identity.clone(),
            RelaySelection::Disabled,
            store.clone(),
            false,
        );
        let _new_ticket = code(&host).await;
        let revoked = dial_with_password(ticket, Some("RightPass!7".into()), false);
        until(|| host.snapshot().rejected_token).await;
        until(|| revoked.snapshot().state == ConnectionState::Error("expired ticket".into())).await;
        assert!(host.snapshot().pending.is_none());
        drop(revoked);
        drop(host);

        // 5. Legacy host that rejects unknown variant by closing control stream yields
        // "password unsupported" on the client.
        let legacy_key = iroh::SecretKey::generate();
        let legacy_token: [u8; 16] = rand::random();
        let legacy_ep = TransportEndpoint::bind_host(
            TransportConfig {
                relay: RelaySelection::Disabled,
                max_inflight_video_streams: 4,
                video_frame_timeout: Duration::from_millis(500),
            },
            legacy_key,
            None,
        )
        .await?;
        let legacy_ticket = legacy_ep.create_ticket(legacy_token).encode_string()?;
        let server = tokio::spawn(async move {
            if let Ok(mut sess) = legacy_ep.accept_session().await {
                if let Some((_tx, mut rx)) = sess.take_control() {
                    let _ = rx.recv().await;
                }
                sess.close(b"unsupported variant");
            }
            legacy_ep.close().await;
        });
        let client = dial_with_password(legacy_ticket, Some("RightPass!7".into()), false);
        until(|| client.snapshot().state == ConnectionState::Error("password unsupported".into()))
            .await;
        drop(client);
        let _ = server.await;
        Ok(())
    }
}

#[test]
fn quality_limits_video_independently_of_logical_input() {
    use neardesk_protocol::Capabilities;
    let negotiate = |preset: Quality, w, h| {
        let request = HandshakeRequest {
            protocol_version: PROTOCOL_VERSION,
            session_token: [0; 16],
            client_name: String::new(),
            capabilities: preset.limit(Capabilities::software()),
        };
        let n = negotiate_session(&request, &Capabilities::software(), &[0; 16], w, h).unwrap();
        (n.width, n.height)
    };
    let video = negotiate(Quality::default(), 3840, 2400);
    assert_eq!(video, (1920, 1200));
    for (q, rate) in [
        (Quality::Balanced, 6000),
        (Quality::Hd, 10000),
        (Quality::Ultra, 16000),
    ] {
        let caps = q.limit(Capabilities::software());
        assert_eq!(Quality::ceiling(&caps, None), rate * 1000);
        assert_eq!(Quality::ceiling(&caps, Some(250)), 250_000);
    }
    println!(
        "packed BGRA bytes {} -> {}",
        3840 * 2400 * 4,
        video.0 * video.1 * 4
    );
    assert_eq!(negotiate(Quality::Ultra, 5120, 2880), (3840, 2160));
    assert_eq!(negotiate(Quality::Balanced, 1200, 1920), (750, 1200));
    assert_eq!(negotiate(Quality::Balanced, 801, 601), (800, 600));
    let mut smaller = Capabilities::software();
    smaller.max_width = 1024;
    assert_eq!(Quality::Ultra.limit(smaller).max_width, 1024);

    // 2560x1600 points at 1.5x backing scale, encoded at 1920x1200.
    let geom = geometry_for((-2560, -400, 2560, 1600));
    for (x, y, point) in [
        (0., 0., (-2560, -400)),
        (1., 0., (-1, -400)),
        (0., 1., (-2560, 1199)),
        (1., 1., (-1, 1199)),
        (0.5, 0.5, (-1280, 400)),
        (1.2, -0.1, (-1, -400)),
    ] {
        assert_eq!(neardesk_input::map_normalized_to_pixel(geom, x, y), point);
    }
}

#[test]
fn probe_dimensions_match_aspect_preserving_negotiation() {
    use neardesk_protocol::Capabilities;
    for (display, preset) in [
        ((3840, 2160), Quality::Balanced),
        ((2940, 1912), Quality::Balanced),
        ((1920, 1080), Quality::Balanced),
        ((2560, 1600), Quality::Hd),
        ((1200, 1920), Quality::Balanced),
    ] {
        let caps = preset.limit(Capabilities::software());
        let req = HandshakeRequest {
            protocol_version: PROTOCOL_VERSION,
            session_token: [0; 16],
            client_name: String::new(),
            capabilities: caps.clone(),
        };
        let neg = negotiate_session(
            &req,
            &Capabilities::software(),
            &[0; 16],
            display.0,
            display.1,
        )
        .unwrap();
        assert_eq!(
            probe_dimensions(display.0, display.1, caps.max_width, caps.max_height),
            (neg.width, neg.height),
            "mismatch for display {display:?}"
        );
    }
    assert_eq!(probe_dimensions(3840, 2160, 1920, 1200), (1920, 1080));
    for quality in [Quality::Balanced, Quality::Hd, Quality::Ultra] {
        assert_eq!(client_probe_dimensions(quality), (648, 360));
    }
}

#[tokio::test]
async fn decode_queue_absorbs_short_burst_and_drops_sustained_overload_cleanly() {
    use neardesk_transport::ReceivedVideoFrame;
    let make_pkt = |seq: u64, is_keyframe: bool| ReceivedVideoFrame {
        header: VideoFrameHeader {
            seq,
            timestamp_us: seq * 16_667,
            width: 1848,
            height: 1200,
            pixel_format: PixelFormat::Nv12,
            codec: CodecKind::H264,
            is_keyframe,
            payload_len: 1,
        },
        payload: vec![seq as u8],
    };

    // 1. Short decode stall (20 ms) is absorbed without dropping P-frames.
    let (mut tx, rx) = decode_queue(4, Duration::from_millis(64));
    let (_shut_tx, mut shut_rx) = watch::channel(false);
    for seq in 0..4 {
        assert_eq!(
            tx.enqueue(make_pkt(seq, seq == 0), &mut shut_rx).await,
            EnqueueOutcome::Enqueued { skipped: 0 }
        );
    }
    let consumer = tokio::task::spawn_blocking(move || {
        std::thread::sleep(Duration::from_millis(20));
        let mut seqs = Vec::new();
        while let Some(pkt) = rx.recv_blocking() {
            seqs.push(pkt.header.seq);
        }
        seqs
    });
    assert_eq!(
        tx.enqueue(make_pkt(4, false), &mut shut_rx).await,
        EnqueueOutcome::Enqueued { skipped: 0 }
    );
    drop(tx);
    assert_eq!(consumer.await.unwrap(), vec![0, 1, 2, 3, 4]);

    // 2. Sustained backlog breaks GOP cleanly once, drains P-frames without blocking,
    // rate-limits PLI, and immediately evicts stale frames when a fresh IDR arrives.
    let (mut tx, rx) = decode_queue(4, Duration::from_millis(20));
    for seq in 10..14 {
        assert_eq!(
            tx.enqueue(make_pkt(seq, seq == 10), &mut shut_rx).await,
            EnqueueOutcome::Enqueued { skipped: 0 }
        );
    }
    assert_eq!(
        tx.enqueue(make_pkt(14, false), &mut shut_rx).await,
        EnqueueOutcome::Skipped {
            skipped: 1,
            request_pli: true
        }
    );
    let fast_start = Instant::now();
    assert_eq!(
        tx.enqueue(make_pkt(15, false), &mut shut_rx).await,
        EnqueueOutcome::Skipped {
            skipped: 1,
            request_pli: false
        }
    );
    assert!(
        fast_start.elapsed() < Duration::from_millis(10),
        "broken GOP P-frame should drain immediately without blocking"
    );
    assert_eq!(
        tx.enqueue(make_pkt(16, true), &mut shut_rx).await,
        EnqueueOutcome::Enqueued { skipped: 4 }
    );
    assert_eq!(
        tx.enqueue(make_pkt(17, false), &mut shut_rx).await,
        EnqueueOutcome::Enqueued { skipped: 0 }
    );
    drop(tx);
    let drained = tokio::task::spawn_blocking(move || {
        let mut seqs = Vec::new();
        while let Some(pkt) = rx.recv_blocking() {
            seqs.push(pkt.header.seq);
        }
        seqs
    })
    .await
    .unwrap();
    assert_eq!(drained, vec![16, 17]);

    // 3. A periodic IDR arriving when the queue is full evicts stale frames immediately.
    let (mut tx, rx) = decode_queue(2, Duration::from_millis(64));
    assert_eq!(
        tx.enqueue(make_pkt(20, true), &mut shut_rx).await,
        EnqueueOutcome::Enqueued { skipped: 0 }
    );
    assert_eq!(
        tx.enqueue(make_pkt(21, false), &mut shut_rx).await,
        EnqueueOutcome::Enqueued { skipped: 0 }
    );
    assert_eq!(
        tx.enqueue(make_pkt(22, true), &mut shut_rx).await,
        EnqueueOutcome::Enqueued { skipped: 2 }
    );
    drop(tx);
    assert_eq!(rx.recv_blocking().unwrap().header.seq, 22);
    assert!(rx.recv_blocking().is_none());
}

#[test]
fn stale_move_cannot_click_after_display_switch() {
    let mut last = None;
    let motion = |display_id| InputEvent::MouseMove {
        x: 0.5,
        y: 0.5,
        display_id,
    };
    let click = |pressed| InputEvent::MouseButton {
        button: neardesk_protocol::MouseButton::Left,
        pressed,
    };
    assert!(pointer_on_display(&mut last, 1, &motion(1)));
    assert!(!pointer_on_display(&mut last, 2, &click(true)));
    assert!(!pointer_on_display(&mut last, 2, &motion(1)));
    assert!(!pointer_on_display(&mut last, 2, &click(true)));
    assert!(pointer_on_display(&mut last, 2, &click(false)));
    assert!(pointer_on_display(&mut last, 2, &motion(2)));
    assert!(pointer_on_display(&mut last, 2, &click(true)));
}

#[cfg(all(test, feature = "hwcodec"))]
#[test]
#[ignore = "requires a verified hardware H.264 decoder"]
fn hardware_recovery_after_corrupt_idr() -> anyhow::Result<()> {
    use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
    use neardesk_transport::ReceivedVideoFrame;
    let registry = Registry::probe(1280, 720).with_hw_h264_decoder();
    let cfg = EncoderConfig::low_latency_default(1280, 720);
    let decoder = registry.decoder(SOFTWARE, cfg)?;
    let backend = decoder.backend();
    assert!(matches!(
        backend,
        "FFmpeg VAAPI" | "FFmpeg VideoToolbox" | "FFmpeg CUDA"
    ));
    let f = SyntheticCapturer::new(1280, 720).capture_frame()?;
    let good = Registry::default()
        .encoder(SOFTWARE, cfg)?
        .encode(&f)?
        .unwrap();
    assert!(good.is_keyframe);
    let packet = |seq, payload: Vec<u8>| ReceivedVideoFrame {
        header: VideoFrameHeader {
            seq,
            timestamp_us: 0,
            width: 1280,
            height: 720,
            pixel_format: SOFTWARE.1,
            codec: SOFTWARE.0,
            is_keyframe: true,
            payload_len: payload.len() as u32,
        },
        payload,
    };
    let (mut tx, rx) = decode_queue(DECODE_QUEUE_CAPACITY, DECODE_QUEUE_GRACE);
    let (_shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    let (ctrl, _) = mpsc::unbounded_channel();
    let metrics = Arc::new(Mutex::new(SessionTelemetry {
        codec: SOFTWARE.0,
        pixel_format: SOFTWARE.1,
        ..Default::default()
    }));
    let m = metrics.clone();
    let (out, frames) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        decode_loop(
            rx,
            decoder,
            registry,
            m,
            Default::default(),
            ctrl,
            Arc::new(move || {
                let _ = out.send(());
            }),
        )
    });
    rt.block_on(tx.enqueue(packet(0, vec![0, 0, 1, 0x65, 0]), &mut shutdown_rx));
    rt.block_on(tx.enqueue(packet(1, good.data.clone()), &mut shutdown_rx));
    frames.recv_timeout(Duration::from_secs(9))?;
    assert_eq!(metrics.lock().decoder, "OpenH264");
    std::thread::sleep(Duration::from_millis(5100));
    rt.block_on(tx.enqueue(packet(2, good.data), &mut shutdown_rx));
    drop(tx);
    worker.join().unwrap();
    let t = metrics.lock();
    assert_eq!(t.decoder, backend);
    assert_eq!(t.retries, 1);
    assert!(!t.decoder_fallback);
    eprintln!("{backend} -> OpenH264 -> {backend}");
    Ok(())
}
