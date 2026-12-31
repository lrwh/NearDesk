use crate::language::{Language, Msg};
mod connection;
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
    scroll_to_updates: bool,
    pub(super) quality: crate::session::Quality,
    hide_cursor: bool,
    cas: bool,
    host: bool,
    recorded: bool,
    connection: connection::Screen,
    pub clipboard: bool,
    system_clipboard: Option<arboard::Clipboard>,
    history: History,
    updates: crate::update::Updates,
    job: Option<Job>,
    hostname: String,
    reveal: bool,
    copied: Option<Instant>,
    language: Language,
    message: Option<(Msg, Instant)>,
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
            .unwrap_or_default();
        Self {
            page: Page::Home,
            dark: false,
            advanced: false,
            scroll_to_updates: false,
            quality: Default::default(),
            hide_cursor: true,
            cas: true,
            host: false,
            recorded: false,
            connection: Default::default(),
            clipboard: true,
            system_clipboard: None,
            history: Default::default(),
            updates: Default::default(),
            job: None,
            hostname,
            reveal: false,
            copied: None,
            language: Language::load(),
            message: None,
            panel: PanelKind::Closed,
        }
    }
}
impl State {
    pub fn begin(&mut self, mode: Mode) {
        self.host = mode == Mode::Host;
        self.recorded = false;
        self.connection = Default::default();
        self.reveal = false;
        self.copied = None;
        self.message = None;
        self.panel = PanelKind::Closed;
    }
    pub(super) fn notify(&mut self, text: Msg) {
        self.message = Some((text, Instant::now()))
    }
    fn theme(&mut self, ui: &Ui) {
        self.dark = !self.dark;
        ui.ctx()
            .set_theme(if self.dark { Theme::Dark } else { Theme::Light })
    }
    fn language_picker(&mut self, ui: &Ui, p: &Palette, x: f32, y: f32) {
        for (i, (language, name)) in [
            (Language::English, "English"),
            (Language::Chinese, "简体中文"),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(ui, x + i as f32 * 84., y, 80., 32.);
            let a = hit(ui, r, name);
            let selected = self.language == language;
            if selected || a.hovered() {
                fill(ui, r, 8., p.tint);
            }
            centered(ui, r, name, 14., if selected { p.accent } else { p.text });
            if !selected && a.clicked() {
                self.language = language;
                if language.save().is_err() {
                    self.notify(Msg::SaveLanguage);
                }
                ui.ctx().request_repaint();
            }
        }
    }
    fn sidebar(&mut self, ui: &mut Ui, p: &Palette) {
        let lang = self.language;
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
            lang.text(Msg::Theme),
            Icon::Moon,
            p.sub,
        ) {
            self.theme(ui)
        }
        let center = rect(ui, 64., 49., 64., 64.).center();
        ui.painter().circle_filled(center, 32., BLUE);
        icon(ui, Icon::Screen, center, 33., WHITE);
        let mut name = if self.hostname.is_empty() {
            lang.text(Msg::Local).into()
        } else {
            self.hostname.clone()
        };
        while ui
            .painter()
            .layout_no_wrap(name.clone(), FontId::proportional(16.), p.text)
            .size()
            .x
            > 142.
        {
            name.pop();
        }
        if !self.hostname.is_empty() && name != self.hostname {
            name.push('…')
        }
        centered(ui, rect(ui, 0., 122., 192., 26.), &name, 16., p.text);
        pill(
            ui,
            rect(ui, 12., 157., 74., 23.),
            lang.text(Msg::Personal),
            if self.dark {
                p.accent
            } else {
                Color32::from_rgb(8, 145, 178)
            },
            Color32::from_rgba_unmultiplied(6, 182, 212, 25),
        );
        pill(
            ui,
            rect(ui, 90., 157., 90., 23.),
            lang.text(Msg::Encrypted),
            p.ok,
            GREEN.gamma_multiply(0.1),
        );
        for (i, (page, text, symbol)) in [
            (Page::Home, lang.text(Msg::Home), Icon::Screen),
            (Page::History, lang.text(Msg::History), Icon::Clock),
            (Page::Settings, lang.text(Msg::Settings), Icon::Gear),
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
        if matches!(
            self.updates.phase,
            crate::update::Phase::Ready(_) | crate::update::Phase::Available(_)
        ) && button(
            ui,
            rect(ui, 14., h - 114., 164., 34.),
            lang.text(Msg::UpdateReady),
            BLUE,
        ) {
            self.page = Page::Settings;
            self.scroll_to_updates = true;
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
        self.ui.updates.poll(&self.handle, ui.ctx());
        let t = self.frame_snapshot(ui.ctx());
        let connected = t.state == Status::Connected;
        if t.pending.is_some() {
            self.ui.reveal = false;
        }
        if self.refreshing && t.ticket.is_some() {
            self.refreshing = false;
            self.ui.notify(Msg::Refreshed);
        }
        self.handle_end(ui.ctx(), &t);
        if !self.ui.host && self.session.is_some() {
            if connected && !self.ui.recorded {
                self.ui.recorded = true;
                if self.ui.history.remember(&self.opts.ticket).is_err() {
                    self.ui.notify(Msg::HistoryFailed)
                } else if self.ui.history.entries.first().is_some_and(|e| {
                    e.ticket.is_some() && (e.saved || self.ui.updates.preferences.remember)
                }) {
                    self.history_action(0, Action::Store, ui.ctx());
                }
            }
            if self.video.is_none() && self.connection_page(ui, &t, &p) {
                return;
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
                            // Painted labels do not contribute to the measured content width.
                            ui.spacing_mut().scroll.floating = false;
                            ScrollArea::vertical()
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.set_min_height(if self.ui.advanced { 710. } else { 629. });
                                    self.settings(ui, &p);
                                });
                        }
                        Page::History => self.history(ui, &p),
                    }
                });
            if let Some((id, node)) = &t.pending
                && let Some(active) = &self.session
                && consent(self.ui.language, ui.ctx(), &p, active, &t, *id, node)
            {
                self.refresh_code(ui);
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
                                ui.add(
                                    Label::new(
                                        RichText::new(self.ui.language.text(text)).color(WHITE),
                                    )
                                    .extend(),
                                )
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
            self.ui.notify(Msg::RefreshFailed);
        } else if listening {
            self.refreshing = true;
            self.start(Mode::Host, ui.ctx());
        } else {
            self.ui.notify(Msg::Refreshed);
        }
    }
    fn handle_end(&mut self, ctx: &Context, t: &SessionTelemetry) {
        if let Status::Error(e) = &t.state {
            let message = if self.refreshing {
                Msg::ListenerFailed
            } else if e.starts_with("identity") {
                Msg::IdentityFailed
            } else if e == "expired ticket" {
                self.opts.ticket.clear();
                Msg::Expired
            } else if e == "access denied" {
                Msg::Denied
            } else if e == "missing relay" {
                Msg::MissingRelay
            } else if e.starts_with("invalid ticket") {
                Msg::Invalid
            } else if e.starts_with("bind") {
                Msg::NetworkFailed
            } else if self.ui.host {
                Msg::ShareFailed
            } else {
                Msg::ConnectFailed
            };
            self.stop(ctx);
            self.ui.notify(message);
        } else if self.session.is_some() && t.state == Status::Idle {
            self.stop(ctx);
            self.ui.notify(Msg::Ended)
        }
    }
    fn stop(&mut self, ctx: &Context) {
        self.refreshing = false;
        self.ui.connection = Default::default();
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
        let lang = self.ui.language;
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
                lang.text(Msg::Controlled)
            } else {
                lang.text(Msg::Viewing)
            },
            15.,
            p.text,
        );
        if button(
            ui,
            rect(ui, w - 224., 4., 126., 32.),
            if t.control {
                lang.text(Msg::Downgrade)
            } else {
                lang.text(Msg::Allow)
            },
            BLUE,
        ) && let Some(a) = &self.session
        {
            a.set_control(!t.control)
        }
        if button(
            ui,
            rect(ui, w - 90., 4., 86., 32.),
            lang.text(Msg::End),
            RED,
        ) {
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
    lang: Language,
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
                lang.text(Msg::RejectRefresh),
                Icon::Refresh,
                p.accent,
            );
            title(ui, 39., 15., lang.text(Msg::Request), 20., p.text);
            label(ui, 0., 57., lang.text(Msg::VerifyPeer), 14., p.sub);
            fill(ui, rect(ui, 0., 77., 408., 46.), 9., p.tint);
            mono(ui, 16., 100., node, 21., p.accent);
            label(
                ui,
                0.,
                143.,
                if t.clipboard {
                    lang.text(Msg::ConsentClip)
                } else {
                    lang.text(Msg::NoSync)
                },
                14.,
                p.text,
            );
            label(ui, 0., 177., lang.countdown(left.ceil() as u32), 13., p.sub);
            fill(ui, rect(ui, 119., 175., 289., 5.), 3., p.line);
            fill(ui, rect(ui, 119., 175., 289. * left / 30., 5.), 3., BLUE);
            let view = rect(ui, 146., 210., 138., 42.);
            let a = hit(ui, view, "view");
            if a.hovered() {
                fill(ui, view, 9., p.tint)
            }
            outline(ui, view, 9., p.edge);
            centered(ui, view, lang.text(Msg::ViewOnly), 15., p.text);
            if button(
                ui,
                rect(ui, 0., 210., 134., 42.),
                lang.text(Msg::Allow),
                BLUE,
            ) {
                active.answer(id, Some(true))
            }
            if a.clicked() {
                active.answer(id, Some(false))
            }
            if button(
                ui,
                rect(ui, 296., 210., 112., 42.),
                lang.text(Msg::Reject),
                RED,
            ) {
                active.answer(id, None)
            }
        });
    refresh
}

#[test]
fn switch_language_with_unavailable_storage_keeps_session_state() {
    // Tests have no configuration path. Exercise both real selector buttons.
    let ctx = Context::default();
    let mut state = State {
        host: true,
        panel: PanelKind::Quality,
        clipboard: false,
        ..Default::default()
    };
    assert_eq!(state.language, Language::English);
    for (x, expected) in [(120., Language::Chinese), (40., Language::English)] {
        let pos = pos2(x, 16.);
        for events in [
            vec![Event::PointerMoved(pos)],
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        ] {
            let _ = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    state.language_picker(ui, &Palette::new(false), 0., 0.);
                },
            );
        }
        assert_eq!(state.language, expected);
        assert_eq!(state.message.unwrap().0, Msg::SaveLanguage);
        assert!(state.host && state.panel == PanelKind::Quality && !state.clipboard);
    }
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
        for (error, english, chinese) in [
            ("missing relay", "No relay", "缺少中继"),
            ("expired ticket", "expired", "失效"),
            ("access denied", "declined", "拒绝"),
        ] {
            let mut t = SessionTelemetry::default();
            t.state = Status::Error(error.into());
            app.handle_end(&ctx, &t);
            let msg = app.ui.message.unwrap().0;
            assert!(Language::Chinese.text(msg).contains(chinese));
            assert!(Language::English.text(msg).contains(english));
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
        for action in ["cancel", "escape", "reject", "disconnect", "remote"] {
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
                "cancel" | "escape" => {
                    let t = wait(&app, |t| t.state == Status::AwaitingApproval).await;
                    assert_eq!(t.local_id, snapshot(&peer).pending.unwrap().1);
                    let screen = Rect::from_min_size(Pos2::ZERO, vec2(760., 520.));
                    let pos = pos2(380., 391.);
                    let press = |pressed| Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    };
                    let escape = Event::Key {
                        key: Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    };
                    let events = if action == "escape" {
                        vec![escape]
                    } else {
                        vec![Event::PointerMoved(pos), press(true), press(false)]
                    };
                    for event in events {
                        let _ = ctx.run_ui(
                            RawInput {
                                screen_rect: Some(screen),
                                events: vec![event],
                                ..Default::default()
                            },
                            |ui| {
                                assert!(app.connection_page(ui, &t, &Palette::new(false)));
                            },
                        );
                    }
                    assert!(!app.ui.recorded);
                }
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
