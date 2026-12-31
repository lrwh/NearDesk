//! One physical-pixel transform for the GPU crop and remote input.
use crate::language::{Language, Msg};
use eframe::egui::{self, Key, Rect, Vec2, vec2};

#[derive(Default)]
pub struct View {
    pub zoom: Option<f32>,
    pub pan: Vec2,
    pub dragging: bool,
    pub scale: f32,
    pub size: (u32, u32),
    pub rendered: Option<u64>,
    pub waiting: Option<u32>,
    after_ack: Option<Option<u64>>,
}

impl View {
    pub fn switch(&mut self, id: u32) {
        self.waiting = Some(id);
        self.pan = Vec2::ZERO;
        self.after_ack = None;
    }
    // Control and video travel independently. Even a freshly uploaded
    // frame could have been queued before the display acknowledgement.
    pub fn observe_display(
        &mut self,
        selected: u32,
        idr: Option<u64>,
        rendered: Option<u64>,
    ) -> bool {
        if self.waiting != Some(selected) {
            return false;
        }
        let Some(previous) = self.after_ack else {
            self.after_ack = Some(idr);
            return true;
        };
        if idr != previous
            && let Some(key) = idr
            && rendered.is_some_and(|seq| seq >= key)
        {
            self.waiting = None;
            self.after_ack = None;
        }
        false
    }

    pub fn adjust(&mut self, key: Key) {
        let scale = self.zoom.unwrap_or(self.scale);
        match key {
            Key::F6 | Key::F7 => {
                self.zoom = (key == Key::F7).then_some(1.);
                self.pan = Vec2::ZERO;
                self.dragging = false;
            }
            Key::F8 | Key::F9 => {
                let next = (scale + if key == Key::F8 { -0.1 } else { 0.1 }).clamp(0.1, 4.);
                self.pan *= next / scale.max(0.01);
                self.zoom = Some(next);
            }
            Key::F10 => self.dragging = !self.dragging,
            _ => (),
        }
    }
    pub fn layout(&mut self, area: Rect, ppp: f32, w: u32, h: u32) -> Rect {
        self.size = (w, h);
        let fit = crate::input_map::fit_video_rect(area, w, h);
        let scale = self.zoom.unwrap_or(fit.width() * ppp / w as f32);
        let size = (vec2(w as f32, h as f32) * scale)
            .round()
            .max(Vec2::splat(1.))
            / ppp;
        self.scale = size.x * ppp / w as f32;
        let limit = ((size - area.size()) * 0.5).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-limit, limit);
        let min = ((area.center() + self.pan - size * 0.5).to_vec2() * ppp).round() / ppp;
        Rect::from_min_size(min.to_pos2(), size)
    }
    pub fn status(&self, lang: Language) -> String {
        let mode = if self.dragging {
            lang.text(Msg::Pan)
        } else if self.zoom.is_none() {
            lang.text(Msg::Fit)
        } else if self.zoom == Some(1.) {
            "1:1"
        } else {
            lang.text(Msg::Zoom)
        };
        format!(
            "{}×{}  {mode} {:.0}%",
            self.size.0,
            self.size.1,
            self.scale * 100.
        )
    }
}

pub fn shortcut(key: egui::Key) -> bool {
    matches!(key, Key::F6 | Key::F7 | Key::F8 | Key::F9 | Key::F10)
}

#[test]
fn physical_pixels_pan_and_fit() {
    let area = Rect::from_min_size(egui::pos2(0., 42.), vec2(760., 478.));
    for ppp in [1., 1.25, 1.5, 2.] {
        let mut view = View::default();
        view.adjust(Key::F7);
        let full = view.layout(area, ppp, 3024, 1964);
        assert!((full.size() * ppp - vec2(3024., 1964.)).length() < 0.001);
        for sign in [-1., 1.] {
            view.pan = Vec2::splat(sign * 10000.);
            let rect = view.layout(area, ppp, 3024, 1964);
            let edge = if sign > 0. {
                rect.min - area.min
            } else {
                rect.max - area.max
            };
            assert!(edge.length() * ppp < 1.);
        }
        view.adjust(Key::F6);
        let fit = view.layout(area, ppp, 3024, 1964);
        assert!(area.expand(1.).contains_rect(fit));
        assert_eq!(view.pan, Vec2::ZERO);
    }
}

#[test]
fn display_switch_requires_new_idr_and_uploaded_frame() {
    let mut v = View::default();
    v.switch(2);
    assert!(!v.observe_display(1, Some(41), Some(42)));
    assert!(v.observe_display(2, Some(41), Some(43)));
    assert!(!v.observe_display(2, Some(41), Some(44)));
    assert!(!v.observe_display(2, Some(45), Some(44)));
    assert_eq!(v.waiting, Some(2));
    assert!(!v.observe_display(2, Some(45), Some(46)));
    assert_eq!(v.waiting, None);
}
