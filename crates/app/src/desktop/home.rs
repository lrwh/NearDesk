use super::*;
use crate::permissions::{Pane, Permissions};

impl Desktop {
    pub(super) fn home(&mut self, ui: &mut Ui, t: &SessionTelemetry, p: &Palette) {
        let lang = self.ui.language;
        let w = ui.max_rect().width();
        let h = ui.max_rect().height();
        let sharing = self.session.is_some() && self.ui.host;
        let live = sharing && t.state == Status::Connected;
        title(ui, 0., 16., lang.text(Msg::Share), 20., p.text);
        if switch(ui, rect(ui, 160., 4., 44., 24.), "share", sharing) {
            if sharing {
                self.stop(ui.ctx())
            } else if self.session.is_none() {
                self.start(Mode::Host, ui.ctx())
            }
        }
        let status = if !sharing {
            lang.text(Msg::Inactive)
        } else if live {
            if t.control {
                lang.text(Msg::Controlled)
            } else {
                lang.text(Msg::Viewing)
            }
        } else if t.ticket.is_none() {
            lang.text(Msg::Generating)
        } else {
            lang.text(Msg::Listening)
        };
        let sw = if sharing { 168. } else { 94. };
        pill(
            ui,
            rect(ui, w - sw, 3., sw, 26.),
            status,
            if sharing { p.accent } else { p.sub },
            if sharing { p.tint } else { p.card },
        );
        let ch = if h < 450. { 102. } else { 128. };
        let split = (w * 0.60).round();
        fill(ui, rect(ui, 0., 50., w, ch), 12., p.card);
        fill(ui, rect(ui, split, 70., 1., ch - 40.), 0., p.edge);
        label(ui, 20., 79., lang.text(Msg::Code), 13., p.sub);
        label(
            ui,
            split + 20.,
            79.,
            lang.text(Msg::Fingerprint),
            13.,
            p.sub,
        );
        let y = 50. + ch * 0.54;
        mono(
            ui,
            split + 20.,
            y,
            if sharing && !t.local_id.is_empty() {
                &t.local_id
            } else {
                self.identity
                    .as_ref()
                    .map_or(lang.text(Msg::Unavailable), |id| id.fingerprint.as_str())
            },
            17.,
            p.text,
        );
        label(
            ui,
            split + 20.,
            ch + 26.,
            lang.text(Msg::Trusted),
            12.,
            p.sub,
        );
        let revoke = rect(ui, split - 121., 65., 112., 28.);
        let action = hit(ui, revoke, "revoke").on_hover_text(lang.text(Msg::RevokeHint));
        if action.hovered() {
            fill(ui, revoke, 6., p.tint);
        }
        centered(
            ui,
            revoke,
            if live {
                lang.text(Msg::EndRevoke)
            } else {
                lang.text(Msg::Refresh)
            },
            13.,
            p.accent,
        );
        if action.clicked() {
            self.refresh_code(ui);
            return;
        }
        if sharing && let Some(ticket) = &t.ticket {
            label(ui, 135., ch + 26., lang.text(Msg::Address), 12., p.sub);
            let copied = self
                .ui
                .copied
                .is_some_and(|s| s.elapsed() < Duration::from_secs(2));
            if copied {
                ui.ctx().request_repaint_after(Duration::from_millis(100))
            }
            mono(ui, 20., y, &mask(ticket), 19., p.text);
            if !live {
                if tool(
                    ui,
                    rect(ui, split - 54., y - 16., 32., 32.),
                    lang.text(Msg::Reveal),
                    Icon::Eye,
                    p.sub,
                ) {
                    self.ui.reveal = true
                }
                let c = if copied { p.ok } else { p.accent };
                let r = rect(ui, 18., ch + 12., 114., 27.);
                let a = hit(ui, r, "copy");
                if a.hovered() {
                    fill(ui, r, 5., p.tint)
                }
                icon(
                    ui,
                    if copied { Icon::Check } else { Icon::Copy },
                    r.left_center() + vec2(10., 0.),
                    16.,
                    c,
                );
                label(
                    ui,
                    41.,
                    ch + 26.,
                    if copied {
                        lang.text(Msg::Copied)
                    } else {
                        lang.text(Msg::Copy)
                    },
                    13.,
                    c,
                );
                if a.clicked() {
                    if let Ok(mut cb) = arboard::Clipboard::new()
                        && cb.set_text(ticket.clone()).is_ok()
                    {
                        self.ui.system_clipboard = Some(cb);
                        self.ui.copied = Some(Instant::now());
                        if t.relay_enabled && !t.relay_ready {
                            self.ui.notify(if t.relay_only {
                                Msg::RelayOnlyCopied
                            } else {
                                Msg::LanCopied
                            });
                        }
                    } else {
                        self.ui.notify(Msg::WriteFailed)
                    }
                }
                if self.ui.reveal && t.pending.is_none() {
                    Modal::new("reveal".into())
                        .frame(Frame::NONE.fill(p.bg).inner_margin(22).corner_radius(14.))
                        .show(ui.ctx(), |ui| {
                            ui.set_width(430.);
                            ui.heading(lang.text(Msg::Private));
                            ui.add_space(10.);
                            ScrollArea::vertical().max_height(260.).show(ui, |ui| {
                                ui.add(Label::new(RichText::new(ticket).monospace()).wrap());
                            });
                            ui.add_space(14.);
                            let (_, r) = ui.allocate_space(vec2(430., 34.));
                            if tool(ui, r, lang.text(Msg::Hide), Icon::Hide, p.accent)
                                || ui.ctx().input(|i| i.key_pressed(Key::Escape))
                            {
                                self.ui.reveal = false
                            }
                        });
                }
            } else {
                label(ui, 20., ch + 26., lang.text(Msg::RefreshEnds), 12., p.sub);
            }
        } else {
            label(
                ui,
                20.,
                y + 4.,
                if sharing {
                    lang.text(Msg::Initializing)
                } else {
                    lang.text(Msg::StartHint)
                },
                if w < 550. { 14. } else { 15. },
                p.text,
            );
        }
        if !sharing {
            label(
                ui,
                20.,
                ch + 26.,
                lang.text(Msg::RevokeHintShort),
                12.,
                p.sub,
            );
        }
        if check(ui, ch + 76., lang.text(Msg::Sync), self.ui.clipboard, p) {
            self.toggle_clipboard()
        }
        if sharing {
            let (label_text, color) = if !t.relay_enabled {
                (lang.text(Msg::DirectLan), p.sub)
            } else if t.relay_ready {
                (lang.text(Msg::RelayReady), p.ok)
            } else {
                let amber = if self.ui.dark {
                    Color32::from_rgb(255, 201, 75)
                } else {
                    Color32::from_rgb(171, 109, 0)
                };
                (
                    if t.relay_only {
                        lang.text(Msg::RelayWaiting)
                    } else {
                        lang.text(Msg::LanOnly)
                    },
                    amber,
                )
            };
            ui.painter().text(
                ui.max_rect().min + vec2(w, ch + 76.),
                Align2::RIGHT_CENTER,
                label_text,
                FontId::proportional(13.),
                color,
            );
        }
        let bottom = h - 70.;
        let lower = ((ch + 110. + bottom - 145.) * 0.5).round().max(ch + 116.);
        fill(ui, rect(ui, 0., lower - 24., w, 1.), 0., p.line);
        title(ui, 0., lower + 12., lang.text(Msg::Assist), 20., p.text);
        let (mode, ready) = if self.opts.no_relay {
            (lang.text(Msg::Direct), lang.text(Msg::DirectMode))
        } else if self
            .opts
            .relay_url
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            (lang.text(Msg::Custom), lang.text(Msg::CustomReady))
        } else {
            (lang.text(Msg::Automatic), lang.text(Msg::Ready))
        };
        icon(
            ui,
            Icon::Shield,
            rect(ui, w - 272., lower + 2., 20., 20.).center(),
            18.,
            p.ok,
        );
        label(ui, w - 248., lower + 12., lang.security(ready), 13., p.ok);
        let iy = lower + 46.;
        let r = rect(ui, 0., iy, w - 140., 44.);
        let edit = ui.put(
            r.shrink2(vec2(12., 3.)).with_max_x(r.right() - 72.),
            TextEdit::singleline(&mut self.opts.ticket)
                .password(true)
                .hint_text(lang.text(Msg::PasteHint))
                .font(FontId::proportional(14.))
                .vertical_align(Align::Center)
                .frame(Frame::NONE),
        );
        outline(ui, r, 10., if edit.has_focus() { BLUE } else { p.edge });
        if tool(
            ui,
            rect(ui, w - 180., iy + 5., 34., 34.),
            lang.text(Msg::Paste),
            Icon::Paste,
            p.accent,
        ) {
            match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                Ok(text) => self.opts.ticket = text.trim().to_owned(),
                Err(_) => self.ui.notify(Msg::EmptyClipboard),
            }
        }
        if !self.opts.ticket.is_empty()
            && tool(
                ui,
                rect(ui, w - 214., iy + 5., 32., 34.),
                lang.text(Msg::Clear),
                Icon::Clear,
                p.sub,
            )
        {
            self.opts.ticket.clear()
        }
        let connect = rect(ui, w - 128., iy, 128., 44.);
        if !self.can_dial() {
            fill(ui, connect, 10., BLUE.gamma_multiply(0.42));
            centered(ui, connect, lang.text(Msg::Connect), 16., WHITE);
            if sharing && self.session.as_ref().is_some_and(|s| !s.can_suspend()) {
                ui.interact(connect, ui.id().with("busy"), Sense::hover())
                    .on_hover_text(lang.text(Msg::Busy));
            }
        } else if button(ui, connect, lang.text(Msg::Connect), BLUE)
            || (edit.lost_focus() && ui.ctx().input(|i| i.key_pressed(Key::Enter)))
        {
            self.start(Mode::Client, ui.ctx())
        }
        if check(
            ui,
            iy + 68.,
            lang.text(Msg::AutoMap),
            self.opts.swap_cmd_ctrl.unwrap_or(true),
            p,
        ) {
            self.opts.swap_cmd_ctrl = if self.opts.swap_cmd_ctrl == Some(false) {
                None
            } else {
                Some(false)
            }
        }
        if let Some(status) = self.permissions.filter(|s| s.missing()) {
            self.permission_card(ui, p, bottom, w, status);
            return;
        }
        let cw = (w - 24.) / 3.;
        for (i, (symbol, name, value)) in [
            (Icon::Network, lang.text(Msg::Network), mode.to_owned()),
            (
                Icon::Clock,
                lang.text(Msg::History),
                lang.devices(self.ui.history.entries.len()),
            ),
            (
                Icon::Clip,
                lang.text(Msg::Clipboard),
                if !self.ui.clipboard {
                    lang.text(Msg::Disabled)
                } else if live && t.sync_epoch().is_none() {
                    lang.text(Msg::Paused)
                } else {
                    lang.text(Msg::Enabled)
                }
                .into(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let x = i as f32 * (cw + 12.);
            let r = rect(ui, x, bottom, cw, 70.);
            let a = hit(ui, r, name);
            if a.hovered() {
                fill(ui, r, 10., p.card)
            }
            outline(ui, r, 10., if a.hovered() { BLUE } else { p.line });
            let badge = rect(ui, x + 14., bottom + 18., 34., 34.);
            fill(ui, badge, 10., p.tint);
            icon(ui, symbol, badge.center(), 19., p.accent);
            label(ui, x + 59., bottom + 24., name, 14., p.text);
            label(ui, x + 59., bottom + 46., value, 12., p.sub);
            if a.clicked() {
                match i {
                    0 => self.ui.page = Page::Settings,
                    1 => self.ui.page = Page::History,
                    _ => self.toggle_clipboard(),
                }
            }
        }
    }

    fn permission_card(&mut self, ui: &mut Ui, p: &Palette, y: f32, w: f32, status: Permissions) {
        let lang = self.ui.language;
        fill(ui, rect(ui, 0., y, w, 76.), 10., p.card);
        let access = |granted| {
            if granted {
                (lang.text(Msg::Granted), p.ok)
            } else {
                (lang.text(Msg::Missing), RED)
            }
        };
        for (x, name, granted, action, pane) in [
            (
                12.,
                lang.text(Msg::Screen),
                status.screen,
                lang.text(Msg::OpenScreen),
                Pane::Screen,
            ),
            (
                w * 0.42,
                lang.text(Msg::Access),
                status.accessibility,
                lang.text(Msg::OpenAccess),
                Pane::Accessibility,
            ),
        ] {
            let (state, color) = access(granted);
            let name_rect = label(ui, x, y + 14., name, 13., p.text);
            label(ui, x + name_rect.width() + 8., y + 14., state, 12., color);
            let r = rect(ui, x - 4., y + 24., 128., 23.);
            let response = hit(ui, r, action);
            if response.hovered() {
                fill(ui, r, 5., p.tint);
            }
            label(ui, x, y + 35., action, 13., p.accent);
            if response.clicked() && !pane.open() {
                self.ui.notify(Msg::OpenFailed);
            }
        }
        if button(
            ui,
            rect(ui, w - 104., y + 9., 92., 32.),
            lang.text(Msg::Recheck),
            BLUE,
        ) {
            self.permissions = Permissions::detect();
            if self.permissions.is_some_and(|s| !s.missing()) {
                self.ui.notify(Msg::Restart);
            }
        }
        label(ui, 12., y + 60., lang.text(Msg::PermissionHint), 12., p.sub);
    }
}
