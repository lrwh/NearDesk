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
            ("流畅", Quality::Balanced),
            ("高清 · 推荐", Quality::Hd),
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
    pub(super) fn history(&mut self, ui: &mut Ui, p: &Palette) {
        title(ui, 0., 16., "最近连接", 22., p.text);
        label(
            ui,
            0.,
            51.,
            "仅记录成功连接的设备，重启后需要更新连接码",
            13.,
            p.sub,
        );
        if self.ui.history.entries.is_empty() {
            let r = ui.max_rect();
            icon(ui, Icon::Clock, r.center() - vec2(0., 26.), 46., p.accent);
            centered(ui, r.translate(vec2(0., 28.)), "暂无连接记录", 16., p.sub);
            return;
        }
        let bounds = ui.max_rect();
        let mut list =
            ui.new_child(UiBuilder::new().max_rect(bounds.with_min_y(bounds.top() + 78.)));
        let mut remove = None;
        let mut dirty = false;
        let mut refill = None;
        ScrollArea::vertical().show(&mut list, |ui| {
            for (i, e) in self.ui.history.entries.iter_mut().enumerate() {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 98.), Sense::hover());
                let ui = &mut ui.new_child(UiBuilder::new().max_rect(r).id_salt(i));
                let w = r.width();
                fill(ui, r, 12., p.card);
                let edit = ui.put(
                    rect(ui, 15., 12., w - 180., 30.),
                    TextEdit::singleline(&mut e.alias)
                        .hint_text("添加设备备注")
                        .char_limit(36)
                        .font(FontId::proportional(15.)),
                );
                dirty |= edit.changed();
                label(
                    ui,
                    16.,
                    65.,
                    format!("ra3:…  节点 {}    ·    {}", e.fingerprint, e.timestamp),
                    13.,
                    p.sub,
                );
                if button(
                    ui,
                    rect(ui, w - 146., 15., 92., 32.),
                    if e.ticket.is_some() {
                        "回填"
                    } else {
                        "更新码"
                    },
                    BLUE,
                ) {
                    refill = Some(e.ticket.clone())
                }
                if tool(
                    ui,
                    rect(ui, w - 46., 15., 32., 32.),
                    "删除记录",
                    Icon::Trash,
                    RED,
                ) {
                    remove = Some(i)
                }
            }
        });
        if let Some(i) = remove {
            self.ui.history.entries.remove(i);
            dirty = true
        }
        if dirty && self.ui.history.save().is_err() {
            self.ui
                .notify("无法保存记录，请检查目录权限或移除备注中的连接码")
        }
        if let Some(ticket) = refill {
            self.ui.page = Page::Home;
            if ticket.is_none() {
                self.ui.notify("请向对方索取新的连接码并粘贴")
            }
            self.opts.ticket = ticket.unwrap_or_default();
        }
    }
}
