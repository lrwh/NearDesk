#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod access_password;
mod bench;
mod clipboard;
mod desktop;
mod flow;
mod fonts;
mod history;
mod identity;
mod input_map;
mod language;
mod latest_frame;
mod permissions;
mod render;
mod session;
mod update;
mod view;

use clap::{Parser, ValueEnum};
use eframe::egui;
use latest_frame::LatestFrameSlot;
use neardesk_protocol::KeyframeReason;
use neardesk_transport::RelaySelection;
use session::{ActiveSession, ClientOptions, HostOptions};
use std::sync::Arc;

#[derive(Clone, Copy, ValueEnum, PartialEq)]
enum Mode {
    Host,
    Client,
}

#[derive(Parser)]
#[command(
    name = "neardesk",
    about = "Share your desktop or connect using a private ticket"
)]
struct Options {
    #[arg(long)]
    mode: Option<Mode>,
    /// Read a private ticket from a pipe, never from command arguments.
    #[arg(long)]
    ticket_stdin: bool,
    #[arg(skip)]
    ticket: String,
    #[arg(skip)]
    password: String,
    /// Custom relay, e.g. http://127.0.0.1:3340. Otherwise use public relays.
    #[arg(long, conflicts_with = "no_relay")]
    relay_url: Option<String>,
    #[arg(long)]
    no_relay: bool,
    /// Use a test pattern and mock input on the host
    #[arg(long)]
    synthetic: bool,
    /// Freeze the synthetic desktop after frame zero for VFR measurements.
    #[arg(long, requires = "synthetic")]
    static_pattern: bool,
    #[arg(long)]
    headless_loopback_bench: bool,
    /// Only valid for the in-process loopback benchmark. Never authorizes a desktop.
    #[arg(long, requires = "headless_loopback_bench")]
    auto_accept: bool,
    /// Override automatic macOS / non-macOS modifier translation.
    #[arg(long,action=clap::ArgAction::Set)]
    swap_cmd_ctrl: Option<bool>,
    #[arg(long,default_value_t=60,value_parser=clap::value_parser!(u32).range(5..=100000))]
    frames: u32,
    #[arg(long,default_value_t=1280,value_parser=clap::value_parser!(u32).range(64..=3840))]
    width: u32,
    #[arg(long,default_value_t=720,value_parser=clap::value_parser!(u32).range(64..=2160))]
    height: u32,
    #[arg(long,default_value_t=60,value_parser=clap::value_parser!(u16).range(1..=60))]
    fps: u16,
    #[arg(long,value_parser=clap::value_parser!(u32).range(250..=50000))]
    bitrate_kbps: Option<u32>,
}

fn main() -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // SAFETY: the documented sentinel needs no handles. A desktop launch
        // has no parent console, and debug builds may already have one.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    if std::env::args_os().any(|a| a.to_string_lossy().contains("ra3:")) {
        anyhow::bail!("请在窗口中粘贴连接码或使用 --ticket-stdin");
    }
    let mut opts = Options::parse();
    if opts.ticket_stdin {
        use std::io::{IsTerminal, Read};
        let stdin = std::io::stdin();
        anyhow::ensure!(!stdin.is_terminal(), "请通过管道输入连接码");
        stdin.take(16387).read_to_string(&mut opts.ticket)?;
        anyhow::ensure!(
            neardesk_protocol::ConnectionTicket::decode_string(opts.ticket.trim()).is_ok(),
            "连接码无效"
        );
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            std::env::var("RUST_LOG")
                .ok()
                // Preserve existing crate-target filters after the rename.
                .and_then(|filter| {
                    tracing_subscriber::EnvFilter::try_new(
                        filter.replace("remote_assist", "neardesk"),
                    )
                    .ok()
                })
                .unwrap_or_else(|| "warn".into()),
        )
        .init();
    let runtime = tokio::runtime::Runtime::new()?;
    if opts.headless_loopback_bench {
        let b = runtime.block_on(bench::run_headless_loopback_bench(bench::BenchOptions {
            width: opts.width,
            height: opts.height,
            frames: opts.frames,
            bitrate_kbps: opts
                .bitrate_kbps
                .unwrap_or(session::Quality::default().limits().2),
            relay_url: opts.relay_url,
        }))?;
        println!(
            "pure encode p50/p95 {:.2}/{:.2} ms\n{} RTT {} ms | decoded {}/{} | {} bytes | stale {} | {:.2} FPS\ncapture+encode p50/p95 {:.2}/{:.2} ms | decode p50 {:.2} ms | E2E p50/p95/max {:.2}/{:.2}/{:.2} ms",
            b.pure_encode_p50_ms,
            b.pure_encode_p95_ms,
            b.path_label,
            b.quic_rtt_ms
                .map_or_else(|| "n/a".to_string(), |v| format!("{v:.2}")),
            b.frames_decoded,
            b.frames_sent,
            b.total_bytes,
            b.transport_dropped_stale,
            b.avg_fps,
            b.encode_p50_ms,
            b.encode_p95_ms,
            b.decode_p50_ms,
            b.e2e_p50_ms,
            b.e2e_p95_ms,
            b.e2e_max_ms
        );
        anyhow::ensure!(b.frames_decoded > 0, "no decoded frames");
        return Ok(());
    }
    let mut native = eframe::NativeOptions {
        centered: true,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([840., 560.])
            .with_min_inner_size([760., 520.])
            .with_app_id("neardesk")
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!(
                "../../../packaging/icon.png"
            ))?),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    native.wgpu_options.surface = eframe::SurfaceConfig {
        present_mode: eframe::wgpu::PresentMode::AutoNoVsync,
        ..eframe::SurfaceConfig::LOW_LATENCY
    };
    let handle = runtime.handle().clone();
    eframe::run_native(
        "NearDesk",
        native,
        Box::new(move |cc| {
            fonts::install(&cc.egui_ctx);
            cc.egui_ctx.set_theme(egui::Theme::Light);
            let mut app = Desktop::new(handle, opts, true);
            if let Some(mode) = app.opts.mode
                && (mode == Mode::Host || !app.opts.ticket.is_empty())
            {
                app.start(mode, &cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

struct Desktop {
    permissions: Option<permissions::Permissions>,
    identity: Option<Arc<identity::Identity>>,
    password_device: Option<String>,
    require_ui_redaction: bool,
    refreshing: bool,
    resume_host_after_client: bool,
    ui: desktop::State,
    handle: tokio::runtime::Handle,
    opts: Options,
    session: Option<ActiveSession>,
    latest: LatestFrameSlot,
    video: Option<render::Video>,
    render: RenderStats,
    view: view::View,
    input: input_map::RemoteInput,
    input_epoch: u64,
}

#[derive(Default)]
struct RenderStats {
    start: Option<std::time::Instant>,
    count: u32,
    fps: f32,
    ms: f32,
}
impl RenderStats {
    fn tick(&mut self) {
        let start = self.start.get_or_insert_with(std::time::Instant::now);
        if start.elapsed().as_millis() >= 500 {
            self.fps = self.count as f32 / start.elapsed().as_secs_f32();
            *self.start.as_mut().unwrap() = std::time::Instant::now();
            self.count = 0;
        }
    }
}

impl Desktop {
    fn new(handle: tokio::runtime::Handle, opts: Options, require_ui_redaction: bool) -> Self {
        Self {
            permissions: permissions::Permissions::detect(),
            resume_host_after_client: false,
            identity: identity::Identity::desktop().ok(),
            password_device: None,
            require_ui_redaction,
            refreshing: false,
            ui: Default::default(),
            handle,
            opts,
            session: None,
            latest: Default::default(),
            video: None,
            render: Default::default(),
            view: Default::default(),
            input: Default::default(),
            input_epoch: 0,
        }
    }
    fn clear_client_password(&mut self, ctx: Option<&egui::Context>) {
        self.opts.password.clear();
        self.password_device = None;
        self.ui.reset_client_password_editor(ctx);
    }
    fn bind_client_password(
        &mut self,
        ticket: &str,
        password: Option<String>,
        ctx: Option<&egui::Context>,
    ) {
        self.ui.reset_client_password_editor(ctx);
        if let Some(pwd) = password.filter(|p| !p.is_empty())
            && let Some(dev) = history::device(ticket.trim())
        {
            self.opts.password = pwd;
            self.password_device = Some(dev);
        } else {
            self.opts.password.clear();
            self.password_device = None;
        }
    }
    fn bound_client_password(&mut self, ctx: Option<&egui::Context>) -> Option<String> {
        if self.opts.password.is_empty() {
            self.password_device = None;
            return None;
        }
        let target = history::device(self.opts.ticket.trim());
        if target.is_some() && target == self.password_device {
            Some(self.opts.password.clone())
        } else {
            self.clear_client_password(ctx);
            None
        }
    }
    fn try_acquire_identity(&mut self) -> Option<Arc<identity::Identity>> {
        if self.identity.is_none() {
            self.identity = identity::Identity::desktop().ok();
        }
        self.identity.clone()
    }
    fn can_dial(&self) -> bool {
        !self.opts.ticket.trim().is_empty()
            && self.session.as_ref().is_none_or(ActiveSession::can_suspend)
    }
    fn start(&mut self, mode: Mode, ctx: &egui::Context) {
        let mut client_password = None;
        if mode == Mode::Client {
            if self.opts.ticket.trim().is_empty() {
                return;
            }
            if let Some(active) = &self.session {
                if !active.suspend() {
                    return;
                }
                self.resume_host_after_client = true;
                self.refreshing = false;
            }
            self.opts.ticket = self.opts.ticket.trim().to_owned();
            client_password = self.bound_client_password(Some(ctx));
        } else if self.session.is_some() {
            return;
        }
        let mut password_reload_failed = false;
        let host_identity = if mode == Mode::Host {
            let Some(identity) = self.try_acquire_identity() else {
                self.ui.notify(language::Msg::LoadFailed);
                return;
            };
            password_reload_failed = identity.access_password.reload().is_err();
            Some(identity)
        } else {
            None
        };
        self.ui.begin(mode, Some(ctx));
        if password_reload_failed {
            self.ui.notify(language::Msg::PasswordStorageError);
        }
        let ctx = ctx.clone();
        let repaint = Arc::new(move || ctx.request_repaint());
        let o = &self.opts;
        let relay = if o.no_relay {
            RelaySelection::Disabled
        } else if let Some(url) = o
            .relay_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            RelaySelection::Custom(vec![url.into()])
        } else {
            RelaySelection::DefaultPublic
        };
        self.render = Default::default();
        self.view = Default::default();
        self.latest = LatestFrameSlot::new();
        self.session = Some(match mode {
            Mode::Host => {
                let identity = host_identity.expect("checked");
                let access_password = identity.access_password.clone();
                session::start_host_session(
                    &self.handle,
                    HostOptions {
                        identity,
                        access_password,
                        require_ui_redaction: self.require_ui_redaction,
                        clipboard: self.ui.clipboard,
                        relay,
                        force_synthetic: o.synthetic,
                        static_pattern: o.static_pattern,
                        synthetic_width: o.width,
                        synthetic_height: o.height,
                        target_fps: o.fps,
                        bitrate_kbps: o.bitrate_kbps,
                    },
                    repaint,
                )
            }
            Mode::Client => session::start_client_session(
                &self.handle,
                ClientOptions {
                    quality: self.ui.quality,
                    lifecycle: self
                        .identity
                        .as_ref()
                        .map(|id| id.listener.clone())
                        .unwrap_or_default(),
                    clipboard: self.ui.clipboard,
                    mapping: o.swap_cmd_ctrl,
                    relay,
                    ticket: o.ticket.clone(),
                    password: client_password,
                },
                self.latest.clone(),
                repaint,
            ),
        });
    }
}

#[test]
fn automation_never_authorizes_remote_host() {
    assert!(Options::try_parse_from(["app", "--mode", "host", "--auto-accept"]).is_err());
    assert!(Options::try_parse_from(["app", "--headless-loopback-bench", "--auto-accept"]).is_ok());
    assert_eq!(
        Options::try_parse_from(["app", "--swap-cmd-ctrl", "false"])
            .unwrap()
            .swap_cmd_ctrl,
        Some(false)
    );
}

#[test]
fn cli_bitrate_is_an_explicit_override() {
    assert_eq!(Options::try_parse_from(["app"]).unwrap().bitrate_kbps, None);
    assert_eq!(
        Options::try_parse_from(["app", "--bitrate-kbps", "300"])
            .unwrap()
            .bitrate_kbps,
        Some(300)
    );
}
