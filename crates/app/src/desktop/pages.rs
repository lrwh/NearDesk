use super::*;

impl Desktop {
    pub(super) fn settings(&mut self, ui: &mut Ui, p: &Palette) {
        let w = ui.max_rect().width();
        title(ui, 0., 16., "高级设置", 22., p.text);
        label(
            ui,
            0.,
            51.,
            "网络与画质在下次连接生效，文字锐化即时生效",
            13.,
            p.sub,
        );
        fill(ui, rect(ui, 0., 68., w, 126.), 12., p.card);
        label(ui, 18., 90., "自定义中继地址", 15., p.text);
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
                .hint_text("Relay URL · 留空自动选择公共中继")
                .frame(Frame::NONE)
                .vertical_align(Align::Center),
        );
        outline(ui, r, 10., if a.has_focus() { BLUE } else { p.edge });
        label(ui, 18., 174., "仅直连（不使用中继）", 14., p.text);
        if switch(
            ui,
            rect(ui, w - 63., 162., 44., 24.),
            "direct",
            self.opts.no_relay,
        ) {
            self.opts.no_relay = !self.opts.no_relay
        }
        label(ui, 0., 222., "默认映射策略", 15., p.text);
        for (i, (name, mode)) in [
            ("跨系统自动", None),
            ("始终交换", Some(true)),
            ("关闭", Some(false)),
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
        label(ui, 0., 263., "深色模式", 15., p.text);
        if switch(ui, rect(ui, w - 44., 251., 44., 24.), "dark", self.ui.dark) {
            self.ui.theme(ui)
        }
        label(ui, 0., 298., "控制时隐藏本地光标", 15., p.text);
        if switch(
            ui,
            rect(ui, w - 44., 286., 44., 24.),
            "cursor",
            self.ui.hide_cursor,
        ) {
            self.ui.hide_cursor = !self.ui.hide_cursor;
        }
        label(ui, 0., 333., "文字锐化增强 (CAS)", 15., p.text);
        if switch(ui, rect(ui, w - 44., 321., 44., 24.), "cas", self.ui.cas) {
            self.ui.cas = !self.ui.cas;
        }
        label(ui, 0., 378., "远程画质", 15., p.text);
        use crate::session::Quality;
        for (i, (text, preset)) in [
            ("流畅 · 推荐", Quality::Balanced),
            ("高清", Quality::Hd),
            ("原画超清", Quality::Ultra),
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
        label(ui, 14., 431., "进阶选项 · 共享画质与调试", 14., p.text);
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
            label(ui, 0., 476., "帧率上限", 14., p.text);
            ui.put(
                rect(ui, 75., 462., 100., 28.),
                DragValue::new(&mut self.opts.fps)
                    .range(1..=60)
                    .suffix(" FPS"),
            );
            label(ui, w / 2., 476., "共享码率", 14., p.text);
            let mut kbps = self.opts.bitrate_kbps.unwrap_or(0);
            if ui
                .put(
                    rect(ui, w / 2. + 74., 462., 160., 28.),
                    DragValue::new(&mut kbps)
                        .range(0..=50000)
                        .speed(50.)
                        .custom_formatter(|v, _| {
                            if v == 0. {
                                "自动".into()
                            } else {
                                format!("{v:.0} kbps")
                            }
                        }),
                )
                .changed()
            {
                self.opts.bitrate_kbps = (kbps > 0).then_some(kbps.max(250));
            }
            if check(
                ui,
                513.,
                "使用合成测试画面（禁用真实输入）",
                self.opts.synthetic,
                p,
            ) {
                self.opts.synthetic = !self.opts.synthetic
            }
        }
    }
    fn recent_dial(&mut self, raw: String, ctx: &Context) {
        if !self
            .session
            .as_ref()
            .is_none_or(crate::session::ActiveSession::can_suspend)
        {
            self.ui.notify("请先结束当前连接或处理接入请求");
            return;
        }
        self.opts.ticket = raw;
        self.start(Mode::Client, ctx);
    }
    pub(super) fn history_action(&mut self, i: usize, action: Action, ctx: &Context) {
        if self.ui.job.is_some() {
            self.ui.notify("正在访问系统凭据库，请稍候");
            return;
        }
        let e = &mut self.ui.history.entries[i];
        if action == Action::Connect {
            if let Some(raw) = e.ticket.clone().filter(|r| e.matches(r)) {
                self.recent_dial(raw, ctx);
                return;
            }
            if !e.saved {
                self.ui.notify("请先复制对方的新码，点击粘贴更新");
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
            self.ui.notify("记录保存失败");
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
                    self.ui.notify("系统已记住，记录保存失败，请重试或忘记");
                } else {
                    self.ui.notify("已保存到系统凭据库");
                }
            }
            (action, Ok(_)) => self.clear_recent(i, action),
            (Action::Connect, Err(_)) => self.ui.notify("无法读取凭据，请复制新码并粘贴更新"),
            (Action::Store, Err(_)) => self.ui.notify("系统保存失败，新码仅保留在内存中"),
            (_, Err(_)) => self.ui.notify("无法删除系统凭据，已保留记录，请解锁后重试"),
        }
    }
    pub(super) fn history(&mut self, ui: &mut Ui, p: &Palette) {
        title(ui, 0., 16., "最近连接", 22., p.text);
        label(
            ui,
            0.,
            51.,
            if self.ui.job.is_some() {
                "正在访问系统凭据库…"
            } else {
                "默认仅本次运行可用。记住后由系统凭据库保存，每次仍需对方确认。"
            },
            13.,
            p.sub,
        );
        if self.ui.history.entries.is_empty() {
            centered(ui, ui.max_rect(), "暂无连接记录", 16., p.sub);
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
                        .hint_text("添加设备备注")
                        .char_limit(36)
                        .font(FontId::proportional(15.)),
                );
                dirty |= edit.changed();
                label(
                    ui,
                    16.,
                    59.,
                    format!(
                        "节点 {} · {}",
                        e.fingerprint,
                        if e.saved {
                            "已记住"
                        } else if e.ticket.is_some() {
                            "仅本次"
                        } else {
                            "需更新"
                        }
                    ),
                    13.,
                    p.sub,
                );
                label(ui, 16., 84., &e.timestamp, 12., p.sub);
                if button(ui, rect(ui, w - 219., 12., 94., 32.), "连接", BLUE) {
                    request = Some((i, Action::Connect));
                }
                let update_rect = rect(ui, w - 114., 12., 102., 32.);
                if hit(ui, update_rect, "update")
                    .on_hover_text("从剪贴板读取同一设备的新码并连接")
                    .clicked()
                {
                    update = Some(i);
                }
                centered(ui, update_rect, "粘贴更新并连", 13., p.accent);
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
                    centered(ui, b, if e.saved { "忘记" } else { "记住" }, 14., p.accent);
                }
                if tool(
                    ui,
                    rect(ui, w - 78., 57., 32., 32.),
                    "删除记录和凭据",
                    Icon::Trash,
                    RED,
                ) {
                    request = Some((i, Action::Remove));
                }
            }
        });
        if dirty && self.ui.history.save().is_err() {
            self.ui.notify("保存失败，请检查权限或移除备注中的连接码");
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
                _ => self.ui.notify("连接码无效或设备不匹配，请重新复制"),
            }
        }
    }
}
