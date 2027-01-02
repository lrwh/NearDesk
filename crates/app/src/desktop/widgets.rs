use eframe::egui::*;

pub const BLUE: Color32 = Color32::from_rgb(22, 119, 255);
pub const HOVER: Color32 = Color32::from_rgb(9, 88, 217);
pub const RED: Color32 = Color32::from_rgb(239, 68, 68);
pub const GREEN: Color32 = Color32::from_rgb(22, 163, 74);
pub const WHITE: Color32 = Color32::WHITE;

pub struct Palette {
    pub bg: Color32,
    pub side: Color32,
    pub card: Color32,
    pub line: Color32,
    pub text: Color32,
    pub sub: Color32,
    pub tint: Color32,
    pub edge: Color32,
    pub accent: Color32,
    pub ok: Color32,
}
impl Palette {
    pub fn new(dark: bool) -> Self {
        let c = |light: u32, night: u32| {
            let v = if dark { night } else { light };
            Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
        };
        Self {
            bg: c(0xffffff, 0x131b29),
            side: c(0xf2f5fa, 0x0d1521),
            card: c(0xf5f7fa, 0x1e2a3c),
            line: c(0xe6ecf5, 0x2f4056),
            text: c(0x1f2937, 0xe7effa),
            sub: c(0x6b7280, 0xa6b6cb),
            tint: c(0xe6effd, 0x203b60),
            edge: c(0xd1d9e6, 0x41536a),
            accent: c(0x1677ff, 0x72b2ff),
            ok: c(0x16a34a, 0x49d88e),
        }
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    Screen,
    Clock,
    Gear,
    Shield,
    Copy,
    Eye,
    Hide,
    Clip,
    Paste,
    Clear,
    Check,
    Refresh,
    Full,
    Trash,
    Network,
    Moon,
    Brand,
    Expand,
    Collapse,
    Key,
}
pub fn icon(ui: &Ui, kind: Icon, center: Pos2, size: f32, c: Color32) {
    let p = ui.painter();
    let k = size / 24.;
    let point = |x: f32, y: f32| center + vec2(x - 12., y - 12.) * k;
    let s = Stroke::new((1.85 * k).max(1.45), c);
    let path = |coords: &[(i8, i8)]| {
        p.line(
            coords
                .iter()
                .map(|&(x, y)| point(x as f32, y as f32))
                .collect(),
            s,
        );
    };
    let box_at = |x, y, w, h| {
        p.rect_stroke(
            Rect::from_min_size(point(x, y), vec2(w, h) * k),
            2.,
            s,
            StrokeKind::Middle,
        );
    };
    let arc = |x: f32, y: f32, r: f32, a: f32, b: f32| {
        p.line(
            (0..=32)
                .map(|i| {
                    let angle = (a + (b - a) * i as f32 / 32.).to_radians();
                    point(x + r * angle.cos(), y + r * angle.sin())
                })
                .collect(),
            s,
        );
    };
    use Icon::*;
    match kind {
        Screen => {
            box_at(2., 3., 20., 14.);
            path(&[(12, 17), (12, 21)]);
            path(&[(7, 21), (17, 21)])
        }
        Clock => {
            arc(12., 12., 9.5, 0., 360.);
            path(&[(12, 6), (12, 12), (16, 14)])
        }
        Gear => {
            arc(12., 12., 3., 0., 360.);
            p.line(
                (0..=32)
                    .map(|i| {
                        let r = if i % 4 < 2 { 10.5 } else { 8. };
                        center + Vec2::angled(i as f32 * std::f32::consts::TAU / 32.) * r * k
                    })
                    .collect(),
                s,
            );
        }
        Shield => {
            path(&[
                (12, 2),
                (21, 5),
                (20, 13),
                (18, 17),
                (12, 22),
                (6, 17),
                (4, 13),
                (3, 5),
                (12, 2),
            ]);
            path(&[(8, 11), (11, 14), (16, 9)])
        }
        Copy => {
            box_at(8., 8., 13., 14.);
            path(&[(5, 16), (3, 16), (3, 3), (16, 3), (16, 5)])
        }
        Eye | Hide => {
            path(&[
                (2, 12),
                (5, 8),
                (9, 6),
                (15, 6),
                (19, 8),
                (22, 12),
                (19, 16),
                (15, 18),
                (9, 18),
                (5, 16),
                (2, 12),
            ]);
            arc(12., 12., 3., 0., 360.);
            if matches!(kind, Hide) {
                path(&[(3, 3), (21, 21)])
            }
        }
        Clip | Paste => {
            box_at(8., 2., 8., 4.);
            path(&[(8, 4), (4, 4), (4, 22), (20, 22), (20, 4), (16, 4)]);
            if matches!(kind, Paste) {
                path(&[(12, 9), (12, 17)]);
                path(&[(8, 13), (12, 17), (16, 13)])
            } else {
                path(&[(8, 11), (16, 11)]);
                path(&[(8, 16), (14, 16)])
            }
        }
        Clear => {
            path(&[(5, 5), (19, 19)]);
            path(&[(19, 5), (5, 19)])
        }
        Check => path(&[(3, 12), (9, 18), (21, 5)]),
        Refresh => {
            arc(12., 12., 9., 6., 329.);
            path(&[(14, 8), (21, 8), (21, 1)])
        }
        Full => {
            for x in [3, 21] {
                for y in [3, 21] {
                    path(&[((x + 12) / 2, y), (x, y), (x, (y + 12) / 2)])
                }
            }
        }
        Trash => {
            path(&[(3, 6), (21, 6)]);
            path(&[(6, 6), (7, 21), (17, 21), (18, 6)]);
            path(&[(9, 5), (9, 3), (15, 3), (15, 5)]);
            path(&[(12, 10), (12, 17)])
        }
        Network => {
            for (x, y) in [(12., 5.), (5., 19.), (19., 19.)] {
                arc(x, y, 3., 0., 360.)
            }
            path(&[(10, 8), (6, 16)]);
            path(&[(14, 8), (18, 16)]);
            path(&[(8, 19), (16, 19)])
        }
        Moon => {
            arc(12., 12., 10., 11., 259.);
            arc(19., 5., 9., 78., 192.)
        }
        Brand => {
            p.rect_filled(Rect::from_center_size(center, Vec2::splat(size)), 7., BLUE);
            p.line(
                vec![
                    point(6., 17.),
                    point(6., 7.),
                    point(18., 17.),
                    point(18., 7.),
                ],
                Stroke::new(2.5 * k, WHITE),
            );
        }
        Expand => path(&[(5, 9), (12, 16), (19, 9)]),
        Collapse => path(&[(5, 15), (12, 8), (19, 15)]),
        Key => {
            arc(8., 12., 4.5, 0., 360.);
            path(&[(12, 12), (21, 12)]);
            path(&[(17, 12), (17, 16)]);
            path(&[(20, 12), (20, 15)]);
        }
    }
}
pub fn rect(ui: &Ui, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(ui.max_rect().min + vec2(x, y), vec2(w, h))
}
pub fn fill(ui: &Ui, r: Rect, radius: f32, c: Color32) {
    ui.painter().rect_filled(r, radius, c);
}
pub fn outline(ui: &Ui, r: Rect, radius: f32, c: Color32) {
    ui.painter()
        .rect_stroke(r, radius, (1., c), StrokeKind::Inside);
}
pub fn label(ui: &Ui, x: f32, y: f32, text: impl ToString, size: f32, c: Color32) -> Rect {
    ui.painter().text(
        ui.max_rect().min + vec2(x, y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(size),
        c,
    )
}
pub fn title(ui: &Ui, x: f32, y: f32, text: &str, size: f32, c: Color32) {
    label(ui, x, y, text, size, c);
    label(ui, x + 0.8, y, text, size, c.gamma_multiply(0.85));
}
pub fn centered(ui: &Ui, r: Rect, text: &str, size: f32, c: Color32) {
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(size),
        c,
    );
}
pub fn pill(ui: &Ui, r: Rect, text: &str, c: Color32, bg: Color32) {
    fill(ui, r, 14., bg);
    centered(ui, r, text, 12., c)
}
pub fn hit(ui: &Ui, r: Rect, key: &str) -> Response {
    ui.interact(r, ui.id().with(key), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}
pub fn button(ui: &Ui, r: Rect, name: &str, c: Color32) -> bool {
    let a = hit(ui, r, name);
    fill(
        ui,
        r,
        9.,
        if a.is_pointer_button_down_on() {
            c.gamma_multiply(0.75)
        } else if a.hovered() {
            if c == BLUE {
                HOVER
            } else {
                c.gamma_multiply(0.85)
            }
        } else {
            c
        },
    );
    centered(ui, r, name, 15., WHITE);
    a.clicked()
}
pub fn tool(ui: &Ui, r: Rect, name: &str, i: Icon, c: Color32) -> bool {
    let a = hit(ui, r, name).on_hover_text(name);
    if a.hovered() {
        fill(
            ui,
            r,
            7.,
            c.gamma_multiply(if a.is_pointer_button_down_on() {
                0.2
            } else {
                0.1
            }),
        )
    }
    icon(ui, i, r.center(), 19., c);
    a.clicked()
}
pub fn switch(ui: &Ui, r: Rect, id: &str, on: bool) -> bool {
    let a = hit(ui, r, id);
    fill(
        ui,
        r,
        15.,
        if on {
            if a.hovered() { HOVER } else { BLUE }
        } else if a.hovered() {
            Color32::from_gray(160)
        } else {
            Color32::from_rgb(203, 213, 225)
        },
    );
    let t = ui.ctx().animate_bool(a.id, on);
    ui.painter()
        .circle_filled(pos2(r.left() + 12. + 20. * t, r.center().y), 9., WHITE);
    a.clicked()
}
pub fn check(ui: &Ui, y: f32, name: &str, on: bool, p: &Palette) -> bool {
    let bounds = label(ui, 26., y, name, 14., p.text);
    let r = rect(ui, 0., y - 8., 16., 16.);
    let a = hit(ui, r.union(bounds).expand(3.), name);
    if on {
        fill(ui, r, 4., if a.hovered() { HOVER } else { BLUE });
        icon(ui, Icon::Check, r.center(), 13., WHITE)
    } else {
        outline(ui, r, 4., if a.hovered() { BLUE } else { p.edge })
    }
    a.clicked()
}
