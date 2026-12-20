use std::path::Path;
use bytemuck::{Pod, Zeroable};
use orcaview_core::{CubeData, IsosurfaceMesh, TrackballCamera};
use wgpu::util::DeviceExt;

use crate::cartoon::RibbonVertex;
use crate::instances::{AtomInstance, BondInstance, CameraUniform};
use crate::mesh::{generate_unit_cylinder, MeshVertex};
use crate::overlay_raster::{composite_overlays_on_rgba, ExportOverlay};
use crate::png_export::write_rgba_png;

/// Vertex for translucent 3D molecular orbital / electron density isosurfaces.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct IsoVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
}

impl IsoVertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<IsoVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x3,
            2 => Float32x4,
        ],
    };
}

/// Merge positive and optional negative isosurface lobes into a single GPU vertex/index buffer.
pub fn build_isosurface_vertices(
    positive: Option<&IsosurfaceMesh>,
    negative: Option<&IsosurfaceMesh>,
    pos_rgba: [f32; 4],
    neg_rgba: [f32; 4],
) -> (Vec<IsoVertex>, Vec<u32>) {
    let mut verts = Vec::new();
    let mut idxs = Vec::new();

    for (mesh_opt, color) in [(positive, pos_rgba), (negative, neg_rgba)] {
        if let Some(m) = mesh_opt {
            let base = verts.len() as u32;
            for (&p, &n) in m.positions.iter().zip(m.normals.iter()) {
                verts.push(IsoVertex {
                    position: p.to_array(),
                    normal: n.to_array(),
                    color,
                });
            }
            for &i in &m.indices {
                idxs.push(base + i);
            }
        }
    }

    (verts, idxs)
}

/// Scientific colormaps for dual-Cube surface property mapping (ESP, NCI/RDG, IGM).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceColorMap {
    /// Classic ESP: negative = red, neutral = white, positive = blue
    RedWhiteBlue,
    /// Classic NCI / RDG / IGM (openMTF): attractive = blue, vdW = green, steric = red
    BlueGreenRed,
    /// Perceptually uniform Viridis
    Viridis,
}

impl SurfaceColorMap {
    pub const ALL: &'static [Self] = &[Self::RedWhiteBlue, Self::BlueGreenRed, Self::Viridis];

    pub fn label(self) -> &'static str {
        match self {
            Self::RedWhiteBlue => "ESP 蓝白红 (红负 · 白中 · 蓝正)",
            Self::BlueGreenRed => "NCI/IGM 蓝绿红 (蓝吸引 · 绿vdW · 红排斥)",
            Self::Viridis => "Viridis 科学色带",
        }
    }

    /// Map normalized `t` in `[0.0, 1.0]` to linear RGB `[r, g, b]`.
    pub fn sample(self, t: f32) -> [f32; 3] {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::RedWhiteBlue => {
                if t < 0.5 {
                    let s = t * 2.0;
                    lerp3([0.90, 0.14, 0.14], [0.96, 0.96, 0.96], s)
                } else {
                    let s = (t - 0.5) * 2.0;
                    lerp3([0.96, 0.96, 0.96], [0.12, 0.36, 0.94], s)
                }
            }
            Self::BlueGreenRed => {
                if t < 0.5 {
                    let s = t * 2.0;
                    lerp3([0.08, 0.30, 0.95], [0.12, 0.82, 0.32], s)
                } else {
                    let s = (t - 0.5) * 2.0;
                    lerp3([0.12, 0.82, 0.32], [0.92, 0.14, 0.14], s)
                }
            }
            Self::Viridis => {
                const STOPS: [[f32; 3]; 5] = [
                    [0.267, 0.005, 0.329],
                    [0.230, 0.322, 0.546],
                    [0.128, 0.567, 0.551],
                    [0.369, 0.789, 0.383],
                    [0.993, 0.906, 0.144],
                ];
                let scaled = t * 4.0;
                let idx = (scaled.floor() as usize).min(3);
                let frac = scaled - idx as f32;
                lerp3(STOPS[idx], STOPS[idx + 1], frac)
            }
        }
    }
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Build GPU vertices for an isosurface whose vertex colors are trilinearly sampled
/// from a second property Cube (e.g. ESP on density, or sign(lambda2)*rho on RDG).
pub fn build_mapped_isosurface_vertices(
    mesh: &IsosurfaceMesh,
    color_cube: &CubeData,
    vmin: f32,
    vmax: f32,
    colormap: SurfaceColorMap,
    opacity: f32,
) -> (Vec<IsoVertex>, Vec<u32>) {
    let span = (vmax - vmin).abs().max(1e-6);
    let mut verts = Vec::with_capacity(mesh.positions.len());
    for (&p, &n) in mesh.positions.iter().zip(mesh.normals.iter()) {
        let val = color_cube.sample_trilinear_world(p).unwrap_or(0.0);
        let t = ((val - vmin) / span).clamp(0.0, 1.0);
        let rgb = colormap.sample(t);
        verts.push(IsoVertex {
            position: p.to_array(),
            normal: n.to_array(),
            color: [rgb[0], rgb[1], rgb[2], opacity],
        });
    }
    (verts, mesh.indices.clone())
}

/// Viewport / export background presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundPreset {
    DarkWorkbench,
    PublicationWhite,
    LightGray,
    Transparent,
}

impl BackgroundPreset {
    pub const ALL: &'static [Self] = &[
        Self::DarkWorkbench,
        Self::PublicationWhite,
        Self::LightGray,
        Self::Transparent,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::DarkWorkbench => "深色工作台",
            Self::PublicationWhite => "出版物纯白",
            Self::LightGray => "浅灰演示",
            Self::Transparent => "透明背景 (PNG Alpha)",
        }
    }

    pub fn clear_color(self) -> [f64; 4] {
        match self {
            Self::DarkWorkbench => [0.08, 0.09, 0.11, 1.0],
            Self::PublicationWhite => [1.0, 1.0, 1.0, 1.0],
            Self::LightGray => [0.92, 0.93, 0.95, 1.0],
            Self::Transparent => [0.0, 0.0, 0.0, 0.0],
        }
    }
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const MSAA_SAMPLES: u32 = 4;

/// Dedicated offscreen 4x MSAA Color + Depth render target for the 3D molecular viewport.
pub struct OffscreenTarget {
    pub width: u32,
    pub height: u32,
    pub color_format: wgpu::TextureFormat,
    pub msaa_color_texture: wgpu::Texture,
    pub msaa_color_view: wgpu::TextureView,
    pub resolve_texture: wgpu::Texture,
    pub resolve_view: wgpu::TextureView,
    pub depth_texture: wgpu::Texture,
    pub depth_view: wgpu::TextureView,
    pub blit_bind_group: wgpu::BindGroup,
}

impl OffscreenTarget {
    pub fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        color_format: wgpu::TextureFormat,
        blit_layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let width = width.max(1);
        let height = height.max(1);

        let msaa_color_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("orcaview_offscreen_msaa_color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: MSAA_SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format: color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let msaa_color_view =
            msaa_color_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let resolve_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("orcaview_offscreen_resolve"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let resolve_view = resolve_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("orcaview_offscreen_depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: MSAA_SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let blit_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("orcaview_blit_bg"),
            layout: blit_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&resolve_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });

        Self {
            width,
            height,
            color_format,
            msaa_color_texture,
            msaa_color_view,
            resolve_texture,
            resolve_view,
            depth_texture,
            depth_view,
            blit_bind_group,
        }
    }
}

/// GPU resources stored inside `egui_wgpu::CallbackResources`.
pub struct SceneGpuResources {
    camera_bgl: wgpu::BindGroupLayout,
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,

    cylinder_vb: wgpu::Buffer,
    cylinder_ib: wgpu::Buffer,
    cylinder_index_count: u32,

    atom_pipeline: wgpu::RenderPipeline,
    bond_pipeline: wgpu::RenderPipeline,
    ribbon_pipeline: wgpu::RenderPipeline,
    iso_pipeline: wgpu::RenderPipeline,

    atom_instance_buf: wgpu::Buffer,
    atom_instance_cap: usize,
    atom_count: u32,

    bond_instance_buf: wgpu::Buffer,
    bond_instance_cap: usize,
    bond_count: u32,

    ribbon_vb: wgpu::Buffer,
    ribbon_vb_cap: usize,
    ribbon_ib: wgpu::Buffer,
    ribbon_ib_cap: usize,
    ribbon_index_count: u32,

    iso_vb: wgpu::Buffer,
    iso_vb_cap: usize,
    iso_ib: wgpu::Buffer,
    iso_ib_cap: usize,
    iso_index_count: u32,

    blit_layout: wgpu::BindGroupLayout,
    blit_sampler: wgpu::Sampler,
    blit_pipeline: wgpu::RenderPipeline,

    target: OffscreenTarget,
}

impl SceneGpuResources {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("orcaview_camera_ubo"),
            contents: bytemuck::bytes_of(&CameraUniform {
                view: glam::Mat4::IDENTITY.to_cols_array_2d(),
                proj: glam::Mat4::IDENTITY.to_cols_array_2d(),
                view_proj: glam::Mat4::IDENTITY.to_cols_array_2d(),
                eye_pos: [0.0, 0.0, 10.0, 1.0],
                hover_index: -1,
                _pad: [0; 3],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let camera_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("orcaview_camera_bgl"),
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

        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("orcaview_camera_bg"),
            layout: &camera_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });

        let (cyl_verts, cyl_idx) = generate_unit_cylinder(16);
        let cylinder_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("orcaview_cyl_vb"),
            contents: bytemuck::cast_slice(&cyl_verts),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let cylinder_ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("orcaview_cyl_ib"),
            contents: bytemuck::cast_slice(&cyl_idx),
            usage: wgpu::BufferUsages::INDEX,
        });

        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("orcaview_scene_layout"),
            bind_group_layouts: &[&camera_bgl],
            push_constant_ranges: &[],
        });

        let atom_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("orcaview_atom_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/atom_instanced.wgsl").into()),
        });
        let atom_instance_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<AtomInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                2 => Float32x3,
                3 => Float32,
                4 => Float32x3,
                5 => Uint32,
            ],
        };
        let atom_pipeline = create_3d_pipeline(
            device,
            "orcaview_atom_impostor_pipeline",
            &scene_layout,
            &atom_shader,
            &[atom_instance_layout],
            target_format,
            None, // billboard quad does not need backface culling
        );

        let bond_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("orcaview_bond_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/bond_instanced.wgsl").into()),
        });
        let bond_instance_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<BondInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                2 => Float32x3,
                3 => Float32,
                4 => Float32x3,
                5 => Uint32,
                6 => Float32x3,
            ],
        };
        let bond_pipeline = create_3d_pipeline(
            device,
            "orcaview_bond_pipeline",
            &scene_layout,
            &bond_shader,
            &[MeshVertex::LAYOUT, bond_instance_layout],
            target_format,
            Some(wgpu::Face::Back),
        );

        let ribbon_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("orcaview_ribbon_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/ribbon.wgsl").into()),
        });
        let ribbon_pipeline = create_3d_pipeline(
            device,
            "orcaview_ribbon_pipeline",
            &scene_layout,
            &ribbon_shader,
            &[RibbonVertex::LAYOUT],
            target_format,
            None, // double-sided ribbon avoids any torsion seam artifacts
        );

        let iso_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("orcaview_iso_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/isosurface.wgsl").into()),
        });
        let iso_pipeline = create_translucent_pipeline(
            device,
            "orcaview_iso_pipeline",
            &scene_layout,
            &iso_shader,
            &[IsoVertex::LAYOUT],
            target_format,
        );

        let initial_cap = 256;
        let atom_instance_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orcaview_atom_instances"),
            size: (initial_cap * std::mem::size_of::<AtomInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bond_instance_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orcaview_bond_instances"),
            size: (initial_cap * std::mem::size_of::<BondInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ribbon_vb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orcaview_ribbon_vb"),
            size: (initial_cap * std::mem::size_of::<RibbonVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ribbon_ib = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orcaview_ribbon_ib"),
            size: (initial_cap * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let iso_vb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orcaview_iso_vb"),
            size: (initial_cap * std::mem::size_of::<IsoVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let iso_ib = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orcaview_iso_ib"),
            size: (initial_cap * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("orcaview_blit_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let blit_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("orcaview_blit_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("orcaview_blit_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/blit.wgsl").into()),
        });
        let blit_pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("orcaview_blit_pl_layout"),
            bind_group_layouts: &[&blit_layout],
            push_constant_ranges: &[],
        });
        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("orcaview_blit_pipeline"),
            layout: Some(&blit_pl_layout),
            vertex: wgpu::VertexState {
                module: &blit_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &blit_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let target =
            OffscreenTarget::new(device, 64, 64, target_format, &blit_layout, &blit_sampler);

        Self {
            camera_bgl,
            camera_buffer,
            camera_bind_group,
            cylinder_vb,
            cylinder_ib,
            cylinder_index_count: cyl_idx.len() as u32,
            atom_pipeline,
            bond_pipeline,
            ribbon_pipeline,
            iso_pipeline,
            atom_instance_buf,
            atom_instance_cap: initial_cap,
            atom_count: 0,
            bond_instance_buf,
            bond_instance_cap: initial_cap,
            bond_count: 0,
            ribbon_vb,
            ribbon_vb_cap: initial_cap,
            ribbon_ib,
            ribbon_ib_cap: initial_cap,
            ribbon_index_count: 0,
            iso_vb,
            iso_vb_cap: initial_cap,
            iso_ib,
            iso_ib_cap: initial_cap,
            iso_index_count: 0,
            blit_layout,
            blit_sampler,
            blit_pipeline,
            target,
        }
    }

    pub fn prepare_and_render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        camera: &CameraUniform,
        clear_color: [f64; 4],
        atoms: Option<&[AtomInstance]>,
        bonds: Option<&[BondInstance]>,
        ribbon: Option<(&[RibbonVertex], &[u32])>,
        isosurface: Option<(&[IsoVertex], &[u32])>,
    ) {
        let w = width.max(1);
        let h = height.max(1);
        if self.target.width != w || self.target.height != h {
            self.target = OffscreenTarget::new(
                device,
                w,
                h,
                self.target.color_format,
                &self.blit_layout,
                &self.blit_sampler,
            );
        }

        queue.write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(camera));

        if let Some(atoms) = atoms {
            if atoms.len() > self.atom_instance_cap {
                self.atom_instance_cap = atoms.len().next_power_of_two();
                self.atom_instance_buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("orcaview_atom_instances"),
                    size: (self.atom_instance_cap * std::mem::size_of::<AtomInstance>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            if !atoms.is_empty() {
                queue.write_buffer(&self.atom_instance_buf, 0, bytemuck::cast_slice(atoms));
            }
            self.atom_count = atoms.len() as u32;
        }

        if let Some(bonds) = bonds {
            if bonds.len() > self.bond_instance_cap {
                self.bond_instance_cap = bonds.len().next_power_of_two();
                self.bond_instance_buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("orcaview_bond_instances"),
                    size: (self.bond_instance_cap * std::mem::size_of::<BondInstance>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            if !bonds.is_empty() {
                queue.write_buffer(&self.bond_instance_buf, 0, bytemuck::cast_slice(bonds));
            }
            self.bond_count = bonds.len() as u32;
        }

        if let Some((verts, idxs)) = ribbon {
            if verts.len() > self.ribbon_vb_cap {
                self.ribbon_vb_cap = verts.len().next_power_of_two();
                self.ribbon_vb = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("orcaview_ribbon_vb"),
                    size: (self.ribbon_vb_cap * std::mem::size_of::<RibbonVertex>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            if idxs.len() > self.ribbon_ib_cap {
                self.ribbon_ib_cap = idxs.len().next_power_of_two();
                self.ribbon_ib = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("orcaview_ribbon_ib"),
                    size: (self.ribbon_ib_cap * std::mem::size_of::<u32>()) as u64,
                    usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            if !verts.is_empty() && !idxs.is_empty() {
                queue.write_buffer(&self.ribbon_vb, 0, bytemuck::cast_slice(verts));
                queue.write_buffer(&self.ribbon_ib, 0, bytemuck::cast_slice(idxs));
            }
            self.ribbon_index_count = idxs.len() as u32;
        }

        if let Some((verts, idxs)) = isosurface {
            if verts.len() > self.iso_vb_cap {
                self.iso_vb_cap = verts.len().next_power_of_two();
                self.iso_vb = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("orcaview_iso_vb"),
                    size: (self.iso_vb_cap * std::mem::size_of::<IsoVertex>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            if idxs.len() > self.iso_ib_cap {
                self.iso_ib_cap = idxs.len().next_power_of_two();
                self.iso_ib = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("orcaview_iso_ib"),
                    size: (self.iso_ib_cap * std::mem::size_of::<u32>()) as u64,
                    usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            if !verts.is_empty() && !idxs.is_empty() {
                queue.write_buffer(&self.iso_vb, 0, bytemuck::cast_slice(verts));
                queue.write_buffer(&self.iso_ib, 0, bytemuck::cast_slice(idxs));
            }
            self.iso_index_count = idxs.len() as u32;
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("orcaview_3d_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.target.msaa_color_view,
                resolve_target: Some(&self.target.resolve_view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: clear_color[0],
                        g: clear_color[1],
                        b: clear_color[2],
                        a: clear_color[3],
                    }),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.target.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });

        if self.ribbon_index_count > 0 {
            pass.set_pipeline(&self.ribbon_pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            pass.set_vertex_buffer(0, self.ribbon_vb.slice(..));
            pass.set_index_buffer(self.ribbon_ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.ribbon_index_count, 0, 0..1);
        }

        if self.bond_count > 0 {
            pass.set_pipeline(&self.bond_pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            pass.set_vertex_buffer(0, self.cylinder_vb.slice(..));
            pass.set_vertex_buffer(1, self.bond_instance_buf.slice(..));
            pass.set_index_buffer(self.cylinder_ib.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(0..self.cylinder_index_count, 0, 0..self.bond_count);
        }

        if self.atom_count > 0 {
            pass.set_pipeline(&self.atom_pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            pass.set_vertex_buffer(0, self.atom_instance_buf.slice(..));
            // 6 vertices (2 triangles) per atom impostor quad.
            pass.draw(0..6, 0..self.atom_count);
        }

        if self.iso_index_count > 0 {
            pass.set_pipeline(&self.iso_pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            pass.set_vertex_buffer(0, self.iso_vb.slice(..));
            pass.set_index_buffer(self.iso_ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.iso_index_count, 0, 0..1);
        }
    }

    pub fn blit(&self, render_pass: &mut wgpu::RenderPass<'static>) {
        render_pass.set_pipeline(&self.blit_pipeline);
        render_pass.set_bind_group(0, &self.target.blit_bind_group, &[]);
        render_pass.draw(0..3, 0..1);
    }

    /// Render the currently uploaded 3D molecular scene to an independent high-resolution
    /// 4x MSAA offscreen target and save it as a lossless 32-bit RGBA PNG (supports Alpha=0).
    pub fn render_offscreen_png(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        camera: &CameraUniform,
        clear_color: [f64; 4],
        overlays: Option<(&TrackballCamera, &[ExportOverlay])>,
        output_path: &Path,
    ) -> Result<(), String> {
        let w = width.clamp(64, 8192);
        let h = height.clamp(64, 8192);
        let color_format = self.target.color_format;

        let msaa_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("orcaview_export_msaa_color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: MSAA_SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format: color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let msaa_view = msaa_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let resolve_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("orcaview_export_resolve"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let resolve_view = resolve_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("orcaview_export_depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: MSAA_SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let export_cam_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("orcaview_export_camera_ubo"),
            contents: bytemuck::bytes_of(camera),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let export_cam_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("orcaview_export_camera_bg"),
            layout: &self.camera_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: export_cam_buf.as_entire_binding(),
            }],
        });

        let bytes_per_pixel = 4u32;
        let unpadded_bytes_per_row = w * bytes_per_pixel;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
        let buffer_size = (padded_bytes_per_row as u64) * (h as u64);

        let readback_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("orcaview_export_readback"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("orcaview_export_encoder"),
        });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("orcaview_export_3d_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &msaa_view,
                    resolve_target: Some(&resolve_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear_color[0],
                            g: clear_color[1],
                            b: clear_color[2],
                            a: clear_color[3],
                        }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            if self.ribbon_index_count > 0 {
                pass.set_pipeline(&self.ribbon_pipeline);
                pass.set_bind_group(0, &export_cam_bg, &[]);
                pass.set_vertex_buffer(0, self.ribbon_vb.slice(..));
                pass.set_index_buffer(self.ribbon_ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.ribbon_index_count, 0, 0..1);
            }
            if self.bond_count > 0 {
                pass.set_pipeline(&self.bond_pipeline);
                pass.set_bind_group(0, &export_cam_bg, &[]);
                pass.set_vertex_buffer(0, self.cylinder_vb.slice(..));
                pass.set_vertex_buffer(1, self.bond_instance_buf.slice(..));
                pass.set_index_buffer(self.cylinder_ib.slice(..), wgpu::IndexFormat::Uint16);
                pass.draw_indexed(0..self.cylinder_index_count, 0, 0..self.bond_count);
            }
            if self.atom_count > 0 {
                pass.set_pipeline(&self.atom_pipeline);
                pass.set_bind_group(0, &export_cam_bg, &[]);
                pass.set_vertex_buffer(0, self.atom_instance_buf.slice(..));
                pass.draw(0..6, 0..self.atom_count);
            }
            if self.iso_index_count > 0 {
                pass.set_pipeline(&self.iso_pipeline);
                pass.set_bind_group(0, &export_cam_bg, &[]);
                pass.set_vertex_buffer(0, self.iso_vb.slice(..));
                pass.set_index_buffer(self.iso_ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.iso_index_count, 0, 0..1);
            }
        }

        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture {
                texture: &resolve_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyBuffer {
                buffer: &readback_buf,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );

        queue.submit(std::iter::once(encoder.finish()));

        let slice = readback_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::Maintain::Wait);

        rx.recv()
            .map_err(|e| format!("GPU readback channel failed: {e}"))?
            .map_err(|e| format!("GPU buffer map failed: {e:?}"))?;

        let mapped = slice.get_mapped_range();
        let is_bgra = matches!(
            color_format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..(h as usize) {
            let src_start = y * (padded_bytes_per_row as usize);
            let dst_start = y * (unpadded_bytes_per_row as usize);
            let src_row = &mapped[src_start..src_start + (unpadded_bytes_per_row as usize)];
            let dst_row = &mut rgba[dst_start..dst_start + (unpadded_bytes_per_row as usize)];
            if is_bgra {
                for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
            } else {
                dst_row.copy_from_slice(src_row);
            }
        }
        drop(mapped);
        readback_buf.unmap();

        if let Some((cam, ovs)) = overlays {
            composite_overlays_on_rgba(&mut rgba, w, h, cam, ovs);
        }

        write_rgba_png(output_path, w, h, &rgba).map_err(|e| format!("PNG 写入失败: {e}"))
    }
}

fn create_3d_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    buffers: &[wgpu::VertexBufferLayout<'_>],
    color_format: wgpu::TextureFormat,
    cull_mode: Option<wgpu::Face>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers,
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Less,
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: MSAA_SAMPLES,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview: None,
        cache: None,
    })
}

fn create_translucent_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    buffers: &[wgpu::VertexBufferLayout<'_>],
    color_format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers,
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: false,
            depth_compare: wgpu::CompareFunction::Less,
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: MSAA_SAMPLES,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview: None,
        cache: None,
    })
}
