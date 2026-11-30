//! Draws a map's style into one surface.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{DMat4, Mat4};
use whisker_surface::{FrameInfo, SurfaceSize};
use whisker_wgpu::{Gpu, LayerTarget, Renderer, wgpu};

use crate::camera::{Ground, View};
use crate::geo::{PlacedTile, TileId, globe_cells};
use crate::map::{LayerSlot, MapInner, StyleState};
use crate::style::color::Rgba;
use crate::style::expr::Context;
use crate::style::{Layer, LayerKind};
use crate::tiles::bucket::{
    CircleVertex, EXTENT, ExtrusionVertex, FillVertex, Geometry, LineVertex,
};
use crate::tiles::{LoadedTile, TileContent, TileSource};

pub(crate) mod labels;
mod terrain;

pub(crate) use labels::PlacedLabel;

pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
const MSAA_SAMPLES: u32 = 4;

/// The atmosphere's glow at the globe's edge and the space beyond, premultiplied sRGB.
const HALO: [f32; 4] = [0.78, 0.88, 1.0, 1.0];
const SPACE: [f32; 4] = [0.05, 0.08, 0.16, 1.0];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct FrameUniform {
    viewport: [f32; 4],
    light: [f32; 4],
    light_color: [f32; 4],
    globe: [[f32; 4]; 4],
    globe_inverse: [[f32; 4]; 4],
    globe_params: [f32; 4],
    camera_dir: [f32; 4],
    halo: [f32; 4],
    space: [f32; 4],
    terrain: [f32; 4],
    inverse: [[f32; 4]; 4],
    sky_color: [f32; 4],
    horizon_color: [f32; 4],
    fog_color: [f32; 4],
    sky: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub(crate) struct DrawUniform {
    pub matrix: [[f32; 4]; 4],
    pub color: [f32; 4],
    pub params: [f32; 4],
    pub extra: [f32; 4],
    pub color2: [f32; 4],
    pub dash0: [f32; 4],
    pub dash1: [f32; 4],
    pub tile: [f32; 4],
    pub dem: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Program {
    ClearMask,
    Mask,
    Background,
    Fill,
    FillPattern,
    Line,
    LinePattern,
    LineGradient,
    Circle,
    Raster,
    /// Writes the extrusions' depth so that `Extrusion` colors only the surface in front.
    ExtrusionDepth,
    Extrusion,
    ExtrusionPattern,
    Symbol,
    /// The background on the globe's surface rather than across the screen.
    GlobeBackground,
    Atmosphere,
    Hillshade,
    ColorRelief,
    /// A terrain tile raised over its heights, colored by its drape.
    Ground,
    Sky,
}

pub(crate) struct Shared {
    pub frame_layout: wgpu::BindGroupLayout,
    pub draw_layout: wgpu::BindGroupLayout,
    pub texture_layout: wgpu::BindGroupLayout,
    pub heights_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pub symbol_shader: wgpu::ShaderModule,
    pub linear: wgpu::Sampler,
    /// Tile-sized meshes cut into 1, 2, 4 … 32 cells each way, indexed by the power of two.
    grids: Vec<GpuMesh>,
    ground: GpuMesh,
    pub empty_texture: wgpu::BindGroup,
    pub empty_heights: wgpu::BindGroup,
    pipelines: RefCell<HashMap<(Program, wgpu::TextureFormat, u32), wgpu::RenderPipeline>>,
}

thread_local! {
    static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

fn shared(gpu: &Gpu) -> Rc<Shared> {
    SHARED.with_borrow_mut(|shared| {
        shared
            .get_or_insert_with(|| Rc::new(Shared::new(gpu)))
            .clone()
    })
}

pub(crate) fn buffer(
    gpu: &Gpu,
    label: &str,
    contents: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (contents.len() as u64)
            .next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
            .max(4),
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if contents.len().is_multiple_of(4) {
        gpu.queue.write_buffer(&buffer, 0, contents);
    } else {
        let mut padded = contents.to_vec();
        padded.resize(buffer.size() as usize, 0);
        gpu.queue.write_buffer(&buffer, 0, &padded);
    }
    buffer
}

impl Shared {
    fn new(gpu: &Gpu) -> Shared {
        let device = &gpu.device;
        let uniform = |dynamic: bool, size: usize| wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: wgpu::BufferSize::new(size as u64),
            },
            count: None,
        };
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("whisker-map frame"),
            entries: &[uniform(false, size_of::<FrameUniform>())],
        });
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("whisker-map draw"),
            entries: &[uniform(true, size_of::<DrawUniform>())],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("whisker-map texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let heights_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("whisker-map heights"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("whisker-map"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&draw_layout),
                Some(&texture_layout),
                Some(&heights_layout),
            ],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("whisker-map"),
            source: wgpu::ShaderSource::Wgsl(include_str!("map.wgsl").into()),
        });
        let symbol_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("whisker-map symbols"),
            source: wgpu::ShaderSource::Wgsl(include_str!("symbol.wgsl").into()),
        });
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("whisker-map linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let grids = (0..6).map(|power| grid_mesh(gpu, 1 << power)).collect();
        let empty = upload_texture(
            gpu,
            &texture_layout,
            &linear,
            1,
            1,
            &[0, 0, 0, 0],
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let empty_heights = heights_bind_group(gpu, &heights_layout, 1, &[0.0]);
        Shared {
            frame_layout,
            draw_layout,
            texture_layout,
            heights_layout,
            layout,
            shader,
            symbol_shader,
            linear,
            grids,
            ground: ground_mesh(gpu, 128),
            empty_texture: empty.1,
            empty_heights,
            pipelines: RefCell::new(HashMap::new()),
        }
    }

    fn draw_grid(&self, pass: &mut wgpu::RenderPass, cells: u32) {
        let grid = &self.grids[(cells.trailing_zeros() as usize).min(self.grids.len() - 1)];
        pass.set_vertex_buffer(0, grid.vertices.slice(..));
        pass.set_index_buffer(grid.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..grid.count, 0, 0..1);
    }

    pub fn pipeline(
        &self,
        gpu: &Gpu,
        program: Program,
        format: wgpu::TextureFormat,
        samples: u32,
    ) -> wgpu::RenderPipeline {
        self.pipelines
            .borrow_mut()
            .entry((program, format, samples))
            .or_insert_with(|| self.create(gpu, program, format, samples))
            .clone()
    }

    fn create(
        &self,
        gpu: &Gpu,
        program: Program,
        format: wgpu::TextureFormat,
        samples: u32,
    ) -> wgpu::RenderPipeline {
        let attrs_fill = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
        let attrs_line = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4];
        let attrs_circle = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4];
        let attrs_quad = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2];
        let attrs_ground = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32];
        let attrs_extrusion =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4];
        let attrs_symbol = labels::SYMBOL_ATTRIBUTES;
        let (module, vs, fs, stride, attributes): (_, _, _, usize, &[wgpu::VertexAttribute]) =
            match program {
                Program::ClearMask | Program::Background => {
                    (&self.shader, "vs_screen", "fs_solid", 0, &[])
                }
                Program::Atmosphere => (&self.shader, "vs_screen", "fs_atmosphere", 0, &[]),
                Program::Sky => (&self.shader, "vs_screen", "fs_sky", 0, &[]),
                Program::Hillshade => (&self.shader, "vs_raster", "fs_hillshade", 16, &attrs_quad),
                Program::ColorRelief => (
                    &self.shader,
                    "vs_raster",
                    "fs_color_relief",
                    16,
                    &attrs_quad,
                ),
                Program::Ground => (&self.shader, "vs_ground", "fs_ground", 20, &attrs_ground),
                Program::GlobeBackground => {
                    (&self.shader, "vs_screen", "fs_globe_background", 0, &[])
                }
                Program::Mask => (&self.shader, "vs_mask", "fs_solid", 16, &attrs_quad[..1]),
                Program::Fill => (
                    &self.shader,
                    "vs_fill",
                    "fs_fill",
                    size_of::<FillVertex>(),
                    &attrs_fill,
                ),
                Program::FillPattern => (
                    &self.shader,
                    "vs_fill_pattern",
                    "fs_fill_pattern",
                    size_of::<FillVertex>(),
                    &attrs_fill,
                ),
                Program::Line | Program::LinePattern | Program::LineGradient => (
                    &self.shader,
                    "vs_line",
                    match program {
                        Program::LinePattern => "fs_line_pattern",
                        Program::LineGradient => "fs_line_gradient",
                        _ => "fs_line",
                    },
                    size_of::<LineVertex>(),
                    &attrs_line,
                ),
                Program::Circle => (
                    &self.shader,
                    "vs_circle",
                    "fs_circle",
                    size_of::<CircleVertex>(),
                    &attrs_circle,
                ),
                Program::Raster => (&self.shader, "vs_raster", "fs_raster", 16, &attrs_quad),
                Program::Extrusion | Program::ExtrusionDepth | Program::ExtrusionPattern => (
                    &self.shader,
                    "vs_extrusion",
                    if program == Program::ExtrusionPattern {
                        "fs_extrusion_pattern"
                    } else {
                        "fs_extrusion"
                    },
                    size_of::<ExtrusionVertex>(),
                    &attrs_extrusion,
                ),
                Program::Symbol => (
                    &self.symbol_shader,
                    "vs_symbol",
                    "fs_symbol",
                    size_of::<labels::SymbolVertex>(),
                    &attrs_symbol,
                ),
            };
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: stride as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes,
        })];
        let masking = matches!(program, Program::ClearMask | Program::Mask);
        let stencil_face = |compare, pass| wgpu::StencilFaceState {
            compare,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: pass,
        };
        let stencil = match program {
            Program::ClearMask | Program::Mask => {
                let face = stencil_face(
                    wgpu::CompareFunction::Always,
                    wgpu::StencilOperation::Replace,
                );
                wgpu::StencilState {
                    front: face,
                    back: face,
                    read_mask: 0xff,
                    write_mask: 0xff,
                }
            }
            Program::Fill
            | Program::FillPattern
            | Program::Line
            | Program::LinePattern
            | Program::LineGradient
            | Program::Raster
            | Program::Hillshade
            | Program::ColorRelief => {
                let face = stencil_face(wgpu::CompareFunction::Equal, wgpu::StencilOperation::Keep);
                wgpu::StencilState {
                    front: face,
                    back: face,
                    read_mask: 0xff,
                    write_mask: 0,
                }
            }
            // Extrusions rise past their tile's ground on screen and circles past its edge, or the
            // globe's limb, so the tile mask would cut them.
            _ => wgpu::StencilState::default(),
        };
        let depth = matches!(
            program,
            Program::Extrusion | Program::ExtrusionDepth | Program::ExtrusionPattern
        );
        gpu.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("whisker-map"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: if stride == 0 { &[] } else { &buffers },
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: if masking || program == Program::ExtrusionDepth {
                            wgpu::ColorWrites::empty()
                        } else {
                            wgpu::ColorWrites::ALL
                        },
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: if depth { Some(wgpu::Face::Back) } else { None },
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(matches!(
                        program,
                        Program::ExtrusionDepth | Program::Ground
                    )),
                    depth_compare: Some(match program {
                        Program::ExtrusionDepth => wgpu::CompareFunction::LessEqual,
                        Program::Ground => wgpu::CompareFunction::Less,
                        Program::Extrusion | Program::ExtrusionPattern => {
                            wgpu::CompareFunction::Equal
                        }
                        _ => wgpu::CompareFunction::Always,
                    }),
                    stencil,
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            })
    }
}

/// A tile's square, 0 to `EXTENT` with texture coordinates 0 to 1, cut into `cells` each way.
fn grid_mesh(gpu: &Gpu, cells: u32) -> GpuMesh {
    let mut vertices: Vec<[f32; 4]> = Vec::new();
    for j in 0..=cells {
        for i in 0..=cells {
            let (u, v) = (i as f32 / cells as f32, j as f32 / cells as f32);
            vertices.push([u * EXTENT, v * EXTENT, u, v]);
        }
    }
    let mut indices = Vec::new();
    let row = cells + 1;
    for j in 0..cells {
        for i in 0..cells {
            let a = j * row + i;
            indices.extend_from_slice(&[a, a + 1, a + row, a + 1, a + row + 1, a + row]);
        }
    }
    GpuMesh::new(gpu, &vertices, &indices)
}

/// A terrain tile's square cut into `cells` each way, with skirts hanging from its edges so that
/// neighbours of different heights leave no gap; the last attribute is 1 on a skirt's bottom.
fn ground_mesh(gpu: &Gpu, cells: u32) -> GpuMesh {
    let mut vertices: Vec<[f32; 5]> = Vec::new();
    for j in 0..=cells {
        for i in 0..=cells {
            let (u, v) = (i as f32 / cells as f32, j as f32 / cells as f32);
            vertices.push([u * EXTENT, v * EXTENT, u, v, 0.0]);
        }
    }
    let mut indices = Vec::new();
    let row = cells + 1;
    for j in 0..cells {
        for i in 0..cells {
            let a = j * row + i;
            indices.extend_from_slice(&[a, a + 1, a + row, a + 1, a + row + 1, a + row]);
        }
    }
    let edges: [Vec<u32>; 4] = [
        (0..=cells).collect(),
        (0..=cells).map(|i| cells * row + i).collect(),
        (0..=cells).map(|j| j * row).collect(),
        (0..=cells).map(|j| j * row + cells).collect(),
    ];
    for edge in edges {
        let start = vertices.len() as u32;
        for &top in &edge {
            let mut bottom = vertices[top as usize];
            bottom[4] = 1.0;
            vertices.push(bottom);
        }
        for k in 0..cells as usize {
            let (a, b) = (edge[k], edge[k + 1]);
            let (c, d) = (start + k as u32, start + k as u32 + 1);
            indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
    GpuMesh::new(gpu, &vertices, &indices)
}

/// A heights texture of `size` samples across inside a one-sample border, in meters.
pub(crate) fn heights_bind_group(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    side: u32,
    data: &[f32],
) -> wgpu::BindGroup {
    let size = wgpu::Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("whisker-map heights"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(data),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(side * 4),
            rows_per_image: Some(side),
        },
        size,
    );
    let view = texture.create_view(&Default::default());
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("whisker-map heights"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    })
}

/// Where a tile sits in the world, for projecting its units onto the globe.
fn tile_params(tile: PlacedTile) -> [f32; 4] {
    let n = f64::from(1u32 << tile.id.z);
    [
        ((f64::from(tile.id.x) + f64::from(tile.wrap) * n) / n) as f32,
        (f64::from(tile.id.y) / n) as f32,
        (1.0 / (n * f64::from(EXTENT))) as f32,
        0.0,
    ]
}

pub(crate) fn upload_texture(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    width: u32,
    height: u32,
    pixels: &[u8],
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::BindGroup) {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("whisker-map texture"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let bytes_per_pixel = format.block_copy_size(None).unwrap_or(4);
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * bytes_per_pixel),
            rows_per_image: Some(height),
        },
        size,
    );
    let bind_group = texture_bind_group(gpu, layout, sampler, &texture);
    (texture, bind_group)
}

pub(crate) fn texture_bind_group(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    texture: &wgpu::Texture,
) -> wgpu::BindGroup {
    let view = texture.create_view(&Default::default());
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("whisker-map texture"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

pub(crate) struct GpuMesh {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub count: u32,
}

impl GpuMesh {
    pub fn new<V: Pod>(gpu: &Gpu, vertices: &[V], indices: &[u32]) -> GpuMesh {
        GpuMesh {
            vertices: buffer(
                gpu,
                "whisker-map vertices",
                bytemuck::cast_slice(vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                gpu,
                "whisker-map indices",
                bytemuck::cast_slice(indices),
                wgpu::BufferUsages::INDEX,
            ),
            count: indices.len() as u32,
        }
    }
}

/// A tile's GPU objects.
struct GpuTile {
    meshes: HashMap<usize, (Program, GpuMesh)>,
    raster: Option<wgpu::BindGroup>,
    heights: Option<wgpu::BindGroup>,
}

/// How long a frame may spend putting newly made tiles on the GPU, after its first.
const UPLOAD_BUDGET: web_time::Duration = web_time::Duration::from_millis(4);

fn gpu_tile<'a>(gpu: &Gpu, shared: &Shared, tile: &'a LoadedTile) -> std::cell::Ref<'a, GpuTile> {
    if tile.gpu.borrow().is_none() {
        let mut meshes = HashMap::new();
        let mut raster = None;
        let mut heights = None;
        match &tile.content {
            TileContent::Vector { buckets, .. } => {
                for bucket in buckets {
                    let entry = match &bucket.geometry {
                        Geometry::Fill(m) => {
                            (Program::Fill, GpuMesh::new(gpu, &m.vertices, &m.indices))
                        }
                        Geometry::Line(m) => {
                            (Program::Line, GpuMesh::new(gpu, &m.vertices, &m.indices))
                        }
                        Geometry::Circle(m) => {
                            (Program::Circle, GpuMesh::new(gpu, &m.vertices, &m.indices))
                        }
                        Geometry::Extrusion(m) => (
                            Program::Extrusion,
                            GpuMesh::new(gpu, &m.vertices, &m.indices),
                        ),
                    };
                    meshes.insert(bucket.layer, entry);
                }
            }
            TileContent::Raster(image) => {
                raster = Some(
                    upload_texture(
                        gpu,
                        &shared.texture_layout,
                        &shared.linear,
                        image.width,
                        image.height,
                        &image.pixels,
                        wgpu::TextureFormat::Rgba8Unorm,
                    )
                    .1,
                );
            }
            TileContent::Dem(dem) => {
                let shade = crate::raster::hillshade_texture(dem, tile.id.z, tile.id.y);
                raster = Some(
                    upload_texture(
                        gpu,
                        &shared.texture_layout,
                        &shared.linear,
                        dem.size,
                        dem.size,
                        &shade,
                        wgpu::TextureFormat::Rgba8Unorm,
                    )
                    .1,
                );
                heights = Some(heights_bind_group(
                    gpu,
                    &shared.heights_layout,
                    dem.size + 2,
                    &dem.heights,
                ));
            }
        }
        *tile.gpu.borrow_mut() = Some(Box::new(GpuTile {
            meshes,
            raster,
            heights,
        }));
    }
    std::cell::Ref::map(tile.gpu.borrow(), |gpu| {
        gpu.as_ref()
            .and_then(|b| b.downcast_ref::<GpuTile>())
            .expect("tile GPU objects")
    })
}

struct Attachments {
    size: (u32, u32),
    depth: wgpu::TextureView,
    msaa: Option<wgpu::TextureView>,
}

/// Per source: the ideal tile zoom, and the loaded tiles to draw.
pub(crate) type TileSet = HashMap<String, (u8, Vec<(PlacedTile, Rc<LoadedTile>)>)>;

/// One queued draw in the frame's single pass.
#[derive(Clone)]
pub(crate) enum Step {
    ClearMask,
    Mask {
        uniform: u32,
        stencil: u32,
        cells: u32,
    },
    Draw {
        program: Program,
        uniform: u32,
        stencil: u32,
        mesh: MeshRef,
        texture: Option<TextureRef>,
        heights: Option<HeightsRef>,
    },
    Screen {
        program: Program,
        uniform: u32,
    },
    /// The app layer at this index of the frame's layers.
    Layer(usize),
}

#[derive(Clone)]
pub(crate) enum MeshRef {
    Tile(Rc<LoadedTile>, usize),
    /// A tile's square cut into this many cells each way.
    Grid(u32),
    Ground,
    Labels(usize),
}

#[derive(Clone)]
pub(crate) enum HeightsRef {
    /// A `raster-dem` tile's own heights.
    Tile(Rc<LoadedTile>),
    Group(wgpu::BindGroup),
}

#[derive(Clone)]
pub(crate) enum TextureRef {
    Tile(Rc<LoadedTile>),
    Labels(usize),
    Group(wgpu::BindGroup),
}

pub(crate) struct MapRenderer {
    map: Rc<MapInner>,
    shared: Rc<Shared>,
    format: wgpu::TextureFormat,
    samples: u32,
    encode_srgb: bool,
    frame_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    draw_buffer: wgpu::Buffer,
    draw_bind_group: wgpu::BindGroup,
    draw_stride: u64,
    draw_capacity: u64,
    size: SurfaceSize,
    attachments: Option<Attachments>,
    labels: labels::LabelRenderer,
    /// Each `line-gradient` layer's colors, kept while the layer is in the style.
    gradients: Vec<(Arc<Layer>, wgpu::BindGroup)>,
    /// Each `color-relief` layer's colors and the elevations at their ends.
    ramps: Vec<(Arc<Layer>, wgpu::BindGroup, (f32, f32))>,
    terrain: terrain::TerrainRenderer,
}

fn draw_buffer(
    gpu: &Gpu,
    shared: &Shared,
    stride: u64,
    capacity: u64,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("whisker-map draws"),
        size: stride * capacity,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("whisker-map draws"),
        layout: &shared.draw_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: 0,
                size: wgpu::BufferSize::new(size_of::<DrawUniform>() as u64),
            }),
        }],
    });
    (buffer, bind_group)
}

/// The app layers, in drawing order, that draw beneath the style layer `id`.
fn layers_before<'a>(
    befores: &'a [Option<String>],
    id: &'a str,
) -> impl Iterator<Item = usize> + 'a {
    befores
        .iter()
        .enumerate()
        .filter(move |(_, before)| before.as_deref() == Some(id))
        .map(|(index, _)| index)
}

/// The app layers no style layer placed, which draw above them all.
fn unplaced_layers(steps: &[Step], count: usize) -> Vec<usize> {
    let mut placed = vec![false; count];
    for step in steps {
        if let Step::Layer(index) = step {
            placed[*index] = true;
        }
    }
    (0..count).filter(|index| !placed[*index]).collect()
}

pub(crate) fn mat(m: DMat4) -> [[f32; 4]; 4] {
    Mat4::from_cols_array(&m.to_cols_array().map(|v| v as f32)).to_cols_array_2d()
}

/// Which style layers a recording takes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Every layer, on flat ground.
    Flat,
    /// Those that stand on the raised ground.
    Raised,
    /// Those drawn into a terrain tile's drape.
    Drape,
}

/// The uniform data and steps one frame records before encoding them.
pub(crate) struct FrameRecorder {
    pub uniforms: Vec<DrawUniform>,
    pub steps: Vec<Step>,
}

impl FrameRecorder {
    pub fn push(&mut self, uniform: DrawUniform) -> u32 {
        self.uniforms.push(uniform);
        (self.uniforms.len() - 1) as u32
    }
}

impl MapRenderer {
    pub(crate) fn new(gpu: &Gpu, format: wgpu::TextureFormat, map: Rc<MapInner>) -> MapRenderer {
        let shared = shared(gpu);
        let multisample = |format: wgpu::TextureFormat| {
            gpu.adapter
                .get_texture_format_features(format)
                .flags
                .sample_count_supported(MSAA_SAMPLES)
        };
        // Native GLES drivers such as the Android emulator's report 4x support but leave the multisampled framebuffer incomplete, dropping every draw.
        let native_gl =
            !cfg!(target_arch = "wasm32") && gpu.adapter.get_info().backend == wgpu::Backend::Gl;
        let samples = if !native_gl && multisample(format) && multisample(DEPTH_FORMAT) {
            MSAA_SAMPLES
        } else {
            1
        };
        let frame_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("whisker-map frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("whisker-map frame"),
            layout: &shared.frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            }],
        });
        let alignment = u64::from(gpu.device.limits().min_uniform_buffer_offset_alignment);
        let draw_stride = (size_of::<DrawUniform>() as u64).next_multiple_of(alignment);
        let (draw_buffer, draw_bind_group) = draw_buffer(gpu, &shared, draw_stride, 256);
        let labels = labels::LabelRenderer::new();
        MapRenderer {
            map,
            shared,
            format,
            samples,
            encode_srgb: format.is_srgb(),
            frame_buffer,
            frame_bind_group,
            draw_buffer,
            draw_bind_group,
            draw_stride,
            draw_capacity: 256,
            size: SurfaceSize {
                width: 1,
                height: 1,
                scale: 1.0,
            },
            attachments: None,
            labels,
            gradients: Vec::new(),
            ramps: Vec::new(),
            terrain: terrain::TerrainRenderer::default(),
        }
    }

    fn prepare_attachments(&mut self, gpu: &Gpu) {
        let size = (self.size.width.max(1), self.size.height.max(1));
        if self.attachments.as_ref().is_some_and(|a| a.size != size) {
            self.attachments = None;
        }
        let (format, samples) = (self.format, self.samples);
        self.attachments.get_or_insert_with(|| {
            let texture = |label, format| {
                gpu.device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: size.0,
                            height: size.1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: samples,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            };
            Attachments {
                size,
                depth: texture("whisker-map depth", DEPTH_FORMAT),
                msaa: (samples > 1).then(|| texture("whisker-map msaa", format)),
            }
        });
    }

    /// The tiles each source draws this frame, ancestors before descendants; a tile not yet on the
    /// GPU is uploaded within [`UPLOAD_BUDGET`], or else its ancestors or children stand in for it.
    fn collect_tiles(
        gpu: &Gpu,
        shared: &Shared,
        map: &MapInner,
        view: &View,
        style: &StyleState,
        wants: Option<(&Rc<TileSource>, &[TileId])>,
    ) -> TileSet {
        let deadline = web_time::Instant::now() + UPLOAD_BUDGET;
        let mut uploaded = false;
        let mut deferred = false;
        let mut ready = |tile: &LoadedTile| {
            if tile.gpu.borrow().is_some() {
                return true;
            }
            if uploaded && web_time::Instant::now() >= deadline {
                deferred = true;
                return false;
            }
            drop(gpu_tile(gpu, shared, tile));
            uploaded = true;
            true
        };
        let zoom = view.zoom();
        let mut tiles_by_source = HashMap::new();
        for (id, source) in &style.sources {
            source.begin_frame();
            let z = source.ideal_zoom(zoom);
            let min_z = source.source.borrow().min_zoom;
            let wanted = if view.globe > 0.0 {
                view.covering_tiles_globe(z, 400)
            } else {
                view.covering_tiles(z, min_z, 400)
            };
            // The terrain's heights go first, ahead of the source's own tiles.
            if let Some((dem, ids)) = wants
                && Rc::ptr_eq(dem, source)
            {
                for id in ids {
                    source.want(*id);
                }
            }
            let mut tiles = source.tiles_for(&wanted, &mut ready);
            tiles.truncate(254);
            source.evict();
            tiles_by_source.insert(id.clone(), (z, tiles));
        }
        if deferred {
            map.keep_drawing();
        }
        tiles_by_source
    }

    /// Records the draws of the style layers `mode` takes for this frame.
    #[allow(clippy::too_many_arguments)]
    fn record(
        &mut self,
        gpu: &Gpu,
        view: &View,
        style: &StyleState,
        tiles_by_source: &TileSet,
        befores: &[Option<String>],
        mode: Mode,
        rec: &mut FrameRecorder,
    ) {
        let zoom = view.zoom();
        let ctx = Context::zoom(zoom);
        let cells = |placed: &PlacedTile| {
            if view.globe > 0.0 {
                globe_cells(placed.id.z)
            } else {
                1
            }
        };
        if view.globe > 0.0 {
            let uniform = rec.push(DrawUniform::default());
            rec.steps.push(Step::Screen {
                program: Program::Atmosphere,
                uniform,
            });
        }

        self.gradients
            .retain(|(kept, _)| style.layers.iter().any(|layer| Arc::ptr_eq(layer, kept)));
        self.ramps
            .retain(|(kept, _, _)| style.layers.iter().any(|layer| Arc::ptr_eq(layer, kept)));
        let relief = view.ground.as_ref().map(|ground| ground.relief.clone());
        let mut masked: Option<&str> = None;
        for (index, layer) in style.layers.iter().enumerate() {
            rec.steps
                .extend(layers_before(befores, &layer.id).map(Step::Layer));
            if !layer.shown_at(zoom) {
                continue;
            }
            let draped = terrain::draped(layer.kind);
            if (mode == Mode::Raised && draped) || (mode == Mode::Drape && !draped) {
                continue;
            }
            if layer.kind == LayerKind::Background {
                let color = layer.get("background-color").color(&ctx, Rgba::BLACK);
                let opacity = layer.get("background-opacity").number(&ctx, 1.0) as f32;
                let uniform = rec.push(DrawUniform {
                    color: color.premultiplied(1.0),
                    params: [0.0, opacity, 0.0, 0.0],
                    ..Default::default()
                });
                rec.steps.push(Step::Screen {
                    program: if view.globe > 0.0 {
                        Program::GlobeBackground
                    } else {
                        Program::Background
                    },
                    uniform,
                });
                continue;
            }
            if layer.kind == LayerKind::Symbol {
                self.labels.record_layer(index, rec);
                continue;
            }
            let Some(source_id) = layer.source.as_deref() else {
                continue;
            };
            let Some((_, tiles)) = tiles_by_source.get(source_id) else {
                continue;
            };
            if tiles.is_empty() {
                continue;
            }
            // What stands on the raised ground is not clipped to its tile.
            if mode != Mode::Raised && masked != Some(source_id) {
                rec.steps.push(Step::ClearMask);
                for (i, (placed, _)) in tiles.iter().enumerate() {
                    let uniform = rec.push(DrawUniform {
                        matrix: mat(view.tile_matrix(*placed, f64::from(EXTENT))),
                        tile: tile_params(*placed),
                        ..Default::default()
                    });
                    rec.steps.push(Step::Mask {
                        uniform,
                        stencil: i as u32 + 1,
                        cells: cells(placed),
                    });
                }
                masked = Some(source_id);
            }
            let first_draw = rec.steps.len();
            for (i, (placed, tile)) in tiles.iter().enumerate() {
                let stencil = i as u32 + 1;
                let matrix = mat(view.tile_matrix(*placed, f64::from(EXTENT)));
                let units = f64::from(EXTENT) / (512.0 * 2f64.powf(zoom - f64::from(placed.id.z)));
                match layer.kind {
                    LayerKind::Raster | LayerKind::Hillshade | LayerKind::ColorRelief => {
                        let program = match (layer.kind, &tile.content) {
                            (LayerKind::Raster, TileContent::Raster(_)) => Program::Raster,
                            (LayerKind::Hillshade, TileContent::Dem(_)) => Program::Hillshade,
                            (LayerKind::ColorRelief, TileContent::Dem(_)) => Program::ColorRelief,
                            _ => continue,
                        };
                        let mut uniform = match program {
                            Program::Hillshade => hillshade_uniform(layer, &ctx, matrix, view),
                            Program::ColorRelief => {
                                let (group, range) = self.ramp(gpu, layer);
                                let mut uniform = DrawUniform {
                                    matrix,
                                    params: [
                                        0.0,
                                        layer.get("color-relief-opacity").number(&ctx, 1.0) as f32,
                                        range.0,
                                        range.1,
                                    ],
                                    ..Default::default()
                                };
                                if let TileContent::Dem(dem) = &tile.content {
                                    uniform.dem = [0.0, 0.0, 1.0, dem.size as f32];
                                }
                                uniform.tile = tile_params(*placed);
                                let uniform = rec.push(uniform);
                                rec.steps.push(Step::Draw {
                                    program,
                                    uniform,
                                    stencil,
                                    mesh: MeshRef::Grid(cells(placed)),
                                    texture: Some(TextureRef::Group(group)),
                                    heights: Some(HeightsRef::Tile(tile.clone())),
                                });
                                continue;
                            }
                            _ => raster_uniform(layer, &ctx, matrix),
                        };
                        uniform.tile = tile_params(*placed);
                        let uniform = rec.push(uniform);
                        rec.steps.push(Step::Draw {
                            program,
                            uniform,
                            stencil,
                            mesh: MeshRef::Grid(cells(placed)),
                            texture: Some(TextureRef::Tile(tile.clone())),
                            heights: None,
                        });
                    }
                    _ => {
                        let Some(built) = tile.built_index(&style.layers, index) else {
                            continue;
                        };
                        let gpu_tile = gpu_tile(gpu, &self.shared, tile);
                        let Some((program, _)) = gpu_tile.meshes.get(&built) else {
                            continue;
                        };
                        let mut program = *program;
                        drop(gpu_tile);
                        let mut uniform = match program {
                            Program::Fill => fill_uniform(layer, &ctx, matrix),
                            Program::Line => line_uniform(layer, &ctx, matrix, units),
                            Program::Circle => circle_uniform(layer, &ctx, matrix),
                            Program::Extrusion => extrusion_uniform(layer, &ctx, matrix, view),
                            _ => continue,
                        };
                        let mut texture = None;
                        let patterned = match program {
                            Program::Fill => Some(("fill-pattern", Program::FillPattern)),
                            Program::Line => Some(("line-pattern", Program::LinePattern)),
                            Program::Extrusion => {
                                Some(("fill-extrusion-pattern", Program::ExtrusionPattern))
                            }
                            _ => None,
                        };
                        if let Some((property, with_pattern)) = patterned
                            && layer.has(property)
                        {
                            // A pattern whose image is not loaded yet draws nothing rather than a color.
                            let Some((rect, place, sheet)) =
                                pattern(style, layer, property, &ctx, *placed, zoom)
                            else {
                                continue;
                            };
                            program = with_pattern;
                            uniform.color2 = rect;
                            uniform.dash0 = place;
                            match program {
                                Program::FillPattern => uniform.params[2] = units as f32,
                                Program::ExtrusionPattern => {
                                    uniform.color = [1.0; 4];
                                    uniform.params[0] = 0.0;
                                    uniform.dash1[0] = units as f32;
                                }
                                _ => {}
                            }
                            texture = Some(TextureRef::Labels(sheet + 1));
                        } else if program == Program::Line && layer.has("line-gradient") {
                            program = Program::LineGradient;
                            texture = Some(TextureRef::Group(self.gradient(gpu, layer)));
                        }
                        let mut heights = None;
                        if let Some(relief) = &relief
                            && let Some((dem, group, _)) =
                                self.terrain.heights(gpu, &self.shared, relief, placed.id)
                        {
                            uniform.dem = dem;
                            heights = Some(HeightsRef::Group(group));
                        }
                        uniform.tile = tile_params(*placed);
                        let uniform = rec.push(uniform);
                        rec.steps.push(Step::Draw {
                            program,
                            uniform,
                            stencil,
                            mesh: MeshRef::Tile(tile.clone(), built),
                            texture,
                            heights,
                        });
                    }
                }
            }
            if layer.kind == LayerKind::FillExtrusion {
                let color = rec.steps[first_draw..].to_vec();
                for step in &mut rec.steps[first_draw..] {
                    if let Step::Draw { program, .. } = step {
                        *program = Program::ExtrusionDepth;
                    }
                }
                rec.steps.extend(color);
            }
        }
    }

    /// `layer`'s `color-relief-color` across 1024 texels between its lowest and highest stops,
    /// premultiplied, and those stops.
    fn ramp(&mut self, gpu: &Gpu, layer: &Arc<Layer>) -> (wgpu::BindGroup, (f32, f32)) {
        if let Some((_, group, range)) = self.ramps.iter().find(|(l, _, _)| Arc::ptr_eq(l, layer)) {
            return (group.clone(), *range);
        }
        let color = layer.get("color-relief-color");
        let stops = color.input_stops();
        let (low, high) = match (stops.first(), stops.last()) {
            (Some(low), Some(high)) if high > low => (*low, *high),
            (Some(low), _) => (*low, *low + 1.0),
            _ => (0.0, 1.0),
        };
        let mut pixels = Vec::with_capacity(1024 * 4);
        for i in 0..1024 {
            let mut ctx = Context::zoom(0.0);
            ctx.input = Some(low + (high - low) * f64::from(i) / 1023.0);
            let c = color.color(&ctx, Rgba::TRANSPARENT).premultiplied(1.0);
            pixels.extend(c.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
        let (_, group) = upload_texture(
            gpu,
            &self.shared.texture_layout,
            &self.shared.linear,
            1024,
            1,
            &pixels,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let range = (low as f32, high as f32);
        self.ramps.push((layer.clone(), group.clone(), range));
        (group, range)
    }

    /// `layer`'s `line-gradient` across 256 texels, premultiplied.
    fn gradient(&mut self, gpu: &Gpu, layer: &Arc<Layer>) -> wgpu::BindGroup {
        if let Some((_, group)) = self.gradients.iter().find(|(l, _)| Arc::ptr_eq(l, layer)) {
            return group.clone();
        }
        let gradient = layer.get("line-gradient");
        let mut pixels = Vec::with_capacity(256 * 4);
        for i in 0..256 {
            let mut ctx = Context::zoom(0.0);
            ctx.input = Some(f64::from(i) / 255.0);
            let color = gradient.color(&ctx, Rgba::TRANSPARENT).premultiplied(1.0);
            pixels.extend(color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
        let (_, group) = upload_texture(
            gpu,
            &self.shared.texture_layout,
            &self.shared.linear,
            256,
            1,
            &pixels,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        self.gradients.push((layer.clone(), group.clone()));
        group
    }
}

/// Where `property`'s sprite sits in its sheet as a texel rectangle, and its size in logical pixels
/// with `placed`'s origin wrapped to that size, so that tiles continue each other's repeats.
fn pattern(
    style: &StyleState,
    layer: &Layer,
    property: &str,
    ctx: &Context,
    placed: PlacedTile,
    zoom: f64,
) -> Option<([f32; 4], [f32; 4], usize)> {
    let name = layer.get(property).string(ctx)?;
    let image = style.sprites.image(&name)?;
    let sheets = style.sprites.sheets.borrow();
    let sheet = sheets.get(image.sheet)?;
    let (width, height) = (sheet.width as f32, sheet.height as f32);
    // Half a texel in from the edges keeps the linear sampler off the neighbouring sprites.
    let rect = [
        (image.x as f32 + 0.5) / width,
        (image.y as f32 + 0.5) / height,
        ((image.x + image.width) as f32 - 0.5) / width,
        ((image.y + image.height) as f32 - 0.5) / height,
    ];
    let ratio = f64::from(image.pixel_ratio);
    let size = [
        f64::from(image.width) / ratio,
        f64::from(image.height) / ratio,
    ];
    if size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    let n = f64::from(1u32 << placed.id.z);
    let tile = 512.0 * 2f64.powf(zoom - f64::from(placed.id.z));
    let origin = [
        ((f64::from(placed.id.x) + f64::from(placed.wrap) * n) * tile).rem_euclid(size[0]),
        (f64::from(placed.id.y) * tile).rem_euclid(size[1]),
    ];
    Some((
        rect,
        [
            size[0] as f32,
            size[1] as f32,
            origin[0] as f32,
            origin[1] as f32,
        ],
        image.sheet,
    ))
}

fn layer_color(layer: &Layer, ctx: &Context, color: &str, opacity: &str) -> ([f32; 4], f32, bool) {
    let c = layer.get(color);
    let o = layer.get(opacity);
    let dynamic = c.feature_dependent || o.feature_dependent;
    if dynamic {
        ([0.0; 4], 1.0, true)
    } else {
        (
            c.color(ctx, Rgba::BLACK).premultiplied(1.0),
            o.number(ctx, 1.0) as f32,
            false,
        )
    }
}

fn fill_uniform(layer: &Layer, ctx: &Context, matrix: [[f32; 4]; 4]) -> DrawUniform {
    let (color, opacity, dynamic) = layer_color(layer, ctx, "fill-color", "fill-opacity");
    DrawUniform {
        matrix,
        color,
        params: [f32::from(u8::from(dynamic)), opacity, 0.0, 0.0],
        ..Default::default()
    }
}

fn line_uniform(layer: &Layer, ctx: &Context, matrix: [[f32; 4]; 4], units: f64) -> DrawUniform {
    let (color, opacity, dynamic) = layer_color(layer, ctx, "line-color", "line-opacity");
    let width = layer.get("line-width").number(ctx, 1.0) as f32;
    let gap = layer.get("line-gap-width").number(ctx, 0.0) as f32;
    let blur = layer.get("line-blur").number(ctx, 0.0) as f32;
    let dashes = layer.get("line-dasharray").numbers(ctx);
    let mut dash = [0.0f32; 8];
    for (slot, d) in dash.iter_mut().zip(&dashes) {
        *slot = *d as f32;
    }
    DrawUniform {
        matrix,
        color,
        params: [f32::from(u8::from(dynamic)), opacity, units as f32, width],
        extra: [gap, 0.0, blur, dashes.len().min(8) as f32],
        dash0: [dash[0], dash[1], dash[2], dash[3]],
        dash1: [dash[4], dash[5], dash[6], dash[7]],
        ..Default::default()
    }
}

fn circle_uniform(layer: &Layer, ctx: &Context, matrix: [[f32; 4]; 4]) -> DrawUniform {
    let (color, opacity, dynamic) = layer_color(layer, ctx, "circle-color", "circle-opacity");
    let radius = layer.get("circle-radius").number(ctx, 5.0) as f32;
    let stroke = layer.get("circle-stroke-width").number(ctx, 0.0) as f32;
    let blur = layer.get("circle-blur").number(ctx, 0.0) as f32;
    let stroke_color = layer
        .get("circle-stroke-color")
        .color(ctx, Rgba::TRANSPARENT);
    let stroke_opacity = layer.get("circle-stroke-opacity").number(ctx, 1.0) as f32;
    DrawUniform {
        matrix,
        color,
        params: [f32::from(u8::from(dynamic)), opacity, 0.0, radius],
        extra: [stroke, blur, 0.0, 0.0],
        color2: stroke_color.premultiplied(stroke_opacity),
        ..Default::default()
    }
}

fn hillshade_uniform(
    layer: &Layer,
    ctx: &Context,
    matrix: [[f32; 4]; 4],
    view: &View,
) -> DrawUniform {
    let method = match layer.get("hillshade-method").string(ctx).as_deref() {
        Some("combined") => 1.0,
        Some("igor") => 2.0,
        Some("basic" | "multidirectional") => 3.0,
        _ => 0.0,
    };
    let color =
        |name: &str, fallback: Rgba| layer.get(name).color(ctx, fallback).premultiplied(1.0);
    let mut azimuth = layer
        .get("hillshade-illumination-direction")
        .number(ctx, 335.0);
    if layer
        .get("hillshade-illumination-anchor")
        .string(ctx)
        .as_deref()
        != Some("map")
    {
        azimuth += f64::from(view.camera.bearing);
    }
    let altitude = layer
        .get("hillshade-illumination-altitude")
        .number(ctx, 45.0);
    DrawUniform {
        matrix,
        color: color("hillshade-shadow-color", Rgba::BLACK),
        color2: color("hillshade-highlight-color", Rgba([1.0; 4])),
        dash0: color("hillshade-accent-color", Rgba::BLACK),
        params: [
            method,
            layer.get("hillshade-exaggeration").number(ctx, 0.5) as f32,
            azimuth.to_radians() as f32,
            altitude.to_radians() as f32,
        ],
        extra: [1.0, 0.0, 0.0, 0.0],
        ..Default::default()
    }
}

fn raster_uniform(layer: &Layer, ctx: &Context, matrix: [[f32; 4]; 4]) -> DrawUniform {
    DrawUniform {
        matrix,
        params: [
            0.0,
            layer.get("raster-opacity").number(ctx, 1.0) as f32,
            0.0,
            0.0,
        ],
        extra: [
            layer.get("raster-brightness-min").number(ctx, 0.0) as f32,
            layer.get("raster-brightness-max").number(ctx, 1.0) as f32,
            layer.get("raster-saturation").number(ctx, 0.0) as f32,
            layer.get("raster-contrast").number(ctx, 0.0) as f32,
        ],
        ..Default::default()
    }
}

fn extrusion_uniform(
    layer: &Layer,
    ctx: &Context,
    matrix: [[f32; 4]; 4],
    view: &View,
) -> DrawUniform {
    let c = layer.get("fill-extrusion-color");
    let opacity = layer.get("fill-extrusion-opacity").number(ctx, 1.0) as f32;
    let gradient = layer.get("fill-extrusion-vertical-gradient").bool(ctx);
    DrawUniform {
        matrix,
        color: c.color(ctx, Rgba::BLACK).0,
        params: [
            f32::from(u8::from(c.feature_dependent)),
            opacity,
            view.pixels_per_meter() as f32,
            0.0,
        ],
        extra: [f32::from(u8::from(gradient)), 0.0, 0.0, 0.0],
        ..Default::default()
    }
}

fn light_uniform(style: &StyleState, view: &View) -> ([f32; 4], [f32; 4]) {
    let light = style.light;
    let [radial, azimuth, polar] = light.position;
    let mut azimuth = (azimuth + 90.0).to_radians();
    if light.viewport_anchor {
        azimuth += f64::from(view.camera.bearing).to_radians();
    }
    let polar = polar.to_radians();
    let dir = [
        (radial * azimuth.cos() * polar.sin()) as f32,
        (radial * azimuth.sin() * polar.sin()) as f32,
        (radial * polar.cos()) as f32,
    ];
    let [r, g, b, _] = light.color.0;
    (
        [dir[0], -dir[1], dir[2], light.intensity as f32],
        [r, g, b, 1.0],
    )
}

impl Renderer for MapRenderer {
    fn resize(&mut self, _gpu: &Gpu, size: SurfaceSize) {
        self.size = size;
        self.map.set_size(size);
    }

    fn render(&mut self, gpu: &Gpu, target: &wgpu::TextureView, frame: FrameInfo) {
        let map = self.map.clone();
        let view = map.begin_frame(&frame, self.size);
        let style = map.style();
        let shared = self.shared.clone();

        let layers = map.layers();
        let mut targets = Vec::with_capacity(layers.len());
        for slot in &layers {
            let target = view
                .layer_view(slot.anchor.get(), slot.altitude.get())
                .map(|local| LayerTarget {
                    view: mat(local),
                    projection: mat(view.perspective),
                    frame,
                    color_format: self.format,
                    depth_format: DEPTH_FORMAT,
                    samples: self.samples,
                    size: (self.size.width.max(1), self.size.height.max(1)),
                    scale: self.size.scale,
                });
            slot.target.set(target);
            targets.push(target);
        }
        let befores: Vec<Option<String>> = layers
            .iter()
            .map(|slot| slot.before.borrow().clone())
            .collect();
        self.terrain.begin_frame();
        let terrain_tiles = match &view.ground {
            Some(_) => terrain::terrain_tiles(&view),
            None => Vec::new(),
        };
        let mut rec = FrameRecorder {
            uniforms: Vec::new(),
            steps: Vec::new(),
        };
        let mut drapes = Vec::new();
        if let Some(style) = &style {
            let dems = view.ground.as_ref().map_or_else(Vec::new, |ground| {
                terrain::dem_tiles(&ground.relief, &terrain_tiles)
            });
            let wants = view
                .ground
                .as_ref()
                .map(|ground| (&ground.relief.source, dems.as_slice()));
            let tiles = Self::collect_tiles(gpu, &shared, &map, &view, style, wants);
            self.labels
                .prepare(gpu, &shared, &map, &view, style, &tiles);
            match &view.ground {
                Some(ground) => {
                    let uniform = rec.push(DrawUniform::default());
                    rec.steps.push(Step::Screen {
                        program: Program::Sky,
                        uniform,
                    });
                    let ground = ground.clone();
                    self.record_ground(
                        gpu,
                        &map,
                        &view,
                        &ground,
                        style,
                        &tiles,
                        &terrain_tiles,
                        &mut rec,
                        &mut drapes,
                    );
                    self.record(gpu, &view, style, &tiles, &befores, Mode::Raised, &mut rec);
                }
                None => self.record(gpu, &view, style, &tiles, &befores, Mode::Flat, &mut rec),
            }
            map.publish_frame(tiles, std::mem::take(&mut self.labels.placed));
        }
        self.terrain
            .end_frame(&terrain_tiles.iter().copied().collect());
        if let Some(style) = &style {
            self.labels.record_overlay(&mut rec, style);
        }
        let unplaced = unplaced_layers(&rec.steps, layers.len());
        rec.steps.extend(unplaced.into_iter().map(Step::Layer));
        let (light, light_color) = style
            .as_ref()
            .map(|style| light_uniform(style, &view))
            .unwrap_or(([0.0, 0.0, 1.0, 0.5], [1.0; 4]));
        let mut frame_uniform = FrameUniform {
            viewport: [
                view.width as f32,
                view.height as f32,
                self.size.scale,
                f32::from(u8::from(self.encode_srgb)),
            ],
            light,
            light_color,
            globe: mat(view.globe_matrix),
            globe_inverse: mat(view.globe_inverse),
            globe_params: [
                view.globe as f32,
                view.horizon as f32,
                view.camera.center.lat.to_radians().cos() as f32,
                view.globe_radius as f32,
            ],
            camera_dir: view.camera_dir.as_vec3().extend(0.0).to_array(),
            halo: HALO,
            space: SPACE,
            inverse: mat(view.inverse),
            ..FrameUniform::zeroed()
        };
        if let Some(ground) = &view.ground {
            frame_uniform.terrain = [
                ground.relief.exaggeration as f32,
                ground.base as f32,
                ground.per_meter as f32,
                1.0,
            ];
            let styled = style.as_ref().and_then(|style| style.sky.clone());
            let fog = styled.is_some();
            {
                let sky = styled.unwrap_or_default();
                let ctx = Context::zoom(view.zoom());
                let color = |name: &str| sky.get(name).color(&ctx, Rgba::BLACK).premultiplied(1.0);
                frame_uniform.sky_color = color("sky-color");
                frame_uniform.horizon_color = color("horizon-color");
                frame_uniform.fog_color = color("fog-color");
                frame_uniform.sky = [
                    sky.get("sky-horizon-blend").number(&ctx, 0.8) as f32,
                    sky.get("horizon-fog-blend").number(&ctx, 0.8) as f32,
                    sky.get("fog-ground-blend").number(&ctx, 0.5) as f32,
                    if fog { view.far as f32 } else { 0.0 },
                ];
            }
        }
        gpu.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame_uniform));

        let count = rec.uniforms.len().max(1) as u64;
        if count > self.draw_capacity {
            let capacity = count.next_power_of_two();
            (self.draw_buffer, self.draw_bind_group) =
                draw_buffer(gpu, &shared, self.draw_stride, capacity);
            self.draw_capacity = capacity;
        }
        let mut staging = vec![0u8; (self.draw_stride * count) as usize];
        for (i, uniform) in rec.uniforms.iter().enumerate() {
            let offset = i * self.draw_stride as usize;
            let bytes = bytemuck::bytes_of(uniform);
            staging[offset..offset + bytes.len()].copy_from_slice(bytes);
        }
        gpu.queue.write_buffer(&self.draw_buffer, 0, &staging);

        self.prepare_attachments(gpu);
        let Some(attachments) = &self.attachments else {
            return;
        };
        let depth = attachments.depth.clone();
        let (view_target, resolve_target) = match &attachments.msaa {
            Some(msaa) => (msaa.clone(), Some(target)),
            None => (target.clone(), None),
        };
        let clear = map.clear_color();
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("whisker-map"),
            });
        for (slot, target) in layers.iter().zip(&targets) {
            if let Some(target) = target {
                slot.layer.borrow_mut().prepare(gpu, &mut encoder, target);
            }
        }
        for (i, (tile, steps, uniform)) in drapes.iter().enumerate() {
            let Some(drape) = self.terrain.drape(*tile) else {
                continue;
            };
            let (size, color) = (drape.size, drape.view());
            let depth = self.terrain.depth(gpu, size);
            let frame_group = self.terrain.frame_group(gpu, &shared, i, uniform);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("whisker-map drape"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                ..Default::default()
            });
            self.encode(
                gpu,
                &mut pass,
                steps,
                &frame_group,
                (terrain::DRAPE_FORMAT, 1),
                (size, size),
                &[],
                &[],
            );
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("whisker-map"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view_target,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: if resolve_target.is_some() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                ..Default::default()
            });
            let size = (self.size.width.max(1), self.size.height.max(1));
            self.encode(
                gpu,
                &mut pass,
                &rec.steps,
                &self.frame_bind_group,
                (self.format, self.samples),
                size,
                &layers,
                &targets,
            );
        }
        gpu.queue.submit([encoder.finish()]);
        map.end_frame(&view);
    }
}

impl MapRenderer {
    /// Records each terrain tile's ground, and the drapes that need drawing before it.
    #[allow(clippy::too_many_arguments)]
    fn record_ground(
        &mut self,
        gpu: &Gpu,
        map: &MapInner,
        view: &View,
        ground: &Ground,
        style: &StyleState,
        tiles: &TileSet,
        terrain_tiles: &[PlacedTile],
        rec: &mut FrameRecorder,
        drapes: &mut Vec<(PlacedTile, Vec<Step>, FrameUniform)>,
    ) {
        ground.relief.prune();
        let shared = self.shared.clone();
        let motion = terrain::motion_key(style, view);
        let skirt = ((ground.high - ground.low).max(ground.per_meter * 100.0) * 0.2) as f32;
        let (mut spent, mut redraws) = (0, 0);
        let mut range = (f64::MAX, f64::MIN);
        for &tile in terrain_tiles {
            let over = terrain::tiles_over(tiles, style, tile);
            let size = terrain::drape_size(view, tile, self.size.scale, &mut spent);
            let key = terrain::content_key(style, &over);
            let redraw = match self.terrain.stale(tile, size, key, motion) {
                terrain::Stale::Fresh => false,
                terrain::Stale::Content => true,
                terrain::Stale::Motion => {
                    redraws += 1;
                    if redraws > terrain::REDRAWS {
                        map.keep_drawing();
                    }
                    redraws <= terrain::REDRAWS
                }
            };
            if redraw {
                self.terrain.claim(gpu, &shared, tile, size, key, motion);
                let flat = terrain::drape_view(view, tile);
                let outer = std::mem::take(&mut rec.steps);
                self.record(gpu, &flat, style, &over, &[], Mode::Drape, rec);
                let steps = std::mem::replace(&mut rec.steps, outer);
                let (_, _, side) = terrain::tile_rect(view, tile);
                let uniform = FrameUniform {
                    viewport: [side as f32, side as f32, size as f32 / side as f32, 0.0],
                    ..FrameUniform::zeroed()
                };
                drapes.push((tile, steps, uniform));
            }
            let Some(drape) = self.terrain.drape(tile) else {
                continue;
            };
            let texture = Some(TextureRef::Group(drape.group.clone()));
            let mut uniform = DrawUniform {
                matrix: mat(view.tile_matrix(tile, f64::from(EXTENT))),
                tile: tile_params(tile),
                params: [0.0, 1.0, 0.0, skirt],
                ..Default::default()
            };
            let mut heights = None;
            if let Some((dem, group, (low, high))) =
                self.terrain.heights(gpu, &shared, &ground.relief, tile.id)
            {
                uniform.dem = dem;
                heights = Some(HeightsRef::Group(group));
                range = (range.0.min(f64::from(low)), range.1.max(f64::from(high)));
            }

            let uniform = rec.push(uniform);
            rec.steps.push(Step::Draw {
                program: Program::Ground,
                uniform,
                stencil: 0,
                mesh: MeshRef::Ground,
                texture,
                heights,
            });
        }
        if range.0 <= range.1 {
            ground.relief.range.set(range);
        }
    }

    /// Encodes `steps` into `pass`, a target of `size` physical pixels.
    #[allow(clippy::too_many_arguments)]
    fn encode(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass,
        steps: &[Step],
        frame_group: &wgpu::BindGroup,
        (format, samples): (wgpu::TextureFormat, u32),
        (width, height): (u32, u32),
        layers: &[Rc<LayerSlot>],
        targets: &[Option<LayerTarget>],
    ) {
        let shared = &self.shared;
        let bind_defaults = |pass: &mut wgpu::RenderPass| {
            pass.set_bind_group(0, frame_group, &[]);
            pass.set_bind_group(2, &shared.empty_texture, &[]);
            pass.set_bind_group(3, &shared.empty_heights, &[]);
        };
        bind_defaults(pass);
        let mut current: Option<Program> = None;
        let stride = self.draw_stride;
        let offset = |uniform: u32| (u64::from(uniform) * stride) as u32;
        let set_program =
            |pass: &mut wgpu::RenderPass, current: &mut Option<Program>, program: Program| {
                if *current != Some(program) {
                    pass.set_pipeline(&shared.pipeline(gpu, program, format, samples));
                    *current = Some(program);
                }
            };
        let draw_mesh = |pass: &mut wgpu::RenderPass, mesh: &GpuMesh| {
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.count, 0, 0..1);
        };
        for step in steps {
            match step {
                Step::Layer(index) => {
                    let (Some(slot), Some(Some(target))) =
                        (layers.get(*index), targets.get(*index))
                    else {
                        continue;
                    };
                    slot.layer.borrow_mut().draw(gpu, pass, target);
                    current = None;
                    pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
                    pass.set_scissor_rect(0, 0, width, height);
                    bind_defaults(pass);
                }
                Step::ClearMask => {
                    set_program(pass, &mut current, Program::ClearMask);
                    pass.set_stencil_reference(0);
                    pass.set_bind_group(1, &self.draw_bind_group, &[0]);
                    pass.draw(0..3, 0..1);
                }
                Step::Mask {
                    uniform,
                    stencil,
                    cells,
                } => {
                    set_program(pass, &mut current, Program::Mask);
                    pass.set_stencil_reference(*stencil);
                    pass.set_bind_group(1, &self.draw_bind_group, &[offset(*uniform)]);
                    shared.draw_grid(pass, *cells);
                }
                Step::Screen { program, uniform } => {
                    set_program(pass, &mut current, *program);
                    pass.set_bind_group(1, &self.draw_bind_group, &[offset(*uniform)]);
                    pass.draw(0..3, 0..1);
                }
                Step::Draw {
                    program,
                    uniform,
                    stencil,
                    mesh,
                    texture,
                    heights,
                } => {
                    set_program(pass, &mut current, *program);
                    pass.set_stencil_reference(*stencil);
                    pass.set_bind_group(1, &self.draw_bind_group, &[offset(*uniform)]);
                    match texture {
                        Some(TextureRef::Tile(tile)) => {
                            let gpu_tile = gpu_tile(gpu, shared, tile);
                            if let Some(group) = &gpu_tile.raster {
                                pass.set_bind_group(2, group, &[]);
                            }
                        }
                        Some(TextureRef::Labels(i)) => {
                            if let Some(group) = self.labels.texture(*i) {
                                pass.set_bind_group(2, group, &[]);
                            }
                        }
                        Some(TextureRef::Group(group)) => pass.set_bind_group(2, group, &[]),
                        None => {}
                    }
                    match heights {
                        Some(HeightsRef::Tile(tile)) => {
                            let gpu_tile = gpu_tile(gpu, shared, tile);
                            if let Some(group) = &gpu_tile.heights {
                                pass.set_bind_group(3, group, &[]);
                            }
                        }
                        Some(HeightsRef::Group(group)) => pass.set_bind_group(3, group, &[]),
                        None => {}
                    }
                    match mesh {
                        MeshRef::Grid(cells) => shared.draw_grid(pass, *cells),
                        MeshRef::Ground => draw_mesh(pass, &shared.ground),
                        MeshRef::Tile(tile, layer) => {
                            let gpu_tile = gpu_tile(gpu, shared, tile);
                            if let Some((_, mesh)) = gpu_tile.meshes.get(layer) {
                                draw_mesh(pass, mesh);
                            }
                        }
                        MeshRef::Labels(i) => {
                            if let Some(mesh) = self.labels.mesh(*i) {
                                draw_mesh(pass, mesh);
                            }
                        }
                    }
                    if texture.is_some() {
                        pass.set_bind_group(2, &shared.empty_texture, &[]);
                    }
                    if heights.is_some() {
                        pass.set_bind_group(3, &shared.empty_heights, &[]);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
