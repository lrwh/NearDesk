//! macOS native screen capture backend built on Apple's `ScreenCaptureKit`.
//!
//! Requires Screen Recording permission in:
//! `System Settings -> Privacy & Security -> Screen & System Audio Recording`.

use crate::latest::Latest;
use core_graphics::display::CGDisplay;
use screencapturekit::cm::SCFrameStatus;
use std::sync::Arc;
use std::time::{Duration, Instant};

use neardesk_protocol::PixelFormat;
use screencapturekit::prelude::*;

use crate::{CaptureError, CapturedFrame, DisplayInfo, ScreenCapturer};

struct Stream {
    handle: SCStream,
    latest: Arc<Latest>,
    interval: Duration,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.latest.stop();
        let _ = self.handle.stop_capture();
    }
}

/// macOS `ScreenCaptureKit` screen capturer.
pub struct MacOsScreenCapturer {
    displays: Vec<DisplayInfo>,
    selected_idx: usize,
    stream: Option<Stream>,
    start: Instant,
}

impl MacOsScreenCapturer {
    pub fn new() -> Result<Self, CaptureError> {
        let content = SCShareableContent::get().map_err(|e| {
            CaptureError::PermissionDenied(format!(
                "ScreenCaptureKit failed to enumerate displays ({e:?}). \
                 Grant Screen Recording permission in System Settings -> Privacy & Security -> Screen & System Audio Recording."
            ))
        })?;

        let sc_displays = content.displays();
        if sc_displays.is_empty() {
            return Err(CaptureError::NoDisplays);
        }

        let displays: Vec<DisplayInfo> = sc_displays
            .iter()
            .enumerate()
            .map(|(idx, d)| {
                let factor = scale(d);
                // CGDisplay::bounds wraps CGDisplayBounds. Only the video source
                // dimensions use the backing scale, never the injection bounds.
                let bounds = CGDisplay::new(d.display_id()).bounds();
                DisplayInfo {
                    id: d.display_id(),
                    name: format!(
                        "macOS Display {} ({}x{})",
                        d.display_id(),
                        d.width(),
                        d.height()
                    ),
                    width: (bounds.size.width as f32 * factor).round() as u32,
                    height: (bounds.size.height as f32 * factor).round() as u32,
                    x: bounds.origin.x as i32,
                    y: bounds.origin.y as i32,
                    scale_factor: factor,
                    is_primary: idx == 0,
                }
            })
            .collect();

        Ok(Self {
            displays,
            selected_idx: 0,
            stream: None,
            start: Instant::now(),
        })
    }
}

fn scale(display: &SCDisplay) -> f32 {
    SCContentFilter::create()
        .with_display(display)
        .with_excluding_windows(&[])
        .build()
        .map(|f| f.point_pixel_scale().max(1.))
        .unwrap_or(1.)
}

fn start_sc_stream(
    display: &SCDisplay,
    width: u32,
    height: u32,
    fps: u16,
    start: Instant,
) -> Result<Stream, CaptureError> {
    let latest = Arc::new(Latest::default());
    let filter = SCContentFilter::create()
        .with_display(display)
        .with_excluding_windows(&[])
        .build()
        .map_err(|e| CaptureError::Backend(format!("SCContentFilter build failed: {e:?}")))?;

    let config = SCStreamConfiguration::new()
        .with_queue_depth(2)
        .with_minimum_frame_interval(&CMTime::new(1, i32::from(fps)))
        .with_scales_to_fit(true)
        .with_width(width)
        .with_height(height)
        .with_pixel_format(screencapturekit::stream::configuration::PixelFormat::BGRA)
        .with_shows_cursor(true);

    let stopped = latest.clone();
    let delegate = ErrorHandler::new(move |_| stopped.stop());
    let mut stream = SCStream::new_with_delegate(&filter, &config, delegate)
        .map_err(|e| CaptureError::Backend(format!("SCStream::new failed: {e:?}")))?;

    let output = latest.clone();
    stream
        .add_output_handler(
            move |sample: CMSampleBuffer, of_type: SCStreamOutputType| {
                if of_type != SCStreamOutputType::Screen {
                    return;
                }
                match sample.frame_status() {
                    Some(SCFrameStatus::Stopped) => return output.stop(),
                    Some(SCFrameStatus::Complete | SCFrameStatus::Started) | None => (),
                    _ => return,
                }
                let Some(pixel_buf) = sample.pixel_buffer() else {
                    return;
                };
                let Ok(guard) =
                    pixel_buf.lock(screencapturekit::cv::CVPixelBufferLockFlags::READ_ONLY)
                else {
                    return;
                };
                let w = pixel_buf.width() as u32;
                let h = pixel_buf.height() as u32;
                let stride = pixel_buf.bytes_per_row();
                // SAFETY: the BGRA surface is locked for the entire copy.
                let Some(raw) = (unsafe { guard.as_slice() }) else {
                    return;
                };
                let row_bytes = w as usize * 4;
                let rows = h as usize;
                if stride < row_bytes
                    || row_bytes == 0
                    || rows == 0
                    || raw.len() < stride.saturating_mul(rows)
                {
                    return;
                }
                let mut packed = output.buffer();
                packed.reserve(row_bytes * rows);
                if stride == row_bytes {
                    packed.extend_from_slice(&raw[..stride * rows]);
                } else {
                    for row in raw.chunks_exact(stride).take(rows) {
                        packed.extend_from_slice(&row[..row_bytes]);
                    }
                }
                drop(guard);
                output.publish(CapturedFrame {
                    data: Arc::new(packed),
                    width: w,
                    height: h,
                    stride: row_bytes,
                    pixel_format: PixelFormat::Bgra,
                    changed: true,
                    timestamp_us: u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX),
                });
            },
            SCStreamOutputType::Screen,
        )
        .map_err(|e| CaptureError::Backend(format!("add_output_handler failed: {e:?}")))?;

    stream
        .start_capture()
        .map_err(|e| CaptureError::Backend(format!("start_capture failed: {e:?}")))?;

    Ok(Stream {
        handle: stream,
        latest,
        interval: Duration::from_secs_f64(1. / f64::from(fps)),
    })
}

impl ScreenCapturer for MacOsScreenCapturer {
    fn displays(&self) -> &[DisplayInfo] {
        &self.displays
    }

    fn selected_display(&self) -> &DisplayInfo {
        &self.displays[self.selected_idx]
    }

    fn select_display(&mut self, display_id: u32) -> Result<(), CaptureError> {
        let d = self
            .displays
            .iter()
            .find(|d| d.id == display_id)
            .ok_or(CaptureError::DisplayNotFound(display_id))?;
        self.configure(display_id, d.width & !1, d.height & !1, 60)
    }

    fn input_bounds(&self) -> (i32, i32, u32, u32) {
        let bounds = CGDisplay::new(self.selected_display().id).bounds();
        (
            bounds.origin.x as i32,
            bounds.origin.y as i32,
            bounds.size.width.round() as u32,
            bounds.size.height.round() as u32,
        )
    }

    fn configure(
        &mut self,
        display_id: u32,
        width: u32,
        height: u32,
        fps: u16,
    ) -> Result<(), CaptureError> {
        let idx = self
            .displays
            .iter()
            .position(|d| d.id == display_id)
            .ok_or(CaptureError::DisplayNotFound(display_id))?;
        let d = &self.displays[idx];
        if width < 2
            || height < 2
            || width > d.width
            || height > d.height
            || (width | height) & 1 != 0
            || fps == 0
        {
            return Err(CaptureError::Backend(
                "invalid capture dimensions or fps".into(),
            ));
        }
        let content =
            SCShareableContent::get().map_err(|e| CaptureError::Backend(e.to_string()))?;
        let displays = content.displays();
        let display = displays
            .iter()
            .find(|d| d.display_id() == display_id)
            .ok_or(CaptureError::DisplayNotFound(display_id))?;
        let stream = start_sc_stream(display, width, height, fps, self.start)?;
        self.stream = Some(stream);
        self.selected_idx = idx;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<CapturedFrame, CaptureError> {
        if self.stream.is_none() {
            self.select_display(self.selected_display().id)?;
        }
        let stream = self.stream.as_ref().expect("stream configured");
        stream.latest.read(
            Duration::from_millis(500),
            stream.interval.min(Duration::from_millis(50)),
        )
    }
}
