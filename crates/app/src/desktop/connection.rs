use super::*;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Screen {
    map: Option<(Rect, Arc<Mesh>)>,
    progress: f32,
    input_ready: bool,
}

impl Screen {
    // The transition frame and releases of held local keys belong to the waiting page.
    pub(super) fn allow_input(&mut self, i: &InputState) -> bool {
        let ready = self.input_ready;
        self.input_ready |=
            i.keys_down.is_empty() && i.modifiers.is_none() && !i.pointer.any_down();
        ready
    }
}

fn stage(state: &Status, generation: u64) -> Option<(Msg, Msg, f32)> {
    // These are positions along the route, not estimates of time remaining.
    match state {
        Status::Connecting => Some((Msg::Connecting, Msg::Securing, 0.17)),
        Status::SendingRequest => Some((Msg::Sending, Msg::Secured, 0.42)),
        Status::VerifyingPassword => Some((Msg::VerifyingPassword, Msg::Secured, 0.66)),
        Status::AwaitingApproval => Some((Msg::Waiting, Msg::Secured, 0.66)),
        Status::Connected if generation == 0 => Some((Msg::WaitingVideo, Msg::Secured, 0.91)),
        _ => None,
    }
}

impl Desktop {
    pub(super) fn connection_page(
        &mut self,
        ui: &mut Ui,
        t: &SessionTelemetry,
        p: &Palette,
    ) -> bool {
        let lang = self.ui.language;
        let dark = self.ui.dark;
        let cancel = lang.text(Msg::Cancel);
        // Input belongs to the page the user saw, even if decoding just finished.
        let action = hit(ui, cancel_rect(ui.max_rect()), cancel);
        if action.clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            self.stop(ui.ctx());
            return true;
        }
        let Some((heading, security, target)) = stage(&t.state, self.latest.generation()) else {
            self.ui.connection = Default::default();
            return false;
        };
        let screen = &mut self.ui.connection;
        let bg = if dark {
            p.bg
        } else {
            Color32::from_rgb(246, 249, 254)
        };
        CentralPanel::no_frame()
            .frame(Frame::NONE.fill(bg))
            .show(ui, |ui| {
                let r = ui.max_rect();
                let painter = ui.painter();
                if screen.map.as_ref().is_none_or(|(bounds, _)| *bounds != r) {
                    screen.map = Some((r, Arc::new(world(r, dark))));
                }
                if let Some((_, map)) = &screen.map {
                    painter.add(Shape::mesh(map.clone()));
                }
                let at = |offset: f32| route_center(r) + vec2(0., offset);
                let size = (r.height() * 0.17).clamp(86., 112.);
                let center = at(-size - 43.);
                let tile = Rect::from_center_size(center, Vec2::splat(size));
                let shadow = epaint::Shadow {
                    offset: [0, 5],
                    blur: 20,
                    spread: 0,
                    color: Color32::from_black_alpha(if dark { 60 } else { 24 }),
                };
                painter.add(shadow.as_shape(tile, 21));
                fill(ui, tile, 21., WHITE);
                icon(ui, Icon::Brand, center, size * 0.56, BLUE);
                let text = |pos, msg, size, color| {
                    painter.text(
                        pos,
                        Align2::CENTER_CENTER,
                        lang.text(msg),
                        FontId::proportional(size),
                        color,
                    )
                };
                text(at(-47.), heading, 22., p.text);
                let (dt, time) = ui.input(|i| (i.stable_dt.min(0.05), i.time as f32));
                screen.progress += (target - screen.progress) * (1. - (-8. * dt).exp());
                route(painter, at(-3.), screen.progress, time, p.tint);
                let status = text(at(32.) + vec2(12., 0.), security, 14., p.sub);
                icon(
                    ui,
                    Icon::Shield,
                    status.left_center() - vec2(16., 0.),
                    18.,
                    p.ok,
                );
                let id = if t.local_id.is_empty() {
                    "…"
                } else {
                    &t.local_id
                };
                let caption = painter.layout_no_wrap(
                    lang.text(Msg::LocalPrint).into(),
                    FontId::proportional(14.),
                    p.sub,
                );
                let value = painter.layout_no_wrap(id.into(), FontId::monospace(16.), p.text);
                let x = at(62.).x - (caption.size().x + 10. + value.size().x) * 0.5;
                painter.galley(
                    pos2(x, at(62.).y - caption.size().y / 2.),
                    caption.clone(),
                    p.sub,
                );
                painter.galley(
                    pos2(x + caption.size().x + 10., at(62.).y - value.size().y / 2.),
                    value,
                    p.text,
                );
                let button = cancel_rect(r);
                fill(ui, button, 9., if action.hovered() { HOVER } else { BLUE });
                centered(ui, button, cancel, 15., WHITE);
                text(
                    r.center_bottom() - vec2(0., 33.),
                    if matches!(t.state, Status::Connected) {
                        Msg::EscapeHint
                    } else if matches!(t.state, Status::VerifyingPassword) {
                        Msg::VerifyPasswordHint
                    } else {
                        Msg::VerifyLocal
                    },
                    14.,
                    p.sub,
                );
            });
        let interval = if target - screen.progress > 0.002 {
            16
        } else {
            40
        };
        ui.ctx()
            .request_repaint_after(Duration::from_millis(interval));
        true
    }
}

fn route_center(r: Rect) -> Pos2 {
    r.center() - vec2(0., ((r.height() - 560.) * 0.28).clamp(0., 100.))
}

fn cancel_rect(r: Rect) -> Rect {
    Rect::from_center_size(route_center(r) + vec2(0., 131.), vec2(172., 44.))
}

fn route(p: &Painter, center: Pos2, progress: f32, time: f32, rail: Color32) {
    let track = Rect::from_center_size(center, vec2(352., 8.));
    p.rect_filled(track, 4., rail);
    let start = track.left_center() + vec2(4., 0.);
    let tip = start + vec2((track.width() - 8.) * progress, 0.);
    let cyan = Color32::from_rgb(0, 203, 208);
    p.circle_filled(start, 4., cyan);
    let mut mesh = Mesh::default();
    for (pt, color) in [(start, cyan), (tip, BLUE)] {
        mesh.colored_vertex(pt - vec2(0., 4.), color);
        mesh.colored_vertex(pt + vec2(0., 4.), color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.add(mesh);
    let pt = |x, y| tip + vec2(x, y);
    let poly = |points, color| p.add(Shape::convex_polygon(points, color, Stroke::NONE));
    poly(
        vec![
            pt(-19. - 2. * (time * 12.).sin(), 0.),
            pt(-7., -3.),
            pt(-7., 3.),
        ],
        Color32::from_rgb(255, 172, 48),
    );
    for side in [-1., 1.] {
        poly(
            vec![
                pt(-10., 9. * side),
                pt(-7., 2. * side),
                pt(3., 3. * side),
                pt(-5., 8. * side),
            ],
            HOVER,
        );
    }
    poly(
        vec![
            pt(-9., -4.),
            pt(1., -6.),
            pt(7., -4.),
            pt(13., 0.),
            pt(7., 4.),
            pt(1., 6.),
            pt(-9., 4.),
        ],
        BLUE,
    );
    p.circle_filled(pt(3., 0.), 3., WHITE);
    p.circle_filled(pt(3., 0.), 1.55, HOVER);
}

// Hand-drawn coastlines in a 120 × 64 grid. Scan each row once per resize,
// then reuse a single mesh (including the soft edges of the dots).
fn world(r: Rect, dark: bool) -> Mesh {
    #[rustfmt::skip]
    const LAND: &[&[(u8,u8)]] = &[
        &[(0,11),(5,6),(11,8),(18,5),(24,7),(23,10),(19,11),(24,15),(27,10),(33,16),(30,18),(25,19),(22,23),(23,26),(20,23),(16,24),(19,27),(23,28),(23,30),(17,28),(13,25),(9,18),(10,14),(6,12),(0,15)],
        &[(16,4),(24,2),(28,6),(23,6)], &[(27,4),(37,1),(44,2),(42,8),(37,10),(34,14),(32,8)],
        &[(22,30),(26,28),(31,30),(33,33),(39,35),(37,41),(33,44),(31,49),(28,52),(27,57),(30,60),(25,58),(24,50),(25,42),(21,36)],
        &[(47,19),(48,15),(50,15),(49,19)], &[(45,10),(49,10),(47,12)],
        &[(50,24),(51,20),(54,19),(56,15),(54,16),(53,13),(60,7),(64,9),(62,13),(67,10),(72,11),(80,6),(86,8),(91,4),(98,7),(108,8),(117,11),(111,13),(107,19),(107,14),(101,16),(99,21),(95,23),(94,26),(90,29),(92,33),(89,35),(85,29),(81,31),(78,36),(75,29),(70,27),(73,31),(67,34),(63,26),(60,23),(56,21),(53,24)],
        &[(48,25),(54,24),(60,26),(63,26),(67,34),(70,34),(65,40),(64,45),(60,52),(56,52),(55,45),(53,42),(53,37),(47,37),(44,34),(44,30)],
        &[(67,44),(69,42),(68,48),(66,49)], &[(99,25),(104,20),(103,24)],
        &[(86,36),(91,39),(96,35),(96,41),(89,41)], &[(98,39),(104,39),(106,42)],
        &[(94,46),(101,42),(104,45),(105,42),(110,49),(107,54),(103,53),(101,51),(94,52)],
        &[(112,58),(116,53),(115,57)],
    ];
    let step = (r.width() / 112.).min(r.height() / 60.);
    let mut mesh = Mesh::default();
    let ink = if dark {
        Color32::from_rgb(108, 164, 228)
    } else {
        Color32::from_rgb(99, 148, 203)
    };
    for coast in LAND {
        for row in 1..61 {
            let y = row as f32 + 0.5;
            let mut crossings = Vec::new();
            for (&(x1, y1), &(x2, y2)) in coast.iter().zip(coast.iter().cycle().skip(1)) {
                if (y1 <= row) != (y2 <= row) {
                    crossings.push(
                        x1 as f32
                            + (y - y1 as f32) * (x2 as f32 - x1 as f32) / (y2 as f32 - y1 as f32),
                    );
                }
            }
            crossings.sort_by(f32::total_cmp);
            for pair in crossings.chunks_exact(2) {
                for col in pair[0].ceil() as i32..pair[1].ceil() as i32 {
                    let d = vec2(col as f32 - 58., y - 31.) * step;
                    let center = r.center() + d;
                    let distance = (center - route_center(r)) / vec2(205., 215.);
                    let fade = (distance.length() - 0.55).clamp(0., 0.9);
                    let color = ink.gamma_multiply(0.055 + 0.13 * fade);
                    let base = mesh.vertices.len() as u32;
                    mesh.colored_vertex(center, color);
                    for i in 0..8 {
                        mesh.colored_vertex(
                            center
                                + Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4)
                                    * (step * 0.37).min(3.4),
                            Color32::TRANSPARENT,
                        );
                        mesh.add_triangle(base, base + 1 + i, base + 1 + (i + 1) % 8);
                    }
                }
            }
        }
    }
    mesh
}

#[test]
fn only_report_completed_handshake_steps() {
    assert_eq!(
        stage(&Status::Connecting, 0),
        Some((Msg::Connecting, Msg::Securing, 0.17))
    );
    assert_eq!(stage(&Status::SendingRequest, 0).unwrap().0, Msg::Sending);
    assert_eq!(
        stage(&Status::VerifyingPassword, 0).unwrap().0,
        Msg::VerifyingPassword
    );
    assert_eq!(stage(&Status::AwaitingApproval, 0).unwrap().0, Msg::Waiting);
    let (heading, security, position) = stage(&Status::Connected, 0).unwrap();
    assert_eq!((heading, security), (Msg::WaitingVideo, Msg::Secured));
    assert!(position < 1.);
    assert!(stage(&Status::Connected, 1).is_none());
    assert!(stage(&Status::Idle, 0).is_none());
    assert!(stage(&Status::Error("access denied".into()), 0).is_none());
}

#[test]
fn local_key_held_across_first_frame_stays_local() {
    let mut screen = Screen::default();
    let mut input = InputState::default();
    input.keys_down.insert(Key::Enter);
    assert!(!screen.allow_input(&input));
    assert!(!screen.allow_input(&input));
    input.keys_down.clear();
    assert!(!screen.allow_input(&input));
    assert!(screen.allow_input(&input));
}
