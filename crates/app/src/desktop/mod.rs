mod home;
mod pages;
mod viewer;
mod widgets;
use self::widgets::*;
use super::{
    Desktop, Mode,
    history::{Action, History, Job},
    session::{ConnectionState as Status, SessionTelemetry},
};
use eframe::egui::*;
use std::time::{Duration, Instant};

#[derive(Default, PartialEq, Clone, Copy)]
enum Page {
    #[default]
    Home,
    History,
    Settings,
}
#[derive(Clone, Copy, PartialEq, Default)]
enum PanelKind {
    #[default]
    Closed,
    Diagnostics,
    Displays,
    Quality,
}
impl PanelKind {
    fn toggle(&mut self, panel: Self) {
        *self = if *self == panel { Self::Closed } else { panel };
    }
}

pub struct State {
    page: Page,
    dark: bool,
    advanced: bool,
    pub(super) quality: crate::session::Quality,
    hide_cursor: bool,
    cas: bool,
    host: bool,
    recorded: bool,
    pub clipboard: bool,
    system_clipboard: Option<arboard::Clipboard>,
    history: History,
    job: Option<Job>,
    hostname: String,
    reveal: bool,
    copied: Option<Instant>,
    message: Option<(&'static str, Instant)>,
    panel: PanelKind,
}
impl Default for State {
    fn default() -> Self {
        let hostname = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .ok()
            .or_else(|| {
                std::process::Command::new("hostname")
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            })
            .unwrap_or_else(|| "本机".into());
        Self {
            page: Page::Home,
            dark: false,
            advanced: false,
            quality: Default::default(),
            hide_cursor: true,
            cas: true,
            host: false,
            recorded: false,
            clipboard: true,
            system_clipboard: None,
            history: Default::default(),
            job: None,
            hostname,
            reveal: false,
            copied: None,
            message: None,
            panel: PanelKind::Closed,
        }
    }
}
impl State {
    pub fn begin(&mut self, mode: Mode) {
        self.host = mode == Mode::Host;
        self.recorded = false;
        self.reveal = false;
        self.copied = None;
        self.message = None;
        self.panel = PanelKind::Closed;
    }
    pub(super) fn notify(&mut self, text: &'static str) {
        self.message = Some((text, Instant::now()))
    }
    fn theme(&mut self, ui: &Ui) {
        self.dark = !self.dark;
        ui.ctx()
            .set_theme(if self.dark { Theme::Dark } else { Theme::Light })
    }
    fn sidebar(&mut self, ui: &mut Ui, p: &Palette) {
        let h = ui.max_rect().height();
        fill(ui, rect(ui, 191., 0., 1., h), 0., p.line);
        label(
            ui,
            19.,
            24.,
            concat!("v", env!("CARGO_PKG_VERSION")),
            12.,
            p.sub,
        );
        if tool(
            ui,
            rect(ui, 144., 9., 30., 30.),
            "切换浅色 / 深色",
            Icon::Moon,
            p.sub,
        ) {
            self.theme(ui)
        }
        let center = rect(ui, 64., 49., 64., 64.).center();
        ui.painter().circle_filled(center, 32., BLUE);
        icon(ui, Icon::Screen, center, 33., WHITE);
        let mut name = self.hostname.clone();
        while ui
            .painter()
            .layout_no_wrap(name.clone(), FontId::proportional(16.), p.text)
            .size()
            .x
            > 142.
        {
            name.pop();
        }
        if name != self.hostname {
            name.push('…')
        }
        centered(ui, rect(ui, 0., 122., 192., 26.), &name, 16., p.text);
        pill(
            ui,
            rect(ui, 17., 157., 52., 23.),
            "自用版",
            if self.dark {
                p.accent
            } else {
                Color32::from_rgb(8, 145, 178)
            },
            Color32::from_rgba_unmultiplied(6, 182, 212, 25),
        );
        pill(
            ui,
            rect(ui, 75., 157., 100., 23.),
            "端到端加密",
            p.ok,
            GREEN.gamma_multiply(0.1),
        );
        for (i, (page, text, symbol)) in [
            (Page::Home, "远程控制", Icon::Screen),
            (Page::History, "最近连接", Icon::Clock),
            (Page::Settings, "高级设置", Icon::Gear),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(ui, 14., 216. + i as f32 * 52., 164., 44.);
            let a = hit(ui, r, text);
            let selected = self.page == page;
            if selected || a.hovered() {
                fill(ui, r, 10., if selected { p.tint } else { p.bg })
            }
            let color = if selected { p.accent } else { p.text };
            icon(ui, symbol, r.left_center() + vec2(22., 0.), 20., color);
            label(ui, 57., 238. + i as f32 * 52., text, 15., color);
            if a.clicked() {
                self.page = page
            }
        }
        icon(
            ui,
            Icon::Brand,
            rect(ui, 28., h - 55., 28., 28.).center(),
            28.,
            BLUE,
        );
        title(ui, 65., h - 41., "NearDesk", 20., p.accent);
    }
}

impl eframe::App for Desktop {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let p = Palette::new(self.ui.dark);
        let t = self.frame_snapshot(ui.ctx());
        let connected = t.state == Status::Connected;
        if t.pending.is_some() {
            self.ui.reveal = false;
        }
        if self.refreshing && t.ticket.is_some() {
            self.refreshing = false;
            self.ui.notify("已刷新连接码，旧连接码已失效");
        }
        self.handle_end(ui.ctx(), &t);
        if connected && !self.ui.host {
            if !self.ui.recorded {
                self.ui.recorded = true;
                if self.ui.history.remember(&self.opts.ticket).is_err() {
                    self.ui.notify("最近连接保存失败")
                } else if self.ui.history.entries.first().is_some_and(|e| e.saved) {
                    self.history_action(0, Action::Store, ui.ctx());
                }
            }
            self.viewer(ui, frame, &t, &p);
        } else {
            Panel::left("navigation")
                .exact_size(192.)
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::NONE.fill(p.side))
                .show(ui, |ui| self.ui.sidebar(ui, &p));
            CentralPanel::no_frame()
                .frame(Frame::NONE.fill(p.bg).inner_margin(28))
                .show(ui, |ui| {
                    let mut body = ui.max_rect();
                    if connected {
                        self.host_bar(ui, &t, &p);
                        body.min.y += 48.;
                    }
                    let ui = &mut ui.new_child(UiBuilder::new().max_rect(body));
                    match self.ui.page {
                        Page::Home => self.home(ui, &t, &p),
                        Page::Settings => {
                            ScrollArea::vertical().show(ui, |ui| {
                                ui.set_min_height(if self.ui.advanced { 538. } else { 460. });
                                self.settings(ui, &p);
                            });
                        }
                        Page::History => self.history(ui, &p),
                    }
                });
            if let Some((id, node)) = &t.pending
                && let Some(active) = &self.session
                && consent(ui.ctx(), &p, active, &t, *id, node)
            {
                self.refresh_code(ui);
            }
            if !self.ui.host && self.session.is_some() {
                Modal::new("connecting".into())
                    .frame(Frame::NONE.fill(p.bg).inner_margin(24).corner_radius(16.))
                    .show(ui.ctx(), |ui| {
                        ui.set_min_size(vec2(340., 194.));
                        icon(
                            ui,
                            Icon::Shield,
                            rect(ui, 0., 0., 30., 30.).center(),
                            27.,
                            p.accent,
                        );
                        let waiting = !t.local_id.is_empty();
                        title(
                            ui,
                            42.,
                            15.,
                            if waiting {
                                "等待对方确认"
                            } else {
                                "正在建立连接"
                            },
                            20.,
                            p.text,
                        );
                        label(ui, 0., 55., "请让对方核对本机节点指纹后再授权", 14., p.sub);
                        fill(ui, rect(ui, 0., 76., 340., 44.), 9., p.tint);
                        mono(
                            ui,
                            16.,
                            98.,
                            if waiting { &t.local_id } else { "…" },
                            20.,
                            p.accent,
                        );
                        let cancel = rect(ui, 0., 152., 340., 42.);
                        let a = hit(ui, cancel, "cancel");
                        if a.hovered() {
                            fill(ui, cancel, 9., p.card)
                        }
                        outline(ui, cancel, 9., p.edge);
                        centered(ui, cancel, "取消连接", 15., p.text);
                        if a.clicked() {
                            self.stop(ui.ctx())
                        }
                    });
            }
            self.notice(ui);
        }
    }
}
impl Desktop {
    fn frame_snapshot(&mut self, ctx: &Context) -> SessionTelemetry {
        // A vault completion can start a session. An earlier Idle snapshot
        // would immediately tear down the just-started dial in handle_end.
        self.poll_job(ctx);
        self.session
            .as_ref()
            .map(|a| a.snapshot())
            .unwrap_or_default()
    }
    fn notice(&mut self, ui: &Ui) -> Option<Rect> {
        if let Some((text, start)) = self.ui.message {
            if start.elapsed() < Duration::from_secs(3) {
                let notice = Area::new("notice".into())
                    .order(Order::Tooltip)
                    .anchor(Align2::CENTER_BOTTOM, [0., -12.])
                    .show(ui.ctx(), |ui| {
                        Frame::NONE
                            .fill(Color32::from_rgb(40, 51, 70))
                            .corner_radius(9.)
                            .inner_margin(10)
                            .show(ui, |ui| {
                                ui.add(Label::new(RichText::new(text).color(WHITE)).extend())
                            });
                    });
                ui.ctx().request_repaint_after(Duration::from_millis(150));
                return Some(notice.response.rect);
            } else {
                self.ui.message = None
            }
        }
        None
    }

    fn refresh_code(&mut self, ui: &Ui) {
        let listening = self.ui.host && self.session.is_some();
        if listening {
            self.stop(ui.ctx());
        }
        self.ui.copied = None;
        if self.identity.is_none() {
            self.identity = crate::identity::Identity::desktop().ok();
        }
        if self
            .identity
            .as_ref()
            .is_none_or(|id| id.refresh().is_err())
        {
            self.ui
                .notify("刷新失败，旧码未撤销，请检查配置权限或其他实例");
        } else if listening {
            self.refreshing = true;
            self.start(Mode::Host, ui.ctx());
        } else {
            self.ui.notify("已刷新连接码，旧连接码已失效");
        }
    }
    fn handle_end(&mut self, ctx: &Context, t: &SessionTelemetry) {
        if let Status::Error(e) = &t.state {
            let message = if self.refreshing {
                "旧码已撤销，新监听启动失败，请重新开启共享"
            } else if e.starts_with("identity") {
                "无法保存本机身份，已停止共享"
            } else if e == "expired ticket" {
                self.opts.ticket.clear();
                "连接码已失效，请在最近连接中粘贴新码更新"
            } else if e == "access denied" {
                "对方已拒绝请求或确认超时"
            } else if e == "missing relay" {
                "连接码缺少中继，请等对方中继就绪后重新复制，或配置自定义中继"
            } else if e.starts_with("invalid ticket") {
                "连接码无效，请重新粘贴"
            } else if e.starts_with("bind") {
                "网络初始化失败，请检查中继地址和网络"
            } else if self.ui.host {
                "无法共享，请检查屏幕录制及输入权限"
            } else {
                "连接失败、请求被拒绝或超时，请核对连接码和网络"
            };
            self.stop(ctx);
            self.ui.notify(message);
        } else if self.session.is_some() && t.state == Status::Idle {
            self.stop(ctx);
            self.ui.notify("连接已结束")
        }
    }
    fn stop(&mut self, ctx: &Context) {
        self.refreshing = false;
        self.session = None;
        self.video = None;
        self.input = Default::default();
        self.ui.reveal = false;
        if std::mem::take(&mut self.resume_host_after_client) {
            self.start(Mode::Host, ctx);
        }
        if ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false))
        }
        ctx.request_repaint();
    }
    fn toggle_clipboard(&mut self) {
        self.ui.clipboard = !self.ui.clipboard;
        if let Some(active) = &self.session {
            active.set_clipboard(self.ui.clipboard)
        }
    }
    fn host_bar(&mut self, ui: &Ui, t: &SessionTelemetry, p: &Palette) {
        let w = ui.max_rect().width();
        fill(ui, rect(ui, 0., 0., w, 40.), 9., RED.gamma_multiply(0.09));
        icon(
            ui,
            Icon::Shield,
            rect(ui, 10., 10., 20., 20.).center(),
            19.,
            RED,
        );
        label(
            ui,
            38.,
            20.,
            if t.control {
                "正在被远程控制"
            } else {
                "仅查看共享中"
            },
            15.,
            p.text,
        );
        if button(
            ui,
            rect(ui, w - 224., 4., 126., 32.),
            if t.control {
                "切换为仅查看"
            } else {
                "允许控制"
            },
            BLUE,
        ) && let Some(a) = &self.session
        {
            a.set_control(!t.control)
        }
        if button(ui, rect(ui, w - 90., 4., 86., 32.), "断开", RED) {
            self.stop(ui.ctx())
        }
    }
}

fn mask(ticket: &str) -> String {
    if ticket.len() < 20 || !ticket.is_ascii() {
        return "ra3:…".into();
    }
    // The suffix of a real ticket contains the token. Show a short digest
    // instead, so rotation is visible without revealing token bytes.
    let tag = blake3::hash(ticket.as_bytes()).to_hex();
    format!("ra3:•••••• · {}", &tag[..6])
}
fn mono(ui: &Ui, x: f32, y: f32, text: &str, size: f32, c: Color32) {
    ui.painter().text(
        ui.max_rect().min + vec2(x, y),
        Align2::LEFT_CENTER,
        text,
        FontId::monospace(size),
        c,
    );
}
fn consent(
    ctx: &Context,
    p: &Palette,
    active: &super::session::ActiveSession,
    t: &SessionTelemetry,
    id: u64,
    node: &str,
) -> bool {
    let mut refresh = false;
    let left = t.deadline.map_or(0., |d| {
        d.saturating_duration_since(Instant::now()).as_secs_f32()
    });
    ctx.request_repaint_after(Duration::from_millis(100));
    Modal::new(Id::new(("consent", id)))
        .backdrop_color(Color32::from_black_alpha(105))
        .frame(
            Frame::NONE
                .fill(p.bg)
                .corner_radius(18.)
                .inner_margin(26)
                .shadow(ctx.global_style().visuals.window_shadow),
        )
        .show(ctx, |ui| {
            ui.set_min_size(vec2(408., 252.));
            icon(
                ui,
                Icon::Shield,
                rect(ui, 0., 1., 28., 28.).center(),
                28.,
                p.accent,
            );
            refresh = tool(
                ui,
                rect(ui, 376., 0., 32., 32.),
                "拒绝并刷新连接码",
                Icon::Refresh,
                p.accent,
            );
            title(ui, 39., 15., "收到远程协助请求", 20., p.text);
            label(ui, 0., 57., "请向对方核对已认证的节点指纹", 14., p.sub);
            fill(ui, rect(ui, 0., 77., 408., 46.), 9., p.tint);
            mono(ui, 16., 100., node, 21., p.accent);
            label(
                ui,
                0.,
                143.,
                if t.clipboard {
                    "允许控制后可双向同步新剪贴板文本 (1 MiB)"
                } else {
                    "剪贴板同步已关闭"
                },
                14.,
                p.text,
            );
            label(
                ui,
                0.,
                177.,
                format!("{} 秒后自动拒绝", left.ceil() as u32),
                13.,
                p.sub,
            );
            fill(ui, rect(ui, 119., 175., 289., 5.), 3., p.line);
            fill(ui, rect(ui, 119., 175., 289. * left / 30., 5.), 3., BLUE);
            let view = rect(ui, 146., 210., 138., 42.);
            let a = hit(ui, view, "view");
            if a.hovered() {
                fill(ui, view, 9., p.tint)
            }
            outline(ui, view, 9., p.edge);
            centered(ui, view, "仅允许查看", 15., p.text);
            if button(ui, rect(ui, 0., 210., 134., 42.), "允许控制", BLUE) {
                active.answer(id, Some(true))
            }
            if a.clicked() {
                active.answer(id, Some(false))
            }
            if button(ui, rect(ui, 296., 210., 112., 42.), "拒绝", RED) {
                active.answer(id, None)
            }
        });
    refresh
}

#[test]
fn session_ui_resets_secrets_and_diagnostics() {
    let mut state = State {
        reveal: true,
        panel: PanelKind::Diagnostics,
        copied: Some(Instant::now()),
        ..Default::default()
    };
    state.begin(Mode::Client);
    assert!(!state.reveal && state.panel == PanelKind::Closed && state.copied.is_none());
    let preview = mask("ra3:012345secretabcdef");
    assert!(!preview.contains("abcdef"));
    assert_ne!(preview, mask("ra3:012345secretghijkl"));
    assert!(!mask("短码").contains('短'));
}

#[cfg(test)]
mod standby_tests {
    use super::*;
    use clap::Parser;

    fn desktop() -> Desktop {
        Desktop::new(
            tokio::runtime::Handle::current(),
            crate::Options::parse_from([
                "test",
                "--no-relay",
                "--synthetic",
                "--width",
                "320",
                "--height",
                "180",
            ]),
        )
    }
    fn snapshot(app: &Desktop) -> SessionTelemetry {
        app.session.as_ref().unwrap().snapshot()
    }
    async fn wait(app: &Desktop, ready: impl Fn(&SessionTelemetry) -> bool) -> SessionTelemetry {
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                let t = snapshot(app);
                if ready(&t) {
                    return t;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("desktop transition timed out")
    }
    async fn waiting(app: &Desktop) -> String {
        wait(app, |t| t.state == Status::HostingWaiting)
            .await
            .ticket
            .unwrap()
    }
    #[tokio::test]
    async fn completed_vault_read_dials_before_sampling_state() {
        let ctx = Context::default();
        let mut app = desktop();
        let mut peer = desktop();
        peer.start(Mode::Host, &ctx);
        let raw = waiting(&peer).await;
        let _ = app.ui.history.remember(&raw);
        app.ui.page = Page::History;
        let e = &mut app.ui.history.entries[0];
        e.ticket = None;
        e.saved = true;
        let (tx, result) = std::sync::mpsc::channel();
        assert!(tx.send(Ok(Some(raw))).is_ok());
        app.ui.job = Some(Job {
            id: e.device.clone().unwrap(),
            action: Action::Connect,
            result,
        });
        let snapshot = app.frame_snapshot(&ctx);
        app.handle_end(&ctx, &snapshot);
        assert!(app.session.is_some());
        wait(&peer, |t| t.pending.is_some()).await;
        assert_ne!(app.frame_snapshot(&ctx).state, Status::Connected);
        app.stop(&ctx);
    }

    #[tokio::test]
    async fn precise_connection_errors() {
        let mut app = desktop();
        let ctx = Context::default();
        for (error, hint) in [
            ("missing relay", "缺少中继"),
            ("expired ticket", "失效"),
            ("access denied", "拒绝"),
        ] {
            let mut t = SessionTelemetry::default();
            t.state = Status::Error(error.into());
            app.handle_end(&ctx, &t);
            assert!(app.ui.message.unwrap().0.contains(hint));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn standby_dial_and_restore() {
        let ctx = Context::default();
        let mut app = desktop();
        app.opts.ticket = "invalid".into();
        app.start(Mode::Client, &ctx);
        assert!(!app.can_dial());
        let failure = wait(&app, |t| matches!(t.state, Status::Error(_))).await;
        app.handle_end(&ctx, &failure);
        assert!(app.session.is_none());
        app.start(Mode::Host, &ctx);
        assert!(app.can_dial());
        let code = waiting(&app).await;
        let port = app.identity.as_ref().unwrap().credentials().1.unwrap();
        app.opts.ticket = "  ".into();
        assert!(!app.can_dial());
        app.opts.ticket = "invalid".into();
        assert!(app.can_dial());
        app.start(Mode::Client, &ctx);
        let failure = wait(&app, |t| matches!(t.state, Status::Error(_))).await;
        assert!(std::net::UdpSocket::bind(("0.0.0.0", port)).is_ok());
        app.handle_end(&ctx, &failure);
        assert!(app.ui.message.is_some());
        assert!(waiting(&app).await == code);
        for action in ["cancel", "reject", "disconnect", "remote"] {
            let mut peer = desktop();
            peer.start(Mode::Host, &ctx);
            let ticket = waiting(&peer).await;
            let _ = app.ui.history.remember(&ticket);
            app.history_action(0, Action::Connect, &ctx);
            assert!(!app.can_dial() && app.resume_host_after_client);
            let id = wait(&peer, |t| t.pending.is_some())
                .await
                .pending
                .unwrap()
                .0;
            peer.opts.ticket = code.clone();
            peer.start(Mode::Client, &ctx);
            assert!(!peer.can_dial() && peer.ui.host && snapshot(&peer).pending.is_some());
            match action {
                "cancel" => app.stop(&ctx),
                "reject" => {
                    peer.session.as_ref().unwrap().answer(id, None);
                    let error = wait(&app, |t| matches!(t.state, Status::Error(_))).await;
                    app.handle_end(&ctx, &error);
                }
                _ => {
                    peer.session
                        .as_ref()
                        .unwrap()
                        .answer(id, Some(action == "remote"));
                    assert!(!peer.can_dial());
                    wait(&app, |t| t.state == Status::Connected).await;
                    peer.start(Mode::Client, &ctx);
                    assert!(peer.ui.host && !peer.can_dial());
                    if action == "disconnect" {
                        app.stop(&ctx);
                    } else {
                        peer.stop(&ctx);
                        let idle = wait(&app, |t| t.state == Status::Idle).await;
                        app.handle_end(&ctx, &idle);
                    }
                }
            }
            assert!(!app.resume_host_after_client && app.ui.host);
            assert!(waiting(&app).await == code);
        }
    }
}
