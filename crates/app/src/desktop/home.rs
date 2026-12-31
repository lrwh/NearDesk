use super::*;
use crate::permissions::{Pane, Permissions};

impl Desktop {
    pub(super) fn home(&mut self, ui: &mut Ui, t: &SessionTelemetry, p: &Palette) {
        let w = ui.max_rect().width();
        let h = ui.max_rect().height();
        let sharing = self.session.is_some() && self.ui.host;
        let live = sharing && t.state == Status::Connected;
        title(ui, 0., 16., "允许控制本设备", 20., p.text);
        if switch(ui, rect(ui, 160., 4., 44., 24.), "share", sharing) {
            if sharing {
                self.stop(ui.ctx())
            } else if self.session.is_none() {
                self.start(Mode::Host, ui.ctx())
            }
        }
        let status = if !sharing {
            "未开启共享"
        } else if live {
            if t.control {
                "正在被远程控制"
            } else {
                "仅查看共享中"
            }
        } else if t.ticket.is_none() {
            "正在生成连接码"
        } else {
            "等待连接 · 接入需手动确认"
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
        label(ui, 20., 79., "本机连接码", 13., p.sub);
        label(ui, split + 20., 79., "本机节点指纹 (NodeId)", 13., p.sub);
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
                    .map_or("身份不可用", |id| id.fingerprint.as_str())
            },
            17.,
            p.text,
        );
        label(ui, split + 20., ch + 26., "仅发给信任的人", 12., p.sub);
        let revoke = rect(ui, split - 121., 65., 112., 28.);
        let action = hit(ui, revoke, "revoke")
            .on_hover_text("撤销所有旧码并断开当前共享，地址自动更新不会撤销旧码");
        if action.hovered() {
            fill(ui, revoke, 6., p.tint);
        }
        centered(
            ui,
            revoke,
            if live {
                "断开并作废旧码"
            } else {
                "刷新并作废旧码"
            },
            13.,
            p.accent,
        );
        if action.clicked() {
            self.refresh_code(ui);
            return;
        }
        if sharing && let Some(ticket) = &t.ticket {
            label(ui, 135., ch + 26., "地址更新不撤销旧码", 12., p.sub);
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
                    "查看完整连接码",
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
                        "已复制"
                    } else {
                        "复制连接码"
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
                                "已复制（仅中继模式，请等待中继连接后再使用）"
                            } else {
                                "已复制（暂未连上中继，仅限同局域网，跨 4G 请稍候或配置自定义中继）"
                            });
                        }
                    } else {
                        self.ui.notify("无法写入系统剪贴板")
                    }
                }
                if self.ui.reveal && t.pending.is_none() {
                    Modal::new("reveal".into())
                        .frame(Frame::NONE.fill(p.bg).inner_margin(22).corner_radius(14.))
                        .show(ui.ctx(), |ui| {
                            ui.set_width(430.);
                            ui.heading("私有连接码");
                            ui.add_space(10.);
                            ScrollArea::vertical().max_height(260.).show(ui, |ui| {
                                ui.add(Label::new(RichText::new(ticket).monospace()).wrap());
                            });
                            ui.add_space(14.);
                            let (_, r) = ui.allocate_space(vec2(430., 34.));
                            if tool(ui, r, "隐藏完整连接码", Icon::Hide, p.accent)
                                || ui.ctx().input(|i| i.key_pressed(Key::Escape))
                            {
                                self.ui.reveal = false
                            }
                        });
                }
            } else {
                label(ui, 20., ch + 26., "刷新将断开连接", 12., p.sub);
            }
        } else {
            label(
                ui,
                20.,
                y + 4.,
                if sharing {
                    "正在初始化网络…"
                } else {
                    "打开上方开关即可开始监听"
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
                "（连接码将保持不变，可随时点击刷新作废旧码）",
                12.,
                p.sub,
            );
        }
        if check(
            ui,
            ch + 76.,
            "允许双向同步新剪贴板文本 (1 MiB)",
            self.ui.clipboard,
            p,
        ) {
            self.toggle_clipboard()
        }
        if sharing {
            let (label_text, color) = if !t.relay_enabled {
                ("仅直连 · 局域网模式", p.sub)
            } else if t.relay_ready {
                ("已连中继 · 支持跨公网/4G", p.ok)
            } else {
                let amber = if self.ui.dark {
                    Color32::from_rgb(255, 201, 75)
                } else {
                    Color32::from_rgb(171, 109, 0)
                };
                (
                    if t.relay_only {
                        "等待中继 · 暂不可连接"
                    } else {
                        "等待中继 · 当前仅限局域网"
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
        title(ui, 0., lower + 12., "远程控制设备", 20., p.text);
        let (mode, ready) = if self.opts.no_relay {
            ("仅直连", "仅直连模式")
        } else if self
            .opts
            .relay_url
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            ("自定义中继", "已配置自定义中继")
        } else {
            ("自动选择", "已准备好连接")
        };
        icon(
            ui,
            Icon::Shield,
            rect(ui, w - 209., lower + 2., 20., 20.).center(),
            18.,
            p.ok,
        );
        label(
            ui,
            w - 185.,
            lower + 12.,
            format!("{ready} · 端到端加密"),
            13.,
            p.ok,
        );
        let iy = lower + 46.;
        let r = rect(ui, 0., iy, w - 140., 44.);
        let edit = ui.put(
            r.shrink2(vec2(12., 3.)).with_max_x(r.right() - 72.),
            TextEdit::singleline(&mut self.opts.ticket)
                .password(true)
                .hint_text("粘贴对方发来的 NearDesk 连接码 (ra3:...)")
                .font(FontId::proportional(14.))
                .vertical_align(Align::Center)
                .frame(Frame::NONE),
        );
        outline(ui, r, 10., if edit.has_focus() { BLUE } else { p.edge });
        if tool(
            ui,
            rect(ui, w - 180., iy + 5., 34., 34.),
            "粘贴",
            Icon::Paste,
            p.accent,
        ) {
            match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                Ok(text) => self.opts.ticket = text.trim().to_owned(),
                Err(_) => self.ui.notify("剪贴板中没有可用文本"),
            }
        }
        if !self.opts.ticket.is_empty()
            && tool(
                ui,
                rect(ui, w - 214., iy + 5., 32., 34.),
                "清空",
                Icon::Clear,
                p.sub,
            )
        {
            self.opts.ticket.clear()
        }
        let connect = rect(ui, w - 128., iy, 128., 44.);
        if !self.can_dial() {
            fill(ui, connect, 10., BLUE.gamma_multiply(0.42));
            centered(ui, connect, "连接", 16., WHITE);
            if sharing && self.session.as_ref().is_some_and(|s| !s.can_suspend()) {
                ui.interact(connect, ui.id().with("busy"), Sense::hover())
                    .on_hover_text("有接入请求或正在共享，请先结束当前连接");
            }
        } else if button(ui, connect, "连接", BLUE)
            || (edit.lost_focus() && ui.ctx().input(|i| i.key_pressed(Key::Enter)))
        {
            self.start(Mode::Client, ui.ctx())
        }
        if check(
            ui,
            iy + 68.,
            "跨系统自动映射 Cmd ↔ Ctrl",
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
            (Icon::Network, "中继与网络", mode.to_owned()),
            (
                Icon::Clock,
                "最近连接",
                format!("{} 台设备", self.ui.history.entries.len()),
            ),
            (
                Icon::Clip,
                "剪贴板与安全",
                if !self.ui.clipboard {
                    "已关闭"
                } else if live && t.sync_epoch().is_none() {
                    "同步已暂停"
                } else {
                    "已开启"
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
        fill(ui, rect(ui, 0., y, w, 76.), 10., p.card);
        let access = |granted| {
            if granted {
                ("已授权", p.ok)
            } else {
                ("未授权", RED)
            }
        };
        for (x, name, granted, action, pane) in [
            (
                12.,
                "录屏与系统录音",
                status.screen,
                "打开录屏设置",
                Pane::Screen,
            ),
            (
                w * 0.42,
                "辅助功能",
                status.accessibility,
                "打开辅助功能设置",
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
                self.ui.notify("无法打开系统设置，请手动前往隐私与安全性");
            }
        }
        if button(ui, rect(ui, w - 104., y + 9., 92., 32.), "重新检测", BLUE) {
            self.permissions = Permissions::detect();
            if self.permissions.is_some_and(|s| !s.missing()) {
                self.ui.notify("权限已就绪，录屏授权后请重启 NearDesk");
            }
        }
        label(
            ui,
            12.,
            y + 60.,
            "授权录屏后请重启应用。重装后仍缺权限，请先点减号移除旧条目再点上方入口重新授权。",
            12.,
            p.sub,
        );
    }
}
