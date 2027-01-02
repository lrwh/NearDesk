use crate::language::{Language, Msg};
mod connection;
mod home;
mod pages;
mod viewer;
mod widgets;
use self::widgets::*;
use super::{
    Desktop, Mode,
    access_password::{self, PasswordValidationError},
    history::{Action, History, Job, StoredCredential},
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
    host_password_draft: String,
    host_password_epoch: u64,
    client_password_epoch: u64,
    show_host_password: bool,
    show_client_password: bool,
    password_modal: bool,
    focus_client_password: bool,
    was_password_locked: bool,
    presented_redaction: Option<(u64, u64, u64)>,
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
            host_password_draft: String::new(),
            host_password_epoch: 0,
            client_password_epoch: 0,
            show_host_password: false,
            show_client_password: false,
            password_modal: false,
            focus_client_password: false,
            was_password_locked: false,
            presented_redaction: None,
        }
    }
}
impl State {
    pub(super) fn reset_client_password_editor(&mut self, ctx: Option<&Context>) {
        if let Some(ctx) = ctx {
            let id = Id::new(("client_password", self.client_password_epoch));
            TextEdit::store_state(ctx, id, Default::default());
        }
        self.client_password_epoch = self.client_password_epoch.wrapping_add(1);
        self.show_client_password = false;
    }
    pub(super) fn reset_host_password_editor(&mut self, ctx: Option<&Context>) {
        if let Some(ctx) = ctx {
            let id = Id::new(("host_password_draft", self.host_password_epoch));
            TextEdit::store_state(ctx, id, Default::default());
        }
        self.host_password_draft.clear();
        self.host_password_epoch = self.host_password_epoch.wrapping_add(1);
        self.show_host_password = false;
    }
    pub fn begin(&mut self, mode: Mode, ctx: Option<&Context>) {
        self.host = mode == Mode::Host;
        self.recorded = false;
        self.connection = Default::default();
        self.reveal = false;
        self.copied = None;
        self.message = None;
        self.panel = PanelKind::Closed;
        self.password_modal = false;
        self.was_password_locked = false;
        self.presented_redaction = None;
        self.reset_host_password_editor(ctx);
        self.show_client_password = false;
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
                if self.page != page {
                    self.reset_host_password_editor(Some(ui.ctx()));
                    self.password_modal = false;
                }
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
        let password_locked = self.host_password_locked(&t);
        if password_locked {
            self.ui.reveal = false;
            self.ui.password_modal = false;
            if !self.ui.was_password_locked
                || !self.ui.host_password_draft.is_empty()
                || self.ui.show_host_password
            {
                self.ui.reset_host_password_editor(Some(ui.ctx()));
            }
            if !self.ui.was_password_locked
                || !self.opts.password.is_empty()
                || self.password_device.is_some()
                || self.ui.show_client_password
            {
                self.clear_client_password(Some(ui.ctx()));
            }
        }
        self.ui.was_password_locked = password_locked;
        if self.refreshing && t.ticket.is_some() {
            self.refreshing = false;
            self.ui.notify(Msg::Refreshed);
        }
        self.handle_end(ui.ctx(), &t);
        if !self.ui.host && self.session.is_some() {
            if connected && !self.ui.recorded {
                self.ui.recorded = true;
                let pwd = self.bound_client_password(Some(ui.ctx()));
                if self
                    .ui
                    .history
                    .remember(&self.opts.ticket, pwd.as_deref())
                    .is_err()
                {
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
                                    ui.set_min_height(if self.ui.advanced { 890. } else { 809. });
                                    self.settings(ui, &t, &p);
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
            self.advance_redaction_ack(ui.ctx(), &t);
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
                self.clear_client_password(Some(ctx));
                Msg::Expired
            } else if e == "access denied" {
                Msg::Denied
            } else if e == "wrong password" {
                self.clear_client_password(Some(ctx));
                self.ui.page = Page::Home;
                self.ui.focus_client_password = true;
                Msg::WrongPassword
            } else if e == "password disabled" {
                self.clear_client_password(Some(ctx));
                self.ui.page = Page::Home;
                Msg::PasswordDisabled
            } else if e == "too many attempts" {
                Msg::TooManyAttempts
            } else if e == "password unsupported" {
                self.clear_client_password(Some(ctx));
                self.ui.page = Page::Home;
                Msg::PasswordUnsupported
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
        self.ui.password_modal = false;
        self.ui.was_password_locked = false;
        self.ui.presented_redaction = None;
        self.ui.reset_host_password_editor(Some(ctx));
        self.clear_client_password(Some(ctx));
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
    pub(super) fn host_password_locked(&self, t: &SessionTelemetry) -> bool {
        self.ui.host
            && self.session.is_some()
            && (t.pending.is_some() || !matches!(t.state, Status::Idle | Status::HostingWaiting))
    }
    /// Two-frame presentation handshake for the capture redaction gate:
    /// Frame 1 (`!will_discard()`) paints the redacted UI, records `(nonce, seq, frame_nr)`
    /// and requests a repaint; only a subsequent non-discarded frame with
    /// `cumulative_frame_nr() > frame_nr` calls `ack_redaction(nonce, seq)` so egui
    /// multi-pass layouts within the same frame never ack prematurely.
    fn advance_redaction_ack(&mut self, ctx: &Context, t: &SessionTelemetry) {
        let Some((nonce, seq)) = t.redaction_required else {
            self.ui.presented_redaction = None;
            return;
        };
        let ui_redacted = self.host_password_locked(t)
            && !self.ui.reveal
            && !self.ui.password_modal
            && self.ui.host_password_draft.is_empty()
            && !self.ui.show_host_password
            && self.opts.password.is_empty()
            && self.password_device.is_none()
            && !self.ui.show_client_password;
        if !ui_redacted {
            self.ui.presented_redaction = None;
            return;
        }
        if ctx.will_discard() {
            ctx.request_repaint();
            return;
        }
        let frame_nr = ctx.cumulative_frame_nr();
        match self.ui.presented_redaction {
            Some((n, s, recorded_frame)) if n == nonce && s == seq => {
                if frame_nr > recorded_frame {
                    if let Some(active) = &self.session {
                        active.ack_redaction(nonce, seq);
                    }
                } else {
                    ctx.request_repaint();
                }
            }
            _ => {
                self.ui.presented_redaction = Some((nonce, seq, frame_nr));
                ctx.request_repaint();
            }
        }
    }
    fn host_password_locked_live(&self) -> bool {
        self.ui.host
            && self.session.as_ref().is_some_and(|s| {
                let t = s.snapshot();
                t.pending.is_some() || !matches!(t.state, Status::Idle | Status::HostingWaiting)
            })
    }
    pub(super) fn host_password_status(&self) -> access_password::AccessPasswordStatus {
        self.identity.as_ref().map_or(
            access_password::AccessPasswordStatus {
                has_password: false,
                enabled: false,
                unavailable: true,
            },
            |id| id.access_password.status(),
        )
    }
    pub(super) fn host_password_block_reason(&self, locked: bool) -> Option<Msg> {
        if locked {
            Some(Msg::PasswordLockedSharing)
        } else if self.identity.is_none() {
            Some(Msg::PasswordAnotherInstance)
        } else if self
            .identity
            .as_ref()
            .is_some_and(|id| id.access_password.status().unavailable)
        {
            Some(Msg::PasswordStorageError)
        } else {
            None
        }
    }
    pub(super) fn save_host_password(&mut self) {
        if self.host_password_locked_live() {
            self.ui.password_modal = false;
            self.ui.reset_host_password_editor(None);
            self.ui.notify(Msg::PasswordLockedSharing);
            return;
        }
        let Some(identity) = self.try_acquire_identity() else {
            self.ui.notify(Msg::PasswordAnotherInstance);
            return;
        };
        match access_password::validate_new_password(&self.ui.host_password_draft) {
            Ok(()) => match identity
                .access_password
                .set_password(&self.ui.host_password_draft, true)
            {
                Ok(()) => {
                    self.ui.notify(Msg::PasswordSaved);
                }
                Err(_) => self.ui.notify(Msg::PasswordSaveFailed),
            },
            Err(PasswordValidationError::TooShort) => self.ui.notify(Msg::PasswordTooShort),
            Err(PasswordValidationError::TooLong) => self.ui.notify(Msg::PasswordTooLong),
            Err(PasswordValidationError::InvalidChars) => self.ui.notify(Msg::PasswordInvalidChars),
        }
    }
    pub(super) fn toggle_host_password(&mut self, open_modal_if_unset: bool) {
        if self.host_password_locked_live() {
            self.ui.password_modal = false;
            self.ui.reset_host_password_editor(None);
            self.ui.notify(Msg::PasswordLockedSharing);
            return;
        }
        let Some(identity) = self.try_acquire_identity() else {
            self.ui.notify(Msg::PasswordAnotherInstance);
            return;
        };
        if identity.access_password.reload().is_err() {
            self.ui.notify(Msg::PasswordStorageError);
            return;
        }
        let status = identity.access_password.status();
        if !status.has_password {
            if open_modal_if_unset {
                self.ui.password_modal = true;
            }
            self.ui.notify(Msg::PasswordSetFirst);
            return;
        }
        if identity
            .access_password
            .set_enabled(!status.enabled)
            .is_err()
        {
            self.ui.notify(Msg::PasswordSaveFailed);
        }
    }
    pub(super) fn clear_host_password(&mut self, ctx: Option<&Context>) {
        if self.host_password_locked_live() {
            self.ui.password_modal = false;
            self.ui.reset_host_password_editor(ctx);
            self.ui.notify(Msg::PasswordLockedSharing);
            return;
        }
        let Some(identity) = self.try_acquire_identity() else {
            self.ui.notify(Msg::PasswordAnotherInstance);
            return;
        };
        if identity.access_password.clear_password().is_err() {
            self.ui.notify(Msg::PasswordSaveFailed);
        } else {
            self.ui.reset_host_password_editor(ctx);
            self.ui.notify(Msg::PasswordCleared);
        }
    }
    pub(super) fn host_password_controls(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        y: f32,
        w: f32,
        modal: bool,
        locked: bool,
    ) {
        let card_bg = !modal;
        let show_close = modal;
        let lang = self.ui.language;
        let status = self.host_password_status();
        let blocked = self.host_password_block_reason(locked);
        let editable = blocked.is_none();
        if card_bg {
            fill(ui, rect(ui, 0., y, w, 166.), 12., p.card);
        }
        let pad = if card_bg { 16. } else { 0. };
        let inner_w = w - pad * 2.;
        label(
            ui,
            pad,
            y + 20.,
            lang.text(Msg::AccessPasswordTitle),
            15.,
            p.text,
        );
        let neutral_pill_bg = if card_bg { p.bg } else { p.card };
        let (pill_text, pill_fg, pill_bg) = if status.unavailable {
            (
                lang.text(Msg::PasswordUnavailable),
                RED,
                RED.gamma_multiply(0.12),
            )
        } else if status.enabled {
            (lang.text(Msg::Enabled), p.ok, GREEN.gamma_multiply(0.12))
        } else if status.has_password {
            (lang.text(Msg::AccessPasswordOff), p.sub, neutral_pill_bg)
        } else {
            (lang.text(Msg::AccessPasswordUnset), p.sub, neutral_pill_bg)
        };
        pill(
            ui,
            rect(ui, w - pad - 126., y + 9., 74., 22.),
            pill_text,
            pill_fg,
            pill_bg,
        );
        let sw_rect = rect(ui, w - pad - 44., y + 8., 44., 24.);
        if editable {
            if switch(
                ui,
                sw_rect,
                if card_bg {
                    "pwd_enable_settings"
                } else {
                    "pwd_enable_modal"
                },
                status.enabled,
            ) {
                self.toggle_host_password(false);
            }
        } else {
            fill(
                ui,
                sw_rect,
                15.,
                if status.enabled {
                    BLUE.gamma_multiply(0.42)
                } else {
                    Color32::from_rgb(203, 213, 225).gamma_multiply(0.45)
                },
            );
            let knob_x = if status.enabled {
                sw_rect.left() + 32.
            } else {
                sw_rect.left() + 12.
            };
            ui.painter().circle_filled(
                pos2(knob_x, sw_rect.center().y),
                9.,
                WHITE.gamma_multiply(0.75),
            );
        }

        let input_y = y + 44.;
        let gen_w = 82.;
        let copy_w = 62.;
        let gap = 8.;
        let input_w = (inner_w - gen_w - copy_w - gap * 2.).max(180.);
        let r = rect(ui, pad, input_y, input_w, 38.);
        fill(ui, r, 9., p.bg);
        let mut input_child = ui.new_child(UiBuilder::new().max_rect(r));
        if !editable {
            input_child.disable();
        }
        let edit = input_child.put(
            r.shrink2(vec2(10., 3.)).with_max_x(r.right() - 66.),
            TextEdit::singleline(&mut self.ui.host_password_draft)
                .id(Id::new((
                    "host_password_draft",
                    self.ui.host_password_epoch,
                )))
                .password(!self.ui.show_host_password)
                .char_limit(access_password::MAX_PASSWORD_CHARS)
                .hint_text(lang.text(Msg::PasswordPlaceholder))
                .font(FontId::proportional(13.))
                .vertical_align(Align::Center)
                .frame(Frame::NONE),
        );
        outline(
            ui,
            r,
            9.,
            if editable && edit.has_focus() {
                BLUE
            } else {
                p.edge
            },
        );
        if editable {
            if tool(
                ui,
                rect(ui, pad + input_w - 34., input_y + 3., 30., 32.),
                lang.text(if self.ui.show_host_password {
                    Msg::HidePassword
                } else {
                    Msg::ShowPassword
                }),
                if self.ui.show_host_password {
                    Icon::Hide
                } else {
                    Icon::Eye
                },
                p.sub,
            ) {
                self.ui.show_host_password = !self.ui.show_host_password;
            }
            if !self.ui.host_password_draft.is_empty()
                && tool(
                    ui,
                    rect(ui, pad + input_w - 64., input_y + 3., 30., 32.),
                    lang.text(Msg::Clear),
                    Icon::Clear,
                    p.sub,
                )
            {
                self.ui.reset_host_password_editor(Some(ui.ctx()));
            }
        }
        let gen_r = rect(ui, pad + input_w + gap, input_y, gen_w, 38.);
        if editable {
            let gen_hit = hit(ui, gen_r, "gen_pwd");
            fill(ui, gen_r, 9., if gen_hit.hovered() { p.tint } else { p.bg });
            outline(ui, gen_r, 9., p.edge);
            centered(ui, gen_r, lang.text(Msg::GeneratePassword), 13., p.accent);
            if gen_hit.clicked() {
                self.ui.host_password_draft = access_password::generate_password();
                self.ui.show_host_password = true;
            }
        } else {
            fill(ui, gen_r, 9., p.bg);
            outline(ui, gen_r, 9., p.line);
            centered(ui, gen_r, lang.text(Msg::GeneratePassword), 13., p.sub);
        }

        let copy_r = rect(ui, pad + input_w + gap + gen_w + gap, input_y, copy_w, 38.);
        let has_draft = editable && !self.ui.host_password_draft.is_empty();
        if editable {
            let copy_hit = hit(ui, copy_r, "copy_pwd");
            fill(
                ui,
                copy_r,
                9.,
                if has_draft && copy_hit.hovered() {
                    p.tint
                } else {
                    p.bg
                },
            );
            outline(ui, copy_r, 9., p.edge);
            centered(
                ui,
                copy_r,
                lang.text(Msg::CopyPassword),
                13.,
                if has_draft { p.accent } else { p.sub },
            );
            if has_draft && copy_hit.clicked() {
                if let Ok(mut cb) = arboard::Clipboard::new()
                    && cb.set_text(self.ui.host_password_draft.clone()).is_ok()
                {
                    self.ui.system_clipboard = Some(cb);
                    self.ui.notify(Msg::PasswordCopied);
                } else {
                    self.ui.notify(Msg::WriteFailed);
                }
            }
        } else {
            fill(ui, copy_r, 9., p.bg);
            outline(ui, copy_r, 9., p.line);
            centered(ui, copy_r, lang.text(Msg::CopyPassword), 13., p.sub);
        }

        let btn_y = y + 92.;
        let save_r = rect(ui, pad, btn_y, 96., 32.);
        if editable {
            if button(ui, save_r, lang.text(Msg::SavePassword), BLUE)
                || (edit.lost_focus() && ui.ctx().input(|i| i.key_pressed(Key::Enter)))
            {
                self.save_host_password();
            }
        } else {
            fill(ui, save_r, 9., BLUE.gamma_multiply(0.42));
            centered(ui, save_r, lang.text(Msg::SavePassword), 15., WHITE);
        }
        if status.has_password {
            let clr = rect(ui, pad + 106., btn_y, 90., 32.);
            if editable {
                let clr_hit = hit(ui, clr, "clear_host_pwd");
                fill(
                    ui,
                    clr,
                    9.,
                    if clr_hit.hovered() {
                        RED.gamma_multiply(0.12)
                    } else {
                        p.bg
                    },
                );
                outline(ui, clr, 9., RED.gamma_multiply(0.45));
                centered(ui, clr, lang.text(Msg::ClearPassword), 13., RED);
                if clr_hit.clicked() {
                    self.clear_host_password(Some(ui.ctx()));
                }
            } else {
                fill(ui, clr, 9., p.bg);
                outline(ui, clr, 9., p.line);
                centered(ui, clr, lang.text(Msg::ClearPassword), 13., p.sub);
            }
        }
        if show_close {
            let close_r = rect(ui, w - pad - 82., btn_y, 82., 32.);
            let close_hit = hit(ui, close_r, "close_pwd_modal");
            fill(
                ui,
                close_r,
                9.,
                if close_hit.hovered() { p.tint } else { p.card },
            );
            outline(ui, close_r, 9., p.edge);
            centered(ui, close_r, lang.text(Msg::Close), 13., p.text);
            if close_hit.clicked() || ui.ctx().input(|i| i.key_pressed(Key::Escape)) {
                self.ui.password_modal = false;
                self.ui.reset_host_password_editor(Some(ui.ctx()));
            }
        }
        let (note_msg, note_color) = match blocked {
            Some(reason) => (reason, RED),
            None => (Msg::PasswordHashNote, p.sub),
        };
        label(ui, pad, y + 144., lang.text(note_msg), 12., note_color);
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
    state.begin(Mode::Client, None);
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
            false,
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
        let _ = app.ui.history.remember(&raw, None);
        app.ui.page = Page::History;
        let e = &mut app.ui.history.entries[0];
        e.ticket = None;
        e.saved = true;
        let (tx, result) = std::sync::mpsc::channel();
        assert!(
            tx.send(Ok(Some(StoredCredential {
                ticket: raw,
                password: None,
            })))
            .is_ok()
        );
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
            (
                "wrong password",
                "Incorrect access password",
                "访问密码错误",
            ),
            (
                "password disabled",
                "not enabled password",
                "未开启密码免确认",
            ),
            ("too many attempts", "Too many failed", "密码错误次数过多"),
            (
                "password unsupported",
                "not support password",
                "不支持密码免确认",
            ),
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
            let _ = app.ui.history.remember(&ticket, None);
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn vault_password_reconnect_and_edit_password_prefill() {
        let ctx = Context::default();
        let mut app = desktop();
        let mut peer = desktop();
        peer.identity
            .as_ref()
            .unwrap()
            .access_password
            .set_password("Direct#77", true)
            .unwrap();
        peer.start(Mode::Host, &ctx);
        let raw = waiting(&peer).await;

        let _ = app.ui.history.remember(&raw, Some("Direct#77"));
        app.ui.page = Page::History;
        let e = &mut app.ui.history.entries[0];
        e.ticket = None;
        e.password = None;
        e.saved = true;
        e.has_password = true;
        let device_id = e.device.clone().unwrap();

        // Reconnect from vault with saved password connects directly without consent popup.
        let (tx, result) = std::sync::mpsc::channel();
        assert!(
            tx.send(Ok(Some(StoredCredential {
                ticket: raw.clone(),
                password: Some("Direct#77".into()),
            })))
            .is_ok()
        );
        app.ui.job = Some(Job {
            id: device_id.clone(),
            action: Action::Connect,
            result,
        });
        let snap = app.frame_snapshot(&ctx);
        app.handle_end(&ctx, &snap);
        assert!(app.session.is_some());
        wait(&app, |t| t.state == Status::Connected && t.control).await;
        assert!(snapshot(&peer).pending.is_none());
        app.stop(&ctx);
        // Blocking #1: stop() unconditionally clears client password.
        assert!(app.opts.password.is_empty() && app.password_device.is_none());
        wait(&peer, |t| t.state == Status::HostingWaiting).await;

        // Edit password action prefills ticket on Home and focuses password input.
        app.ui.page = Page::History;
        app.ui.history.entries[0].ticket = None;
        app.ui.history.entries[0].password = None;
        let (tx, result) = std::sync::mpsc::channel();
        assert!(
            tx.send(Ok(Some(StoredCredential {
                ticket: raw.clone(),
                password: Some("Direct#77".into()),
            })))
            .is_ok()
        );
        app.ui.job = Some(Job {
            id: device_id,
            action: Action::LoadForPassword,
            result,
        });
        let _ = app.frame_snapshot(&ctx);
        assert!(app.ui.page == Page::Home);
        assert_eq!(app.opts.ticket, raw);
        assert!(app.opts.password.is_empty());
        assert!(app.ui.focus_client_password);
        assert_eq!(app.ui.message.unwrap().0, Msg::PasswordPrefilled);

        // Wrong password returns to Home with ticket preserved and password cleared.
        peer.identity
            .as_ref()
            .unwrap()
            .access_password
            .set_password("Changed#88", true)
            .unwrap();
        app.bind_client_password(&raw, Some("Direct#77".into()), Some(&ctx));
        app.ui.page = Page::History;
        app.start(Mode::Client, &ctx);
        let err = wait(&app, |t| matches!(t.state, Status::Error(_))).await;
        app.handle_end(&ctx, &err);
        assert!(app.session.is_none());
        assert!(app.ui.page == Page::Home);
        assert_eq!(app.opts.ticket, raw);
        assert!(app.opts.password.is_empty());
        assert_eq!(app.ui.message.unwrap().0, Msg::WrongPassword);
        peer.stop(&ctx);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn password_never_leaks_across_devices() {
        let ctx = Context::default();
        let mut app = desktop();
        let mut host_a = desktop();
        let mut host_b = desktop();
        host_a
            .identity
            .as_ref()
            .unwrap()
            .access_password
            .set_password("HostAPass!1", true)
            .unwrap();
        host_b
            .identity
            .as_ref()
            .unwrap()
            .access_password
            .set_password("HostBPass!2", true)
            .unwrap();
        host_a.start(Mode::Host, &ctx);
        host_b.start(Mode::Host, &ctx);
        let ticket_a = waiting(&host_a).await;
        let ticket_b = waiting(&host_b).await;

        // 1. Connect to Host A from History with saved password, then disconnect.
        let _ = app.ui.history.remember(&ticket_a, Some("HostAPass!1"));
        app.history_action(0, Action::Connect, &ctx);
        wait(&app, |t| t.state == Status::Connected && t.control).await;
        assert!(snapshot(&host_a).pending.is_none());
        app.stop(&ctx);
        assert!(app.opts.password.is_empty() && app.password_device.is_none());

        // 2. Dial Host B: must send passwordless HandshakeReq (triggering Host B consent popup),
        // never Host A's password.
        app.opts.ticket = ticket_b.clone();
        app.start(Mode::Client, &ctx);
        wait(&host_b, |t| t.pending.is_some()).await;
        app.stop(&ctx);
        wait(&host_b, |t| t.state == Status::HostingWaiting).await;

        // 3. Even if password was bound to Host A before switching ticket to Host B,
        // start() strips the mismatched password and dials Host B passwordless.
        app.bind_client_password(&ticket_a, Some("HostAPass!1".into()), Some(&ctx));
        app.opts.ticket = ticket_b;
        app.start(Mode::Client, &ctx);
        assert!(app.opts.password.is_empty() && app.password_device.is_none());
        wait(&host_b, |t| t.pending.is_some()).await;
        app.stop(&ctx);
        host_a.stop(&ctx);
        host_b.stop(&ctx);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn host_password_mutations_blocked_while_sharing_or_pending() {
        let ctx = Context::default();
        let mut host = desktop();
        let mut client = desktop();
        let store = host.identity.as_ref().unwrap().access_password.clone();
        store.set_password("HostInit!1", true).unwrap();
        host.start(Mode::Host, &ctx);
        let ticket = waiting(&host).await;

        // Active connected session blocks all password edits and clears draft/modal.
        client.opts.ticket = ticket.clone();
        client.bind_client_password(&ticket, Some("HostInit!1".into()), Some(&ctx));
        client.start(Mode::Client, &ctx);
        wait(&host, |t| t.state == Status::Connected && t.control).await;
        let t = snapshot(&host);
        assert!(host.host_password_locked(&t));
        host.ui.password_modal = true;
        host.ui.host_password_draft = "Attacker!9".into();
        host.save_host_password();
        assert_eq!(host.ui.message.unwrap().0, Msg::PasswordLockedSharing);
        assert!(!host.ui.password_modal && host.ui.host_password_draft.is_empty());
        assert_eq!(
            store.verify("Attacker!9"),
            access_password::VerifyOutcome::WrongPassword
        );
        assert_eq!(
            store.verify("HostInit!1"),
            access_password::VerifyOutcome::Accepted
        );
        host.toggle_host_password(false);
        assert!(store.status().enabled);
        host.clear_host_password(Some(&ctx));
        assert!(store.status().has_password && store.status().enabled);
        client.stop(&ctx);
        wait(&host, |t| t.state == Status::HostingWaiting).await;

        // Pending manual approval request also blocks password edits and clears draft/modal.
        client.opts.ticket = ticket;
        client.clear_client_password(Some(&ctx));
        client.start(Mode::Client, &ctx);
        wait(&host, |t| t.pending.is_some()).await;
        let t = snapshot(&host);
        assert!(host.host_password_locked(&t));
        host.ui.password_modal = true;
        host.ui.host_password_draft = "Pending!99".into();
        host.save_host_password();
        assert_eq!(host.ui.message.unwrap().0, Msg::PasswordLockedSharing);
        assert!(!host.ui.password_modal && host.ui.host_password_draft.is_empty());
        assert!(store.status().has_password && store.status().enabled);
        client.stop(&ctx);
        host.stop(&ctx);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn refresh_ticket_keeps_vault_password_and_failed_history_save_rolls_back_store() {
        let ctx = Context::default();
        let mut app = desktop();
        let mut peer = desktop();
        peer.identity
            .as_ref()
            .unwrap()
            .access_password
            .set_password("KeepPwd!9", true)
            .unwrap();
        peer.start(Mode::Host, &ctx);
        let old_ticket = waiting(&peer).await;
        let _ = app.ui.history.remember(&old_ticket, Some("KeepPwd!9"));
        app.ui.page = Page::History;
        let device_id = app.ui.history.entries[0].device.clone().unwrap();

        // Major #5: new vault Store followed by history.save() failure (path=None) dispatches
        // RollbackStore without prematurely reporting success or clearing `saved`.
        app.ui.history.entries[0].saved = false;
        app.ui.message = None;
        let (tx, result) = std::sync::mpsc::channel();
        assert!(
            tx.send(Ok(Some(StoredCredential {
                ticket: old_ticket.clone(),
                password: Some("KeepPwd!9".into()),
            })))
            .is_ok()
        );
        app.ui.job = Some(Job {
            id: device_id.clone(),
            action: Action::Store,
            result,
        });
        let _ = app.frame_snapshot(&ctx);
        assert!(app.ui.history.entries[0].saved);
        assert!(app.ui.message.is_none());
        assert!(
            app.ui
                .job
                .as_ref()
                .is_some_and(|j| j.action == Action::RollbackStore)
        );
        // 1) When RollbackStore fails, saved stays true so user can retry Forget.
        let (rtx, rres) = std::sync::mpsc::channel();
        assert!(rtx.send(Err(())).is_ok());
        app.ui.job = Some(Job {
            id: device_id.clone(),
            action: Action::RollbackStore,
            result: rres,
        });
        let _ = app.frame_snapshot(&ctx);
        assert!(app.ui.history.entries[0].saved);
        assert_eq!(app.ui.message.unwrap().0, Msg::RollbackFailed);

        // 2) When RollbackStore succeeds, saved flips to false and StoreRolledBack is shown.
        let (rtx, rres) = std::sync::mpsc::channel();
        assert!(rtx.send(Ok(None)).is_ok());
        app.ui.job = Some(Job {
            id: device_id.clone(),
            action: Action::RollbackStore,
            result: rres,
        });
        let _ = app.frame_snapshot(&ctx);
        assert!(!app.ui.history.entries[0].saved);
        assert_eq!(app.ui.message.unwrap().0, Msg::StoreRolledBack);

        // Major #4: restarted entry refreshing with a new ticket queries vault and preserves
        // saved password even when history.json had a stale has_password=false flag.
        peer.stop(&ctx);
        peer.identity.as_ref().unwrap().refresh().unwrap();
        peer.start(Mode::Host, &ctx);
        let new_ticket = waiting(&peer).await;
        assert_ne!(old_ticket, new_ticket);

        let e = &mut app.ui.history.entries[0];
        e.saved = true;
        e.has_password = false;
        e.ticket = None;
        e.password = None;
        let (tx, result) = std::sync::mpsc::channel();
        assert!(
            tx.send(Ok(Some(StoredCredential {
                ticket: new_ticket,
                password: Some("KeepPwd!9".into()),
            })))
            .is_ok()
        );
        app.ui.job = Some(Job {
            id: device_id,
            action: Action::RefreshWithTicket,
            result,
        });
        let snap = app.frame_snapshot(&ctx);
        app.handle_end(&ctx, &snap);
        assert!(app.ui.history.entries[0].has_password);
        wait(&app, |t| t.state == Status::Connected && t.control).await;
        assert!(snapshot(&peer).pending.is_none());
        app.stop(&ctx);
        peer.stop(&ctx);
    }

    #[tokio::test]
    async fn egui_undo_cannot_recover_cleared_password_after_device_switch() {
        let ctx = Context::default();
        let mut app = desktop();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(840., 560.));
        let p = Palette::new(false);
        let t = SessionTelemetry::default();
        let ticket_a = neardesk_protocol::ConnectionTicket::new(
            *iroh::SecretKey::generate().public().as_bytes(),
            vec![],
            vec![],
            rand::random(),
        )
        .encode_string()
        .unwrap();
        let ticket_b = neardesk_protocol::ConnectionTicket::new(
            *iroh::SecretKey::generate().public().as_bytes(),
            vec![],
            vec![],
            rand::random(),
        )
        .encode_string()
        .unwrap();

        let run_home = |app: &mut Desktop, events: Vec<Event>| {
            let _ = ctx.run_ui(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    CentralPanel::no_frame()
                        .frame(Frame::NONE.fill(p.bg).inner_margin(28))
                        .show(ui, |ui| app.home(ui, &t, &p));
                },
            );
        };

        // 1. Focus client password input for Device A and type its password.
        app.opts.ticket = ticket_a;
        app.ui.focus_client_password = true;
        run_home(&mut app, vec![]);
        run_home(&mut app, vec![Event::Text("DeviceA#Secret".into())]);
        assert_eq!(app.opts.password, "DeviceA#Secret");

        // 2. Switch ticket to Device B and clear client password (bumps epoch + clears state).
        app.opts.ticket = ticket_b;
        app.clear_client_password(Some(&ctx));
        assert!(app.opts.password.is_empty());

        // 3. Focus the client password box again and press Ctrl+Z (Undo).
        app.ui.focus_client_password = true;
        run_home(&mut app, vec![]);
        run_home(
            &mut app,
            vec![Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
        );
        assert!(
            app.opts.password.is_empty(),
            "Ctrl+Z must never restore Device A's password after switching to Device B"
        );
    }

    #[tokio::test]
    async fn connecting_state_locks_and_redacts_both_host_and_client_passwords() {
        let ctx = Context::default();
        let mut host = desktop();
        host.start(Mode::Host, &ctx);
        let _ticket = waiting(&host).await;

        // While waiting on Home, user had typed a 3rd-party outbound password and revealed it.
        host.opts.password = "ThirdParty!88".into();
        host.ui.show_client_password = true;
        host.ui.reveal = true;
        host.ui.password_modal = true;
        host.ui.host_password_draft = "DraftHost!77".into();
        host.ui.show_host_password = true;

        // As soon as an incoming peer transitions host telemetry to Status::Connecting,
        // host_password_locked() becomes true and redaction purges every secret field.
        let mut t = snapshot(&host);
        t.state = Status::Connecting;
        assert!(host.host_password_locked(&t));

        // Simulate the exact redaction pass from eframe::App::ui and verify two-frame ack.
        host.ui.reveal = false;
        host.ui.password_modal = false;
        host.ui.reset_host_password_editor(Some(&ctx));
        host.clear_client_password(Some(&ctx));
        assert!(host.opts.password.is_empty());
        assert!(!host.ui.show_client_password);
        assert!(host.ui.host_password_draft.is_empty());
        assert!(!host.ui.show_host_password);
        assert!(!host.ui.reveal && !host.ui.password_modal);

        // Two-frame presentation handshake guarded by cumulative_frame_nr() and !will_discard():
        // Repeated passes within the same frame (and discarded passes) must never ack early;
        // only advancing to a later non-discarded frame acks matching (nonce, 1).
        let nonce = host.session.as_ref().unwrap().snapshot().session_nonce;
        host.session
            .as_ref()
            .unwrap()
            .telemetry
            .lock()
            .redaction_required = Some((nonce, 1));
        t.redaction_required = Some((nonce, 1));

        // Real egui multi-pass frame: pass 1 is discarded (must neither record nor ack),
        // pass 2 in the same frame records frame_nr and repeated calls still must not ack.
        let mut passes = 0;
        let mut frame_1 = 0;
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            passes += 1;
            if passes == 1 {
                ui.ctx().request_discard("layout pass");
                assert!(ui.ctx().will_discard());
                host.advance_redaction_ack(ui.ctx(), &t);
                assert!(host.ui.presented_redaction.is_none());
                assert!(!host.session.as_ref().unwrap().is_redaction_acked(nonce, 1));
            } else {
                assert!(!ui.ctx().will_discard());
                frame_1 = ui.ctx().cumulative_frame_nr();
                host.advance_redaction_ack(ui.ctx(), &t);
                host.advance_redaction_ack(ui.ctx(), &t);
                host.advance_redaction_ack(ui.ctx(), &t);
            }
        });
        assert_eq!(passes, 2);
        assert_eq!(host.ui.presented_redaction, Some((nonce, 1, frame_1)));
        assert!(!host.session.as_ref().unwrap().is_redaction_acked(nonce, 1));

        // Next non-discarded frame (cumulative_frame_nr > frame_1) acks matching (nonce, 1).
        let mut frame_2 = 0;
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            frame_2 = ui.ctx().cumulative_frame_nr();
            host.advance_redaction_ack(ui.ctx(), &t);
        });
        assert!(frame_2 > frame_1);
        assert!(host.session.as_ref().unwrap().is_redaction_acked(nonce, 1));
        host.stop(&ctx);
    }

    #[tokio::test]
    async fn layout_fits_without_clipping_or_overlap() {
        let mut app = desktop();
        app.identity
            .as_ref()
            .unwrap()
            .access_password
            .set_password("Layout#99", true)
            .unwrap();
        let raw = neardesk_protocol::ConnectionTicket::new(
            *iroh::SecretKey::generate().public().as_bytes(),
            vec![],
            vec![],
            rand::random(),
        )
        .encode_string()
        .unwrap();
        let _ = app.ui.history.remember(&raw, Some("Layout#99"));
        app.ui.history.entries[0].saved = true;
        app.ui.history.entries[0].alias = "Office Mac Studio".into();

        fn collect_texts(shapes: &[epaint::ClippedShape], out: &mut Vec<(Rect, String)>) {
            for clipped in shapes {
                let mut stack = vec![&clipped.shape];
                while let Some(shape) = stack.pop() {
                    match shape {
                        epaint::Shape::Vec(v) => stack.extend(v.iter()),
                        epaint::Shape::Text(text) => {
                            let content = text.galley.text().trim();
                            if !content.is_empty() {
                                let raw = text.visual_bounding_rect();
                                let visible = raw.intersect(clipped.clip_rect);
                                if visible.width() > 0. && visible.height() > 0. {
                                    // Preserve raw horizontal extent so clipped overhang fails the check.
                                    let rect = Rect::from_min_max(
                                        pos2(raw.left(), visible.top()),
                                        pos2(raw.right(), visible.bottom()),
                                    );
                                    out.push((rect, content.to_owned()));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        let ctx = Context::default();
        crate::fonts::install(&ctx);
        for (width, height) in [(760., 520.), (840., 560.)] {
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
            for dark in [false, true] {
                for language in [Language::English, Language::Chinese] {
                    app.ui.dark = dark;
                    app.ui.language = language;
                    let p = Palette::new(dark);

                    // Check Home (idle and connected with host bar), History, Password Modal,
                    // and Settings (both editable and locked while sharing).
                    for (case_name, connected, page, modal) in [
                        ("home-idle", false, Page::Home, false),
                        ("home-connected", true, Page::Home, false),
                        ("home-modal", false, Page::Home, true),
                        ("history", false, Page::History, false),
                        ("settings", false, Page::Settings, false),
                        ("settings-locked", true, Page::Settings, false),
                    ] {
                        app.ui.page = page;
                        app.ui.password_modal = modal;
                        app.ui.host = connected;
                        let mut t = SessionTelemetry::default();
                        t.ticket = Some(raw.clone());
                        t.local_id = "012345abcdef".into();
                        t.relay_enabled = true;
                        t.relay_ready = true;
                        if connected {
                            t.state = Status::Connected;
                            t.control = true;
                        }
                        let output = ctx.run_ui(
                            RawInput {
                                screen_rect: Some(screen),
                                ..Default::default()
                            },
                            |ui| {
                                Panel::left("navigation")
                                    .exact_size(192.)
                                    .resizable(false)
                                    .show_separator_line(false)
                                    .frame(Frame::NONE.fill(p.side))
                                    .show(ui, |ui| app.ui.sidebar(ui, &p));
                                CentralPanel::no_frame()
                                    .frame(Frame::NONE.fill(p.bg).inner_margin(28))
                                    .show(ui, |ui| {
                                        let mut body = ui.max_rect();
                                        if connected {
                                            app.host_bar(ui, &t, &p);
                                            body.min.y += 48.;
                                        }
                                        let ui = &mut ui.new_child(UiBuilder::new().max_rect(body));
                                        match page {
                                            Page::Home => app.home(ui, &t, &p),
                                            Page::History => app.history(ui, &p),
                                            Page::Settings => {
                                                ScrollArea::vertical()
                                                    .auto_shrink([false, true])
                                                    .show(ui, |ui| {
                                                        ui.set_min_height(809.);
                                                        app.settings(ui, &t, &p);
                                                    });
                                            }
                                        }
                                    });
                            },
                        );
                        let mut texts = Vec::new();
                        collect_texts(&output.shapes, &mut texts);
                        assert!(
                            !texts.is_empty(),
                            "empty render for {case_name} {width}x{height} {language:?}"
                        );
                        for (rect, label) in &texts {
                            assert!(
                                rect.left() >= -1.
                                    && rect.right() <= width + 1.
                                    && rect.top() >= -1.
                                    && rect.bottom() <= height + 1.,
                                "clipped text {label:?} at {rect:?} in {case_name} ({width}x{height}, {language:?}, dark={dark})"
                            );
                        }
                        // Skip modal overlap check against dimmed background behind modal.
                        if !modal && page != Page::Settings {
                            for i in 0..texts.len() {
                                for j in (i + 1)..texts.len() {
                                    let (a, la) = &texts[i];
                                    let (b, lb) = &texts[j];
                                    // Allow title's faux-bold 0.8px duplicate stroke on identical text.
                                    if la == lb && (a.left() - b.left()).abs() <= 1.5 {
                                        continue;
                                    }
                                    let inter = a.intersect(*b);
                                    assert!(
                                        inter.width() <= 1. || inter.height() <= 1.,
                                        "overlapping text {la:?} ({a:?}) and {lb:?} ({b:?}) in {case_name} ({width}x{height}, {language:?}, dark={dark})"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
