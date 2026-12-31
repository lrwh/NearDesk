//! QUIC / iroh P2P + self-hosted Relay transport layer for `neardesk`.
//!
//! Architecture:
//! - Reliable bidirectional QUIC stream for handshake, input events, RTT pings, and PLI requests.
//! - Independent unidirectional QUIC streams (`open_uni`) per video frame with bounded in-flight
//!   concurrency and active QUIC `RESET_STREAM` cancellation of stale/timed-out frames
//!   (never uses `send_datagram` for large video frames).
//! - Supports custom local/self-hosted `iroh-relay` URLs (`http://127.0.0.1:3340` or LAN/VPS),
//!   n0 default relays, or pure direct mode (`RelayMode::Disabled`).

use std::collections::BTreeSet;
use std::time::Duration;

use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, TransportAddr, Watcher};
use neardesk_protocol::{ConnectionTicket, NEARDESK_ALPN};

pub mod control;
mod ticket;
pub mod video;

pub use control::{ControlReceiver, ControlSender};
pub use video::{
    RESET_CODE_STALE_FRAME, ReceivedVideoFrame, VideoSendStats, VideoStreamReceiver,
    VideoStreamSender,
};

/// Transport-level errors.
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("failed to bind iroh endpoint: {0}")]
    Bind(String),

    #[error("invalid relay URL '{url}': {reason}")]
    InvalidRelayUrl { url: String, reason: String },

    #[error("invalid endpoint id in ticket: {0}")]
    InvalidEndpointId(String),

    #[error("connection failed: {0}")]
    Connect(String),

    #[error("accept failed: {0}")]
    Accept(String),

    #[error("stream I/O error: {0}")]
    StreamIo(String),

    #[error("protocol error: {0}")]
    Protocol(#[from] neardesk_protocol::ProtocolError),

    #[error("connection closed")]
    Closed,
}

/// Relay server configuration strategy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelaySelection {
    /// Use one or more custom relay URLs (e.g. local `http://127.0.0.1:3340` or LAN/VPS relay).
    Custom(Vec<String>),
    /// Disable IP transports to exercise a self-hosted relay end to end.
    RelayOnly(Vec<String>),
    /// Use iroh's default public relay network.
    DefaultPublic,
    /// Disable relays completely (direct LAN / loopback only).
    Disabled,
}

/// Configuration for binding a [`TransportEndpoint`].
#[derive(Debug, Clone)]
pub struct TransportConfig {
    pub relay: RelaySelection,
    /// Maximum concurrent in-flight video uni-streams before cancelling the oldest stale frame.
    pub max_inflight_video_streams: usize,
    /// Timeout before an uncompleted video uni-stream is aborted via QUIC `RESET_STREAM`.
    pub video_frame_timeout: Duration,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            relay: RelaySelection::DefaultPublic,
            max_inflight_video_streams: 16,
            video_frame_timeout: Duration::from_millis(500),
        }
    }
}

/// Active transport path reported by iroh multipath state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionPathKind {
    Direct,
    Relay,
    Unknown,
}

impl std::fmt::Display for ConnectionPathKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Direct => write!(f, "P2P Direct"),
            Self::Relay => write!(f, "Relay"),
            Self::Unknown => write!(f, "Connecting"),
        }
    }
}

/// Snapshot of transport-level path & latency telemetry for the status HUD.
#[derive(Debug, Clone, Copy)]
pub struct ConnectionStats {
    pub bytes: u64,
    pub sent: u64,
    pub lost: u64,
    pub path_kind: ConnectionPathKind,
    pub rtt_ms: Option<f32>,
}

/// Managed iroh QUIC endpoint capable of hosting or dialing neardesk sessions.
pub struct TransportEndpoint {
    endpoint: Endpoint,
    config: TransportConfig,
    configured_relays: Vec<String>,
}

impl TransportEndpoint {
    /// Binds a new iroh QUIC endpoint with the requested relay configuration.
    pub async fn bind(config: TransportConfig) -> Result<Self, TransportError> {
        let ep = Self::bind_inner(config, None).await?;
        ep.wait_discovery().await;
        Ok(ep)
    }

    /// Bind the dialer before its cancellable discovery phase.
    pub async fn bind_client(config: TransportConfig) -> Result<Self, TransportError> {
        Self::bind_inner(config, None).await
    }

    /// Only the controlled desktop reuses an identity. Dialers and benchmarks
    /// keep the ephemeral defaults.
    pub async fn bind_host(
        config: TransportConfig,
        key: iroh::SecretKey,
        preferred: Option<u16>,
    ) -> Result<Self, TransportError> {
        if matches!(config.relay, RelaySelection::RelayOnly(_)) {
            return Self::bind_inner(config, Some((key, 0))).await;
        }
        if let Some(port) = preferred {
            // A just-closed endpoint can still have socket tasks winding down.
            for delay in [0, 40, 120, 250, 500] {
                if delay > 0 {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                match Self::bind_inner(config.clone(), Some((key.clone(), port))).await {
                    Ok(ep) => return Ok(ep),
                    Err(TransportError::Bind(_)) => continue,
                    Err(e) => return Err(e),
                }
            }
        }
        // Select one OS-assigned port for both families, so the first IPv6
        // hint uses the same port as all subsequent binds.
        for _ in 0..3 {
            let port = std::net::UdpSocket::bind(("0.0.0.0", 0))
                .and_then(|s| s.local_addr())
                .map_err(|e| TransportError::Bind(e.to_string()))?
                .port();
            match Self::bind_inner(config.clone(), Some((key.clone(), port))).await {
                Err(TransportError::Bind(_)) => continue,
                result => return result,
            }
        }
        Self::bind_inner(config, Some((key, 0))).await
    }

    pub fn local_port(&self) -> Option<u16> {
        self.endpoint
            .bound_sockets()
            .into_iter()
            .find(|a| a.is_ipv4())
            .map(|a| a.port())
    }

    async fn bind_inner(
        config: TransportConfig,
        host: Option<(iroh::SecretKey, u16)>,
    ) -> Result<Self, TransportError> {
        let mut configured_relays = Vec::new();
        let mut builder = match &config.relay {
            RelaySelection::DefaultPublic => Endpoint::builder(presets::N0),
            RelaySelection::Disabled => {
                Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled)
            }
            RelaySelection::Custom(urls) | RelaySelection::RelayOnly(urls) => {
                let mut parsed = Vec::with_capacity(urls.len());
                for raw in urls {
                    let url: RelayUrl =
                        raw.parse().map_err(|e| TransportError::InvalidRelayUrl {
                            url: raw.clone(),
                            reason: format!("{e}"),
                        })?;
                    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
                        return Err(TransportError::InvalidRelayUrl {
                            url: raw.clone(),
                            reason: "expected HTTP(S) URL".into(),
                        });
                    }
                    configured_relays.push(url.to_string());
                    // Loopback dev relays provide HTTP only. Probing their
                    // default public QUIC port delays shutdown and cannot
                    // discover a public mapping on the loopback interface.
                    let local = url.scheme() == "http"
                        && url.host_str().is_some_and(|host| {
                            matches!(host, "localhost" | "127.0.0.1" | "[::1]")
                        });
                    parsed.push(if local {
                        iroh::RelayConfig::new(url, None)
                    } else {
                        url.into()
                    });
                }
                let mut builder = Endpoint::builder(presets::Minimal);
                if matches!(config.relay, RelaySelection::RelayOnly(_)) {
                    builder = builder.clear_ip_transports();
                }
                builder.relay_mode(RelayMode::Custom(parsed.into_iter().collect()))
            }
        };
        if let Some((key, port)) = host {
            builder = builder.secret_key(key);
            if !matches!(config.relay, RelaySelection::RelayOnly(_)) {
                builder = builder
                    .clear_ip_transports()
                    .bind_addr((std::net::Ipv4Addr::UNSPECIFIED, port))
                    .map_err(|e| TransportError::Bind(e.to_string()))?
                    .bind_addr_with_opts(
                        (std::net::Ipv6Addr::UNSPECIFIED, port),
                        iroh::endpoint::BindOpts::default().set_is_required(false),
                    )
                    .map_err(|e| TransportError::Bind(e.to_string()))?;
            }
        }
        let endpoint = builder
            .alpns(vec![NEARDESK_ALPN.to_vec()])
            .bind()
            .await
            .map_err(|e| TransportError::Bind(e.to_string()))?;

        Ok(Self {
            endpoint,
            config,
            configured_relays,
        })
    }

    /// Wait for the initial route set. The desktop can cancel this separately
    /// from binding, so it can still explicitly close the endpoint.
    pub async fn wait_discovery(&self) {
        if !matches!(self.config.relay, RelaySelection::Disabled) {
            let _ = tokio::time::timeout(Duration::from_millis(4500), self.endpoint.online()).await;
        }
        if !matches!(self.config.relay, RelaySelection::RelayOnly(_)) {
            let mut previous = self.endpoint.addr();
            let mut stable = 0;
            for _ in 0..16 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let current = self.endpoint.addr();
                if current == previous && current.ip_addrs().any(|a| !a.ip().is_loopback()) {
                    stable += 1;
                    if stable >= 5 {
                        break;
                    }
                } else {
                    stable = 0;
                }
                previous = current;
            }
        }
    }

    /// Observe both changes to the advertised addresses and relay transport
    /// state. A selected home relay does not imply a connected transport.
    pub async fn watch_routes(
        &self,
        token: [u8; 16],
        mut publish: impl FnMut(ConnectionTicket, bool),
    ) {
        let mut addresses = self.endpoint.watch_addr();
        let mut status = self.endpoint.home_relay_status();
        loop {
            let addr = addresses.get();
            let connected: Vec<_> = status
                .get()
                .into_iter()
                .filter(|s| s.is_connected())
                .map(|s| s.url().to_string())
                .collect();
            let ready = !connected.is_empty();
            publish(self.ticket_for(token, addr, connected), ready);
            tokio::select! {
                result=addresses.updated()=>if result.is_err(){break;},
                result=status.updated()=>if result.is_err(){break;},
            }
        }
    }

    /// Returns this endpoint's Ed25519 public key bytes.
    #[must_use]
    pub fn endpoint_id_bytes(&self) -> [u8; 32] {
        *self.endpoint.id().as_bytes()
    }

    /// Builds a self-contained [`ConnectionTicket`] embedding this endpoint's public key,
    /// selected relay and direct address hints. This does not restrict iroh discovery.
    #[must_use]
    pub fn create_ticket(&self, session_token: [u8; 16]) -> ConnectionTicket {
        let connected = self
            .endpoint
            .home_relay_status()
            .get()
            .into_iter()
            .filter(|s| s.is_connected())
            .map(|s| s.url().to_string())
            .collect();
        self.ticket_for(session_token, self.endpoint.addr(), connected)
    }
    fn ticket_for(
        &self,
        session_token: [u8; 16],
        addr: EndpointAddr,
        connected: Vec<String>,
    ) -> ConnectionTicket {
        let relay_urls = ticket::relays(
            &self.config.relay,
            &self.configured_relays,
            connected.into_iter(),
        );
        let direct_addrs = ticket::direct(
            &self.config.relay,
            addr.ip_addrs().copied(),
            &self.endpoint.bound_sockets(),
            netdev::get_interfaces,
        );
        ConnectionTicket::new(
            *self.endpoint.id().as_bytes(),
            relay_urls,
            direct_addrs,
            session_token,
        )
    }

    /// Waits for a single incoming client connection and accepts its reliable control bi-stream.
    pub async fn accept_session(&self) -> Result<TransportSession, TransportError> {
        let incoming = self.endpoint.accept().await.ok_or(TransportError::Closed)?;
        let conn = incoming
            .await
            .map_err(|e| TransportError::Accept(e.to_string()))?;
        let (ctrl_send, ctrl_recv) =
            tokio::time::timeout(Duration::from_secs(10), conn.accept_bi())
                .await
                .map_err(|_| TransportError::Accept("control stream timeout".into()))?
                .map_err(|e| TransportError::Accept(format!("accept control bi-stream: {e}")))?;
        Ok(TransportSession::new(
            conn,
            ControlSender::new(ctrl_send),
            ControlReceiver::new(ctrl_recv),
            self.config.max_inflight_video_streams,
            self.config.video_frame_timeout,
        ))
    }

    /// Connects to a host using a decoded [`ConnectionTicket`] and opens the control bi-stream.
    pub async fn connect_ticket(
        &self,
        ticket: &ConnectionTicket,
    ) -> Result<TransportSession, TransportError> {
        let peer_id = EndpointId::from_bytes(&ticket.endpoint_id)
            .map_err(|e| TransportError::InvalidEndpointId(e.to_string()))?;

        let mut addrs: BTreeSet<TransportAddr> = BTreeSet::new();
        let relay_urls = match &self.config.relay {
            RelaySelection::Disabled => &[][..],
            RelaySelection::Custom(_) | RelaySelection::RelayOnly(_) => {
                self.configured_relays.as_slice()
            }
            RelaySelection::DefaultPublic => ticket.relay_urls.as_slice(),
        };
        for raw_url in relay_urls {
            if let Ok(relay_url) = raw_url.parse::<RelayUrl>() {
                addrs.insert(TransportAddr::Relay(relay_url));
            }
        }
        for sock in &ticket.direct_addrs {
            addrs.insert(TransportAddr::Ip(*sock));
        }

        let endpoint_addr = EndpointAddr::from_parts(peer_id, addrs);
        let conn = self
            .endpoint
            .connect(endpoint_addr, NEARDESK_ALPN)
            .await
            .map_err(|e| TransportError::Connect(e.to_string()))?;

        let (ctrl_send, ctrl_recv) = conn
            .open_bi()
            .await
            .map_err(|e| TransportError::Connect(format!("open control bi-stream: {e}")))?;

        Ok(TransportSession::new(
            conn,
            ControlSender::new(ctrl_send),
            ControlReceiver::new(ctrl_recv),
            self.config.max_inflight_video_streams,
            self.config.video_frame_timeout,
        ))
    }

    /// Gracefully closes the underlying iroh endpoint.
    pub async fn close(self) {
        self.endpoint.close().await;
    }
}

/// Active peer-to-peer QUIC session separating reliable control traffic from
/// independent per-frame unidirectional video streams.
pub struct TransportSession {
    conn: iroh::endpoint::Connection,
    control_tx: Option<ControlSender>,
    control_rx: Option<ControlReceiver>,
    max_inflight_video_streams: usize,
    video_frame_timeout: Duration,
}

impl TransportSession {
    pub fn connection(&self) -> iroh::endpoint::Connection {
        self.conn.clone()
    }
    fn new(
        conn: iroh::endpoint::Connection,
        control_tx: ControlSender,
        control_rx: ControlReceiver,
        max_inflight_video_streams: usize,
        video_frame_timeout: Duration,
    ) -> Self {
        Self {
            conn,
            control_tx: Some(control_tx),
            control_rx: Some(control_rx),
            max_inflight_video_streams,
            video_frame_timeout,
        }
    }

    /// Takes ownership of the reliable bidirectional control stream halves.
    pub fn take_control(&mut self) -> Option<(ControlSender, ControlReceiver)> {
        match (self.control_tx.take(), self.control_rx.take()) {
            (Some(tx), Some(rx)) => Some((tx, rx)),
            _ => None,
        }
    }

    /// Creates a [`VideoStreamSender`] that sends each video frame on its own QUIC uni-stream
    /// and resets stale frames via `RESET_STREAM` when backpressure builds.
    #[must_use]
    pub fn video_sender(&self) -> VideoStreamSender {
        VideoStreamSender::new(
            self.conn.clone(),
            self.max_inflight_video_streams,
            self.video_frame_timeout,
        )
    }

    /// Starts accepting incoming video uni-streams and returning them via a [`VideoStreamReceiver`].
    #[must_use]
    pub fn video_receiver(&self) -> VideoStreamReceiver {
        VideoStreamReceiver::spawn(self.conn.clone())
    }

    /// Queries the current iroh multipath state (Direct P2P vs Relay) and smoothed RTT.
    #[must_use]
    pub fn stats(&self) -> ConnectionStats {
        self.stats_handle().stats()
    }

    /// Returns a cloneable stats handle bound to the underlying QUIC connection.
    #[must_use]
    pub fn stats_handle(&self) -> ConnectionStatsHandle {
        ConnectionStatsHandle {
            conn: self.conn.clone(),
        }
    }

    /// Closes the QUIC connection cleanly.
    pub fn close(&self, reason: &[u8]) {
        self.conn.close(0u32.into(), reason);
    }
}

/// Lightweight cloneable handle for polling path & RTT stats from UI/telemetry tasks.
#[derive(Clone)]
pub struct ConnectionStatsHandle {
    conn: iroh::endpoint::Connection,
}

impl ConnectionStatsHandle {
    #[must_use]
    pub fn stats(&self) -> ConnectionStats {
        let stats = self.conn.stats();
        let paths = self.conn.paths();
        let selected = paths
            .iter()
            .find(|p| p.is_selected())
            .or_else(|| paths.iter().next());
        match selected {
            Some(p) => ConnectionStats {
                bytes: stats.sent_bytes,
                sent: stats.sent_packets,
                lost: stats.lost_packets,
                path_kind: if p.is_ip() {
                    ConnectionPathKind::Direct
                } else if p.is_relay() {
                    ConnectionPathKind::Relay
                } else {
                    ConnectionPathKind::Unknown
                },
                rtt_ms: Some(p.rtt().as_secs_f32() * 1000.0),
            },
            None => ConnectionStats {
                bytes: stats.sent_bytes,
                sent: stats.sent_packets,
                lost: stats.lost_packets,
                path_kind: ConnectionPathKind::Unknown,
                rtt_ms: None,
            },
        }
    }

    pub fn close(&self, reason: &[u8]) {
        self.conn.close(0u32.into(), reason);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use neardesk_protocol::{
        CodecKind, ConnectionTicket, ControlMessage, InputEvent, PixelFormat, VideoFrameHeader,
    };

    use crate::{ConnectionPathKind, RelaySelection, TransportConfig, TransportEndpoint};

    #[tokio::test]
    async fn iroh_quic_loopback_control_and_large_video_uni_streams() {
        let cfg = TransportConfig {
            relay: RelaySelection::Disabled,
            max_inflight_video_streams: 4,
            video_frame_timeout: Duration::from_millis(500),
        };

        let host_ep = TransportEndpoint::bind(cfg.clone())
            .await
            .expect("bind host");
        let client_ep = TransportEndpoint::bind(cfg).await.expect("bind client");

        let token = [0xAB; 16];
        let ticket_str = host_ep
            .create_ticket(token)
            .encode_string()
            .expect("ticket");
        let decoded_ticket = ConnectionTicket::decode_string(&ticket_str).expect("decode");

        let accept_task = tokio::spawn(async move {
            let mut session = host_ep.accept_session().await.expect("accept session");
            let (mut ctrl_tx, mut ctrl_rx) = session.take_control().expect("control");
            let msg = ctrl_rx.recv().await.expect("recv ping");
            assert_eq!(
                msg,
                ControlMessage::Ping {
                    seq: 1,
                    sent_us: 12345
                }
            );
            ctrl_tx
                .send(&ControlMessage::Pong {
                    seq: 1,
                    sent_us: 12345,
                })
                .await
                .expect("send pong");

            // Send 10 large video frames (128 KiB each — far beyond datagram MTU) over independent uni-streams
            let mut video_tx = session.video_sender();
            for seq in 0u64..10 {
                let hdr = VideoFrameHeader {
                    seq,
                    timestamp_us: seq * 16_666,
                    width: 1280,
                    height: 720,
                    pixel_format: PixelFormat::Nv12,
                    codec: CodecKind::H264,
                    is_keyframe: seq == 0,
                    payload_len: 0,
                };
                let payload = vec![(seq as u8).wrapping_add(1); 128 * 1024];
                video_tx
                    .send_frame(&hdr, &payload)
                    .await
                    .expect("send frame");
                video_tx.flush().await;
            }
            video_tx.flush().await;
            assert_eq!(
                ctrl_rx.recv().await.expect("release"),
                ControlMessage::Input(1, InputEvent::ReleaseAllModifiers)
            );
            (session, host_ep)
        });

        let mut client_session = client_ep
            .connect_ticket(&decoded_ticket)
            .await
            .expect("connect");
        let (mut ctrl_tx, mut ctrl_rx) = client_session.take_control().expect("client control");
        let mut video_rx = client_session.video_receiver();

        ctrl_tx
            .send(&ControlMessage::Ping {
                seq: 1,
                sent_us: 12345,
            })
            .await
            .expect("send ping");
        let pong = ctrl_rx.recv().await.expect("recv pong");
        assert_eq!(
            pong,
            ControlMessage::Pong {
                seq: 1,
                sent_us: 12345
            }
        );

        let mut received_seqs = Vec::new();
        while received_seqs.len() < 10 {
            let frame = tokio::time::timeout(Duration::from_secs(5), video_rx.recv())
                .await
                .expect("recv timeout")
                .expect("frame");
            assert_eq!(frame.payload.len(), 128 * 1024);
            assert_eq!(frame.payload[0], (frame.header.seq as u8).wrapping_add(1));
            received_seqs.push(frame.header.seq);
        }

        let stats = client_session.stats();
        assert_eq!(stats.path_kind, ConnectionPathKind::Direct);
        assert!(stats.rtt_ms.is_some());

        // Also verify input event round-trip
        ctrl_tx
            .send(&ControlMessage::Input(1, InputEvent::ReleaseAllModifiers))
            .await
            .expect("send release");

        let (host_session, host_ep) = accept_task.await.expect("host task");
        client_session.close(b"test done");
        host_session.close(b"test done");
        host_ep.close().await;
        client_ep.close().await;
    }

    #[tokio::test]
    async fn video_sender_resets_stale_streams_when_inflight_limit_exceeded() {
        let cfg = TransportConfig {
            relay: RelaySelection::Disabled,
            max_inflight_video_streams: 2,
            video_frame_timeout: Duration::from_secs(2),
        };
        let host_ep = TransportEndpoint::bind(cfg.clone())
            .await
            .expect("bind host");
        let client_ep = TransportEndpoint::bind(cfg).await.expect("bind client");
        let ticket = host_ep.create_ticket([1u8; 16]);

        let host_task = tokio::spawn(async move {
            let mut session = host_ep.accept_session().await.expect("accept");
            let (_tx, mut rx) = session.take_control().expect("ctrl");
            let _ = rx.recv().await;

            let mut video_tx = session.video_sender();
            // Blast 20 large 512 KiB frames back-to-back with one protected IDR slot and one replaceable P slot to exercise RESET_STREAM eviction
            for seq in 0u64..20 {
                let hdr = VideoFrameHeader {
                    seq,
                    timestamp_us: seq * 1000,
                    width: 1920,
                    height: 1080,
                    pixel_format: PixelFormat::Nv12,
                    codec: CodecKind::H264,
                    is_keyframe: seq == 0,
                    payload_len: 0,
                };
                let payload = vec![0x5A; 512 * 1024];
                video_tx.send_frame(&hdr, &payload).await.expect("schedule");
            }
            video_tx.flush().await;
            let stats = video_tx.stats();
            (stats, session, host_ep)
        });

        let mut client_session = client_ep.connect_ticket(&ticket).await.expect("connect");
        let (mut tx, _rx) = client_session.take_control().expect("ctrl");
        let mut video_rx = client_session.video_receiver();
        tx.send(&ControlMessage::Ping { seq: 0, sent_us: 0 })
            .await
            .expect("ping");

        // The final sequence must survive eviction, even when the executor is busy.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let frame = video_rx.recv().await.expect("video stream");
                if frame.header.seq == 19 {
                    assert_eq!(frame.payload, vec![0x5A; 512 * 1024]);
                    break;
                }
            }
        })
        .await
        .expect("latest frame timed out");

        let (stats, host_session, host_ep) = host_task.await.expect("host task");
        assert_eq!(stats.frames_scheduled, 20);
        assert!(stats.frames_dropped_stale > 0);
        assert!(
            stats.frames_completed + stats.frames_dropped_stale == 20,
            "all scheduled frames accounted for: {stats:?}"
        );

        client_session.close(b"done");
        host_session.close(b"done");
        host_ep.close().await;
        client_ep.close().await;
    }

    #[tokio::test]
    async fn sixteenth_reader_bypasses_fifteen_partial_headers() -> anyhow::Result<()> {
        let cfg = TransportConfig {
            relay: RelaySelection::Disabled,
            max_inflight_video_streams: 1,
            video_frame_timeout: Duration::from_millis(500),
        };
        let host = TransportEndpoint::bind(cfg.clone()).await?;
        let client = TransportEndpoint::bind(cfg).await?;
        let ticket = host.create_ticket([2; 16]);
        tokio::time::timeout(Duration::from_secs(10), async {
            let dial = async {
                let mut peer = client.connect_ticket(&ticket).await?;
                let (mut tx, _rx) = peer.take_control().expect("control");
                tx.send(&ControlMessage::Ping { seq: 1, sent_us: 0 })
                    .await?;
                Ok::<_, super::TransportError>(peer)
            };
            let (server, peer) = tokio::try_join!(host.accept_session(), dial)?;
            let mut sender = server.video_sender();
            let header = VideoFrameHeader {
                seq: 0,
                timestamp_us: 0,
                width: 1920,
                height: 1080,
                pixel_format: PixelFormat::Nv12,
                codec: CodecKind::H264,
                is_keyframe: true,
                payload_len: 0,
            };
            let mut rx = peer.video_receiver();
            let mut stalled = Vec::new();
            for _ in 0..15 {
                let mut stream = server.conn.open_uni().await?;
                stream.write_all(&[0]).await?;
                stalled.push(stream);
            }
            sender.send_frame(&header, &[7; 32]).await?;
            let frame = tokio::time::timeout(Duration::from_secs(1), rx.recv())
                .await?
                .unwrap();
            assert_eq!(frame.payload, vec![7; 32]);
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        Ok(())
    }

    #[tokio::test]
    async fn stalled_stream_receives_reset_code() -> anyhow::Result<()> {
        let cfg = TransportConfig {
            relay: RelaySelection::Disabled,
            max_inflight_video_streams: 1,
            video_frame_timeout: Duration::from_millis(500),
        };
        let host = TransportEndpoint::bind(cfg.clone()).await?;
        let client = TransportEndpoint::bind(cfg).await?;
        let ticket = host.create_ticket([2; 16]);
        tokio::time::timeout(Duration::from_secs(10), async {
            let dial = async {
                let mut peer = client.connect_ticket(&ticket).await?;
                let (mut tx, _rx) = peer.take_control().expect("control");
                tx.send(&ControlMessage::Ping { seq: 1, sent_us: 0 })
                    .await?;
                Ok::<_, super::TransportError>(peer)
            };
            let (server, peer) = tokio::try_join!(host.accept_session(), dial)?;
            let mut sender = server.video_sender();
            let header = VideoFrameHeader {
                seq: 0,
                timestamp_us: 0,
                width: 1920,
                height: 1080,
                pixel_format: PixelFormat::Nv12,
                codec: CodecKind::H264,
                is_keyframe: true,
                payload_len: 0,
            };
            // Withhold flow-control credit by leaving the stream unread.
            sender
                .send_frame(&header, &vec![0; neardesk_protocol::MAX_VIDEO_FRAME_BYTES])
                .await?;
            let mut stream = peer.conn.accept_uni().await?;
            // A delta frame cannot displace the only IDR. A stuck IDR
            // must still be reset at the deadline.
            let delta = VideoFrameHeader {
                seq: 1,
                is_keyframe: false,
                ..header
            };
            sender.send_frame(&delta, &[0; 32]).await?;
            assert_eq!(sender.stats().frames_dropped_stale, 1);
            assert!(
                tokio::time::timeout(Duration::from_millis(30), stream.received_reset())
                    .await
                    .is_err()
            );
            let code = stream.received_reset().await?;
            assert_eq!(
                code,
                Some(iroh::endpoint::VarInt::from_u32(
                    super::RESET_CODE_STALE_FRAME
                ))
            );
            sender.flush().await;
            assert_eq!(sender.stats().frames_dropped_stale, 2);
            Ok::<(), anyhow::Error>(())
        })
        .await??;
        host.close().await;
        client.close().await;
        Ok(())
    }
}

#[cfg(test)]
#[tokio::test]
async fn late_external_address_updates_live_ticket() -> anyhow::Result<()> {
    let ep = TransportEndpoint::bind(TransportConfig {
        relay: RelaySelection::Disabled,
        ..Default::default()
    })
    .await?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let token = [42; 16];
    let future = ep.watch_routes(token, |ticket, ready| {
        assert!(
            !ready && ticket.session_token == token && ticket.endpoint_id == ep.endpoint_id_bytes()
        );
        let _ = tx.send(ticket);
    });
    let exercise = async {
        let late = "203.0.113.12:49130".parse().unwrap();
        let first = rx.recv().await.unwrap();
        assert!(!first.direct_addrs.contains(&late));
        ep.endpoint.add_external_addr(late).await;
        while !rx.recv().await.unwrap().direct_addrs.contains(&late) {}
        assert!(ep.endpoint.remove_external_addr(&late).await);
        while rx.recv().await.unwrap().direct_addrs.contains(&late) {}
    };
    tokio::select! {
        _=future=>panic!("unexpected watcher shutdown"),
        result=tokio::time::timeout(Duration::from_secs(8),exercise)=>result?,
    }
    ep.close().await;
    Ok(())
}
