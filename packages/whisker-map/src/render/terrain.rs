//! The raised ground: each terrain tile's flat layers drawn into a texture laid over its heights.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use glam::{DMat4, DVec3, DVec4};
use whisker_wgpu::{Gpu, wgpu};

use super::{DEPTH_FORMAT, FrameUniform, Shared, TileSet, heights_bind_group, texture_bind_group};
use crate::camera::View;
use crate::geo::{PlacedTile, TileId};
use crate::map::StyleState;
use crate::style::LayerKind;
use crate::terrain::Relief;

/// Drapes are drawn at these sizes, the smallest that covers a tile's size on screen.
const SIZES: [u32; 3] = [256, 512, 1024];
/// The drapes' total bytes past which every further one is drawn at the smallest size.
const BUDGET: u64 = 64 << 20;
/// How many drapes a frame redraws only because the zoom or bearing moved.
pub(crate) const REDRAWS: usize = 4;
const MAX_TILES: usize = 128;

/// Whether a layer of `kind` is drawn into the drapes rather than standing on the ground.
pub(crate) fn draped(kind: LayerKind) -> bool {
    matches!(
        kind,
        LayerKind::Background
            | LayerKind::Fill
            | LayerKind::Line
            | LayerKind::Raster
            | LayerKind::Hillshade
            | LayerKind::ColorRelief
    )
}

pub(crate) struct Drape {
    pub size: u32,
    texture: wgpu::Texture,
    pub group: wgpu::BindGroup,
    key: u64,
    motion: (i64, i64),
}

impl Drape {
    pub fn view(&self) -> wgpu::TextureView {
        self.texture.create_view(&Default::default())
    }
}

struct GpuHeights {
    data: Arc<Vec<f32>>,
    group: wgpu::BindGroup,
    used: u64,
}

#[derive(Default)]
pub(crate) struct TerrainRenderer {
    drapes: HashMap<PlacedTile, Drape>,
    pool: Vec<Drape>,
    depths: HashMap<u32, wgpu::TextureView>,
    frames: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    heights: HashMap<TileId, GpuHeights>,
    frame: u64,
}

/// What a terrain tile's drape needs redrawn for.
pub(crate) enum Stale {
    Fresh,
    /// Only the zoom or the bearing it was drawn at has moved.
    Motion,
    Content,
}

impl TerrainRenderer {
    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    /// Lets go of what this frame did not use.
    pub fn end_frame(&mut self, used: &HashSet<PlacedTile>) {
        let frame = self.frame;
        self.heights.retain(|_, h| h.used == frame);
        let unused: Vec<PlacedTile> = self
            .drapes
            .keys()
            .filter(|tile| !used.contains(tile))
            .copied()
            .collect();
        for tile in unused {
            if let Some(drape) = self.drapes.remove(&tile) {
                self.pool.push(drape);
            }
        }
        self.pool.truncate(8);
    }

    /// The heights the ground under `id` is raised by, how `id` sits in them, and their lowest
    /// and highest meters.
    pub fn heights(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        relief: &Relief,
        id: TileId,
    ) -> Option<([f32; 4], wgpu::BindGroup, (f32, f32))> {
        let (dem, heights) = relief.deepest(id)?;
        let entry = self
            .heights
            .entry(dem)
            .and_modify(|gpu_heights| {
                if !Arc::ptr_eq(&gpu_heights.data, &heights.data) {
                    gpu_heights.data = heights.data.clone();
                    gpu_heights.group = heights_bind_group(
                        gpu,
                        &shared.heights_layout,
                        heights.size + 2,
                        &heights.data,
                    );
                }
            })
            .or_insert_with(|| GpuHeights {
                data: heights.data.clone(),
                group: heights_bind_group(
                    gpu,
                    &shared.heights_layout,
                    heights.size + 2,
                    &heights.data,
                ),
                used: 0,
            });
        entry.used = self.frame;
        let shift = id.z.saturating_sub(dem.z);
        let scale = 1.0 / f64::from(1u32 << shift);
        let offset = |own: u32, outer: u32| f64::from(own - (outer << shift)) * scale;
        Some((
            [
                offset(id.x, dem.x) as f32,
                offset(id.y, dem.y) as f32,
                scale as f32,
                heights.size as f32,
            ],
            entry.group.clone(),
            (heights.min, heights.max),
        ))
    }

    pub fn stale(&self, tile: PlacedTile, size: u32, key: u64, motion: (i64, i64)) -> Stale {
        match self.drapes.get(&tile) {
            Some(drape) if drape.size == size && drape.key == key => {
                if drape.motion == motion {
                    Stale::Fresh
                } else {
                    Stale::Motion
                }
            }
            _ => Stale::Content,
        }
    }

    /// The drape `tile` is drawn into, made or resized for `size` and marked as drawn for `key`.
    pub fn claim(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        tile: PlacedTile,
        size: u32,
        key: u64,
        motion: (i64, i64),
    ) -> &Drape {
        if self.drapes.get(&tile).is_some_and(|d| d.size != size)
            && let Some(old) = self.drapes.remove(&tile)
        {
            self.pool.push(old);
        }
        if !self.drapes.contains_key(&tile) {
            let drape = match self.pool.iter().position(|d| d.size == size) {
                Some(index) => self.pool.swap_remove(index),
                None => new_drape(gpu, shared, size),
            };
            self.drapes.insert(tile, drape);
        }
        let drape = self.drapes.get_mut(&tile).expect("claimed drape");
        drape.key = key;
        drape.motion = motion;
        drape
    }

    pub fn drape(&self, tile: PlacedTile) -> Option<&Drape> {
        self.drapes.get(&tile)
    }

    /// A depth and stencil target as large as a drape of `size`.
    pub fn depth(&mut self, gpu: &Gpu, size: u32) -> wgpu::TextureView {
        self.depths
            .entry(size)
            .or_insert_with(|| {
                gpu.device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("whisker-map drape depth"),
                        size: wgpu::Extent3d {
                            width: size,
                            height: size,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: DEPTH_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .clone()
    }

    /// The `index`th drape pass's frame uniform, written as `uniform`.
    pub fn frame_group(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        index: usize,
        uniform: &FrameUniform,
    ) -> wgpu::BindGroup {
        while self.frames.len() <= index {
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("whisker-map drape frame"),
                size: size_of::<FrameUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("whisker-map drape frame"),
                layout: &shared.frame_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            self.frames.push((buffer, group));
        }
        let (buffer, group) = &self.frames[index];
        gpu.queue
            .write_buffer(buffer, 0, bytemuck::bytes_of(uniform));
        group.clone()
    }
}

fn new_drape(gpu: &Gpu, shared: &Shared, size: u32) -> Drape {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("whisker-map drape"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DRAPE_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let group = texture_bind_group(gpu, &shared.texture_layout, &shared.linear, &texture);
    Drape {
        size,
        texture,
        group,
        key: 0,
        motion: (0, 0),
    }
}

/// Drapes hold premultiplied sRGB as it is, which the ground's shader then encodes.
pub(crate) const DRAPE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The terrain tiles that cover the screen, none inside another, nearest the center first.
pub(crate) fn terrain_tiles(view: &View) -> Vec<PlacedTile> {
    let z = view.zoom().floor().max(0.0) as u8;
    let covering = view.covering_tiles(z, 0, 400);
    let inside = |outer: PlacedTile, inner: PlacedTile| {
        inner.wrap == outer.wrap
            && inner.id.z > outer.id.z
            && inner.id.ancestor(outer.id.z) == outer.id
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack: Vec<PlacedTile> = covering.iter().rev().copied().collect();
    while let Some(tile) = stack.pop() {
        if covering.iter().any(|other| inside(tile, *other)) {
            for child in tile.id.children().into_iter().rev() {
                stack.push(PlacedTile {
                    id: child,
                    wrap: tile.wrap,
                });
            }
        } else if seen.insert(tile) {
            out.push(tile);
        }
    }
    out.truncate(MAX_TILES);
    out
}

/// The heights tiles the terrain tiles need, coarse ones first so that the ground rises
/// everywhere before it sharpens.
pub(crate) fn dem_tiles(relief: &Relief, tiles: &[PlacedTile]) -> Vec<TileId> {
    let max = relief.max_zoom();
    let fine: Vec<TileId> = tiles
        .iter()
        .map(|tile| tile.id.ancestor(max.min(tile.id.z)))
        .collect();
    let coarse = fine.iter().map(|id| id.ancestor(id.z.saturating_sub(4)));
    let mut seen = HashSet::new();
    coarse
        .chain(fine.iter().copied())
        .filter(|id| seen.insert(*id))
        .collect()
}

/// Whether one of `a` and `b` lies inside the other.
pub(crate) fn overlaps(a: PlacedTile, b: PlacedTile) -> bool {
    a.wrap == b.wrap
        && if a.id.z <= b.id.z {
            b.id.ancestor(a.id.z) == a.id
        } else {
            a.id.ancestor(b.id.z) == b.id
        }
}

/// The tiles of the draped layers' sources that lie over `tile`.
pub(crate) fn tiles_over(tiles: &TileSet, style: &StyleState, tile: PlacedTile) -> TileSet {
    let mut out = TileSet::new();
    for layer in style.layers.iter().filter(|layer| draped(layer.kind)) {
        let Some(source) = layer.source.as_deref() else {
            continue;
        };
        if out.contains_key(source) {
            continue;
        }
        let Some((z, list)) = tiles.get(source) else {
            continue;
        };
        let over = list
            .iter()
            .filter(|(placed, _)| overlaps(*placed, tile))
            .cloned()
            .collect();
        out.insert(source.to_string(), (*z, over));
    }
    out
}

/// A hash of everything a drape shows apart from the zoom and bearing it was drawn at.
pub(crate) fn content_key(style: &StyleState, over: &TileSet) -> u64 {
    let mut hasher = DefaultHasher::new();
    for layer in style.layers.iter().filter(|layer| draped(layer.kind)) {
        (Arc::as_ptr(layer) as usize).hash(&mut hasher);
    }
    let mut sources: Vec<&String> = over.keys().collect();
    sources.sort();
    for source in sources {
        source.hash(&mut hasher);
        for (placed, tile) in &over[source].1 {
            placed.hash(&mut hasher);
            (Rc::as_ptr(tile) as usize).hash(&mut hasher);
        }
    }
    style.sprites.sheets.borrow().len().hash(&mut hasher);
    hasher.finish()
}

/// The zoom in 32nds, and the bearing in degrees when a hillshade lit from the viewport shows.
pub(crate) fn motion_key(style: &StyleState, view: &View) -> (i64, i64) {
    let zoom = (view.zoom() * 32.0).round() as i64;
    let lit = style.layers.iter().any(|layer| {
        layer.kind == LayerKind::Hillshade
            && layer.shown_at(view.zoom())
            && layer
                .get("hillshade-illumination-anchor")
                .string(&crate::style::expr::Context::zoom(view.zoom()))
                .as_deref()
                != Some("map")
    });
    let bearing = if lit {
        f64::from(view.camera.bearing).round() as i64
    } else {
        0
    };
    (zoom, bearing)
}

/// The drape size for `tile`: its size on screen in physical pixels, rounded up to one of
/// [`SIZES`].
pub(crate) fn drape_size(view: &View, tile: PlacedTile, scale: f32, spent: &mut u64) -> u32 {
    let (x0, y0, side) = tile_rect(view, tile);
    let corners = [
        (x0, y0),
        (x0 + side, y0),
        (x0 + side, y0 + side),
        (x0, y0 + side),
    ];
    let points: Vec<_> = corners
        .iter()
        .filter_map(|(x, y)| view.world_to_screen(DVec3::new(*x, *y, 0.0)))
        .collect();
    let screen = if points.len() == 4 {
        (0..4)
            .map(|i| points[i].distance(points[(i + 1) % 4]))
            .fold(0.0, f64::max)
    } else {
        512.0
    } * f64::from(scale);
    let wanted = SIZES
        .iter()
        .position(|size| f64::from(*size) >= screen)
        .unwrap_or(SIZES.len() - 1);
    let size = SIZES[..=wanted]
        .iter()
        .rev()
        .copied()
        .find(|size| *spent + u64::from(size * size * 4) <= BUDGET)
        .unwrap_or(SIZES[0]);
    *spent += u64::from(size * size * 4);
    size
}

/// A tile's west and north edges and its side, in world pixels.
pub(crate) fn tile_rect(view: &View, tile: PlacedTile) -> (f64, f64, f64) {
    let n = f64::from(1u32 << tile.id.z);
    let side = view.world_size / n;
    (
        (f64::from(tile.id.x) + f64::from(tile.wrap) * n) * side,
        f64::from(tile.id.y) * side,
        side,
    )
}

/// `view` looking straight down on `tile`, which fills its clip space.
pub(crate) fn drape_view(view: &View, tile: PlacedTile) -> View {
    let (x0, y0, side) = tile_rect(view, tile);
    let mut flat = view.clone();
    flat.ground = None;
    flat.globe = 0.0;
    flat.proj = DMat4::from_cols(
        DVec4::new(2.0 / side, 0.0, 0.0, 0.0),
        DVec4::new(0.0, -2.0 / side, 0.0, 0.0),
        DVec4::ZERO,
        DVec4::new(-1.0 - 2.0 * x0 / side, 1.0 + 2.0 * y0 / side, 0.0, 1.0),
    );
    flat
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::MapCamera;
    use crate::geo::LatLng;

    fn placed(z: u8, x: u32, y: u32) -> PlacedTile {
        PlacedTile {
            id: TileId::new(z, x, y),
            wrap: 0,
        }
    }

    #[test]
    fn tiles_overlap_only_their_ancestors_and_descendants() {
        assert!(overlaps(placed(3, 2, 2), placed(5, 9, 8)));
        assert!(overlaps(placed(5, 9, 8), placed(3, 2, 2)));
        assert!(!overlaps(placed(3, 2, 2), placed(5, 12, 8)));
        assert!(!overlaps(
            placed(3, 2, 2),
            PlacedTile {
                id: TileId::new(3, 2, 2),
                wrap: 1
            }
        ));
    }

    #[test]
    fn terrain_tiles_do_not_overlap() {
        let camera = MapCamera {
            center: LatLng::new(36.0, 138.0),
            zoom: 12.5,
            pitch: 75.0,
            ..Default::default()
        };
        let view = View::new(camera, 800.0, 600.0);
        let tiles = terrain_tiles(&view);
        assert!(!tiles.is_empty());
        for (i, a) in tiles.iter().enumerate() {
            for b in &tiles[i + 1..] {
                assert!(!overlaps(*a, *b), "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn a_drape_view_fills_clip_space_with_its_tile() {
        let view = View::new(MapCamera::default(), 800.0, 600.0);
        let tile = placed(2, 1, 2);
        let flat = drape_view(&view, tile);
        let (x0, y0, side) = tile_rect(&view, tile);
        let corner = flat.proj * DVec4::new(x0, y0, 0.0, 1.0);
        assert!((corner.x + 1.0).abs() < 1e-9 && (corner.y - 1.0).abs() < 1e-9);
        let corner = flat.proj * DVec4::new(x0 + side, y0 + side, 0.0, 1.0);
        assert!((corner.x - 1.0).abs() < 1e-9 && (corner.y + 1.0).abs() < 1e-9);
    }
}
