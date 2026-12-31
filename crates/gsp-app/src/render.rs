//! Off-screen wgpu renderer for the 3D window and for image export.

use bytemuck::{Pod, Zeroable};
use eframe::{egui, egui_wgpu, wgpu};
use glam::{Mat4, Vec3};
use gsp_core::Fabric;
use gsp_io::Asset;
use std::collections::HashMap;
use wgpu::util::DeviceExt;

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
const SHADOW: u32 = 2048;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub glow: f32,
    /// Replaces the fabric by a flat colour where the last number is one.
    pub tint: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct LineVertex {
    pub pos: [f32; 3],
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SceneUniform {
    view_proj: Mat4,
    light_proj: Mat4,
    eye: [f32; 4],
    light: [f32; 4],
    ambient: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialUniform {
    color: [f32; 4],
    params: [f32; 4],
    pattern: [f32; 4],
}

/// Everything that defines one picture.
pub struct View {
    pub view_proj: Mat4,
    pub eye: Vec3,
    pub perspective: bool,
    pub light_dir: Vec3,
    pub light: f32,
    pub ambient: f32,
    pub background: [f32; 4],
    pub show_body: bool,
    pub show_cloth: bool,
    pub show_floor: bool,
}

/// A growable GPU buffer.
struct Buf {
    raw: wgpu::Buffer,
    count: u32,
}

impl Buf {
    fn new(d: &wgpu::Device, usage: wgpu::BufferUsages) -> Buf {
        let raw = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: 1024, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Buf { raw, count: 0 }
    }
    fn set<T: Pod>(&mut self, d: &wgpu::Device, q: &wgpu::Queue, data: &[T]) {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        if bytes.len() as u64 > self.raw.size() {
            let size = (bytes.len() as u64 * 3 / 2).next_multiple_of(256);
            self.raw = d.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: self.raw.usage(), mapped_at_creation: false });
        }
        q.write_buffer(&self.raw, 0, bytes);
        self.count = data.len() as u32;
    }
}

struct Target {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    color: wgpu::Texture,
    view: wgpu::TextureView,
}

struct Material {
    bind: wgpu::BindGroup,
    clear: bool,
}

pub struct Renderer {
    rs: egui_wgpu::RenderState,
    scene_buf: wgpu::Buffer,
    scene_bind: wgpu::BindGroup,
    shadow_bind: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    mat_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    cloth: wgpu::RenderPipeline,
    body: wgpu::RenderPipeline,
    floor: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    cloth_v: Buf,
    cloth_i: Buf,
    body_v: Buf,
    body_i: Buf,
    floor_v: Buf,
    lines: Buf,
    /// (fabric id, index range)
    draws: Vec<(u32, std::ops::Range<u32>)>,
    materials: HashMap<u32, Material>,
    textures: HashMap<u32, Option<wgpu::TextureView>>,
    white: wgpu::TextureView,
    target: Option<(Target, egui::TextureId)>,
}

impl Renderer {
    pub fn new(rs: egui_wgpu::RenderState) -> Renderer {
        let d = &rs.device;
        let shader =
            d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("scene"), source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()) });
        let uniform = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let texture = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let samp =
            |binding, kind| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(kind), count: None };
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let layout = |entries: &[wgpu::BindGroupLayoutEntry]| d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries });
        let scene_layout = layout(&[
            uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
            texture(1, wgpu::TextureSampleType::Depth),
            samp(2, wgpu::SamplerBindingType::Comparison),
        ]);
        let shadow_layout = layout(&[uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT)]);
        let mat_layout =
            layout(&[uniform(0, wgpu::ShaderStages::FRAGMENT), texture(1, float), texture(2, float), samp(3, wgpu::SamplerBindingType::Filtering)]);

        let scene_buf = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene"),
            size: size_of::<SceneUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_view = attachment(d, [SHADOW; 2], DEPTH, 1, wgpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default());
        let linear = wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() };
        let cmp = d.create_sampler(&wgpu::SamplerDescriptor { compare: Some(wgpu::CompareFunction::LessEqual), ..linear.clone() });
        let repeat = wgpu::AddressMode::Repeat;
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: repeat,
            address_mode_v: repeat,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..linear
        });
        let scene_bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &scene_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: scene_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&shadow_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&cmp) },
            ],
        });
        let shadow_bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &shadow_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: scene_buf.as_entire_binding() }],
        });

        let mesh_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32, 4 => Float32x4];
        let line_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        let mesh_layout =
            wgpu::VertexBufferLayout { array_stride: size_of::<Vertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &mesh_attrs };
        let line_layout =
            wgpu::VertexBufferLayout { array_stride: size_of::<LineVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &line_attrs };
        let pipeline = |vs: &str, fs: Option<&str>, groups: &[&wgpu::BindGroupLayout], buf: &wgpu::VertexBufferLayout<'_>, lines: bool, depth_write: bool| {
            let groups: Vec<_> = groups.iter().map(|g| Some(*g)).collect();
            let pl = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &groups, immediate_size: 0 });
            let targets = [Some(wgpu::ColorTargetState { format: COLOR, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })];
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[Some(buf.clone())] },
                primitive: wgpu::PrimitiveState {
                    topology: if lines { wgpu::PrimitiveTopology::LineList } else { wgpu::PrimitiveTopology::TriangleList },
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: if fs.is_some() { SAMPLES } else { 1 }, ..Default::default() },
                fragment: fs.map(|f| wgpu::FragmentState { module: &shader, entry_point: Some(f), compilation_options: Default::default(), targets: &targets }),
                multiview_mask: None,
                cache: None,
            })
        };
        let cloth = pipeline("vs", Some("fs_cloth"), &[&scene_layout, &mat_layout], &mesh_layout, false, true);
        let body = pipeline("vs", Some("fs_body"), &[&scene_layout], &mesh_layout, false, true);
        let floor = pipeline("vs", Some("fs_floor"), &[&scene_layout], &mesh_layout, false, false);
        let line = pipeline("vs_line", Some("fs_line"), &[&scene_layout], &line_layout, true, false);
        let shadow = pipeline("vs_shadow", None, &[&shadow_layout], &mesh_layout, false, true);

        let (vu, iu) = (wgpu::BufferUsages::VERTEX, wgpu::BufferUsages::INDEX);
        let mut floor_v = Buf::new(d, vu);
        let f = |x: f32, z: f32| Vertex { pos: [x, 0.0, z], normal: [0.0, 1.0, 0.0], ..Default::default() };
        floor_v.set(d, &rs.queue, &[f(-3., -3.), f(-3., 3.), f(3., 3.), f(-3., -3.), f(3., 3.), f(3., -3.)]);
        let white = upload(d, &rs.queue, &image::RgbaImage::from_pixel(1, 1, image::Rgba([255; 4])), false);
        Renderer {
            scene_bind,
            shadow_bind,
            shadow_view,
            mat_layout,
            sampler,
            cloth,
            body,
            floor,
            line,
            shadow,
            cloth_v: Buf::new(d, vu),
            cloth_i: Buf::new(d, iu),
            body_v: Buf::new(d, vu),
            body_i: Buf::new(d, iu),
            floor_v,
            lines: Buf::new(d, vu),
            draws: vec![],
            materials: HashMap::new(),
            textures: HashMap::new(),
            white,
            target: None,
            scene_buf,
            rs,
        }
    }

    pub fn set_cloth(&mut self, verts: &[Vertex], indices: &[u32], draws: Vec<(u32, std::ops::Range<u32>)>) {
        self.cloth_v.set(&self.rs.device, &self.rs.queue, verts);
        self.cloth_i.set(&self.rs.device, &self.rs.queue, indices);
        self.draws = draws;
    }
    pub fn set_body(&mut self, verts: &[Vertex], indices: &[u32]) {
        self.body_v.set(&self.rs.device, &self.rs.queue, verts);
        self.body_i.set(&self.rs.device, &self.rs.queue, indices);
    }
    pub fn set_lines(&mut self, l: &[LineVertex]) {
        self.lines.set(&self.rs.device, &self.rs.queue, l);
    }

    /// Forget decoded textures, for when another project is opened.
    pub fn clear_textures(&mut self) {
        self.textures.clear();
    }

    pub fn set_fabrics(&mut self, fabrics: &[Fabric], assets: &[Asset]) {
        let (d, q) = (self.rs.device.clone(), self.rs.queue.clone());
        self.materials.clear();
        for f in fabrics {
            let l = &f.look;
            for (id, srgb) in [(l.texture, true), (l.normal_map, false)] {
                if let Some(id) = id {
                    self.textures.entry(id).or_insert_with(|| {
                        let a = assets.iter().find(|a| a.id == id)?;
                        let img = image::load_from_memory(&a.bytes).ok()?;
                        let max = d.limits().max_texture_dimension_2d.min(4096);
                        let img = if img.width().max(img.height()) > max { img.resize(max, max, image::imageops::FilterType::Triangle) } else { img };
                        Some(upload(&d, &q, &img.to_rgba8(), srgb))
                    });
                }
            }
            let view = |id: Option<u32>| id.and_then(|i| self.textures.get(&i)).and_then(|t| t.as_ref());
            let (tex, nrm) = (view(l.texture), view(l.normal_map));
            let c = l.color.map(|c| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) });
            let u = MaterialUniform {
                color: [c[0], c[1], c[2], l.opacity],
                params: [l.roughness, l.metallic, l.sheen, l.relief],
                pattern: [l.weave as i32 as f32, 1.0 / l.texture_mm.max(1.0), tex.is_some() as u8 as f32, nrm.is_some() as u8 as f32],
            };
            let buf =
                d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::bytes_of(&u), usage: wgpu::BufferUsages::UNIFORM });
            let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.mat_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(tex.unwrap_or(&self.white)) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(nrm.unwrap_or(&self.white)) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            });
            self.materials.insert(f.id, Material { bind, clear: l.opacity < 0.999 || l.weave == gsp_core::fabric::Weave::Mesh });
        }
    }

    fn make_target(&self, size: [u32; 2]) -> Target {
        let d = &self.rs.device;
        let color = attachment(d, size, COLOR, 1, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC);
        Target {
            size,
            msaa: attachment(d, size, COLOR, SAMPLES, wgpu::TextureUsages::empty()).create_view(&Default::default()),
            depth: attachment(d, size, DEPTH, SAMPLES, wgpu::TextureUsages::empty()).create_view(&Default::default()),
            view: color.create_view(&Default::default()),
            color,
        }
    }

    fn draw(&self, t: &Target, v: &View) {
        let center = Vec3::new(0.0, 0.95, 0.0);
        let light_view = Mat4::look_at_rh(center + v.light_dir * 4.0, center, Vec3::Y);
        let u = SceneUniform {
            view_proj: v.view_proj,
            light_proj: Mat4::orthographic_rh(-1.35, 1.35, -1.35, 1.35, 0.5, 8.0) * light_view,
            eye: v.eye.extend(v.perspective as u8 as f32).to_array(),
            light: v.light_dir.extend(v.light).to_array(),
            ambient: [v.ambient, 0.0, 0.0, 0.0],
        };
        self.rs.queue.write_buffer(&self.scene_buf, 0, bytemuck::bytes_of(&u));
        let mut enc = self.rs.device.create_command_encoder(&Default::default());
        let depth = |view, store| wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store }),
            stencil_ops: None,
        };
        fn mesh(p: &mut wgpu::RenderPass<'_>, v: &Buf, i: &Buf, r: std::ops::Range<u32>) {
            if !r.is_empty() {
                p.set_vertex_buffer(0, v.raw.slice(..));
                p.set_index_buffer(i.raw.slice(..), wgpu::IndexFormat::Uint32);
                p.draw_indexed(r, 0, 0..1);
            }
        }
        {
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                depth_stencil_attachment: Some(depth(&self.shadow_view, wgpu::StoreOp::Store)),
                ..Default::default()
            });
            p.set_pipeline(&self.shadow);
            p.set_bind_group(0, &self.shadow_bind, &[]);
            if v.show_body {
                mesh(&mut p, &self.body_v, &self.body_i, 0..self.body_i.count);
            }
            if v.show_cloth {
                mesh(&mut p, &self.cloth_v, &self.cloth_i, 0..self.cloth_i.count);
            }
        }
        {
            let b = v.background.map(f64::from);
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.msaa,
                    depth_slice: None,
                    resolve_target: Some(&t.view),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: b[0], g: b[1], b: b[2], a: b[3] }), store: wgpu::StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(depth(&t.depth, wgpu::StoreOp::Discard)),
                ..Default::default()
            });
            p.set_bind_group(0, &self.scene_bind, &[]);
            if v.show_body {
                p.set_pipeline(&self.body);
                mesh(&mut p, &self.body_v, &self.body_i, 0..self.body_i.count);
            }
            if v.show_floor {
                p.set_pipeline(&self.floor);
                p.set_vertex_buffer(0, self.floor_v.raw.slice(..));
                p.draw(0..self.floor_v.count, 0..1);
            }
            if v.show_cloth {
                p.set_pipeline(&self.cloth);
                for clear in [false, true] {
                    for (f, r) in &self.draws {
                        if let Some(m) = self.materials.get(f).filter(|m| m.clear == clear) {
                            p.set_bind_group(1, &m.bind, &[]);
                            mesh(&mut p, &self.cloth_v, &self.cloth_i, r.clone());
                        }
                    }
                }
            }
            if self.lines.count > 0 {
                p.set_pipeline(&self.line);
                p.set_vertex_buffer(0, self.lines.raw.slice(..));
                p.draw(0..self.lines.count, 0..1);
            }
        }
        self.rs.queue.submit([enc.finish()]);
    }

    /// Draws into the viewport texture and returns it for egui to show.
    pub fn frame(&mut self, size: [u32; 2], v: &View) -> egui::TextureId {
        let max = self.rs.device.limits().max_texture_dimension_2d;
        let size = size.map(|s| s.clamp(1, max));
        if self.target.as_ref().is_none_or(|t| t.0.size != size) {
            let t = self.make_target(size);
            let mut r = self.rs.renderer.write();
            let id = match self.target.take() {
                Some((_, id)) => {
                    r.update_egui_texture_from_wgpu_texture(&self.rs.device, &t.view, wgpu::FilterMode::Linear, id);
                    id
                }
                None => r.register_native_texture(&self.rs.device, &t.view, wgpu::FilterMode::Linear),
            };
            drop(r);
            self.target = Some((t, id));
        }
        let (t, id) = self.target.as_ref().expect("target was just created");
        self.draw(t, v);
        *id
    }

    /// Renders one still image at any size the GPU allows.
    pub fn picture(&self, size: [u32; 2], v: &View) -> Result<image::RgbaImage, String> {
        let t = self.make_target(size);
        self.draw(&t, v);
        let row = (size[0] * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = self.rs.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * size[1]) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.rs.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            t.color.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } },
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        self.rs.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.rs.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        let data = buf.slice(..).get_mapped_range().map_err(|e| e.to_string())?;
        let mut px = Vec::with_capacity((size[0] * size[1] * 4) as usize);
        for r in data.chunks(row as usize) {
            px.extend_from_slice(&r[..size[0] as usize * 4]);
        }
        image::RgbaImage::from_raw(size[0], size[1], px).ok_or_else(|| "incomplete image".into())
    }
}

fn attachment(d: &wgpu::Device, size: [u32; 2], format: wgpu::TextureFormat, sample_count: u32, extra: wgpu::TextureUsages) -> wgpu::Texture {
    d.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | extra,
        view_formats: &[],
    })
}

/// Uploads an image with a full mip chain.
fn upload(d: &wgpu::Device, q: &wgpu::Queue, img: &image::RgbaImage, srgb: bool) -> wgpu::TextureView {
    let (w, h) = img.dimensions();
    let levels = 32 - w.max(h).leading_zeros();
    let mut data = img.as_raw().clone();
    let mut level = img.clone();
    for _ in 1..levels {
        let (a, b) = ((level.width() / 2).max(1), (level.height() / 2).max(1));
        level = image::imageops::resize(&level, a, b, image::imageops::FilterType::Triangle);
        data.extend_from_slice(level.as_raw());
    }
    d.create_texture_with_data(
        q,
        &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if srgb { wgpu::TextureFormat::Rgba8UnormSrgb } else { wgpu::TextureFormat::Rgba8Unorm },
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &data,
    )
    .create_view(&Default::default())
}
