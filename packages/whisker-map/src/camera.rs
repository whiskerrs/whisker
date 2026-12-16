//! Where the map looks from, and the matrices and tiles that follow from it.

use std::rc::Rc;

use glam::{DMat4, DVec2, DVec3, DVec4};

use crate::geo::{
    LatLng, MAX_LATITUDE, PlacedTile, TILE_SIZE, TileId, globe_unit, mercator, unit_place,
    unmercator,
};
use crate::style::MapProjection;
use crate::terrain::Relief;

const EARTH_CIRCUMFERENCE: f64 = 40_075_016.686;

/// MapLibre's vertical field of view.
const FOV_Y: f64 = 0.643_501_108_793_284_4;

/// The steepest tilt the camera takes, in degrees.
pub const MAX_PITCH: f32 = 85.0;
/// Pitch past which distant tiles come from lower zooms.
const LOD_PITCH: f32 = 60.0;
/// Tiles of the full zoom around the center before lower zooms take over.
const LOD_RADIUS: f64 = 3.0;
pub const MAX_ZOOM: f64 = 24.0;
/// The lowest zoom of the globe, where the world is 128 logical pixels across; flat Mercator
/// stops at 0.
pub const MIN_ZOOM: f64 = -2.0;

pub(crate) fn min_zoom(projection: MapProjection) -> f64 {
    match projection {
        MapProjection::Globe => MIN_ZOOM,
        _ => 0.0,
    }
}

/// MapLibre's globe: a full globe up to this zoom, turning into Mercator by `MERCATOR_ZOOM`.
const GLOBE_ZOOM: f64 = 11.0;
const MERCATOR_ZOOM: f64 = 12.0;

/// Where the map looks: its center, how far in, which way is up, and how far it tilts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapCamera {
    pub center: LatLng,
    /// MapLibre's zoom: the world is 512 logical pixels across at zoom 0.
    pub zoom: f64,
    /// Degrees clockwise from north that point up the screen.
    pub bearing: f32,
    /// Degrees away from looking straight down.
    pub pitch: f32,
}

impl Default for MapCamera {
    fn default() -> Self {
        MapCamera {
            center: LatLng::new(0.0, 0.0),
            zoom: 1.0,
            bearing: 0.0,
            pitch: 0.0,
        }
    }
}

/// A camera resolved against a viewport: matrices and conversions between screen and world.
///
/// World coordinates are Mercator pixels at the camera's zoom, 0 to `world_size` across.
#[derive(Clone, Debug)]
pub(crate) struct View {
    pub camera: MapCamera,
    pub width: f64,
    pub height: f64,
    pub world_size: f64,
    pub center: DVec2,
    pub proj: DMat4,
    /// World pixels to the camera's view space, and view space to clip space; `proj` is their
    /// product.
    pub eye: DMat4,
    pub perspective: DMat4,
    pub inverse: DMat4,
    pub projection: MapProjection,
    /// How far the map has turned into a globe, from 0 for flat Mercator to 1.
    pub globe: f64,
    pub globe_radius: f64,
    /// Takes unit vectors from the Earth's center, in Earth-fixed axes, to clip space.
    pub globe_matrix: DMat4,
    pub globe_inverse: DMat4,
    /// Earth-fixed unit vectors to world pixels.
    pub globe_world: DMat4,
    /// The unit direction from the Earth's center to the camera.
    pub camera_dir: DVec3,
    /// The dot product with `camera_dir` below which the globe is past the horizon.
    pub horizon: f64,
    pub near: f64,
    pub far: f64,
    /// The raised ground, on flat Mercator only.
    pub ground: Option<Ground>,
}

/// The terrain as one view draws it: heights become world pixels above the ground at `base`.
#[derive(Clone)]
pub(crate) struct Ground {
    pub relief: Rc<Relief>,
    /// The exaggerated height in meters drawn at z 0: the ground under the center, lowered so
    /// that no hill reaches the camera.
    pub base: f64,
    /// World pixels per meter of height.
    pub per_meter: f64,
    /// The lowest and highest ground under the last frame, as world z.
    pub low: f64,
    pub high: f64,
}

impl std::fmt::Debug for Ground {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ground")
            .field("base", &self.base)
            .field("per_meter", &self.per_meter)
            .finish()
    }
}

impl Ground {
    /// The exaggerated height in meters at a Mercator point, sea level where no heights loaded.
    pub fn height(&self, x: f64, y: f64) -> f64 {
        self.relief
            .elevation(x, y)
            .map_or(0.0, |h| h * self.relief.exaggeration)
    }
}

/// The ground stays at least this many meters below the camera.
const CLEARANCE: f64 = 50.0;

impl View {
    /// A flat Mercator view; `width` and `height` are logical pixels.
    #[cfg(test)]
    pub fn new(camera: MapCamera, width: f64, height: f64) -> View {
        View::projected(camera, width, height, MapProjection::Mercator)
    }

    /// The same viewport and projection looking from `camera`.
    pub fn at(&self, camera: MapCamera) -> View {
        View::projected(camera, self.width, self.height, self.projection)
            .grounded(self.ground.as_ref().map(|g| g.relief.clone()))
    }

    pub fn projected(
        camera: MapCamera,
        width: f64,
        height: f64,
        projection: MapProjection,
    ) -> View {
        let width = width.max(1.0);
        let height = height.max(1.0);
        let zoom = camera.zoom.clamp(min_zoom(projection), MAX_ZOOM);
        let world_size = TILE_SIZE * 2f64.powf(zoom);
        let (mx, my) = mercator(camera.center);
        let center = DVec2::new(mx * world_size, my * world_size);
        let pitch = f64::from(camera.pitch.clamp(0.0, MAX_PITCH)).to_radians();
        let bearing = f64::from(camera.bearing).to_radians();
        let camera_to_center = 0.5 / (FOV_Y / 2.0).tan() * height;

        // As in MapLibre, the far plane reaches the ground at the top of the screen or, once that
        // is past the horizon, at 85% of the way to it.
        let ground_angle = std::f64::consts::FRAC_PI_2 + pitch;
        let ground_ahead = |angle: f64| {
            angle.sin() * camera_to_center
                / (std::f64::consts::PI - ground_angle - angle)
                    .clamp(0.01, std::f64::consts::PI - 0.01)
                    .sin()
        };
        let horizon = (std::f64::consts::FRAC_PI_2 - pitch).tan() * camera_to_center * 0.85;
        let top_half =
            ground_ahead(FOV_Y / 2.0).min(ground_ahead((horizon / camera_to_center).atan()));
        let far =
            ((std::f64::consts::FRAC_PI_2 - pitch).cos() * top_half + camera_to_center) * 1.01;
        let near = height / 50.0;

        let eye = DMat4::from_scale(DVec3::new(1.0, -1.0, 1.0))
            * DMat4::from_translation(DVec3::new(0.0, 0.0, -camera_to_center))
            * DMat4::from_rotation_x(pitch)
            * DMat4::from_rotation_z(-bearing)
            * DMat4::from_translation(DVec3::new(-center.x, -center.y, 0.0));
        let perspective = DMat4::perspective_rh(FOV_Y, width / height, near, far);
        let proj = perspective * eye;

        let globe = match projection {
            MapProjection::Mercator => 0.0,
            MapProjection::Globe => {
                ((MERCATOR_ZOOM - zoom) / (MERCATOR_ZOOM - GLOBE_ZOOM)).clamp(0.0, 1.0)
            }
        };
        // The scale at the center matches Mercator's, so the two meet without a jump.
        let lat = camera
            .center
            .lat
            .clamp(-MAX_LATITUDE, MAX_LATITUDE)
            .to_radians();
        let globe_radius = world_size / (2.0 * std::f64::consts::PI * lat.cos());
        let up = globe_unit(mx, my);
        let east = DVec3::new(-up.y, up.x, 0.0).normalize_or(DVec3::Y);
        let north = up.cross(east);
        // Earth-fixed unit vectors to world pixels, with the center touching the ground plane.
        let to_world = DMat4::from_cols(
            (east * globe_radius).extend(center.x),
            (-north * globe_radius).extend(center.y),
            (up * globe_radius).extend(-globe_radius),
            DVec4::W,
        )
        .transpose();
        let globe_matrix = proj * to_world;
        let eye_world = eye.inverse().transform_point3(DVec3::ZERO);
        let eye_unit = to_world.inverse().transform_point3(eye_world);
        let distance = eye_unit.length().max(1.0 + 1e-9);
        View {
            camera: MapCamera { zoom, ..camera },
            width,
            height,
            world_size,
            center,
            proj,
            eye,
            perspective,
            inverse: proj.inverse(),
            projection,
            globe,
            globe_radius,
            globe_matrix,
            globe_inverse: globe_matrix.inverse(),
            globe_world: to_world,
            camera_dir: eye_unit / distance,
            horizon: 1.0 / distance,
            near,
            far,
            ground: None,
        }
    }

    /// This view over `relief`'s raised ground, which only flat Mercator draws.
    pub fn grounded(mut self, relief: Option<Rc<Relief>>) -> View {
        let Some(relief) = relief.filter(|_| self.globe <= 0.0) else {
            return self;
        };
        let (cx, cy) = (
            self.center.x / self.world_size,
            self.center.y / self.world_size,
        );
        let exaggeration = relief.exaggeration;
        let per_meter = self.pixels_per_meter();
        let mut base = relief.elevation(cx, cy).map_or(0.0, |h| h * exaggeration);
        let eye = self.eye.inverse().transform_point3(DVec3::ZERO);
        if let Some(under) = relief.elevation(eye.x / self.world_size, eye.y / self.world_size) {
            let clearance = (CLEARANCE * per_meter).max(self.near * 2.0);
            let top = (under * exaggeration - base) * per_meter + clearance;
            if top > eye.z {
                base += (top - eye.z) / per_meter;
            }
        }
        let (lowest, highest) = relief.range.get();
        // Ground whose heights have not loaded stands at sea level.
        let low = ((lowest.min(0.0) * exaggeration - base) * per_meter).min(0.0);
        let high = ((highest * exaggeration - base) * per_meter).max(0.0);
        // Ground below the center's reaches past the flat far plane, and hills stand above it.
        let camera_height = eye.z.max(1.0);
        self.far *= 1.0 + ((-low) / camera_height).min(8.0) + 0.5;
        self.perspective =
            DMat4::perspective_rh(FOV_Y, self.width / self.height, self.near, self.far);
        self.proj = self.perspective * self.eye;
        self.inverse = self.proj.inverse();
        self.ground = Some(Ground {
            relief,
            base,
            per_meter,
            low,
            high,
        });
        self
    }

    /// The world z of the ground at a world point, 0 without terrain.
    pub fn ground_z(&self, world: DVec2) -> f64 {
        self.ground.as_ref().map_or(0.0, |g| {
            (g.height(world.x / self.world_size, world.y / self.world_size) - g.base) * g.per_meter
        })
    }

    /// Whether the ground stands between the camera and `world`.
    pub fn hidden(&self, world: DVec3) -> bool {
        let Some(ground) = &self.ground else {
            return false;
        };
        let eye = self.eye.inverse().transform_point3(DVec3::ZERO);
        let steps = 16;
        (1..steps).any(|i| {
            let t = f64::from(i) / f64::from(steps);
            let p = world.lerp(eye, t * t);
            if p.z > ground.high {
                return false;
            }
            self.ground_z(p.truncate()) > p.z + 1.0
        })
    }

    pub fn zoom(&self) -> f64 {
        self.camera.zoom
    }

    /// The matrix that takes a tile's own units, 0 to `extent` across, to clip space.
    pub fn tile_matrix(&self, tile: PlacedTile, extent: f64) -> DMat4 {
        let scale = self.world_size / f64::from(1u32 << tile.id.z);
        let x =
            (f64::from(tile.id.x) + f64::from(tile.wrap) * f64::from(1u32 << tile.id.z)) * scale;
        let y = f64::from(tile.id.y) * scale;
        self.proj
            * DMat4::from_translation(DVec3::new(x, y, 0.0))
            * DMat4::from_scale(DVec3::new(scale / extent, scale / extent, 1.0))
    }

    /// The screen point of a point in a tile's own units, 0 to `extent` across.
    pub fn tile_point_to_screen(
        &self,
        tile: PlacedTile,
        point: [f32; 2],
        extent: f64,
    ) -> Option<DVec2> {
        let world = self.tile_world(tile, point, extent);
        self.world_to_screen(world.extend(self.ground_z(world)))
    }

    /// The perspective with its far plane moved in to the raised ground under a screen point, so
    /// that what stands behind that ground lies past it.
    pub fn perspective_to_ground(&self, point: DVec2) -> Option<DMat4> {
        self.ground.as_ref()?;
        let world = self.screen_to_world(point)?;
        let depth = -self
            .eye
            .transform_point3(world.extend(self.ground_z(world)))
            .z;
        let far = (depth * 1.001).max(self.near * 2.0);
        Some(DMat4::perspective_rh(
            FOV_Y,
            self.width / self.height,
            self.near,
            far,
        ))
    }

    /// Whether the ground hides a point in a tile's own units, 0 to `extent` across.
    pub fn tile_point_hidden(&self, tile: PlacedTile, point: [f32; 2], extent: f64) -> bool {
        if self.ground.is_none() {
            return false;
        }
        let world = self.tile_world(tile, point, extent);
        self.hidden(world.extend(self.ground_z(world)))
    }

    fn tile_world(&self, tile: PlacedTile, point: [f32; 2], extent: f64) -> DVec2 {
        let n = f64::from(1u32 << tile.id.z);
        let scale = self.world_size / n;
        DVec2::new(
            (f64::from(tile.id.x) + f64::from(tile.wrap) * n + f64::from(point[0]) / extent)
                * scale,
            (f64::from(tile.id.y) + f64::from(point[1]) / extent) * scale,
        )
    }

    /// Takes a layer's local space, meters with +X east, +Y up and -Z north from `anchor` at
    /// `altitude` meters, to the camera's view space; `None` while `anchor` is past the globe's
    /// horizon.
    pub fn layer_view(&self, anchor: LatLng, altitude: f64) -> Option<DMat4> {
        let (mx, my) = mercator(anchor);
        let up = globe_unit(mx, my);
        if self.globe > 0.0 && up.dot(self.camera_dir) < self.horizon {
            return None;
        }
        let meters = self.world_size / (EARTH_CIRCUMFERENCE * anchor.lat.to_radians().cos());
        let z = match &self.ground {
            Some(ground) => (altitude - ground.base) * ground.per_meter,
            None => altitude * meters,
        };
        let flat =
            DMat4::from_translation(DVec3::new(mx * self.world_size, my * self.world_size, z))
                * DMat4::from_cols(
                    DVec4::new(meters, 0.0, 0.0, 0.0),
                    DVec4::new(0.0, 0.0, meters, 0.0),
                    DVec4::new(0.0, meters, 0.0, 0.0),
                    DVec4::W,
                );
        if self.globe <= 0.0 {
            return Some(self.eye * flat);
        }
        let east = DVec3::new(-up.y, up.x, 0.0).normalize_or(DVec3::Y);
        let north = up.cross(east);
        let unit = 2.0 * std::f64::consts::PI / EARTH_CIRCUMFERENCE;
        let round = self.globe_world
            * DMat4::from_cols(
                (east * unit).extend(0.0),
                (up * unit).extend(0.0),
                (-north * unit).extend(0.0),
                (up * (1.0 + altitude * unit)).extend(1.0),
            );
        let blend = |a: DMat4, b: DMat4| a * (1.0 - self.globe) + b * self.globe;
        Some(self.eye * blend(flat, round))
    }

    /// World pixels per meter at the center's latitude.
    pub fn pixels_per_meter(&self) -> f64 {
        let lat = self.camera.center.lat.to_radians();
        self.world_size / (EARTH_CIRCUMFERENCE * lat.cos())
    }

    /// The screen point of a world point, or `None` behind the camera or past the horizon.
    pub fn world_to_screen(&self, world: DVec3) -> Option<DVec2> {
        let mut clip = self.proj * world.extend(1.0);
        if self.globe > 0.0 {
            let unit = globe_unit(world.x / self.world_size, world.y / self.world_size);
            if unit.dot(self.camera_dir) < self.horizon {
                return None;
            }
            let lift = 1.0 + world.z / self.globe_radius;
            let globe = self.globe_matrix * (unit * lift).extend(1.0);
            clip = clip.lerp(globe, self.globe);
        }
        if clip.w <= 0.0 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        Some(DVec2::new(
            (ndc.x + 1.0) / 2.0 * self.width,
            (1.0 - ndc.y) / 2.0 * self.height,
        ))
    }

    pub fn project(&self, place: LatLng) -> Option<DVec2> {
        let world = self.world_point(place);
        self.world_to_screen(world.extend(self.ground_z(world)))
    }

    /// The place a screen point lands on, or `None` above the horizon.
    pub fn unproject(&self, point: DVec2) -> Option<LatLng> {
        let world = self.screen_to_world(point)?;
        Some(unmercator(
            world.x / self.world_size,
            world.y / self.world_size,
        ))
    }

    /// Where the ray through a screen point meets the ground, in world pixels.
    pub fn screen_to_world(&self, point: DVec2) -> Option<DVec2> {
        if self.globe >= 0.5 {
            let unit = self.screen_to_unit(point)?;
            let (x, y) = mercator(unit_place(unit));
            let x = x + ((self.center.x / self.world_size) - x + 0.5).floor();
            return Some(DVec2::new(x * self.world_size, y * self.world_size));
        }
        match &self.ground {
            Some(ground) => self.screen_to_ground(point, ground),
            None => self.screen_to_plane(point, 0.0),
        }
    }

    /// The ray through a screen point, from the near plane to the far plane, in world pixels.
    fn ray(&self, point: DVec2) -> (DVec3, DVec3) {
        let ndc_x = point.x / self.width * 2.0 - 1.0;
        let ndc_y = 1.0 - point.y / self.height * 2.0;
        let a = self.inverse * DVec4::new(ndc_x, ndc_y, 0.0, 1.0);
        let b = self.inverse * DVec4::new(ndc_x, ndc_y, 1.0, 1.0);
        (a.truncate() / a.w, b.truncate() / b.w)
    }

    /// Where the ray through a screen point first meets the raised ground, stepping down it
    /// between the highest and lowest ground and then halving the step that crosses it.
    fn screen_to_ground(&self, point: DVec2, ground: &Ground) -> Option<DVec2> {
        let (a, b) = self.ray(point);
        let dz = b.z - a.z;
        if dz >= -1e-12 {
            return None;
        }
        let t_at = |z: f64| ((z - a.z) / dz).clamp(0.0, 1.0);
        let (start, end) = (t_at(ground.high + 1.0), t_at(ground.low - 1.0));
        let above = |t: f64| {
            let p = a.lerp(b, t);
            p.z > self.ground_z(p.truncate())
        };
        let steps = 64;
        let mut previous = start;
        for i in 1..=steps {
            let t = start + (end - start) * f64::from(i) / f64::from(steps);
            if !above(t) {
                let (mut lo, mut hi) = (previous, t);
                for _ in 0..16 {
                    let mid = (lo + hi) / 2.0;
                    if above(mid) {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                return Some(a.lerp(b, hi).truncate());
            }
            previous = t;
        }
        None
    }

    /// Where the ray through a screen point first meets the globe, as an Earth-fixed unit vector.
    pub fn screen_to_unit(&self, point: DVec2) -> Option<DVec3> {
        let ndc_x = point.x / self.width * 2.0 - 1.0;
        let ndc_y = 1.0 - point.y / self.height * 2.0;
        let a = self.globe_inverse * DVec4::new(ndc_x, ndc_y, 0.0, 1.0);
        let b = self.globe_inverse * DVec4::new(ndc_x, ndc_y, 1.0, 1.0);
        let origin = a.truncate() / a.w;
        let dir = (b.truncate() / b.w - origin).normalize();
        let half_b = origin.dot(dir);
        let discriminant = half_b * half_b - (origin.length_squared() - 1.0);
        if discriminant < 0.0 {
            return None;
        }
        let t = -half_b - discriminant.sqrt();
        (t >= 0.0).then(|| (origin + dir * t).normalize())
    }

    /// Where the ray through a screen point meets the plane at world height `z`.
    fn screen_to_plane(&self, point: DVec2, z: f64) -> Option<DVec2> {
        let (a, b) = self.ray(point);
        let dz = b.z - a.z;
        if dz.abs() < 1e-12 {
            return None;
        }
        let t = (z - a.z) / dz;
        if t < 0.0 {
            return None;
        }
        let hit = a + (b - a) * t;
        // Points on the far plane or past it have no ground under them.
        if t > 1.0 {
            return None;
        }
        Some(hit.truncate())
    }

    pub fn world_point(&self, place: LatLng) -> DVec2 {
        let (x, y) = mercator(place);
        DVec2::new(x * self.world_size, y * self.world_size)
    }

    pub fn place_at_world(&self, world: DVec2) -> LatLng {
        unmercator(world.x / self.world_size, world.y / self.world_size)
    }

    /// The ground the screen shows, as world points around its edge.
    pub fn ground_outline(&self) -> Vec<DVec2> {
        let mut points = Vec::new();
        let steps = 8;
        let (w, h) = (self.width, self.height);
        let edge = |t: f64, side: usize| match side {
            0 => DVec2::new(w * t, 0.0),
            1 => DVec2::new(w, h * t),
            2 => DVec2::new(w * (1.0 - t), h),
            _ => DVec2::new(0.0, h * (1.0 - t)),
        };
        // Raised ground shows nearer than the plane through the center, and lowered ground farther.
        // A plane at or above the eye would meet the screen's rays behind it.
        let eye = self.eye.inverse().transform_point3(DVec3::ZERO).z;
        let planes = match &self.ground {
            Some(ground) => vec![ground.low, ground.high.min(eye * 0.9)],
            None => vec![0.0],
        };
        for z in planes {
            for side in 0..4 {
                for step in 0..steps {
                    let point = edge(f64::from(step) / f64::from(steps), side);
                    if let Some(world) = self.screen_to_plane(point, z) {
                        points.push(world);
                    } else if let Some(world) = self.horizon_point(point, z) {
                        points.push(world);
                    }
                }
            }
        }
        points
    }

    /// For a point above the horizon, the farthest ground point straight below it on screen.
    fn horizon_point(&self, point: DVec2, z: f64) -> Option<DVec2> {
        let mut low = point.y;
        let mut high = self.height;
        self.screen_to_plane(DVec2::new(point.x, high), z)?;
        for _ in 0..24 {
            let mid = (low + high) / 2.0;
            if self.screen_to_plane(DVec2::new(point.x, mid), z).is_some() {
                high = mid;
            } else {
                low = mid;
            }
        }
        self.screen_to_plane(DVec2::new(point.x, high), z)
    }

    /// The tiles at `z` that cover the screen, nearest the center first.
    ///
    /// Tilted past 60°, tiles more than a few tiles from the center come from lower zooms, down to
    /// `min_z`, as in MapLibre.
    pub fn covering_tiles(&self, z: u8, min_z: u8, max_tiles: usize) -> Vec<PlacedTile> {
        let outline = self.ground_outline();
        if outline.len() < 3 {
            return Vec::new();
        }
        let count = 1i64 << z;
        let scale = count as f64 / self.world_size;
        let polygon = ConvexPolygon::new(convex_hull(outline.iter().map(|p| *p * scale).collect()));
        let (min_x, max_x) = polygon
            .points
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), p| {
                (lo.min(p.x), hi.max(p.x))
            });
        let center = self.center * scale;
        let lod = self.camera.pitch > LOD_PITCH;

        let mut tiles = Vec::new();
        let mut stack = Vec::new();
        let copies = (min_x / count as f64).floor() as i64..=(max_x / count as f64).floor() as i64;
        for wrap in copies {
            stack.push((0u8, 0i64, 0i64));
            while let Some((level, x, y)) = stack.pop() {
                let span = (1i64 << (z - level)) as f64;
                let lo = DVec2::new((wrap * count) as f64 + x as f64 * span, y as f64 * span);
                if !polygon.meets_square(lo, span) {
                    continue;
                }
                if level == z || (lod && level >= min_z && lod_stops(lo, span, center)) {
                    let nearest = center.clamp(lo + 0.5, lo + DVec2::splat(span - 0.5));
                    tiles.push((
                        (nearest - center).length_squared(),
                        PlacedTile {
                            id: TileId::new(level, x as u32, y as u32),
                            wrap: wrap as i32,
                        },
                    ));
                    continue;
                }
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    stack.push((level + 1, x * 2 + dx, y * 2 + dy));
                }
            }
        }
        tiles.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<PlacedTile> = tiles.into_iter().map(|(_, tile)| tile).collect();
        out.truncate(max_tiles);
        out
    }

    /// The tiles at `z` on the visible side of the globe, nearest the center first.
    pub fn covering_tiles_globe(&self, z: u8, max_tiles: usize) -> Vec<PlacedTile> {
        let count = 1i64 << z;
        let tile_of = |unit: DVec3| {
            let (x, y) = mercator(unit_place(unit));
            let x = ((x * count as f64).floor() as i64).rem_euclid(count);
            let y = ((y * count as f64).floor() as i64).clamp(0, count - 1);
            (x, y)
        };
        let mut seen = std::collections::HashSet::new();
        let mut queue = std::collections::VecDeque::new();
        let mut seed = |tile: (i64, i64), queue: &mut std::collections::VecDeque<(i64, i64)>| {
            if seen.insert(tile) {
                queue.push_back(tile);
            }
        };
        let (cx, cy) = mercator(self.camera.center);
        seed(tile_of(globe_unit(cx, cy)), &mut queue);
        let steps = 12;
        for i in 0..=steps {
            for j in 0..=steps {
                let point = DVec2::new(
                    self.width * f64::from(i) / f64::from(steps),
                    self.height * f64::from(j) / f64::from(steps),
                );
                if let Some(unit) = self.screen_to_unit(point) {
                    seed(tile_of(unit), &mut queue);
                }
            }
        }
        // Grow out to the neighbors that show, which catches tiles squeezed against the limb.
        let mut tiles = Vec::new();
        while let Some((x, y)) = queue.pop_front() {
            tiles.push((x, y));
            if tiles.len() >= max_tiles * 2 {
                break;
            }
            for (dx, dy) in [
                (-1, 0),
                (1, 0),
                (0, -1),
                (0, 1),
                (-1, -1),
                (1, 1),
                (-1, 1),
                (1, -1),
            ] {
                let neighbor = ((x + dx).rem_euclid(count), y + dy);
                if neighbor.1 < 0 || neighbor.1 >= count || seen.contains(&neighbor) {
                    continue;
                }
                if self.tile_shows_on_globe(z, neighbor) {
                    seen.insert(neighbor);
                    queue.push_back(neighbor);
                }
            }
        }
        let center = globe_unit(cx, cy);
        let n = count as f64;
        let mut placed: Vec<(f64, PlacedTile)> = tiles
            .into_iter()
            .map(|(x, y)| {
                let middle = globe_unit((x as f64 + 0.5) / n, (y as f64 + 0.5) / n);
                // The copy nearest the center, which Mercator draws while the globe flattens.
                let wrap = (cx - (x as f64 + 0.5) / n).round() as i32;
                let tile = PlacedTile {
                    id: TileId::new(z, x as u32, y as u32),
                    wrap,
                };
                (-middle.dot(center), tile)
            })
            .collect();
        placed.sort_by(|a, b| a.0.total_cmp(&b.0));
        placed.truncate(max_tiles);
        placed.into_iter().map(|(_, tile)| tile).collect()
    }

    /// Whether any of a grid of points in the tile is in front of the horizon and on screen.
    fn tile_shows_on_globe(&self, z: u8, (x, y): (i64, i64)) -> bool {
        let n = f64::from(1u32 << z);
        let margin = 0.25 * self.width.max(self.height);
        (0..=4).any(|i| {
            (0..=4).any(|j| {
                let mx = (x as f64 + f64::from(i) / 4.0) / n;
                let my = (y as f64 + f64::from(j) / 4.0) / n;
                let unit = globe_unit(mx, my);
                if unit.dot(self.camera_dir) < self.horizon {
                    return false;
                }
                let clip = self.globe_matrix * unit.extend(1.0);
                if clip.w <= 0.0 {
                    return false;
                }
                let x = (clip.x / clip.w + 1.0) / 2.0 * self.width;
                let y = (1.0 - clip.y / clip.w) / 2.0 * self.height;
                x > -margin && x < self.width + margin && y > -margin && y < self.height + margin
            })
        })
    }
}

/// MapLibre's quadtree split: the zoom the tile at `x`, `y` of `z` is drawn from, where each level
/// up is used once its tile lies farther from `center` (in tiles of `z`) than the level below needs.
/// Whether the tiles inside a square `span` tiles across, at `lo`, all take its zoom, being far
/// enough from `center`.
fn lod_stops(lo: DVec2, span: f64, center: DVec2) -> bool {
    let longest = (center.clamp(lo, lo + DVec2::splat(span)) - center)
        .abs()
        .max_element();
    longest > LOD_RADIUS + span - 2.0
}

fn convex_hull(mut points: Vec<DVec2>) -> Vec<DVec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let cross = |o: DVec2, a: DVec2, b: DVec2| (a - o).perp_dot(b - o);
    let mut lower: Vec<DVec2> = Vec::new();
    for &p in &points {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<DVec2> = Vec::new();
    for &p in points.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// A convex polygon, with its extent along each axis that could separate a square from it.
struct ConvexPolygon {
    points: Vec<DVec2>,
    axes: Vec<(DVec2, f64, f64)>,
}

impl ConvexPolygon {
    fn new(points: Vec<DVec2>) -> Self {
        let mut axes = vec![DVec2::X, DVec2::Y];
        if points.len() >= 3 {
            for i in 0..points.len() {
                axes.push((points[(i + 1) % points.len()] - points[i]).perp());
            }
        }
        let axes = axes
            .into_iter()
            .map(|axis| {
                let (lo, hi) = points.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
                    let d = p.dot(axis);
                    (lo.min(d), hi.max(d))
                });
                (axis, lo, hi)
            })
            .collect();
        ConvexPolygon { points, axes }
    }

    /// Whether an axis-aligned square meets the polygon, by separating axes.
    fn meets_square(&self, lo: DVec2, size: f64) -> bool {
        if self.points.len() < 3 {
            return true;
        }
        self.axes.iter().all(|&(axis, b0, b1)| {
            let d = lo.dot(axis);
            let (dx, dy) = (axis.x * size, axis.y * size);
            let a0 = d + dx.min(0.0) + dy.min(0.0);
            let a1 = d + dx.max(0.0) + dy.max(0.0);
            a1 >= b0 && b1 >= a0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(zoom: f64, bearing: f32, pitch: f32) -> MapCamera {
        MapCamera {
            center: LatLng::new(35.68, 139.76),
            zoom,
            bearing,
            pitch,
        }
    }

    #[test]
    fn center_projects_to_screen_center() {
        for (bearing, pitch) in [(0.0, 0.0), (30.0, 0.0), (45.0, 60.0)] {
            let view = View::new(camera(12.0, bearing, pitch), 800.0, 600.0);
            let point = view.project(view.camera.center).unwrap();
            assert!((point.x - 400.0).abs() < 1e-6, "{point:?}");
            assert!((point.y - 300.0).abs() < 1e-6, "{point:?}");
        }
    }

    #[test]
    fn unproject_inverts_project() {
        let view = View::new(camera(14.0, 20.0, 50.0), 800.0, 600.0);
        let place = view.unproject(DVec2::new(100.0, 500.0)).unwrap();
        let back = view.project(place).unwrap();
        assert!((back - DVec2::new(100.0, 500.0)).length() < 1e-6);
    }

    #[test]
    fn one_zoom_level_doubles_distances() {
        let a = View::new(camera(10.0, 0.0, 0.0), 800.0, 600.0);
        let b = View::new(camera(11.0, 0.0, 0.0), 800.0, 600.0);
        let east = LatLng::new(35.68, 139.8);
        let da = a.project(east).unwrap().x - 400.0;
        let db = b.project(east).unwrap().x - 400.0;
        assert!((db / da - 2.0).abs() < 1e-9);
    }

    #[test]
    fn north_up_has_north_at_top() {
        let view = View::new(camera(10.0, 0.0, 0.0), 800.0, 600.0);
        let north = view.project(LatLng::new(35.8, 139.76)).unwrap();
        assert!(north.y < 300.0);
        let turned = View::new(camera(10.0, 90.0, 0.0), 800.0, 600.0);
        let north = turned.project(LatLng::new(35.8, 139.76)).unwrap();
        assert!(
            north.x < 400.0,
            "bearing 90 looks east, so north is left: {north:?}"
        );
    }

    fn globe(zoom: f64) -> View {
        View::projected(camera(zoom, 0.0, 0.0), 800.0, 600.0, MapProjection::Globe)
    }

    #[test]
    fn globe_center_and_nearby_places_match_mercator() {
        let flat = View::new(camera(11.0, 0.0, 0.0), 800.0, 600.0);
        let round = globe(11.0);
        assert_eq!(round.globe, 1.0);
        let center = round.project(round.camera.center).unwrap();
        assert!(
            (center - DVec2::new(400.0, 300.0)).length() < 1e-6,
            "{center:?}"
        );
        for place in [LatLng::new(35.68, 139.77), LatLng::new(35.69, 139.76)] {
            let a = flat.project(place).unwrap();
            let b = round.project(place).unwrap();
            assert!((a - b).length() < 0.5, "{a:?} {b:?}");
        }
        assert_eq!(globe(12.0).globe, 0.0);
        assert_eq!(globe(11.5).globe, 0.5);
    }

    #[test]
    fn globe_unproject_inverts_project_and_hides_the_far_side() {
        let view = globe(2.0);
        let place = view.unproject(DVec2::new(250.0, 380.0)).unwrap();
        let back = view.project(place).unwrap();
        assert!(
            (back - DVec2::new(250.0, 380.0)).length() < 1e-6,
            "{back:?}"
        );
        assert!(view.project(LatLng::new(-35.68, -40.24)).is_none());
        assert!(view.unproject(DVec2::new(0.0, 0.0)).is_none());
    }

    #[test]
    fn globe_covers_the_visible_side_once() {
        let view = globe(1.5);
        let tiles = view.covering_tiles_globe(1, 64);
        assert_eq!(tiles.len(), 4, "{tiles:?}");
        let tiles = globe(4.0).covering_tiles_globe(4, 200);
        let ids: std::collections::HashSet<_> = tiles.iter().map(|t| t.id).collect();
        assert_eq!(ids.len(), tiles.len());
        assert!(
            tiles.iter().any(|t| t.wrap == 1),
            "tiles past 180° sit east of the center"
        );
        assert!(
            tiles.contains(&PlacedTile {
                id: TileId::new(4, 14, 6),
                wrap: 0
            }),
            "{tiles:?}"
        );
    }

    /// The zoom a tile at `z` takes from `lod_stops`, from the top down.
    fn lod_zoom(x: i64, y: i64, z: u8, min_z: u8, center: DVec2) -> u8 {
        (min_z..z)
            .find(|&level| {
                let span = 1i64 << (z - level);
                let lo =
                    DVec2::new(x.div_euclid(span) as f64, y.div_euclid(span) as f64) * span as f64;
                lod_stops(lo, span as f64, center)
            })
            .unwrap_or(z)
    }

    #[test]
    fn tilted_past_60_degrees_lower_zooms_start_three_tiles_from_the_center() {
        let center = DVec2::new(100.5, 100.5);
        assert_eq!(lod_zoom(100, 100, 14, 0, center), 14);
        assert_eq!(lod_zoom(103, 100, 14, 0, center), 14);
        assert_eq!(lod_zoom(105, 100, 14, 0, center), 13);
        assert_eq!(lod_zoom(120, 100, 14, 0, center), 11);
        assert_eq!(lod_zoom(120, 100, 14, 13, center), 13);
        let level = View::new(camera(16.0, 0.0, 60.0), 800.0, 600.0);
        assert!(
            level
                .covering_tiles(16, 0, 400)
                .iter()
                .all(|t| t.id.z == 16)
        );
    }

    #[test]
    fn the_far_plane_stops_short_of_the_horizon() {
        let view = View::new(camera(16.8, 0.0, 85.0), 1024.0, 722.0);
        let farthest = view
            .ground_outline()
            .iter()
            .map(|p| view.center.y - p.y)
            .fold(0.0, f64::max);
        let pitch = 85f64.to_radians();
        let camera_to_center = 0.5 / (FOV_Y / 2.0).tan() * view.height;
        let horizon = (std::f64::consts::FRAC_PI_2 - pitch).tan() * camera_to_center * 0.85;
        let to_horizon =
            ((horizon / camera_to_center).atan() + pitch).tan() * camera_to_center * pitch.cos()
                - camera_to_center * pitch.sin();
        assert!(farthest < to_horizon * 1.02, "{farthest} vs {to_horizon}");
    }

    #[test]
    fn covers_the_screen() {
        let view = View::new(camera(2.0, 0.0, 0.0), 1024.0, 1024.0);
        let tiles = view.covering_tiles(2, 0, 64);
        assert!(tiles.len() >= 4 && tiles.len() <= 16, "{tiles:?}");
        let pitched = View::new(camera(14.0, 0.0, 70.0), 800.0, 600.0);
        let tiles = pitched.covering_tiles(14, 0, 200);
        assert!(tiles.iter().any(|t| t.id.z < 14));
        assert!(tiles.iter().any(|t| t.id.z == 14));
    }

    /// Where `local`, in the layer space around `anchor`, lands on screen.
    fn layer_point(view: &View, anchor: LatLng, local: DVec3) -> DVec2 {
        let clip = view.perspective * view.layer_view(anchor, 0.0).unwrap() * local.extend(1.0);
        let ndc = clip.truncate() / clip.w;
        DVec2::new(
            (ndc.x + 1.0) / 2.0 * view.width,
            (1.0 - ndc.y) / 2.0 * view.height,
        )
    }

    /// `place` moved `east` and `north` meters, on a sphere.
    fn offset(place: LatLng, east: f64, north: f64) -> LatLng {
        let degrees = 360.0 / EARTH_CIRCUMFERENCE;
        LatLng::new(
            place.lat + north * degrees,
            place.lng + east * degrees / place.lat.to_radians().cos(),
        )
    }

    #[test]
    fn layer_space_is_meters_east_up_and_south_of_the_anchor() {
        let view = View::new(camera(16.0, 30.0, 50.0), 800.0, 600.0);
        let anchor = offset(view.camera.center, 120.0, -80.0);
        for (local, east, north) in [
            (DVec3::ZERO, 0.0, 0.0),
            (DVec3::new(100.0, 0.0, 0.0), 100.0, 0.0),
            (DVec3::new(0.0, 0.0, -100.0), 0.0, 100.0),
            (DVec3::new(-60.0, 0.0, 40.0), -60.0, -40.0),
        ] {
            let drawn = layer_point(&view, anchor, local);
            let expected = view.project(offset(anchor, east, north)).unwrap();
            assert!(
                drawn.distance(expected) < 0.05,
                "{local}: {drawn} vs {expected}"
            );
        }
    }

    #[test]
    fn layer_space_winds_like_a_scene_and_scales_evenly() {
        let view = View::new(camera(17.0, -40.0, 60.0), 800.0, 600.0);
        let local = view.layer_view(view.camera.center, 0.0).unwrap();
        assert!(local.determinant() > 0.0);
        let lengths =
            [local.x_axis, local.y_axis, local.z_axis].map(|axis| axis.truncate().length());
        assert!(
            (lengths[0] - lengths[1]).abs() < lengths[0] * 1e-9,
            "{lengths:?}"
        );
        assert!(
            (lengths[0] - lengths[2]).abs() < lengths[0] * 1e-9,
            "{lengths:?}"
        );
    }

    #[test]
    fn on_the_globe_layer_space_sits_on_the_tangent_plane_and_hides_past_the_horizon() {
        let view = View::projected(camera(3.0, 20.0, 0.0), 800.0, 600.0, MapProjection::Globe);
        assert_eq!(view.globe, 1.0);
        let anchor = offset(view.camera.center, 300_000.0, 200_000.0);
        for (local, east, north) in [
            (DVec3::ZERO, 0.0, 0.0),
            (DVec3::new(2_000.0, 0.0, 0.0), 2_000.0, 0.0),
            (DVec3::new(0.0, 0.0, -2_000.0), 0.0, 2_000.0),
        ] {
            let drawn = layer_point(&view, anchor, local);
            let expected = view.project(offset(anchor, east, north)).unwrap();
            assert!(
                drawn.distance(expected) < 0.01,
                "{local}: {drawn} vs {expected}"
            );
        }
        let far_side = LatLng::new(-view.camera.center.lat, view.camera.center.lng - 180.0);
        assert!(view.layer_view(far_side, 0.0).is_none());
    }
}
