use super::*;
use crate::{KeyframeReason, render};
use neardesk_transport::ConnectionPathKind;

fn hide_cursor(
    enabled: bool,
    control: bool,
    embedded: bool,
    video: Rect,
    overlays: &[Rect],
    pointer: Option<Pos2>,
) -> bool {
    enabled
        && control
        && embedded
        && pointer.is_some_and(|pos| crate::input_map::in_video(video, overlays, pos))
}

impl Desktop {
    pub(super) fn viewer(
        &mut self,
        ui: &mut Ui,
        frame: &mut eframe::Frame,
        t: &SessionTelemetry,
        p: &Palette,
    ) {
        ui.ctx().set_cursor_icon(CursorIcon::Default);
        let w = ui.max_rect().width();
        let rtt = t
            .rtt_ms
            .map_or_else(|| "—".to_string(), |x| format!("{x:.1}"));
        let path = match t.path_kind {
            ConnectionPathKind::Direct => "P2P",
            ConnectionPathKind::Relay => "Relay",
            ConnectionPathKind::Unknown => "检测中",
        };
        let metrics = format!(
            "{path}   RTT {rtt} ms   {:.0} FPS   {}  {}",
            t.fps, t.codec, t.pixel_format
        );
        let mut disconnect = false;
        Panel::top("toolbar")
            .exact_size(42.)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(p.bg))
            .show(ui, |ui| {
                pill(
                    ui,
                    rect(ui, 10., 8., 76., 26.),
                    if t.control { "控制中" } else { "仅查看" },
                    p.accent,
                    p.tint,
                );
                if tool(
                    ui,
                    rect(ui, 94., 5., 32., 32.),
                    "选择显示器",
                    Icon::Screen,
                    p.sub,
                ) {
                    self.ui.displays = !self.ui.displays;
                    self.ui.diagnostics = false;
                }
                let sync = if t.sync_epoch().is_some() {
                    "剪贴板同步中，点击关闭"
                } else if t.clipboard {
                    "同步暂停，点击关闭"
                } else {
                    "启用剪贴板同步"
                };
                if tool(
                    ui,
                    rect(ui, 132., 5., 32., 32.),
                    sync,
                    Icon::Clip,
                    if t.clipboard { p.accent } else { p.sub },
                ) {
                    self.toggle_clipboard()
                }
                let mapping = rect(ui, 170., 7., 96., 28.);
                let a = hit(ui, mapping, "mapping").on_hover_text("切换 Cmd 与 Ctrl 映射");
                if t.mapping || a.hovered() {
                    fill(ui, mapping, 7., p.tint)
                }
                centered(
                    ui,
                    mapping,
                    "Cmd ↔ Ctrl",
                    13.,
                    if t.mapping { p.accent } else { p.sub },
                );
                if a.clicked() {
                    self.session.as_ref().unwrap().set_mapping(!t.mapping);
                    self.input = Default::default()
                }
                if tool(
                    ui,
                    rect(ui, 272., 5., 32., 32.),
                    "刷新画面（请求关键帧）",
                    Icon::Refresh,
                    p.sub,
                ) {
                    self.session
                        .as_ref()
                        .unwrap()
                        .request_keyframe(KeyframeReason::Manual);
                    self.ui.notify("已请求关键帧")
                }
                let stats = rect(
                    ui,
                    w - 135. - (w - 450.).min(360.),
                    7.,
                    (w - 450.).min(360.),
                    28.,
                );
                let a = hit(ui, stats, "stats").on_hover_text("展开或收起性能诊断");
                fill(
                    ui,
                    stats,
                    14.,
                    if a.hovered() || self.ui.diagnostics {
                        p.tint
                    } else {
                        p.card
                    },
                );
                centered(
                    ui,
                    stats,
                    &metrics,
                    if stats.width() < 330. { 12. } else { 13. },
                    p.text,
                );
                if a.clicked() {
                    self.ui.diagnostics = !self.ui.diagnostics;
                    self.ui.displays = false
                }
                if tool(
                    ui,
                    rect(ui, w - 128., 5., 32., 32.),
                    "切换全屏",
                    Icon::Full,
                    p.sub,
                ) {
                    let full = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
                    ui.ctx()
                        .send_viewport_cmd(ViewportCommand::Fullscreen(!full))
                }
                let r = rect(ui, w - 88., 6., 80., 30.);
                let a = hit(ui, r, "disconnect");
                fill(
                    ui,
                    r,
                    8.,
                    if a.hovered() {
                        Color32::from_rgb(211, 44, 44)
                    } else {
                        RED
                    },
                );
                icon(ui, Icon::Exit, r.left_center() + vec2(17., 0.), 16., WHITE);
                label(ui, w - 55., 21., "断开", 14., WHITE);
                disconnect = a.clicked();
            });
        if disconnect {
            self.stop(ui.ctx());
            return;
        }
        let notice = self.notice(ui);
        let active = self.session.as_ref().unwrap();
        if !t.control || self.input_epoch != t.host_epoch {
            self.input_epoch = t.host_epoch;
            self.input = Default::default()
        }
        let overlay = if self.ui.diagnostics {
            let panel = Rect::from_min_size(
                ui.max_rect().right_top() + vec2(-348., 52.),
                vec2(336., 302.),
            );
            Some(panel)
        } else if self.ui.displays {
            Some(Rect::from_min_size(
                ui.max_rect().min + vec2(90., 52.),
                vec2(256., (t.displays.len().max(1) as f32 * 36. + 24.).min(390.)),
            ))
        } else {
            None
        };
        let overlays = [
            overlay.unwrap_or(Rect::NOTHING),
            notice.unwrap_or(Rect::NOTHING),
        ];
        self.render.tick();
        CentralPanel::no_frame()
            .frame(Frame::NONE.fill(Color32::BLACK))
            .show(ui, |ui| {
                if let Some(state) = frame.wgpu_render_state() {
                    let now = Instant::now();
                    let mut fresh = false;
                    if let Some((_, f)) = self.latest.take_latest() {
                        fresh = true;
                        render::Video::upload(&mut self.video, state, &f)
                    }
                    if let Some(video) = &self.video {
                        let rect = video.paint(ui, &state.queue, self.ui.cas);
                        if fresh {
                            self.render.count += 1;
                            self.render.ms = now.elapsed().as_secs_f32() * 1000.;
                        }
                        let pointer = ui
                            .ctx()
                            .input(|i| i.pointer.hover_pos().filter(|_| i.focused));
                        if hide_cursor(
                            self.ui.hide_cursor,
                            t.control,
                            t.embedded_cursor,
                            rect,
                            &overlays,
                            pointer,
                        ) {
                            ui.ctx().set_cursor_icon(CursorIcon::None);
                        }
                        if t.control {
                            ui.ctx()
                                .input(|i| self.input.forward(i, rect, active, &overlays));
                        }
                    } else {
                        centered(ui, ui.max_rect(), "正在等待首帧…", 16., WHITE)
                    }
                }
                if let Some(r) = overlay {
                    let ui = &mut ui.new_child(UiBuilder::new().max_rect(r));
                    fill(ui, r, 12., p.bg);
                    outline(ui, r, 12., p.line);
                    if self.ui.diagnostics {
                        title(ui, 17., 24., "性能诊断", 16., p.text);
                        if tool(
                            ui,
                            rect(ui, 295., 9., 30., 30.),
                            "关闭诊断",
                            Icon::Clear,
                            p.sub,
                        ) {
                            self.ui.diagnostics = false
                        }
                        for (i, line) in [
                            format!(
                                "{} × {}    {}    {}",
                                t.width, t.height, t.codec, t.pixel_format
                            ),
                            format!(
                                "TX {:.1} KiB     RX 视频 {:.1} KiB",
                                t.sent_bytes as f32 / 1024.,
                                t.received_video as f32 / 1024.
                            ),
                            format!("接收码率 {:.0} kbps    RTT {rtt} ms", t.kbps),
                            format!("编码 {:.2} ms    解码 {:.2} ms", t.encode_ms, t.decode_ms),
                            format!(
                                "渲染 {:.1} FPS    upload+submit {:.2} ms",
                                self.render.fps, self.render.ms
                            ),
                            format!(
                                "过期 stale {}     跳过 skipped {}",
                                t.dropped_stale_frames, t.skipped
                            ),
                            format!(
                                "本地解码  {}{}",
                                t.decoder,
                                if t.decoder_fallback {
                                    "（已回退）"
                                } else {
                                    ""
                                }
                            ),
                            format!("覆盖 overwritten {}", self.latest.overwritten_count()),
                        ]
                        .iter()
                        .enumerate()
                        {
                            label(ui, 17., 57. + i as f32 * 26., line, 14., p.text);
                        }
                        label(ui, 17., 274., "文字锐化增强 (CAS)", 14., p.text);
                        if switch(ui, rect(ui, 274., 262., 44., 24.), "live_cas", self.ui.cas) {
                            self.ui.cas = !self.ui.cas;
                        }
                    } else {
                        let mut list = ui.new_child(UiBuilder::new().max_rect(r.shrink(12.)));
                        ScrollArea::vertical().show(&mut list, |ui| {
                            if t.displays.is_empty() {
                                ui.label("正在获取显示器列表");
                            }
                            for (i, (id, _)) in t.displays.iter().enumerate() {
                                if ui
                                    .selectable_label(
                                        t.selected == *id,
                                        format!("显示器 {}", i + 1),
                                    )
                                    .clicked()
                                {
                                    if t.selected != *id {
                                        active.send_input(
                                            neardesk_protocol::InputEvent::ReleaseAllModifiers,
                                        );
                                        self.input = Default::default();
                                        active.select_display(*id)
                                    }
                                    self.ui.displays = false;
                                }
                            }
                        });
                    }
                }
            });
    }
}

#[test]
fn cursor_requires_remote_control_and_unobstructed_video() {
    let region = Rect::from_min_size(pos2(0., 42.), vec2(1000., 1000.));
    let video = crate::input_map::fit_video_rect(region, 1920, 1200);
    let menu = Rect::from_min_size(video.min, vec2(200., 100.));
    let hide = |enabled, control, embedded, pos| {
        hide_cursor(enabled, control, embedded, video, &[menu], pos)
    };
    let center = Some(video.center());
    assert!(hide(true, true, true, center));
    assert!(!hide(false, true, true, center));
    assert!(!hide(true, false, true, center));
    assert!(!hide(true, true, false, center));
    for pos in [
        None,
        Some(pos2(10., 15.)),
        Some(region.min),
        Some(menu.center()),
    ] {
        assert!(!hide(true, true, true, pos));
    }
}
