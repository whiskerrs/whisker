//! The state one map shares between its component, gestures, and renderer.

use glam::DVec2;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use whisker::RwSignal;
use whisker_surface::{FrameInfo, SurfaceSize, WeakSurface};
use whisker_wgpu::{LayerHandle, LayerHost, LayerTarget, wgpu};

use crate::animation::{Animation, clamp_center, normalize_bearing};
use crate::camera::{MAX_PITCH, MAX_ZOOM, MIN_ZOOM, MapCamera, View, min_zoom};
use crate::events::{MapEvents, MapSourceData};
use crate::geo::LatLng;
use crate::query::{Keep, MapFeature, MapTap, ScreenArea};
use crate::render::{PlacedLabel, TileSet};
use crate::sprite::SpriteStore;
use crate::style::{GeoJsonOptions, Layer, Light, MapProjection, MapStyle, Sky, SourceKind, Style};
use crate::terrain::Relief;
use crate::text::GlyphStore;
use crate::tiles::pmtiles::Archive;
use crate::tiles::{TileSource, log};

/// A loaded style and the tile sources it reads.
#[derive(Clone)]
pub(crate) struct StyleState {
    pub sources: HashMap<String, Rc<TileSource>>,
    pub layers: Arc<Vec<Arc<Layer>>>,
    pub light: Light,
    pub glyphs: Option<Rc<GlyphStore>>,
    pub sprite: Vec<(String, String)>,
    pub sprites: Rc<SpriteStore>,
    pub projection: MapProjection,
    pub relief: Option<Rc<Relief>>,
    pub sky: Option<Sky>,
    /// Asks the map for another frame once something it waits on has arrived.
    pub on_change: Rc<dyn Fn()>,
}

/// A layer the map draws, where it sits, and the target of the last frame that drew it.
pub(crate) struct LayerSlot {
    pub layer: LayerHandle,
    pub anchor: Cell<LatLng>,
    pub altitude: Cell<f64>,
    pub before: RefCell<Option<String>>,
    pub target: Cell<Option<LayerTarget>>,
}

/// A marker's place and where the last frame put it on screen.
pub(crate) struct MarkerSlot {
    pub position: Cell<LatLng>,
    pub screen: RwSignal<Option<(f32, f32)>>,
}

pub(crate) struct MapInner {
    camera: Cell<MapCamera>,
    camera_signal: Cell<Option<RwSignal<MapCamera>>>,
    size: Cell<SurfaceSize>,
    style: RefCell<Option<Rc<StyleState>>>,
    style_generation: Cell<u64>,
    surface: RefCell<Option<WeakSurface>>,
    animation: RefCell<Option<Animation>>,
    markers: RefCell<Vec<Weak<MarkerSlot>>>,
    layers: RefCell<Vec<Rc<LayerSlot>>>,
    layer_host: RefCell<Option<LayerHost>>,
    /// The loaded style document and the URL it came from, which `add_source` and `add_layer` edit.
    document: RefCell<Option<(serde_json::Value, Option<String>)>>,
    /// Edits the app made before the style document loaded.
    pending_edits: RefCell<Vec<StyleEdit>>,
    /// GeoJSON data the app set before its source existed, by source id.
    pending_geojson: RefCell<HashMap<String, serde_json::Value>>,
    /// The tiles and labels of the last frame drawn.
    drawn: RefCell<(TileSet, Vec<PlacedLabel>)>,
    /// Whether the next frame should be requested even when nothing else asks for one.
    busy: Cell<bool>,
    /// The app's projection, which wins over the style's.
    projection: Cell<Option<MapProjection>>,
    events: RefCell<MapEvents>,
    /// The camera the last frame drew, to tell when a move has ended.
    drawn_camera: Cell<MapCamera>,
    moving: Cell<bool>,
    idle: Cell<bool>,
    touching: Cell<bool>,
    /// Each source's `data_version` as of the last frame.
    seen_data: RefCell<HashMap<String, u64>>,
    terrain_revision: Cell<Option<RwSignal<u64>>>,
    /// The terrain and its source's `data_version` as of the last frame.
    seen_terrain: Cell<(usize, u64)>,
}

impl MapInner {
    pub fn new(camera: MapCamera) -> Rc<MapInner> {
        let camera = clamp_camera(camera, MIN_ZOOM);
        Rc::new(MapInner {
            camera: Cell::new(camera),
            camera_signal: Cell::new(None),
            size: Cell::new(SurfaceSize {
                width: 1,
                height: 1,
                scale: 1.0,
            }),
            style: RefCell::new(None),
            style_generation: Cell::new(0),
            surface: RefCell::new(None),
            animation: RefCell::new(None),
            markers: RefCell::new(Vec::new()),
            layers: RefCell::new(Vec::new()),
            layer_host: RefCell::new(None),
            document: RefCell::new(None),
            pending_edits: RefCell::new(Vec::new()),
            pending_geojson: RefCell::new(HashMap::new()),
            drawn: RefCell::new((HashMap::new(), Vec::new())),
            busy: Cell::new(false),
            projection: Cell::new(None),
            events: RefCell::new(MapEvents::default()),
            drawn_camera: Cell::new(camera),
            moving: Cell::new(false),
            idle: Cell::new(false),
            touching: Cell::new(false),
            seen_data: RefCell::new(HashMap::new()),
            terrain_revision: Cell::new(None),
            seen_terrain: Cell::new((0, 0)),
        })
    }

    pub fn set_events(&self, events: MapEvents) {
        *self.events.borrow_mut() = events;
    }

    /// Records whether a finger or button is down on the map, which holds back `on_move_end`.
    pub fn set_touching(&self, touching: bool) {
        if self.touching.replace(touching) && !touching {
            self.request_frame();
        }
    }

    /// Applies `edit` to the style, now or once the style has loaded.
    pub fn edit_style(self: &Rc<Self>, edit: StyleEdit) {
        let mut document = self.document.borrow_mut();
        let Some((json, base)) = document.as_mut() else {
            self.pending_edits.borrow_mut().push(edit);
            return;
        };
        let painted = match &edit {
            StyleEdit::SetPaint(layer, ..) => Some(layer.clone()),
            _ => None,
        };
        edit.apply(json);
        if let Some(layer) = painted
            && self.replace_layer(json, &layer)
        {
            return;
        }
        let style = Style::from_json(json);
        let base = base.clone();
        drop(document);
        self.install_style(style, base.as_deref());
    }

    /// Swaps in the layer `id` as `document` now defines it, without reloading the rest of the
    /// style; false when it cannot.
    fn replace_layer(&self, document: &serde_json::Value, id: &str) -> bool {
        let Some(state) = self.style() else {
            return false;
        };
        let layers_json = document.get("layers").cloned().unwrap_or_default();
        let Some(layer) = layers_json
            .as_array()
            .and_then(|layers| {
                layers
                    .iter()
                    .find(|l| l.get("id").and_then(serde_json::Value::as_str) == Some(id))
            })
            .and_then(crate::style::parse_layer)
        else {
            return false;
        };
        let mut layers = (*state.layers).clone();
        let Some(slot) = layers.iter_mut().find(|l| l.id == id) else {
            return false;
        };
        *slot = Arc::new(layer);
        let layers = Arc::new(layers);
        crate::work::register_layers(&layers, &layers_json);
        for source in state.sources.values() {
            source.restyle(layers.clone());
        }
        *self.style.borrow_mut() = Some(Rc::new(StyleState {
            layers,
            ..(*state).clone()
        }));
        self.request_frame();
        true
    }

    /// Replaces a GeoJSON source's data; other sources are left alone.
    pub fn set_geojson(&self, source: &str, data: serde_json::Value) {
        let tile_source = self
            .style()
            .and_then(|style| style.sources.get(source).cloned());
        let Some(tile_source) = tile_source else {
            self.pending_geojson
                .borrow_mut()
                .insert(source.to_string(), data);
            return;
        };
        let options = match &tile_source.source.borrow().kind {
            SourceKind::GeoJson { options, .. } => options.clone(),
            _ => return,
        };
        load_geojson(&tile_source, data, options);
    }

    pub fn publish_frame(&self, tiles: TileSet, labels: Vec<PlacedLabel>) {
        *self.drawn.borrow_mut() = (tiles, labels);
    }

    /// What a tap at `point`, in logical pixels, lands on.
    pub fn tap_at(&self, point: DVec2) -> MapTap {
        let view = self.view();
        let features = match self.style() {
            Some(style) => {
                let drawn = self.drawn.borrow();
                crate::query::features_at(&view, &style, &drawn.0, &drawn.1, point, &Keep::all())
            }
            None => Vec::new(),
        };
        MapTap {
            position: view.unproject(point),
            x: point.x,
            y: point.y,
            features,
        }
    }

    /// The features the last frame drew in `area`, or on the whole map when it is `None`.
    pub fn query_rendered(&self, area: Option<ScreenArea>, keep: &Keep) -> Vec<MapFeature> {
        let Some(style) = self.style() else {
            return Vec::new();
        };
        let view = self.view();
        let drawn = self.drawn.borrow();
        let (min, max) = match area {
            Some(ScreenArea::Point(x, y)) => {
                let point = DVec2::new(x, y);
                return crate::query::features_at(&view, &style, &drawn.0, &drawn.1, point, keep);
            }
            Some(ScreenArea::Box(a, b)) => (
                DVec2::new(a[0].min(b[0]), a[1].min(b[1])),
                DVec2::new(a[0].max(b[0]), a[1].max(b[1])),
            ),
            None => (DVec2::ZERO, DVec2::new(view.width, view.height)),
        };
        crate::query::features_in(&view, &style, &drawn.0, &drawn.1, min, max, keep)
    }

    /// The features of `source` in the tiles the last frame drew.
    pub fn query_source(
        &self,
        source: &str,
        source_layer: Option<&str>,
        keep: &Keep,
    ) -> Vec<MapFeature> {
        let zoom = self.view().zoom();
        crate::query::source_features(&self.drawn.borrow().0, source, source_layer, keep, zoom)
    }

    /// The index a GeoJSON source's tiles are cut from, once its data has loaded.
    pub fn geojson(&self, source: &str) -> Option<crate::work::GeoJson> {
        self.style()?.sources.get(source)?.geojson()
    }

    pub fn set_surface(&self, surface: WeakSurface) {
        *self.layer_host.borrow_mut() = Some(LayerHost::new(surface.clone()));
        *self.surface.borrow_mut() = Some(surface);
    }

    pub fn bind_camera(&self, signal: RwSignal<MapCamera>) {
        self.camera_signal.set(Some(signal));
    }

    pub fn request_frame(&self) {
        if let Some(surface) = self
            .surface
            .borrow()
            .as_ref()
            .and_then(WeakSurface::upgrade)
        {
            surface.request_frame();
        }
    }

    pub fn camera(&self) -> MapCamera {
        self.camera.get()
    }

    /// The viewport in logical pixels.
    pub fn logical_size(&self) -> (f64, f64) {
        let size = self.size.get();
        let scale = f64::from(size.scale.max(0.01));
        (
            f64::from(size.width) / scale,
            f64::from(size.height) / scale,
        )
    }

    /// Physical pixels per logical pixel.
    pub fn logical_scale(&self) -> f32 {
        self.size.get().scale
    }

    pub fn view(&self) -> View {
        let (width, height) = self.logical_size();
        View::projected(self.camera.get(), width, height, self.projection()).grounded(self.relief())
    }

    pub fn relief(&self) -> Option<Rc<Relief>> {
        self.style()?.relief.clone()
    }

    pub fn bind_terrain_revision(&self, signal: RwSignal<u64>) {
        self.terrain_revision.set(Some(signal));
    }

    /// Bumps the terrain revision when the terrain or its loaded heights changed.
    fn report_terrain(&self) {
        let relief = self.relief();
        let seen = relief.as_ref().map_or((0, 0), |relief| {
            (
                Rc::as_ptr(relief) as usize,
                relief.source.data_version.get(),
            )
        });
        if self.seen_terrain.replace(seen) != seen
            && let Some(signal) = self.terrain_revision.get()
        {
            whisker::task::spawn_local(async move {
                signal.set(signal.get_untracked().wrapping_add(1));
            });
        }
    }

    pub fn projection(&self) -> MapProjection {
        self.projection.get().unwrap_or_else(|| {
            self.style()
                .map_or(MapProjection::Mercator, |style| style.projection)
        })
    }

    pub fn set_projection(&self, projection: MapProjection) {
        self.projection.set(Some(projection));
        self.move_camera(self.camera.get());
        self.request_frame();
    }

    /// Takes a camera the app wrote, stopping any motion the map was playing.
    pub fn camera_from_app(&self, camera: MapCamera) {
        let camera = clamp_camera(camera, min_zoom(self.projection()));
        if camera == self.camera.get() {
            return;
        }
        self.animation.borrow_mut().take();
        self.camera.set(camera);
        self.request_frame();
    }

    /// Moves the camera for a gesture or motion and tells the app.
    pub fn move_camera(&self, camera: MapCamera) {
        let camera = clamp_camera(camera, min_zoom(self.projection()));
        if camera == self.camera.get() {
            return;
        }
        self.camera.set(camera);
        if let Some(signal) = self.camera_signal.get()
            && signal.get_untracked() != camera
        {
            signal.set(camera);
        }
        self.request_frame();
    }

    pub fn animate(&self, animation: Animation) {
        *self.animation.borrow_mut() = Some(animation);
        self.request_frame();
    }

    pub fn stop_animation(&self) {
        self.animation.borrow_mut().take();
    }

    #[cfg(test)]
    pub fn is_animating(&self) -> bool {
        self.animation.borrow().is_some()
    }

    pub fn set_size(&self, size: SurfaceSize) {
        self.size.set(size);
    }

    pub fn style(&self) -> Option<Rc<StyleState>> {
        self.style.borrow().clone()
    }

    pub fn clear_color(&self) -> wgpu::Color {
        wgpu::Color::TRANSPARENT
    }

    pub fn add_marker(&self, slot: &Rc<MarkerSlot>) {
        let mut markers = self.markers.borrow_mut();
        markers.retain(|m| m.strong_count() > 0);
        markers.push(Rc::downgrade(slot));
        drop(markers);
        self.request_frame();
    }

    /// Draws `slot` above the layers added before it, until [`MapInner::remove_layer`].
    pub fn add_layer(&self, slot: Rc<LayerSlot>) {
        let host = self.layer_host.borrow().as_ref().map(LayerHost::separate);
        self.layers.borrow_mut().push(slot.clone());
        if let Some(host) = host {
            slot.layer.borrow_mut().attach(host);
        }
        self.request_frame();
    }

    pub fn remove_layer(&self, slot: &Rc<LayerSlot>) {
        self.layers
            .borrow_mut()
            .retain(|kept| !Rc::ptr_eq(kept, slot));
        slot.layer.borrow_mut().detach();
        self.request_frame();
    }

    /// The layers in drawing order.
    pub fn layers(&self) -> Vec<Rc<LayerSlot>> {
        self.layers.borrow().clone()
    }

    /// Offers a tap to the layers from the top down; returns whether one took it.
    pub fn tap_layers(&self, point: DVec2) -> bool {
        let to_ground = self.view().perspective_to_ground(point);
        self.layers().iter().rev().any(|slot| {
            slot.target.get().is_some_and(|mut target| {
                if let Some(perspective) = to_ground {
                    target.projection = crate::render::mat(perspective);
                }
                slot.layer
                    .borrow_mut()
                    .tap([point.x as f32, point.y as f32], &target)
            })
        })
    }

    /// Advances any motion and resolves the camera for the frame about to draw.
    pub fn begin_frame(&self, frame: &FrameInfo, size: SurfaceSize) -> View {
        self.size.set(size);
        if let Some(relief) = self.relief() {
            relief.begin_frame();
        }
        let sampled = {
            let view = self.view();
            self.animation
                .borrow_mut()
                .as_mut()
                .map(|animation| animation.sample(frame.timestamp, &view))
        };
        if let Some((camera, done)) = sampled {
            if done {
                self.animation.borrow_mut().take();
            }
            self.move_camera(camera);
        }
        self.busy.set(false);
        self.view()
    }

    /// Asks for another frame while work remains, and moves markers to where this frame drew.
    pub fn end_frame(&self, view: &View) {
        let markers: Vec<Rc<MarkerSlot>> = self
            .markers
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        // Markers more than half the map past an edge are hidden and stop following the camera.
        let (margin_x, margin_y) = (view.width / 2.0, view.height / 2.0);
        for marker in markers {
            let screen = view
                .project(marker.position.get())
                .filter(|p| {
                    (-margin_x..=view.width + margin_x).contains(&p.x)
                        && (-margin_y..=view.height + margin_y).contains(&p.y)
                })
                .map(|p| (p.x as f32, p.y as f32));
            let changed = match (marker.screen.get_untracked(), screen) {
                (Some(a), Some(b)) => (a.0 - b.0).abs() > 0.01 || (a.1 - b.1).abs() > 0.01,
                (a, b) => a.is_some() != b.is_some(),
            };
            if changed {
                marker.screen.set(screen);
            }
        }
        let animating = self.animation.borrow().is_some();
        let moved = self.drawn_camera.replace(self.camera.get()) != self.camera.get();
        self.report(moved, animating);
        self.report_terrain();
        if animating || moved || self.busy.get() {
            self.request_frame();
        }
    }

    /// Calls the app's event callbacks for what this frame changed, once the frame is done.
    fn report(&self, moved: bool, animating: bool) {
        let events = self.events.borrow().clone();
        let mut calls: Vec<Box<dyn FnOnce()>> = Vec::new();
        if moved {
            self.moving.set(true);
        } else if self.moving.get() && !animating && !self.touching.get() {
            self.moving.set(false);
            if let Some(callback) = events.move_end.clone() {
                calls.push(Box::new(move || (callback.0)()));
            }
        }
        let mut loaded = true;
        if let Some(style) = self.style() {
            let mut seen = self.seen_data.borrow_mut();
            seen.retain(|id, _| style.sources.contains_key(id));
            for (id, source) in &style.sources {
                let source_loaded = source.is_loaded();
                if !source.layer_indices.borrow().is_empty() {
                    loaded &= source_loaded;
                }
                let version = source.data_version.get();
                match seen.get_mut(id) {
                    Some(seen) if *seen == version => continue,
                    Some(seen) => *seen = version,
                    None => {
                        seen.insert(id.clone(), version);
                    }
                }
                if let Some(callback) = events.source_data.clone() {
                    let data = MapSourceData {
                        source: id.clone(),
                        loaded: source_loaded,
                    };
                    calls.push(Box::new(move || (callback.0)(data)));
                }
            }
            loaded &= !style.sprites.is_loading()
                && style
                    .glyphs
                    .as_ref()
                    .is_none_or(|glyphs| !glyphs.is_loading());
        } else {
            loaded = false;
        }
        let quiet = loaded && !self.moving.get() && !animating && !self.busy.get();
        if quiet
            && !self.idle.get()
            && let Some(callback) = events.idle.clone()
        {
            calls.push(Box::new(move || (callback.0)()));
        }
        self.idle.set(quiet);
        if !calls.is_empty() {
            whisker::task::spawn_local(async move {
                for call in calls {
                    call();
                }
            });
        }
    }

    /// Asks the frame being drawn to be followed by another.
    pub fn keep_drawing(&self) {
        self.busy.set(true);
    }

    pub fn load_style(self: &Rc<Self>, style: MapStyle) {
        let generation = self.style_generation.get() + 1;
        self.style_generation.set(generation);
        let weak = Rc::downgrade(self);
        whisker::task::spawn_local(async move {
            let (text, base) = match style {
                MapStyle::Json(text) => (text, None),
                MapStyle::Url(url) => match crate::net::fetch(url.clone(), None).await {
                    Ok(Some(bytes)) => (String::from_utf8_lossy(&bytes).into_owned(), Some(url)),
                    Ok(None) => {
                        log(&format!("whisker-map: style {url} not found"));
                        return;
                    }
                    Err(error) => {
                        log(&format!("whisker-map: style {url}: {error}"));
                        return;
                    }
                },
            };
            let mut document: serde_json::Value = match serde_json::from_str(&text) {
                Ok(document) => document,
                Err(error) => {
                    log(&format!("whisker-map: style JSON: {error}"));
                    return;
                }
            };
            let Some(map) = weak.upgrade() else { return };
            if map.style_generation.get() != generation {
                return;
            }
            for edit in map.pending_edits.borrow_mut().drain(..) {
                edit.apply(&mut document);
            }
            map.install_style(Style::from_json(&document), base.as_deref());
            *map.document.borrow_mut() = Some((document, base));
        });
    }

    fn install_style(self: &Rc<Self>, style: Style, base: Option<&str>) {
        let layers = Arc::new(style.layers);
        crate::work::register_layers(&layers, &style.layers_json);
        let weak = Rc::downgrade(self);
        let on_change: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(map) = weak.upgrade() {
                map.request_frame();
            }
        });
        let previous = self.style();
        let mut sources = HashMap::new();
        for (id, mut source) in style.sources {
            if let Some(url) = &source.url {
                source.url = Some(match url.strip_prefix(PMTILES) {
                    Some(archive) => format!("{PMTILES}{}", resolve_url(base, archive)),
                    None => resolve_url(base, url),
                });
            }
            source.tiles = source.tiles.iter().map(|t| resolve_url(base, t)).collect();
            if let Some(kept) = previous
                .as_ref()
                .and_then(|p| p.sources.get(&id))
                .filter(|kept| kept.definition == source)
            {
                kept.restyle(layers.clone());
                sources.insert(id, kept.clone());
                continue;
            }
            let archive = source
                .url
                .as_deref()
                .and_then(|url| url.strip_prefix(PMTILES))
                .map(str::to_string);
            let needs_tilejson =
                source.tiles.is_empty() && source.url.is_some() && archive.is_none();
            let geojson = match &source.kind {
                SourceKind::GeoJson { data, options } => Some((data.clone(), options.clone())),
                _ => None,
            };
            let tile_source =
                TileSource::new(id.clone(), source, layers.clone(), on_change.clone());
            if needs_tilejson {
                fetch_tilejson(&tile_source, on_change.clone());
            }
            if let Some(archive) = archive {
                open_pmtiles(&tile_source, archive);
            }
            if let Some((data, options)) = geojson {
                let data = self
                    .pending_geojson
                    .borrow_mut()
                    .remove(&id)
                    .unwrap_or(data);
                let data = match data.as_str() {
                    Some(url) => serde_json::Value::String(resolve_url(base, url)),
                    None => data,
                };
                load_geojson(&tile_source, data, options);
            }
            sources.insert(id, tile_source);
        }
        let sprite: Vec<(String, String)> = style
            .sprite
            .into_iter()
            .map(|(id, url)| (id, resolve_url(base, &url)))
            .collect();
        let relief = style.terrain.as_ref().and_then(|terrain| {
            let source = sources.get(&terrain.source)?;
            if !matches!(source.source.borrow().kind, SourceKind::RasterDem { .. }) {
                return None;
            }
            previous
                .as_ref()
                .and_then(|p| p.relief.clone())
                .filter(|kept| {
                    Rc::ptr_eq(&kept.source, source) && kept.exaggeration == terrain.exaggeration
                })
                .or_else(|| Some(Relief::new(source.clone(), terrain.exaggeration)))
        });
        let state = StyleState {
            relief,
            sky: style.sky,
            sources,
            layers,
            light: style.light,
            glyphs: style.glyphs.map(|g| {
                let url = resolve_url(base, &g);
                previous
                    .as_ref()
                    .and_then(|p| p.glyphs.clone())
                    .filter(|kept| kept.url() == url)
                    .unwrap_or_else(|| GlyphStore::new(url, on_change.clone()))
            }),
            sprites: previous
                .as_ref()
                .filter(|p| p.sprite == sprite)
                .map_or_else(|| Rc::new(SpriteStore::default()), |p| p.sprites.clone()),
            sprite,
            projection: style.projection,
            on_change,
        };
        *self.style.borrow_mut() = Some(Rc::new(state));
        self.request_frame();
    }
}

/// A change the app makes to the loaded style document.
pub(crate) enum StyleEdit {
    AddSource(String, serde_json::Value),
    AddLayer(serde_json::Value, Option<String>),
    SetTerrain(Option<serde_json::Value>),
    /// Sets one paint property of a layer, or removes it for `null`.
    SetPaint(String, String, serde_json::Value),
}

impl StyleEdit {
    fn apply(self, document: &mut serde_json::Value) {
        match self {
            StyleEdit::AddSource(id, source) => {
                if let Some(sources) = document
                    .as_object_mut()
                    .map(|d| d.entry("sources").or_insert_with(|| serde_json::json!({})))
                    .and_then(serde_json::Value::as_object_mut)
                {
                    sources.insert(id, source);
                }
            }
            StyleEdit::AddLayer(layer, before) => {
                let Some(layers) = document
                    .as_object_mut()
                    .map(|d| d.entry("layers").or_insert_with(|| serde_json::json!([])))
                    .and_then(serde_json::Value::as_array_mut)
                else {
                    return;
                };
                let id = layer.get("id").cloned();
                layers.retain(|l| id.is_none() || l.get("id") != id.as_ref());
                let index = before
                    .and_then(|before| {
                        layers.iter().position(|l| {
                            l.get("id").and_then(serde_json::Value::as_str) == Some(before.as_str())
                        })
                    })
                    .unwrap_or(layers.len());
                layers.insert(index, layer);
            }
            StyleEdit::SetPaint(id, name, value) => {
                let Some(layer) = document
                    .get_mut("layers")
                    .and_then(serde_json::Value::as_array_mut)
                    .and_then(|layers| {
                        layers.iter_mut().find(|l| {
                            l.get("id").and_then(serde_json::Value::as_str) == Some(id.as_str())
                        })
                    })
                    .and_then(serde_json::Value::as_object_mut)
                else {
                    return;
                };
                let paint = layer
                    .entry("paint")
                    .or_insert_with(|| serde_json::json!({}));
                if let Some(paint) = paint.as_object_mut() {
                    if value.is_null() {
                        paint.remove(&name);
                    } else {
                        paint.insert(name, value);
                    }
                }
            }
            StyleEdit::SetTerrain(terrain) => {
                let Some(document) = document.as_object_mut() else {
                    return;
                };
                match terrain {
                    Some(terrain) => document.insert("terrain".to_string(), terrain),
                    None => document.remove("terrain"),
                };
            }
        }
    }
}

/// Builds a GeoJSON source's tiles from `data`, a GeoJSON object or the URL of one.
fn load_geojson(source: &Rc<TileSource>, data: serde_json::Value, options: GeoJsonOptions) {
    let weak = Rc::downgrade(source);
    whisker::task::spawn_local(async move {
        let text = match data.as_str() {
            Some(url) => match crate::net::fetch(url.to_string(), None).await {
                Ok(Some(bytes)) => bytes,
                Ok(None) => {
                    log(&format!("whisker-map: GeoJSON {url} not found"));
                    fail(&weak);
                    return;
                }
                Err(error) => {
                    log(&format!("whisker-map: GeoJSON {url}: {error}"));
                    fail(&weak);
                    return;
                }
            },
            None => data.to_string().into_bytes(),
        };
        let Some(index) = crate::work::geojson_index(text, options).await else {
            log("whisker-map: GeoJSON does not parse");
            fail(&weak);
            return;
        };
        if let Some(source) = weak.upgrade() {
            source.set_geojson(index);
        }
    });
}

const PMTILES: &str = "pmtiles://";

fn open_pmtiles(source: &Rc<TileSource>, url: String) {
    let weak = Rc::downgrade(source);
    whisker::task::spawn_local(async move {
        let archive = match Archive::open(url).await {
            Ok(archive) => Rc::new(archive),
            Err(error) => {
                log(&format!("whisker-map: PMTiles {error}"));
                fail(&weak);
                return;
            }
        };
        if let Some(source) = weak.upgrade() {
            source.set_pmtiles(archive);
        }
    });
}

fn fetch_tilejson(source: &Rc<TileSource>, on_change: Rc<dyn Fn()>) {
    let Some(url) = source.source.borrow().url.clone() else {
        return;
    };
    let weak = Rc::downgrade(source);
    whisker::task::spawn_local(async move {
        let json = match crate::net::fetch(url.clone(), None).await {
            Ok(Some(bytes)) => serde_json::from_slice::<serde_json::Value>(&bytes),
            Ok(None) => {
                log(&format!("whisker-map: TileJSON {url} not found"));
                fail(&weak);
                return;
            }
            Err(error) => {
                log(&format!("whisker-map: TileJSON {url}: {error}"));
                fail(&weak);
                return;
            }
        };
        let json = match json {
            Ok(json) => json,
            Err(error) => {
                log(&format!("whisker-map: TileJSON {url}: {error}"));
                fail(&weak);
                return;
            }
        };
        let Some(source) = weak.upgrade() else { return };
        {
            let mut s = source.source.borrow_mut();
            s.apply_tilejson(&json);
            let base = Some(url.as_str());
            s.tiles = s.tiles.iter().map(|t| resolve_url(base, t)).collect();
        }
        if source.source.borrow().tiles.is_empty() {
            source.fail();
        } else {
            source.ready.set(true);
            on_change();
        }
    });
}

fn fail(source: &Weak<TileSource>) {
    if let Some(source) = source.upgrade() {
        source.fail();
    }
}

/// Resolves `url` against the document it was found in.
pub(crate) fn resolve_url(base: Option<&str>, url: &str) -> String {
    if url.contains("://") || url.starts_with("data:") {
        return url.to_string();
    }
    let Some(base) = base else {
        return url.to_string();
    };
    if let Some(rest) = url.strip_prefix("//") {
        let scheme = base.split("://").next().unwrap_or("https");
        return format!("{scheme}://{rest}");
    }
    let Some(scheme_end) = base.find("://") else {
        return url.to_string();
    };
    let after_scheme = scheme_end + 3;
    if url.starts_with('/') {
        let host_end = base[after_scheme..]
            .find('/')
            .map_or(base.len(), |i| after_scheme + i);
        return format!("{}{url}", &base[..host_end]);
    }
    let path = base.split(['?', '#']).next().unwrap_or(base);
    let dir_end = path
        .rfind('/')
        .filter(|&i| i >= after_scheme)
        .map_or(path.len(), |i| i + 1);
    let mut dir = path[..dir_end].to_string();
    if !dir.ends_with('/') {
        dir.push('/');
    }
    format!("{dir}{url}")
}

pub(crate) fn clamp_camera(camera: MapCamera, min_zoom: f64) -> MapCamera {
    MapCamera {
        center: clamp_center(camera.center),
        zoom: camera.zoom.clamp(min_zoom, MAX_ZOOM),
        bearing: normalize_bearing(camera.bearing),
        pitch: camera.pitch.clamp(0.0, MAX_PITCH),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_urls() {
        let base = Some("https://example.com/styles/liberty.json?key=1");
        assert_eq!(
            resolve_url(base, "tiles.json"),
            "https://example.com/styles/tiles.json"
        );
        assert_eq!(resolve_url(base, "/planet"), "https://example.com/planet");
        assert_eq!(
            resolve_url(base, "//cdn.example.com/a"),
            "https://cdn.example.com/a"
        );
        assert_eq!(resolve_url(base, "https://other/x"), "https://other/x");
        assert_eq!(resolve_url(None, "x"), "x");
    }

    #[test]
    fn a_paint_change_swaps_only_the_layer() {
        let document = serde_json::json!({
            "sources": {"v": {"type": "vector", "tiles": ["https://example.com/{z}/{x}/{y}.pbf"]}},
            "layers": [
                {"id": "fill", "type": "fill", "source": "v", "source-layer": "b",
                    "paint": {"fill-color": "red", "fill-opacity": 0.5}},
                {"id": "line", "type": "line", "source": "v", "source-layer": "b"},
            ],
        });
        let map = MapInner::new(MapCamera::default());
        *map.document.borrow_mut() = Some((document.clone(), None));
        map.install_style(Style::from_json(&document), None);
        let before = map.style().unwrap();

        map.edit_style(StyleEdit::SetPaint(
            "fill".into(),
            "fill-color".into(),
            serde_json::json!("blue"),
        ));
        map.edit_style(StyleEdit::SetPaint(
            "fill".into(),
            "fill-opacity".into(),
            serde_json::Value::Null,
        ));

        let after = map.style().unwrap();
        assert!(Rc::ptr_eq(&before.sources["v"], &after.sources["v"]));
        assert!(Arc::ptr_eq(&before.layers[1], &after.layers[1]));
        let paint = map.document.borrow().as_ref().unwrap().0["layers"][0]["paint"].clone();
        assert_eq!(paint, serde_json::json!({"fill-color": "blue"}));
        assert!(after.layers[0].has("fill-color") && !after.layers[0].has("fill-opacity"));
    }

    #[test]
    fn clamps_the_camera() {
        let c = clamp_camera(
            MapCamera {
                center: LatLng::new(89.0, 190.0),
                zoom: 30.0,
                bearing: 270.0,
                pitch: 90.0,
            },
            0.0,
        );
        assert!(c.center.lat < 85.06);
        assert!((c.center.lng + 170.0).abs() < 1e-9);
        assert_eq!(c.zoom, MAX_ZOOM);
        assert_eq!(c.bearing, -90.0);
        assert_eq!(c.pitch, MAX_PITCH);
    }
}
