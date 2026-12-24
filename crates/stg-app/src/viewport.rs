//! The 3D viewport: an orbit camera and a small wgpu renderer that draws the
//! mesh plus the printer's build plate into an offscreen texture, which the
//! UI then shows as an image. Keeping it offscreen means it doesn't depend on
//! egui's own render pass settings (depth buffer, MSAA).

use eframe::wgpu::{self, util::DeviceExt};
use glam::{Mat4, Vec3};
use stg_core::Mesh;
use stg_core::sdf::Aabb;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;

/// Orbit camera around a target point, Z up.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub target: Vec3,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: -0.6,
            pitch: 0.45,
            distance: 450.0,
            target: Vec3::new(0.0, 0.0, 60.0),
        }
    }
}

impl Camera {
    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cp * sy, -cp * cy, sp) * self.distance
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let near = (self.distance * 0.01).max(0.5);
        // wgpu uses DirectX-style clip space: depth 0..1, Y up.
        let proj = glam::camera::rh::proj::directx::perspective(
            35f32.to_radians(),
            aspect.max(1e-3),
            near,
            self.distance * 10.0,
        );
        proj * glam::camera::rh::view::look_at_mat4(self.eye(), self.target, Vec3::Z)
    }

    /// Drag to orbit; `dx`, `dy` in points.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(-1.5, 1.5);
    }

    /// Drag to pan; `dx`, `dy` in points, `height` is the viewport height in points.
    pub fn pan(&mut self, dx: f32, dy: f32, height: f32) {
        let per_point = 2.0 * self.distance * (17.5f32.to_radians()).tan() / height.max(1.0);
        let fwd = (self.target - self.eye()).normalize();
        let right = fwd.cross(Vec3::Z).normalize_or(Vec3::X);
        let up = right.cross(fwd);
        self.target += (-right * dx + up * dy) * per_point;
    }

    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(20.0, 5000.0);
    }

    /// Frame a bounding box, keeping the current viewing angle.
    pub fn frame(&mut self, b: &Aabb) {
        self.target = b.center();
        let r = (b.size().length() * 0.5).max(10.0);
        self.distance = r / (17.5f32.to_radians()).sin() * 1.1;
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MeshVertex {
    pos: [f32; 3],
    normal: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LineVertex {
    pos: [f32; 3],
    colour: [f32; 4],
}

/// A mesh made ready for the graphics card. That takes a while for a big one,
/// so do it off the UI thread.
pub struct Drawable {
    vertices: Vec<MeshVertex>,
    triangles: Vec<[u32; 3]>,
}

impl Drawable {
    pub fn new(mesh: &Mesh) -> Self {
        let vertices = mesh
            .vertices
            .iter()
            .zip(mesh.vertex_normals())
            .map(|(p, n)| MeshVertex {
                pos: p.to_array(),
                normal: n.to_array(),
            })
            .collect();
        Self {
            vertices,
            triangles: mesh.triangles.clone(),
        }
    }
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

struct Target {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
}

pub struct Renderer {
    mesh_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    mesh: Option<GpuMesh>,
    lines: Option<(wgpu::Buffer, u32)>,
    target: Option<Target>,
}

impl Renderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("stg shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("stg uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("stg bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("stg bind group"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("stg layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = |label, vs, fs, attrs: &[wgpu::VertexAttribute], stride, topology, cull| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: stride,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: attrs,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let mesh_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let line_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        let mesh_pipeline = pipeline(
            "stg mesh",
            "vs_mesh",
            "fs_mesh",
            &mesh_attrs,
            std::mem::size_of::<MeshVertex>() as u64,
            wgpu::PrimitiveTopology::TriangleList,
            Some(wgpu::Face::Back),
        );
        let line_pipeline = pipeline(
            "stg lines",
            "vs_line",
            "fs_line",
            &line_attrs,
            std::mem::size_of::<LineVertex>() as u64,
            wgpu::PrimitiveTopology::LineList,
            None,
        );

        Self {
            mesh_pipeline,
            line_pipeline,
            uniforms,
            bind_group,
            mesh: None,
            lines: None,
            target: None,
        }
    }

    pub fn set_mesh(&mut self, device: &wgpu::Device, mesh: &Drawable) {
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("stg mesh vertices"),
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("stg mesh indices"),
            contents: bytemuck::cast_slice(&mesh.triangles),
            usage: wgpu::BufferUsages::INDEX,
        });
        self.mesh = Some(GpuMesh {
            vertices,
            indices,
            count: mesh.triangles.len() as u32 * 3,
        });
    }

    /// Draw the build plate grid and the build volume outline. The outline is
    /// red when the part doesn't fit.
    pub fn set_build_volume(&mut self, device: &wgpu::Device, volume: Vec3, fits: bool) {
        let mut v = Vec::new();
        let (hx, hy, z) = (volume.x * 0.5, volume.y * 0.5, volume.z);
        let grid = [0.0, 0.0, 0.0, 0.18];
        let mut line = |a: [f32; 3], b: [f32; 3], c: [f32; 4]| {
            v.push(LineVertex { pos: a, colour: c });
            v.push(LineVertex { pos: b, colour: c });
        };
        let step = 16.0;
        let n = (volume.x / step).round() as i32;
        for i in 0..=n {
            let x = -hx + i as f32 * step;
            line([x, -hy, 0.0], [x, hy, 0.0], grid);
        }
        let n = (volume.y / step).round() as i32;
        for i in 0..=n {
            let y = -hy + i as f32 * step;
            line([-hx, y, 0.0], [hx, y, 0.0], grid);
        }
        let edge = if fits {
            [0.15, 0.35, 0.8, 0.45]
        } else {
            [0.85, 0.1, 0.1, 0.9]
        };
        let c = [[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]];
        for i in 0..4 {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            line([a[0], a[1], 0.0], [b[0], b[1], 0.0], edge);
            line([a[0], a[1], z], [b[0], b[1], z], edge);
            line([a[0], a[1], 0.0], [a[0], a[1], z], edge);
        }
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("stg lines"),
            contents: bytemuck::cast_slice(&v),
            usage: wgpu::BufferUsages::VERTEX,
        });
        self.lines = Some((buf, v.len() as u32));
    }

    /// Render at `size` pixels. Returns true when the colour texture was
    /// (re)created, so the caller must re-register it with egui.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &Camera,
        size: [u32; 2],
    ) -> bool {
        let size = [size[0].max(1), size[1].max(1)];
        let recreated = self.target.as_ref().is_none_or(|t| t.size != size);
        if recreated {
            self.target = Some(make_target(device, size));
        }
        let t = self.target.as_ref().expect("target exists");

        let u = Uniforms {
            view_proj: camera
                .view_proj(size[0] as f32 / size[1] as f32)
                .to_cols_array_2d(),
            eye: camera.eye().extend(1.0).to_array(),
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("stg viewport"),
        });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("stg viewport pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.msaa,
                    depth_slice: None,
                    resolve_target: Some(&t.color_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.52,
                            g: 0.53,
                            b: 0.55,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind_group, &[]);
            if let Some(m) = &self.mesh {
                pass.set_pipeline(&self.mesh_pipeline);
                pass.set_vertex_buffer(0, m.vertices.slice(..));
                pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..m.count, 0, 0..1);
            }
            if let Some((buf, n)) = &self.lines {
                pass.set_pipeline(&self.line_pipeline);
                pass.set_vertex_buffer(0, buf.slice(..));
                pass.draw(0..*n, 0..1);
            }
        }
        queue.submit([enc.finish()]);
        recreated
    }

    pub fn color_view(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|t| &t.color_view)
    }

    pub fn color_texture(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|t| &t.color)
    }
}

fn make_target(device: &wgpu::Device, size: [u32; 2]) -> Target {
    let extent = wgpu::Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: 1,
    };
    let tex = |label, format, samples, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: extent,
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let msaa = tex(
        "stg msaa",
        COLOR_FORMAT,
        SAMPLES,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let depth = tex(
        "stg depth",
        DEPTH_FORMAT,
        SAMPLES,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let color = tex(
        "stg color",
        COLOR_FORMAT,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
    );
    Target {
        size,
        msaa: msaa.create_view(&Default::default()),
        depth: depth.create_view(&Default::default()),
        color_view: color.create_view(&Default::default()),
        color,
    }
}
