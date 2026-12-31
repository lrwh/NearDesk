use eframe::{
    egui, egui_wgpu,
    wgpu::{self, util::DeviceExt},
};
use neardesk_codec::DecodedFrame;
use neardesk_protocol::{ColorSpace, PixelFormat};

#[derive(Clone)]
struct Draw {
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
}

impl egui_wgpu::CallbackTrait for Draw {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub struct Video {
    draw: Draw,
    uniform: wgpu::Buffer,
    textures: [wgpu::Texture; 4],
    layout: (u32, u32, PixelFormat, ColorSpace),
}

impl Video {
    fn new(d: &wgpu::Device, target: wgpu::TextureFormat, f: &DecodedFrame) -> Self {
        let shader = d.create_shader_module(wgpu::include_wgsl!("yuv_shader.wgsl"));
        let pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("BT.709"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(target.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let planar = f.pixel_format == PixelFormat::Yuv444;
        let params = [
            u32::from(planar),
            u32::from(f.color_space == ColorSpace::Bt709Full),
            u32::from(target.is_srgb()),
            0,
            f.width,
            f.height,
            f.width,
            f.height,
            0,
            0,
            1f32.to_bits(),
            1f32.to_bits(),
        ];
        let uniform = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&params),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // Bind 1x1 placeholders for unused planes to share one pipeline.
        let textures = std::array::from_fn(|i| {
            let (width, height) = match i {
                0 => (f.width, f.height),
                1 if !planar => (f.width / 2, f.height / 2),
                2 | 3 if planar => (f.width, f.height),
                _ => (1, 1),
            };
            d.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: if i == 1 {
                    wgpu::TextureFormat::Rg8Unorm
                } else {
                    wgpu::TextureFormat::R8Unorm
                },
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        });
        let views = textures
            .each_ref()
            .map(|t| t.create_view(&Default::default()));
        let entries: [wgpu::BindGroupEntry; 6] = std::array::from_fn(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: match i {
                4 => wgpu::BindingResource::Sampler(&sampler),
                5 => uniform.as_entire_binding(),
                _ => wgpu::BindingResource::TextureView(&views[i]),
            },
        });
        let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Self {
            textures,
            uniform,
            draw: Draw { pipeline, group },
            layout: (f.width, f.height, f.pixel_format, f.color_space),
        }
    }

    pub fn upload(slot: &mut Option<Self>, state: &egui_wgpu::RenderState, f: &DecodedFrame) {
        if slot
            .as_ref()
            .is_none_or(|v| v.layout != (f.width, f.height, f.pixel_format, f.color_space))
        {
            *slot = Some(Self::new(&state.device, state.target_format, f));
        }
        if let Some(v) = slot {
            v.write(&state.queue, f)
        }
    }
    fn write(&self, queue: &wgpu::Queue, f: &DecodedFrame) {
        for (texture, bytes) in
            self.textures
                .iter()
                .zip([&f.y_plane, &f.uv_plane, &f.u_plane, &f.v_plane])
        {
            if bytes.is_empty() {
                continue;
            }
            queue.write_texture(
                texture.as_image_copy(),
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(f.width),
                    rows_per_image: None,
                },
                texture.size(),
            );
        }
    }

    fn output(&self, queue: &wgpu::Queue, width: u32, height: u32, cas: bool) {
        queue.write_buffer(
            &self.uniform,
            12,
            bytemuck::cast_slice(&[
                u32::from(cas),
                self.layout.0,
                self.layout.1,
                width.max(1),
                height.max(1),
            ]),
        );
    }

    pub fn paint(
        &self,
        ui: &egui::Ui,
        queue: &wgpu::Queue,
        cas: bool,
        view: &mut crate::view::View,
    ) -> egui::Rect {
        let area = ui.available_rect_before_wrap();
        let ppp = ui.ctx().pixels_per_point();
        let full = view.layout(area, ppp, self.layout.0, self.layout.1);
        let visible = full.intersect(area).intersect(ui.clip_rect());
        if !visible.is_positive() {
            return egui::Rect::NOTHING;
        }
        let visible = egui::Rect::from_min_max(
            ((visible.min.to_vec2() * ppp).round() / ppp).to_pos2(),
            ((visible.max.to_vec2() * ppp).round() / ppp).to_pos2(),
        );
        let origin = (visible.min - full.min) / full.size();
        let scale = visible.size() / full.size();
        self.output(
            queue,
            (full.width() * ppp).round() as u32,
            (full.height() * ppp).round() as u32,
            cas,
        );
        queue.write_buffer(
            &self.uniform,
            32,
            bytemuck::cast_slice(&[origin.x, origin.y, scale.x, scale.y]),
        );
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            visible,
            self.draw.clone(),
        ));
        full
    }
}

#[cfg(all(test, feature = "hwcodec"))]
#[tokio::test]
#[ignore = "requires NEARDESK_HW=reference, FFmpeg libx264/libx265 and a wgpu adapter"]
async fn negotiated_444_to_shader() -> anyhow::Result<()> {
    use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
    use neardesk_codec::{EncoderConfig, hw::Registry};
    use neardesk_protocol::{CodecKind, HandshakeRequest, PROTOCOL_VERSION, negotiate_session};
    let registry = Registry::probe(320, 180);
    let caps = registry.capabilities();
    let adapter = wgpu::Instance::default()
        .request_adapter(&Default::default())
        .await?;
    eprintln!("adapter {:?}", adapter.get_info().name);
    let (d, q) = adapter.request_device(&Default::default()).await?;
    let target = wgpu::TextureFormat::Rgba8Unorm;
    let mut frame = SyntheticCapturer::new(320, 180).capture_frame()?;
    for px in std::sync::Arc::make_mut(&mut frame.data).chunks_exact_mut(4) {
        px.copy_from_slice(&[0, 0, 255, 255]);
    }
    for codec in [CodecKind::Hevc, CodecKind::H264] {
        let mut client = caps.clone();
        client.profiles.retain(|p| p.0 == codec);
        let req = HandshakeRequest {
            protocol_version: PROTOCOL_VERSION,
            session_token: [0; 16],
            client_name: "offscreen".into(),
            capabilities: client,
        };
        let n = negotiate_session(&req, &caps, &[0; 16], 320, 180)?;
        assert_eq!(n.pixel_format, PixelFormat::Yuv444);
        let profile = (n.codec, n.pixel_format);
        let cfg = EncoderConfig::low_latency_default(320, 180);
        let packet = registry.encoder(profile, cfg)?.encode(&frame)?.unwrap();
        let decoded = registry.decoder(profile, cfg)?.decode(&packet)?.unwrap();
        assert_eq!(decoded.u_plane.len(), 320 * 180);
        assert_eq!(decoded.v_plane.len(), 320 * 180);
        let bytes = readback(&d, &q, target, &decoded, (256, 144), true)?;
        eprintln!("{codec} {:?}", &bytes[..4]);
        assert!(bytes[0] > 220 && bytes[1] < 30 && bytes[2] < 30);
    }
    Ok(())
}

#[test]
fn validate_cas_shader() {
    use wgpu::naga::{front::wgsl, valid::*};
    let module = wgsl::parse_str(include_str!("yuv_shader.wgsl")).unwrap();
    Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .unwrap();
}

#[cfg(test)]
fn readback(
    d: &wgpu::Device,
    q: &wgpu::Queue,
    target: wgpu::TextureFormat,
    decoded: &DecodedFrame,
    (width, height): (u32, u32),
    cas: bool,
) -> anyhow::Result<Vec<u8>> {
    assert!(width.is_multiple_of(64)); // RGBA rows aligned to 256 bytes
    let v = Video::new(d, target, decoded);
    v.write(q, decoded);
    v.output(q, width, height, cas);
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let out = d.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: target,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let buffer = d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(width * height * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let view = out.create_view(&Default::default());
    let mut cmd = d.create_command_encoder(&Default::default());
    {
        let mut pass = cmd.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: Default::default(),
            })],
            ..Default::default()
        });
        pass.set_pipeline(&v.draw.pipeline);
        pass.set_bind_group(0, &v.draw.group, &[]);
        pass.draw(0..3, 0..1);
    }
    cmd.copy_texture_to_buffer(
        out.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                bytes_per_row: Some(width * 4),
                ..Default::default()
            },
        },
        size,
    );
    q.submit([cmd.finish()]);
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    d.poll(wgpu::PollType::wait_indefinitely())?;
    let bytes = buffer.slice(..).get_mapped_range();

    Ok(bytes.to_vec())
}

#[tokio::test]
#[ignore = "requires a wgpu adapter"]
async fn cas_gpu_readback() -> anyhow::Result<()> {
    use neardesk_capture::{ScreenCapturer, SyntheticCapturer};
    use wgpu::TextureFormat::{Rgba8Unorm, Rgba8UnormSrgb};
    let adapter = wgpu::Instance::default()
        .request_adapter(&Default::default())
        .await?;
    eprintln!("adapter {:?}", adapter.get_info().name);
    let (d, q) = adapter.request_device(&Default::default()).await?;
    let source = SyntheticCapturer::new(448, 192).capture_frame()?;
    let mut f = DecodedFrame::from_bgra_as_yuv444(&source, 0);
    let render =
        |frame: &DecodedFrame, target, size, cas| readback(&d, &q, target, frame, size, cas);
    for format in [PixelFormat::Yuv444, PixelFormat::Nv12] {
        f.pixel_format = format;
        if format == PixelFormat::Nv12 {
            f.uv_plane = [128, 128].repeat(448 * 192 / 4);
            f.u_plane.clear();
            f.v_plane.clear();
        }
        let mut flat = f.clone();
        flat.y_plane.fill(63);
        flat.u_plane.fill(102);
        flat.v_plane.fill(240);
        for pair in flat.uv_plane.chunks_exact_mut(2) {
            pair.copy_from_slice(&[102, 240]);
        }
        for target in [Rgba8Unorm, Rgba8UnormSrgb] {
            let test = |f: &DecodedFrame, size, cas| render(f, target, size, cas);
            let red = test(&flat, (320, 137), true)?;
            assert_eq!(red, test(&flat, (320, 137), false)?);
            assert!(
                red.chunks_exact(4)
                    .all(|p| p[0] > 250 && p[1] < 4 && p[2] < 4)
            );
            assert_eq!(test(&f, (448, 192), true)?, test(&f, (448, 192), false)?);
            for size in [(640, 274), (320, 137)] {
                let off = test(&f, size, false)?;
                let on = test(&f, size, true)?;
                let changes = off
                    .chunks_exact(4)
                    .zip(on.chunks_exact(4))
                    .filter(|(a, b)| a[0].abs_diff(b[0]) > 2)
                    .count();
                eprintln!(
                    "{format:?} {target:?} {size:?}: {changes} changed pixels, red {:?}",
                    &red[..4]
                );
                assert!(changes > 100);
                if size.0 == 640 {
                    // Contrast across adjacent pixels in the text rows, excluding color bars.
                    let contrast = |data: &[u8]| -> u64 {
                        data.chunks_exact(640 * 4)
                            .skip(65)
                            .take(130)
                            .map(|row| {
                                row.windows(5)
                                    .step_by(4)
                                    .map(|p| u64::from(p[0].abs_diff(p[4])))
                                    .sum::<u64>()
                            })
                            .sum()
                    };
                    eprintln!("text contrast {} -> {}", contrast(&off), contrast(&on));
                    assert!(contrast(&on) > contrast(&off));
                }
                if target == Rgba8Unorm
                    && format == PixelFormat::Yuv444
                    && let Some(dir) = std::env::var_os("NEARDESK_GPU_DUMP")
                {
                    for (name, bytes) in [("on", on), ("off", off)] {
                        std::fs::write(
                            std::path::Path::new(&dir)
                                .join(format!("cas-{}x{}-{name}.rgba", size.0, size.1)),
                            bytes,
                        )?;
                    }
                }
            }
        }
    }
    Ok(())
}
