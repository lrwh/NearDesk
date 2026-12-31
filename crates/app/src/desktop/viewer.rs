use super::*;
use crate::session::Quality;

impl Quality {
    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Balanced => lang.text(Msg::Smooth),
            Self::Hd => lang.text(Msg::Hd),
            Self::Ultra => lang.text(Msg::Ultra),
        }
    }
}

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
        let input_ready = ui.input(|i| self.ui.connection.allow_input(i));
        let lang = self.ui.language;
        ui.ctx().set_cursor_icon(CursorIcon::Default);
        let w = ui.max_rect().width();
        let backend = |name: &'static str| {
            if name.is_empty() {
                lang.text(Msg::First)
            } else {
                name
            }
        };
        let rtt = t
            .rtt_ms
            .map_or_else(|| "—".to_string(), |x| format!("{x:.1}"));
        let path = match t.path_kind {
            ConnectionPathKind::Direct => "P2P",
            ConnectionPathKind::Relay => lang.text(Msg::Relay),
            ConnectionPathKind::Unknown => lang.text(Msg::Detecting),
        };
        let metrics = if self.view.size.0 == 0 {
            lang.text(Msg::First).to_owned()
        } else if w < 880. {
            self.view.status(lang)
        } else {
            format!(
                "{}  {path}  {rtt} ms  {:.0} FPS",
                self.view.status(lang),
                t.fps
            )
        };
        ui.ctx().input(|i| {
            for event in &i.events {
                if let Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } = event
                    && i.focused
                    && crate::view::shortcut(*key)
                {
                    self.view.adjust(*key);
                }
            }
        });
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
                    if t.control {
                        lang.text(Msg::Control)
                    } else {
                        lang.text(Msg::View)
                    },
                    p.accent,
                    p.tint,
                );
                if tool(
                    ui,
                    rect(ui, 94., 5., 32., 32.),
                    lang.text(Msg::Select),
                    Icon::Screen,
                    p.sub,
                ) {
                    self.ui.panel.toggle(PanelKind::Displays);
                }
                let sync = if t.sync_epoch().is_some() {
                    lang.text(Msg::SyncOn)
                } else if t.clipboard {
                    lang.text(Msg::SyncPaused)
                } else {
                    lang.text(Msg::SyncOff)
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
                let a = hit(ui, mapping, "mapping").on_hover_text(lang.text(Msg::ToggleMapping));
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
                    lang.text(Msg::RefreshFrame),
                    Icon::Refresh,
                    p.sub,
                ) {
                    self.session
                        .as_ref()
                        .unwrap()
                        .request_keyframe(KeyframeReason::Manual);
                    self.ui.notify(Msg::Requested)
                }
                let quality = rect(ui, 310., 7., 92., 28.);
                let a = hit(ui, quality, "quality").on_hover_text(lang.text(Msg::ToggleQuality));
                let open = self.ui.panel == PanelKind::Quality;
                fill(
                    ui,
                    quality,
                    14.,
                    if open || a.hovered() { p.tint } else { p.card },
                );
                centered(
                    ui,
                    quality.shrink2(vec2(9., 0.)).translate(vec2(-7., 0.)),
                    self.ui.quality.label(lang),
                    13.,
                    p.accent,
                );
                icon(
                    ui,
                    if open { Icon::Collapse } else { Icon::Expand },
                    quality.right_center() - vec2(14., 0.),
                    14.,
                    p.accent,
                );
                if a.clicked() {
                    self.ui.panel.toggle(PanelKind::Quality);
                }
                let stats = rect(
                    ui,
                    w - 135. - (w - 546.).min(360.),
                    7.,
                    (w - 546.).min(360.),
                    28.,
                );
                let a = hit(ui, stats, "stats").on_hover_text(lang.text(Msg::ToggleStats));
                fill(
                    ui,
                    stats,
                    14.,
                    if a.hovered() || self.ui.panel == PanelKind::Diagnostics {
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
                    self.ui.panel.toggle(PanelKind::Diagnostics);
                }
                if tool(
                    ui,
                    rect(ui, w - 128., 5., 32., 32.),
                    lang.text(Msg::Fullscreen),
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
                centered(ui, r, lang.text(Msg::End), 13., WHITE);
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
        let overlay = if self.ui.panel == PanelKind::Diagnostics {
            let panel = Rect::from_min_size(
                ui.max_rect().right_top() + vec2(-348., 52.),
                vec2(336., 376.),
            );
            Some(panel)
        } else if self.ui.panel == PanelKind::Quality {
            Some(Rect::from_min_size(
                ui.max_rect().min + vec2(210., 52.),
                vec2(296., 420.),
            ))
        } else if self.ui.panel == PanelKind::Displays {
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
            Rect::from_min_max(
                pos2(f32::NEG_INFINITY, f32::NEG_INFINITY),
                pos2(f32::INFINITY, ui.max_rect().top() + 42.),
            ),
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
                        self.view.rendered = Some(f.seq);
                        render::Video::upload(&mut self.video, state, &f)
                    }
                    if self
                        .view
                        .observe_display(t.selected, t.last_idr, self.view.rendered)
                    {
                        active.request_keyframe(KeyframeReason::Manual);
                    }
                    if let Some(video) = &self.video {
                        let area = ui.available_rect_before_wrap();
                        if self.view.dragging {
                            ui.ctx().input(|i| {
                                let allowed =
                                    |pos| crate::input_map::in_video(area, &overlays, pos);
                                if i.focused
                                    && i.pointer.primary_down()
                                    && i.pointer.press_origin().is_some_and(allowed)
                                    && i.pointer.hover_pos().is_some_and(allowed)
                                {
                                    self.view.pan += i.pointer.delta();
                                }
                            });
                            ui.ctx().set_cursor_icon(CursorIcon::Grab);
                        }
                        let rect = video.paint(ui, &state.queue, self.ui.cas, &mut self.view);
                        let forward = input_ready
                            && t.control
                            && !self.view.dragging
                            && self.view.waiting.is_none()
                            && active.display_id() == t.selected;
                        if fresh {
                            self.render.count += 1;
                            self.render.ms = now.elapsed().as_secs_f32() * 1000.;
                        }
                        let pointer = ui
                            .ctx()
                            .input(|i| i.pointer.hover_pos().filter(|_| i.focused));
                        if hide_cursor(
                            self.ui.hide_cursor,
                            forward,
                            t.embedded_cursor,
                            rect,
                            &overlays,
                            pointer,
                        ) {
                            ui.ctx().set_cursor_icon(CursorIcon::None);
                        }
                        if forward {
                            ui.ctx().input(|i| {
                                self.input.forward(i, rect, active, &overlays, t.selected)
                            });
                        } else if t.control {
                            self.input.release(active);
                        }
                    } else {
                        centered(ui, ui.max_rect(), lang.text(Msg::WaitingVideo), 16., WHITE)
                    }
                }
                if let Some(r) = overlay {
                    let ui = &mut ui.new_child(UiBuilder::new().max_rect(r));
                    fill(ui, r, 12., p.bg);
                    outline(ui, r, 12., p.line);
                    if self.ui.panel == PanelKind::Quality {
                        title(ui, 17., 23., lang.text(Msg::Quality), 16., p.text);
                        if tool(
                            ui,
                            rect(ui, 255., 8., 30., 30.),
                            lang.text(Msg::CloseQuality),
                            Icon::Clear,
                            p.sub,
                        ) {
                            self.ui.panel = PanelKind::Closed;
                        }
                        for (i, q) in [Quality::Balanced, Quality::Hd, Quality::Ultra]
                            .into_iter()
                            .enumerate()
                        {
                            let row = rect(ui, 10., 46. + i as f32 * 44., 276., 40.);
                            let a = hit(ui, row, q.label(lang));
                            let selected = self.ui.quality == q;
                            if selected || a.hovered() {
                                fill(ui, row, 8., p.tint);
                            }
                            let c = if selected { p.accent } else { p.sub };
                            let center = row.left_center() + vec2(17., 0.);
                            ui.painter().circle_stroke(center, 7., Stroke::new(1.5, c));
                            if selected {
                                ui.painter().circle_filled(center, 4., c);
                            }
                            let y = row.center().y - r.top();
                            label(
                                ui,
                                42.,
                                y,
                                q.label(lang),
                                14.,
                                if selected { p.accent } else { p.text },
                            );
                            let (w, h, kbps) = q.limits();
                            let size = if q == Quality::Ultra {
                                "4K".into()
                            } else {
                                format!("{w}×{h}")
                            };
                            label(
                                ui,
                                122.,
                                y,
                                format!("{size} · {} Mbps", kbps / 1000),
                                13.,
                                c,
                            );
                            if a.clicked() && !selected {
                                if active.set_quality(q) {
                                    self.ui.quality = q;
                                    self.ui.notify(Msg::QualityRequested);
                                } else {
                                    self.ui.notify(Msg::QualityFailed);
                                }
                            }
                        }
                        fill(ui, rect(ui, 16., 183., 264., 1.), 0., p.line);
                        label(ui, 17., 207., lang.text(Msg::Sharpen), 14., p.text);
                        if switch(
                            ui,
                            rect(ui, 235., 195., 44., 24.),
                            "quality_cas",
                            self.ui.cas,
                        ) {
                            self.ui.cas = !self.ui.cas;
                        }
                        fill(ui, rect(ui, 16., 229., 264., 1.), 0., p.line);
                        label(ui, 17., 250., self.view.status(lang), 14., p.text);
                        for (idx, (name, key)) in [
                            (lang.text(Msg::FitKey), Key::F6),
                            (lang.text(Msg::PixelKey), Key::F7),
                            ("−  F8", Key::F8),
                            ("+  F9", Key::F9),
                            (lang.text(Msg::PanKey), Key::F10),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let (x, y, width) = match idx {
                                0 => (16., 269., 128.),
                                1 => (152., 269., 128.),
                                2 => (16., 311., 59.),
                                3 => (83., 311., 61.),
                                _ => (152., 311., 128.),
                            };
                            let b = rect(ui, x, y, width, 34.);
                            let a = hit(ui, b, name);
                            let selected = match key {
                                Key::F6 => self.view.zoom.is_none(),
                                Key::F7 => self.view.zoom == Some(1.),
                                Key::F10 => self.view.dragging,
                                _ => false,
                            };
                            fill(
                                ui,
                                b,
                                7.,
                                if selected {
                                    BLUE
                                } else if a.hovered() {
                                    p.tint
                                } else {
                                    p.card
                                },
                            );
                            centered(ui, b, name, 13., if selected { WHITE } else { p.accent });
                            if a.clicked() {
                                self.view.adjust(key);
                                ui.ctx().request_repaint();
                            }
                        }
                        label(
                            ui,
                            17.,
                            361.,
                            if self.view.dragging {
                                lang.text(Msg::Panning)
                            } else {
                                lang.text(Msg::ZoomRange)
                            },
                            12.,
                            p.sub,
                        );
                        self.ui.language_picker(ui, p, 66., 378.);
                    } else if self.ui.panel == PanelKind::Diagnostics {
                        title(ui, 17., 24., lang.text(Msg::Diagnostics), 16., p.text);
                        if tool(
                            ui,
                            rect(ui, 295., 9., 30., 30.),
                            lang.text(Msg::CloseStats),
                            Icon::Clear,
                            p.sub,
                        ) {
                            self.ui.panel = PanelKind::Closed
                        }
                        for (i, line) in [
                            format!(
                                "{} × {}    {}    {}",
                                t.width, t.height, t.codec, t.pixel_format
                            ),
                            lang.traffic(
                                t.sent_bytes as f32 / 1024.,
                                t.received_video as f32 / 1024.,
                            ),
                            lang.rate(t.kbps, &rtt),
                            lang.timing(t.encode_ms, t.decode_ms),
                            lang.render(self.render.fps, self.render.ms),
                            lang.drops(t.dropped_stale_frames, t.skipped),
                            lang.decoder(
                                backend(t.decoder),
                                if t.decoder_fallback {
                                    lang.text(Msg::Fallback)
                                } else {
                                    ""
                                },
                            ),
                            lang.overwritten(self.latest.overwritten_count()),
                            lang.initial(backend(t.first_decoder)),
                            lang.errors(lang.text(t.decode_note), t.decode_errors, t.retries),
                        ]
                        .iter()
                        .enumerate()
                        {
                            label(ui, 17., 57. + i as f32 * 26., line, 14., p.text);
                        }
                        label(ui, 17., 332., lang.text(Msg::Sharpen), 14., p.text);
                        if switch(ui, rect(ui, 274., 320., 44., 24.), "live_cas", self.ui.cas) {
                            self.ui.cas = !self.ui.cas;
                        }
                    } else {
                        let mut list = ui.new_child(UiBuilder::new().max_rect(r.shrink(12.)));
                        ScrollArea::vertical().show(&mut list, |ui| {
                            if t.displays.is_empty() {
                                ui.label(lang.text(Msg::Loading));
                            }
                            for (i, (id, _)) in t.displays.iter().enumerate() {
                                if ui
                                    .selectable_label(t.selected == *id, lang.display(i + 1))
                                    .clicked()
                                {
                                    if t.selected != *id || self.view.waiting.is_some() {
                                        self.input.release(active);
                                        self.view.switch(*id);
                                        active.select_display(*id)
                                    }
                                    self.ui.panel = PanelKind::Closed;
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
