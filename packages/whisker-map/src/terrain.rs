//! The ground a style's `terrain` raises, from the heights of its `raster-dem` source.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use crate::geo::{LatLng, TileId, mercator};
use crate::tiles::{LoadedTile, TileContent, TileSource};

const NEIGHBOURS: [(i64, i64); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// A DEM tile's heights in meters, `size` samples across inside a one-sample border that takes
/// the neighbouring tiles' edge samples once they have loaded, so that tiles meet without a step.
#[derive(Clone)]
pub(crate) struct Heights {
    pub size: u32,
    pub data: Arc<Vec<f32>>,
    /// Counts the borders filled since the tile loaded, so a copy on the GPU can tell it is stale.
    pub version: u32,
    pub min: f32,
    pub max: f32,
    filled: u8,
    tile: Weak<LoadedTile>,
}

impl Heights {
    fn new(tile: &Rc<LoadedTile>) -> Option<Heights> {
        let TileContent::Dem(dem) = &tile.content else {
            return None;
        };
        let (min, max) = dem
            .heights
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
        Some(Heights {
            size: dem.size,
            data: Arc::new(dem.heights.clone()),
            version: 0,
            min,
            max,
            filled: 0,
            tile: Rc::downgrade(tile),
        })
    }

    /// The height at `u`, `v`, each 0 to 1 across the tile, between the four nearest samples.
    pub fn sample(&self, u: f64, v: f64) -> f64 {
        sample(self.size, &self.data, u, v)
    }

    /// Copies into this tile's border the edge of `other`, the tile `dx`, `dy` tiles away.
    fn fill_from(&mut self, other: &Heights, dx: i64, dy: i64) {
        if other.size != self.size {
            return;
        }
        let size = i64::from(self.size);
        let stride = size + 2;
        let range = |d: i64| match d {
            -1 => 0..=0,
            1 => size + 1..=size + 1,
            _ => 1..=size,
        };
        let data = Arc::make_mut(&mut self.data);
        for ay in range(dy) {
            for ax in range(dx) {
                let (bx, by) = (ax - dx * size, ay - dy * size);
                data[(ay * stride + ax) as usize] = other.data[(by * stride + bx) as usize];
            }
        }
        self.version += 1;
    }
}

fn sample(size: u32, data: &[f32], u: f64, v: f64) -> f64 {
    let size = f64::from(size);
    let stride = size as usize + 2;
    let x = (u * size - 0.5).clamp(-1.0, size);
    let y = (v * size - 0.5).clamp(-1.0, size);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let last = stride - 1;
    let at = |x: f64, y: f64| {
        let x = ((x + 1.0) as usize).min(last);
        let y = ((y + 1.0) as usize).min(last);
        f64::from(data[y * stride + x])
    };
    let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1.0, y0) * fx;
    let bottom = at(x0, y0 + 1.0) * (1.0 - fx) + at(x0 + 1.0, y0 + 1.0) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// The deepest loaded tile over a point, and its heights.
type Found = Rc<Option<(TileId, Heights)>>;

/// The terrain of one style: its DEM source and how much taller the ground is drawn.
pub(crate) struct Relief {
    pub source: Rc<TileSource>,
    pub exaggeration: f64,
    heights: RefCell<HashMap<TileId, Heights>>,
    /// For each tile at the source's highest zoom, the deepest loaded tile over it and its heights,
    /// until more tiles load.
    deepest: RefCell<HashMap<TileId, Found>>,
    /// The last entry of `deepest` read, so that nearby points skip the lookup.
    last: RefCell<Option<(TileId, Found)>>,
    /// The source's data version `deepest` was found under.
    found_at: Cell<u64>,
    /// The lowest and highest ground, in meters before exaggeration, under the last frame.
    pub range: Cell<(f64, f64)>,
}

impl Relief {
    pub fn new(source: Rc<TileSource>, exaggeration: f64) -> Rc<Relief> {
        Rc::new(Relief {
            source,
            exaggeration,
            heights: RefCell::new(HashMap::new()),
            deepest: RefCell::new(HashMap::new()),
            last: RefCell::new(None),
            found_at: Cell::new(0),
            range: Cell::new((0.0, 0.0)),
        })
    }

    pub fn max_zoom(&self) -> u8 {
        self.source.source.borrow().max_zoom
    }

    fn min_zoom(&self) -> u8 {
        self.source.source.borrow().min_zoom
    }

    /// The heights of `id` once it has loaded, its borders filled from the neighbours that have.
    pub fn heights(&self, id: TileId) -> Option<Heights> {
        self.entry(id)?;
        let missing = self.heights.borrow().get(&id).map_or(0, |h| !h.filled);
        if missing != 0 {
            self.fill(id, missing);
        }
        self.heights.borrow().get(&id).cloned()
    }

    /// Makes `id`'s entry if its tile has loaded, replacing one made from an older tile.
    fn entry(&self, id: TileId) -> Option<()> {
        let tile = self.source.loaded_tile(id)?;
        let mut heights = self.heights.borrow_mut();
        let current = heights
            .get(&id)
            .is_some_and(|h| h.tile.upgrade().is_some_and(|t| Rc::ptr_eq(&t, &tile)));
        if !current {
            heights.insert(id, Heights::new(&tile)?);
        }
        Some(())
    }

    fn fill(&self, id: TileId, missing: u8) {
        let n = 1i64 << id.z;
        for (bit, (dx, dy)) in NEIGHBOURS.iter().enumerate() {
            if missing & (1 << bit) == 0 {
                continue;
            }
            let y = i64::from(id.y) + dy;
            if !(0..n).contains(&y) {
                if let Some(h) = self.heights.borrow_mut().get_mut(&id) {
                    h.filled |= 1 << bit;
                }
                continue;
            }
            let x = (i64::from(id.x) + dx).rem_euclid(n);
            let other_id = TileId::new(id.z, x as u32, y as u32);
            if self.entry(other_id).is_none() {
                continue;
            }
            // Copies held here would make the border fill below copy the whole tile.
            self.forget_deepest();
            let mut heights = self.heights.borrow_mut();
            let Some(other) = heights.get(&other_id).cloned() else {
                continue;
            };
            let Some(own) = heights.get_mut(&id) else {
                return;
            };
            own.fill_from(&other, *dx, *dy);
            own.filled |= 1 << bit;
            let own = own.clone();
            if let Some(other) = heights.get_mut(&other_id) {
                let back = NEIGHBOURS
                    .iter()
                    .position(|n| *n == (-dx, -dy))
                    .expect("opposite neighbour");
                if other.filled & (1 << back) == 0 {
                    other.fill_from(&own, -dx, -dy);
                    other.filled |= 1 << back;
                }
            }
        }
    }

    /// The deepest loaded tile at or above `id`, and its heights.
    pub fn deepest(&self, id: TileId) -> Option<(TileId, Heights)> {
        let mut at = id.ancestor(self.max_zoom());
        loop {
            if let Some(heights) = self.heights(at) {
                return Some((at, heights));
            }
            if at.z <= self.min_zoom() {
                return None;
            }
            at = at.parent()?;
        }
    }

    /// The ground's height in meters, before exaggeration, at the Mercator point `x`, `y`, from
    /// the deepest tile that has loaded there.
    pub fn elevation(&self, x: f64, y: f64) -> Option<f64> {
        let z = self.max_zoom();
        let n = f64::from(1u32 << z);
        let tx = (x * n).floor().rem_euclid(n);
        let ty = (y * n).floor().clamp(0.0, n - 1.0);
        let top = TileId::new(z, tx as u32, ty as u32);
        let at = |found: &Found| {
            found.as_ref().as_ref().map(|(id, heights)| {
                let n = f64::from(1u32 << id.z);
                heights.sample(
                    x.rem_euclid(1.0) * n - f64::from(id.x),
                    y * n - f64::from(id.y),
                )
            })
        };
        if let Some((last, found)) = &*self.last.borrow()
            && *last == top
        {
            return at(found);
        }
        let known = self.deepest.borrow().get(&top).cloned();
        let found = match known {
            Some(found) => found,
            None => {
                let found = Rc::new(self.deepest(top));
                self.deepest.borrow_mut().insert(top, found.clone());
                found
            }
        };
        let height = at(&found);
        *self.last.borrow_mut() = Some((top, found));
        height
    }

    /// Forgets which tiles held the deepest heights once more have loaded.
    pub fn begin_frame(&self) {
        let version = self.source.data_version.get();
        if self.found_at.replace(version) != version {
            self.forget_deepest();
        }
    }

    fn forget_deepest(&self) {
        self.deepest.borrow_mut().clear();
        self.last.borrow_mut().take();
    }

    /// Forgets the heights of tiles the source has let go of.
    pub fn prune(&self) {
        self.heights
            .borrow_mut()
            .retain(|_, h| h.tile.strong_count() > 0);
    }

    /// A copy of every loaded tile between `south_west` and `north_east`.
    pub fn snapshot(&self, south_west: LatLng, north_east: LatLng) -> TerrainSnapshot {
        let (x0, y1) = mercator(south_west);
        let (x1, y0) = mercator(north_east);
        let mut tiles = HashMap::new();
        for tile in self.source.loaded_tiles() {
            let id = tile.id;
            let n = f64::from(1u32 << id.z);
            let (tx0, ty0) = (f64::from(id.x) / n, f64::from(id.y) / n);
            let (tx1, ty1) = (tx0 + 1.0 / n, ty0 + 1.0 / n);
            let crosses = if x0 <= x1 {
                tx1 >= x0 && tx0 <= x1
            } else {
                tx1 >= x0 || tx0 <= x1
            };
            if !crosses || ty1 < y0 || ty0 > y1 {
                continue;
            }
            if let Some(heights) = self.heights(id) {
                tiles.insert(id, (heights.size, heights.data));
            }
        }
        TerrainSnapshot {
            tiles,
            max_zoom: self.max_zoom(),
            exaggeration: self.exaggeration,
        }
    }
}

/// The terrain's heights over an area as the map had them when the snapshot was taken, readable
/// on any thread.
#[derive(Clone)]
pub struct TerrainSnapshot {
    tiles: HashMap<TileId, (u32, Arc<Vec<f32>>)>,
    max_zoom: u8,
    exaggeration: f64,
}

impl TerrainSnapshot {
    /// The ground's height at `place` in meters, multiplied by the exaggeration, from the deepest
    /// tile in the snapshot; `None` where the snapshot holds none.
    pub fn elevation(&self, place: LatLng) -> Option<f64> {
        let (x, y) = mercator(place);
        for z in (0..=self.max_zoom).rev() {
            let n = f64::from(1u32 << z);
            let tx = (x * n).floor().rem_euclid(n);
            let ty = (y * n).floor().clamp(0.0, n - 1.0);
            if let Some((size, data)) = self.tiles.get(&TileId::new(z, tx as u32, ty as u32)) {
                let u = x.rem_euclid(1.0) * n - tx;
                let v = y * n - ty;
                return Some(sample(*size, data, u, v) * self.exaggeration);
            }
        }
        None
    }

    /// How many times taller than it is the map draws the ground.
    pub fn exaggeration(&self) -> f64 {
        self.exaggeration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bordered(size: u32, f: impl Fn(u32, u32) -> f32) -> Arc<Vec<f32>> {
        let stride = size + 2;
        let mut data = vec![0.0; (stride * stride) as usize];
        for y in 0..stride {
            for x in 0..stride {
                let (sx, sy) = (x.clamp(1, size) - 1, y.clamp(1, size) - 1);
                data[(y * stride + x) as usize] = f(sx, sy);
            }
        }
        Arc::new(data)
    }

    #[test]
    fn samples_between_the_four_nearest() {
        let data = bordered(2, |x, _| x as f32 * 10.0);
        assert_eq!(sample(2, &data, 0.25, 0.5), 0.0);
        assert_eq!(sample(2, &data, 0.75, 0.5), 10.0);
        assert_eq!(sample(2, &data, 0.5, 0.5), 5.0);
    }

    #[test]
    fn borders_take_the_neighbours_edges() {
        let mut west = Heights {
            size: 2,
            data: bordered(2, |_, _| 0.0),
            version: 0,
            min: 0.0,
            max: 0.0,
            filled: 0,
            tile: Weak::new(),
        };
        let east = Heights {
            data: bordered(2, |_, _| 100.0),
            ..west.clone()
        };
        west.fill_from(&east, 1, 0);
        assert_eq!(west.sample(1.0, 0.5), 50.0);
        assert_eq!(west.sample(0.5, 0.5), 0.0);
        assert_eq!(west.version, 1);
    }
}
