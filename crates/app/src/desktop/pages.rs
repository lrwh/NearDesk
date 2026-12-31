use super::*;

impl Desktop {
    pub(super) fn settings(&mut self, ui: &mut Ui, p: &Palette) {
        let lang = self.ui.language;
        let w = ui.max_rect().width();
        title(ui, 0., 16., lang.text(Msg::Settings), 22., p.text);
        self.ui.language_picker(ui, p, w - 164., 0.);
        label(ui, 0., 51., lang.text(Msg::SettingsHint), 13., p.sub);
        fill(ui, rect(ui, 0., 68., w, 126.), 12., p.card);
        label(ui, 18., 90., lang.text(Msg::RelayUrl), 15., p.text);
        let r = rect(ui, 18., 110., w - 36., 44.);
        fill(ui, r, 10., p.bg);
        let mut field = ui.new_child(UiBuilder::new().max_rect(r));
        if self.opts.no_relay {
            field.disable()
        }
        let a = field.put(
            r.shrink2(vec2(10., 3.)),
            TextEdit::singleline(self.opts.relay_url.get_or_insert_default())
                .font(FontId::proportional(14.))
                .hint_text(lang.text(Msg::RelayHint))
                .frame(Frame::NONE)
                .vertical_align(Align::Center),
        );
        outline(ui, r, 10., if a.has_focus() { BLUE } else { p.edge });
        label(ui, 18., 174., lang.text(Msg::NoRelay), 14., p.text);
        if switch(
            ui,
            rect(ui, w - 63., 162., 44., 24.),
            "direct",
            self.opts.no_relay,
        ) {
            self.opts.no_relay = !self.opts.no_relay
        }
        label(ui, 0., 222., lang.text(Msg::Mapping), 15., p.text);
        for (i, (name, mode)) in [
            (lang.text(Msg::Cross), None),
            (lang.text(Msg::Always), Some(true)),
            (lang.text(Msg::Never), Some(false)),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(ui, w - 302. + i as f32 * 102., 205., 98., 34.);
            let a = hit(ui, r, name);
            let selected = self.opts.swap_cmd_ctrl == mode;
            fill(
                ui,
                r,
                8.,
                if selected || a.hovered() {
                    p.tint
                } else {
                    p.card
                },
            );
            centered(ui, r, name, 14., if selected { p.accent } else { p.text });
            if a.clicked() {
                self.opts.swap_cmd_ctrl = mode
            }
        }
        label(ui, 0., 242., "Cmd ↔ Ctrl", 12., p.sub);
        label(ui, 0., 263., lang.text(Msg::Dark), 15., p.text);
        if switch(ui, rect(ui, w - 44., 251., 44., 24.), "dark", self.ui.dark) {
            self.ui.theme(ui)
        }
        label(ui, 0., 298., lang.text(Msg::Cursor), 15., p.text);
        if switch(
            ui,
            rect(ui, w - 44., 286., 44., 24.),
            "cursor",
            self.ui.hide_cursor,
        ) {
            self.ui.hide_cursor = !self.ui.hide_cursor;
        }
        label(ui, 0., 333., lang.text(Msg::Sharpen), 15., p.text);
        if switch(ui, rect(ui, w - 44., 321., 44., 24.), "cas", self.ui.cas) {
            self.ui.cas = !self.ui.cas;
        }
        label(ui, 0., 378., lang.text(Msg::Quality), 15., p.text);
        use crate::session::Quality;
        for (i, (text, preset)) in [
            (lang.text(Msg::Recommended), Quality::Balanced),
            (lang.text(Msg::Hd), Quality::Hd),
            (lang.text(Msg::Ultra), Quality::Ultra),
        ]
        .into_iter()
        .enumerate()
        {
            let step = (w - 90.) / 3.;
            let r = rect(ui, 90. + i as f32 * step, 354., step - 4., 48.);
            let a = hit(ui, r, text);
            let selected = self.ui.quality == preset;
            fill(
                ui,
                r,
                8.,
                if selected || a.hovered() {
                    p.tint
                } else {
                    p.card
                },
            );
            let color = if selected { p.accent } else { p.text };
            centered(ui, r.translate(vec2(0., -10.)), text, 14., color);
            let (width, height, rate) = preset.limits();
            centered(
                ui,
                r.translate(vec2(0., 10.)),
                &format!("{width}×{height} · {}M", rate / 1000),
                12.,
                color,
            );
            if a.clicked() {
                self.ui.quality = preset;
            }
        }
        let r = rect(ui, 0., 410., w, 42.);
        let a = hit(ui, r, "advanced");
        fill(ui, r, 9., if a.hovered() { p.tint } else { p.card });
        label(ui, 14., 431., lang.text(Msg::Advanced), 14., p.text);
        icon(
            ui,
            if self.ui.advanced {
                Icon::Collapse
            } else {
                Icon::Expand
            },
            r.right_center() - vec2(22., 0.),
            17.,
            p.sub,
        );
        if a.clicked() {
            self.ui.advanced = !self.ui.advanced
        }
        if self.ui.advanced {
            label(ui, 0., 476., lang.text(Msg::Fps), 14., p.text);
            ui.put(
                rect(ui, 75., 462., 100., 28.),
                DragValue::new(&mut self.opts.fps)
                    .range(1..=60)
                    .suffix(" FPS"),
            );
            label(ui, w / 2., 476., lang.text(Msg::Rate), 14., p.text);
            let mut kbps = self.opts.bitrate_kbps.unwrap_or(0);
            if ui
                .put(
                    rect(ui, w / 2. + 74., 462., 160., 28.),
                    DragValue::new(&mut kbps)
                        .range(0..=50000)
                        .speed(50.)
                        .custom_formatter(|v, _| {
                            if v == 0. {
                                lang.text(Msg::Auto).into()
                            } else {
                                format!("{v:.0} kbps")
                            }
                        }),
                )
                .changed()
            {
                self.opts.bitrate_kbps = (kbps > 0).then_some(kbps.max(250));
            }
            if check(ui, 513., lang.text(Msg::Synthetic), self.opts.synthetic, p) {
                self.opts.synthetic = !self.opts.synthetic
            }
        }
        self.update_settings(ui, p, if self.ui.advanced { 542. } else { 461. });
    }

    fn update_settings(&mut self, ui: &mut Ui, p: &Palette, y: f32) {
        use crate::update::Phase;
        let lang = self.ui.language;
        let w = ui.max_rect().width();
        let updates = &mut self.ui.updates;
        let prefs = &mut updates.preferences;
        let save = check(ui, y + 14., lang.text(Msg::AutoSave), prefs.remember, p);
        let auto = check(ui, y + 47., lang.text(Msg::AutoDownload), prefs.auto, p);
        if save || auto {
            prefs.remember ^= save;
            prefs.auto ^= auto;
            if prefs.save().is_err() {
                prefs.remember ^= save;
                prefs.auto ^= auto;
                self.ui.notify(Msg::SavePrefs);
                return;
            }
        }
        let r = rect(ui, 0., y + 70., w, 90.);
        fill(ui, r, 12., p.card);
        let (text, action) = match &updates.phase {
            Phase::Idle => (lang.text(Msg::Updates).to_owned(), Some(Msg::CheckNow)),
            Phase::Checking => (lang.text(Msg::Checking).to_owned(), None),
            Phase::Current => (lang.text(Msg::Current).to_owned(), Some(Msg::CheckNow)),
            Phase::Failed => (lang.text(Msg::FailedUpdate).to_owned(), Some(Msg::CheckNow)),
            Phase::Available(pkg) => (format!("NearDesk {}", pkg.version), Some(Msg::Download)),
            Phase::Downloading => (lang.text(Msg::Downloading).to_owned(), None),
            Phase::Ready(_) if self.session.is_some() => {
                (lang.text(Msg::InstallIdle).to_owned(), None)
            }
            Phase::Ready(pkg) => (format!("NearDesk {}", pkg.version), Some(Msg::Install)),
            Phase::Opening => (lang.text(Msg::Opening).to_owned(), None),
            Phase::Opened => (lang.text(Msg::Opened).to_owned(), Some(Msg::CheckNow)),
        };
        label(ui, 14., y + 94., text, 15., p.text);
        label(ui, 14., y + 120., lang.text(Msg::InstallHelp), 12., p.sub);
        let link = rect(ui, 14., y + 131., 115., 22.);
        if hit(ui, link, "releases").clicked() {
            ui.ctx().open_url(OpenUrl::new_tab(
                "https://github.com/lrwh/NearDesk/releases/latest",
            ));
        }
        label(ui, 14., y + 142., "GitHub Releases", 12., p.accent);
        if let Some(action) = action
            && button(
                ui,
                rect(ui, w - 172., y + 94., 158., 38.),
                lang.text(action),
                BLUE,
            )
        {
            updates.run(&self.handle, ui.ctx());
        }
        if std::mem::take(&mut self.ui.scroll_to_updates) {
            ui.scroll_to_rect(r, None);
        }
    }
    fn recent_dial(&mut self, raw: String, ctx: &Context) {
        if !self
            .session
            .as_ref()
            .is_none_or(crate::session::ActiveSession::can_suspend)
        {
            self.ui.notify(Msg::EndFirst);
            return;
        }
        self.opts.ticket = raw;
        self.start(Mode::Client, ctx);
    }
    pub(super) fn history_action(&mut self, i: usize, action: Action, ctx: &Context) {
        if self.ui.job.is_some() {
            self.ui.notify(Msg::VaultBusy);
            return;
        }
        let e = &mut self.ui.history.entries[i];
        if action == Action::Connect {
            if let Some(raw) = e.ticket.clone().filter(|r| e.matches(r)) {
                self.recent_dial(raw, ctx);
                return;
            }
            if !e.saved {
                self.ui.notify(Msg::UpdateFirst);
                return;
            }
        }
        if !e.saved && matches!(action, Action::Remove | Action::Forget) {
            self.clear_recent(i, action);
            return;
        }
        let Some(id) = e.device.clone() else { return };
        self.ui.job = Some(Job::start(id, action, e.ticket.clone()));
        ctx.request_repaint();
    }
    fn clear_recent(&mut self, i: usize, action: Action) {
        let e = &mut self.ui.history.entries[i];
        if e.matches(&self.opts.ticket) {
            self.opts.ticket.clear();
        }
        e.saved = false;
        e.ticket = None;
        if action == Action::Remove {
            self.ui.history.entries.remove(i);
        }
        if self.ui.history.save().is_err() {
            self.ui.notify(Msg::SaveFailed);
        }
    }
    pub(super) fn poll_job(&mut self, ctx: &Context) {
        use std::sync::mpsc::TryRecvError;
        let Some(job) = self.ui.job.take() else {
            return;
        };
        let result = match job.result.try_recv() {
            Err(TryRecvError::Empty) => {
                self.ui.job = Some(job);
                ctx.request_repaint_after(Duration::from_millis(80));
                return;
            }
            Err(_) => Err(()),
            Ok(value) => value,
        };
        let Some(i) = self
            .ui
            .history
            .entries
            .iter()
            .position(|e| e.device.as_ref() == Some(&job.id))
        else {
            return;
        };
        match (job.action, result) {
            (Action::Connect, Ok(Some(raw))) if self.ui.page == Page::History => {
                self.recent_dial(raw, ctx)
            }
            (Action::Connect, Ok(_)) => (),
            (Action::Store, Ok(_)) => {
                self.ui.history.entries[i].saved = true;
                if self.ui.history.save().is_err() {
                    self.ui.notify(Msg::Partial);
                } else if self.ui.page == Page::History && self.session.is_none() {
                    self.ui.notify(Msg::Saved);
                }
            }
            (action, Ok(_)) => self.clear_recent(i, action),
            (Action::Connect, Err(_)) => self.ui.notify(Msg::ReadFailed),
            (Action::Store, Err(_)) => self.ui.notify(Msg::StoreFailed),
            (_, Err(_)) => self.ui.notify(Msg::RemoveFailed),
        }
    }
    pub(super) fn history(&mut self, ui: &mut Ui, p: &Palette) {
        let lang = self.ui.language;
        title(ui, 0., 16., lang.text(Msg::History), 22., p.text);
        label(
            ui,
            0.,
            51.,
            if self.ui.job.is_some() {
                lang.text(Msg::Reading)
            } else if !self.ui.updates.preferences.remember {
                lang.text(Msg::PrivateHistory)
            } else {
                lang.text(Msg::HistoryHint)
            },
            13.,
            p.sub,
        );
        if self.ui.history.entries.is_empty() {
            centered(ui, ui.max_rect(), lang.text(Msg::Empty), 16., p.sub);
            return;
        }
        let bounds = ui.max_rect();
        let mut list =
            ui.new_child(UiBuilder::new().max_rect(bounds.with_min_y(bounds.top() + 78.)));
        let mut dirty = false;
        let mut request = None;
        let mut update = None;
        ScrollArea::vertical().show(&mut list, |ui| {
            for (i, e) in self.ui.history.entries.iter_mut().enumerate() {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 108.), Sense::hover());
                let ui = &mut ui.new_child(UiBuilder::new().max_rect(r).id_salt(i));
                let w = r.width();
                fill(ui, r, 12., p.card);
                let edit = ui.put(
                    rect(ui, 14., 10., w - 244., 30.),
                    TextEdit::singleline(&mut e.alias)
                        .hint_text(lang.text(Msg::Alias))
                        .char_limit(36)
                        .font(FontId::proportional(15.)),
                );
                dirty |= edit.changed();
                label(
                    ui,
                    16.,
                    59.,
                    lang.node(
                        &e.fingerprint,
                        if e.saved {
                            lang.text(Msg::Remembered)
                        } else if e.ticket.is_some() {
                            lang.text(Msg::Temporary)
                        } else {
                            lang.text(Msg::UpdateNeeded)
                        },
                    ),
                    13.,
                    p.sub,
                );
                label(ui, 16., 84., &e.timestamp, 12., p.sub);
                let available = e.can_reconnect();
                let primary = rect(ui, w - 161., 12., 145., 32.);
                if button(
                    ui,
                    primary,
                    lang.text(if available { Msg::Connect } else { Msg::Update }),
                    BLUE,
                ) {
                    if available {
                        request = Some((i, Action::Connect));
                    } else {
                        update = Some(i);
                    }
                }
                if available {
                    let replace = rect(ui, w - 218., 12., 42., 32.);
                    if tool(
                        ui,
                        replace,
                        lang.text(Msg::UpdateHint),
                        Icon::Refresh,
                        p.accent,
                    ) {
                        update = Some(i);
                    }
                }
                if e.saved || e.ticket.is_some() {
                    let b = rect(ui, w - 219., 57., 94., 32.);
                    if hit(ui, b, "store").clicked() {
                        request = Some((
                            i,
                            if e.saved {
                                Action::Forget
                            } else {
                                Action::Store
                            },
                        ));
                    }
                    centered(
                        ui,
                        b,
                        if e.saved {
                            lang.text(Msg::Forget)
                        } else {
                            lang.text(Msg::Remember)
                        },
                        14.,
                        p.accent,
                    );
                }
                if tool(
                    ui,
                    rect(ui, w - 78., 57., 32., 32.),
                    lang.text(Msg::Delete),
                    Icon::Trash,
                    RED,
                ) {
                    request = Some((i, Action::Remove));
                }
            }
        });
        if dirty && self.ui.history.save().is_err() {
            self.ui.notify(Msg::NoteFailed);
        }
        if let Some((i, action)) = request {
            self.history_action(i, action, ui.ctx());
        }
        if let Some(i) = update
            && self.ui.job.is_none()
        {
            match arboard::Clipboard::new().and_then(|mut cb| cb.get_text()) {
                Ok(raw) if self.ui.history.entries[i].matches(raw.trim()) => {
                    self.recent_dial(raw, ui.ctx())
                }
                _ => self.ui.notify(Msg::Mismatch),
            }
        }
    }
}
