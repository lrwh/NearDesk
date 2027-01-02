use super::*;
use crate::permissions::{Pane, Permissions};

impl Desktop {
    pub(super) fn home(&mut self, ui: &mut Ui, t: &SessionTelemetry, p: &Palette) {
        let lang = self.ui.language;
        let w = ui.max_rect().width();
        let h = ui.max_rect().height();
        let compact = h < 455.;
        let sharing = self.session.is_some() && self.ui.host;
        let live = sharing && t.state == Status::Connected;
        let pw_status = self.host_password_status();
        let pw_locked = self.host_password_locked(t);
        let pw_blocked = self.host_password_block_reason(pw_locked);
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
        } else if pw_status.enabled {
            lang.text(Msg::ListeningPassword)
        } else {
            lang.text(Msg::Listening)
        };
        let sw = if sharing {
            if pw_status.enabled && !live && t.ticket.is_some() {
                196.
            } else {
                168.
            }
        } else {
            94.
        };
        pill(
            ui,
            rect(ui, w - sw, 3., sw, 26.),
            status,
            if sharing { p.accent } else { p.sub },
            if sharing { p.tint } else { p.card },
        );
        let card_top = 36.;
        let ch = if compact { 94. } else { 108. };
        let card_bottom = card_top + ch;
        let split = (w * 0.60).round();
        fill(ui, rect(ui, 0., card_top, w, ch), 12., p.card);
        fill(
            ui,
            rect(ui, split, card_top + 16., 1., ch - 32.),
            0.,
            p.edge,
        );
        label(ui, 20., card_top + 19., lang.text(Msg::Code), 13., p.sub);
        label(
            ui,
            split + 20.,
            card_top + 19.,
            lang.text(Msg::Fingerprint),
            13.,
            p.sub,
        );
        let y = card_top + ch * 0.53;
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
            card_bottom - 15.,
            lang.text(Msg::Trusted),
            12.,
            p.sub,
        );
        let revoke = rect(ui, split - 121., card_top + 6., 112., 26.);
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
            label(
                ui,
                135.,
                card_bottom - 15.,
                lang.text(Msg::Address),
                12.,
                p.sub,
            );
            let copied = self
                .ui
                .copied
                .is_some_and(|s| s.elapsed() < Duration::from_secs(2));
            if copied {
                ui.ctx().request_repaint_after(Duration::from_millis(100))
            }
            mono(ui, 20., y, &mask(ticket), 19., p.text);
            if !pw_locked {
                if tool(
                    ui,
                    rect(ui, split - 54., y - 14., 28., 28.),
                    lang.text(Msg::Reveal),
                    Icon::Eye,
                    p.sub,
                ) {
                    self.ui.reveal = true
                }
                let c = if copied { p.ok } else { p.accent };
                let r = rect(ui, 18., card_bottom - 27., 114., 24.);
                let a = hit(ui, r, "copy");
                if a.hovered() {
                    fill(ui, r, 5., p.tint)
                }
                icon(
                    ui,
                    if copied { Icon::Check } else { Icon::Copy },
                    r.left_center() + vec2(10., 0.),
                    15.,
                    c,
                );
                label(
                    ui,
                    41.,
                    card_bottom - 15.,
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
                if self.ui.reveal {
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
                self.ui.reveal = false;
                if live {
                    label(
                        ui,
                        20.,
                        card_bottom - 15.,
                        lang.text(Msg::RefreshEnds),
                        12.,
                        p.sub,
                    );
                }
            }
        } else {
            label(
                ui,
                20.,
                y + 2.,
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
                card_bottom - 15.,
                lang.text(Msg::RevokeHintShort),
                12.,
                p.sub,
            );
        }
        if check(
            ui,
            card_bottom + 14.,
            lang.text(Msg::Sync),
            self.ui.clipboard,
            p,
        ) {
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
                ui.max_rect().min + vec2(w, card_bottom + 14.),
                Align2::RIGHT_CENTER,
                label_text,
                FontId::proportional(13.),
                color,
            );
        }

        // Compact host access password status & quick entry row.
        let pw_y = card_bottom + 38.;
        icon(
            ui,
            Icon::Key,
            rect(ui, 0., pw_y - 9., 18., 18.).center(),
            16.,
            if pw_status.enabled { p.ok } else { p.sub },
        );
        let pw_label = label(ui, 24., pw_y, lang.text(Msg::AccessPassword), 14., p.text);
        let sw_x = (24. + pw_label.width() + 10.).max(142.);
        let sw_rect = rect(ui, sw_x, pw_y - 11., 44., 22.);
        if let Some(reason) = pw_blocked {
            fill(
                ui,
                sw_rect,
                15.,
                if pw_status.enabled {
                    BLUE.gamma_multiply(0.42)
                } else {
                    Color32::from_rgb(203, 213, 225).gamma_multiply(0.45)
                },
            );
            let knob_x = if pw_status.enabled {
                sw_rect.left() + 32.
            } else {
                sw_rect.left() + 12.
            };
            ui.painter().circle_filled(
                pos2(knob_x, sw_rect.center().y),
                8.5,
                WHITE.gamma_multiply(0.75),
            );
            ui.interact(
                sw_rect,
                ui.id().with("home_pwd_toggle_locked"),
                Sense::hover(),
            )
            .on_hover_text(lang.text(reason));
        } else if switch(ui, sw_rect, "home_pwd_toggle", pw_status.enabled) {
            self.toggle_host_password(true);
        }
        let (pw_pill_text, pw_pill_fg, pw_pill_bg) = if pw_status.unavailable {
            (
                lang.text(Msg::PasswordUnavailable),
                RED,
                RED.gamma_multiply(0.12),
            )
        } else if pw_status.enabled {
            (lang.text(Msg::Enabled), p.ok, GREEN.gamma_multiply(0.12))
        } else if pw_status.has_password {
            (lang.text(Msg::AccessPasswordOff), p.sub, p.card)
        } else {
            (lang.text(Msg::AccessPasswordUnset), p.sub, p.card)
        };
        pill(
            ui,
            rect(ui, sw_x + 52., pw_y - 11., 76., 22.),
            pw_pill_text,
            pw_pill_fg,
            pw_pill_bg,
        );
        let manage_r = rect(ui, w - 112., pw_y - 13., 112., 26.);
        let manage_text = lang.text(if pw_status.has_password {
            Msg::ManagePassword
        } else {
            Msg::SetPassword
        });
        if let Some(reason) = pw_blocked {
            fill(ui, manage_r, 7., p.card);
            centered(ui, manage_r, manage_text, 13., p.sub);
            ui.interact(
                manage_r,
                ui.id().with("home_pwd_manage_locked"),
                Sense::hover(),
            )
            .on_hover_text(lang.text(reason));
        } else {
            let manage_hit = hit(ui, manage_r, "home_pwd_manage");
            fill(
                ui,
                manage_r,
                7.,
                if manage_hit.hovered() { p.tint } else { p.card },
            );
            centered(ui, manage_r, manage_text, 13., p.accent);
            if manage_hit.clicked() {
                if let Some(identity) = self.try_acquire_identity() {
                    if identity.access_password.reload().is_err() {
                        self.ui.notify(Msg::PasswordStorageError);
                    } else {
                        self.ui.password_modal = true;
                    }
                } else {
                    self.ui.notify(Msg::PasswordAnotherInstance);
                }
            }
        }
        if self.ui.password_modal && !pw_locked {
            Modal::new("access_password_modal".into())
                .backdrop_color(Color32::from_black_alpha(105))
                .frame(
                    Frame::NONE
                        .fill(p.bg)
                        .corner_radius(16.)
                        .inner_margin(24)
                        .shadow(ui.ctx().global_style().visuals.window_shadow),
                )
                .show(ui.ctx(), |ui| {
                    ui.set_min_size(vec2(456., 162.));
                    self.host_password_controls(ui, p, 0., 456., true, pw_locked);
                });
        }

        let top_end = pw_y + 15.;
        let bottom_h = if compact { 62. } else { 70. };
        let bottom = h - bottom_h;
        let client_block = if compact { 130. } else { 138. };
        let lower =
            (top_end + 16. + ((bottom - top_end - 16. - client_block).max(0.) * 0.5)).round();
        fill(ui, rect(ui, 0., lower - 12., w, 1.), 0., p.line);
        title(ui, 0., lower + 6., lang.text(Msg::Assist), 20., p.text);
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
            rect(ui, w - 272., lower - 4., 20., 20.).center(),
            18.,
            p.ok,
        );
        label(ui, w - 248., lower + 6., lang.security(ready), 13., p.ok);
        let iy = lower + 28.;
        let ih = if compact { 36. } else { 40. };
        let r = rect(ui, 0., iy, w - 140., ih);
        let edit = ui.put(
            r.shrink2(vec2(12., 3.)).with_max_x(r.right() - 72.),
            TextEdit::singleline(&mut self.opts.ticket)
                .password(true)
                .hint_text(lang.text(Msg::PasteHint))
                .font(FontId::proportional(14.))
                .vertical_align(Align::Center)
                .frame(Frame::NONE),
        );
        if edit.changed() {
            self.clear_client_password(Some(ui.ctx()));
        }
        outline(ui, r, 10., if edit.has_focus() { BLUE } else { p.edge });
        if tool(
            ui,
            rect(ui, w - 180., iy + (ih - 32.) * 0.5, 34., 32.),
            lang.text(Msg::Paste),
            Icon::Paste,
            p.accent,
        ) {
            match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                Ok(text) => {
                    self.opts.ticket = text.trim().to_owned();
                    self.clear_client_password(Some(ui.ctx()));
                }
                Err(_) => self.ui.notify(Msg::EmptyClipboard),
            }
        }
        if !self.opts.ticket.is_empty()
            && tool(
                ui,
                rect(ui, w - 214., iy + (ih - 32.) * 0.5, 32., 32.),
                lang.text(Msg::Clear),
                Icon::Clear,
                p.sub,
            )
        {
            self.opts.ticket.clear();
            self.clear_client_password(Some(ui.ctx()));
        }

        // Optional client access password input row (disabled & redacted while a
        // host peer is connecting, awaiting approval, or connected).
        let py = iy + ih + 8.;
        let ph = if compact { 34. } else { 36. };
        let pr = rect(ui, 0., py, w, ph);
        let mut pwd_child = ui.new_child(UiBuilder::new().max_rect(pr));
        if pw_locked {
            pwd_child.disable();
        }
        let pwd_edit = pwd_child.put(
            pr.shrink2(vec2(12., 3.)).with_max_x(pr.right() - 72.),
            TextEdit::singleline(&mut self.opts.password)
                .id(Id::new(("client_password", self.ui.client_password_epoch)))
                .password(pw_locked || !self.ui.show_client_password)
                .char_limit(access_password::MAX_PASSWORD_CHARS)
                .hint_text(lang.text(Msg::ClientPasswordHint))
                .font(FontId::proportional(13.))
                .vertical_align(Align::Center)
                .frame(Frame::NONE),
        );
        if pwd_edit.changed() {
            self.password_device = (!self.opts.password.is_empty())
                .then(|| crate::history::device(self.opts.ticket.trim()))
                .flatten();
        }
        if !pw_locked && std::mem::take(&mut self.ui.focus_client_password) {
            pwd_edit.request_focus();
        }
        outline(
            ui,
            pr,
            10.,
            if !pw_locked && pwd_edit.has_focus() {
                BLUE
            } else {
                p.edge
            },
        );
        if !pw_locked {
            if tool(
                ui,
                rect(ui, w - 38., py + (ph - 30.) * 0.5, 32., 30.),
                lang.text(if self.ui.show_client_password {
                    Msg::HidePassword
                } else {
                    Msg::ShowPassword
                }),
                if self.ui.show_client_password {
                    Icon::Hide
                } else {
                    Icon::Eye
                },
                p.sub,
            ) {
                self.ui.show_client_password = !self.ui.show_client_password;
            }
            if !self.opts.password.is_empty()
                && tool(
                    ui,
                    rect(ui, w - 70., py + (ph - 30.) * 0.5, 30., 30.),
                    lang.text(Msg::Clear),
                    Icon::Clear,
                    p.sub,
                )
            {
                self.clear_client_password(Some(ui.ctx()));
            }
        }

        let connect = rect(ui, w - 128., iy, 128., ih);
        let enter_connect = (edit.lost_focus() || pwd_edit.lost_focus())
            && ui.ctx().input(|i| i.key_pressed(Key::Enter));
        if !self.can_dial() {
            fill(ui, connect, 10., BLUE.gamma_multiply(0.42));
            centered(ui, connect, lang.text(Msg::Connect), 16., WHITE);
            if sharing && self.session.as_ref().is_some_and(|s| !s.can_suspend()) {
                ui.interact(connect, ui.id().with("busy"), Sense::hover())
                    .on_hover_text(lang.text(Msg::Busy));
            }
        } else if button(ui, connect, lang.text(Msg::Connect), BLUE) || enter_connect {
            self.start(Mode::Client, ui.ctx())
        }
        if check(
            ui,
            py + ph + 14.,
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
            let r = rect(ui, x, bottom, cw, bottom_h);
            let a = hit(ui, r, name);
            if a.hovered() {
                fill(ui, r, 10., p.card)
            }
            outline(ui, r, 10., if a.hovered() { BLUE } else { p.line });
            let badge = rect(ui, x + 14., bottom + (bottom_h - 34.) * 0.5, 34., 34.);
            fill(ui, badge, 10., p.tint);
            icon(ui, symbol, badge.center(), 19., p.accent);
            label(ui, x + 59., bottom + bottom_h * 0.36, name, 14., p.text);
            label(ui, x + 59., bottom + bottom_h * 0.68, value, 12., p.sub);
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
