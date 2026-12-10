use super::*;

fn square() -> mvt::Layer {
    mvt::Layer {
        name: "b".into(),
        extent: 4096,
        features: vec![mvt::Feature {
            id: None,
            kind: mvt::GeometryKind::Polygon,
            properties: HashMap::new(),
            geometry: vec![vec![[0, 0], [100, 0], [100, 100], [0, 100], [0, 0]]],
            progress: Vec::new(),
        }],
    }
}

fn built(z: u8) -> Vec<usize> {
    let layers = crate::style::parse_layers(&serde_json::json!([
        {"id": "fill", "type": "fill", "source": "v", "source-layer": "b", "minzoom": 13.5},
        {"id": "3d", "type": "fill-extrusion", "source": "v", "source-layer": "b", "minzoom": 14},
    ]));
    let id = TileId::new(z, 0, 0);
    match vector_content(id, Arc::new(vec![square()]), &layers, &[0, 1], 14) {
        TileContent::Vector { buckets, .. } => buckets.iter().map(|b| b.layer).collect(),
        _ => unreachable!(),
    }
}

#[test]
fn a_tile_carries_a_layer_from_the_whole_zoom_its_minimum_falls_in() {
    assert_eq!(built(13), vec![0]);
    assert_eq!(built(14), vec![0, 1]);
}

#[test]
fn a_tile_leaves_circles_in_its_buffer_to_the_tile_they_belong_to() {
    let points = mvt::Layer {
        name: "p".into(),
        extent: 4096,
        features: vec![mvt::Feature {
            id: None,
            kind: mvt::GeometryKind::Point,
            properties: HashMap::new(),
            geometry: vec![vec![[-20, 100], [100, 100], [100, 4100]]],
            progress: Vec::new(),
        }],
    };
    let layers = crate::style::parse_layers(&serde_json::json!([
        {"id": "dots", "type": "circle", "source": "v", "source-layer": "p"},
    ]));
    let content = vector_content(
        TileId::new(14, 0, 0),
        Arc::new(vec![points]),
        &layers,
        &[0],
        14,
    );
    let TileContent::Vector { buckets, .. } = content else {
        unreachable!()
    };
    let bucket::Geometry::Circle(mesh) = &buckets[0].geometry else {
        unreachable!()
    };
    assert_eq!(mesh.vertices.len(), 4);
}

#[test]
fn a_dem_sample_past_any_ground_takes_its_neighbor_height() {
    let mut image = image::RgbaImage::from_pixel(2, 2, image::Rgba([128, 100, 0, 255]));
    image.put_pixel(1, 1, image::Rgba([255, 255, 0, 255]));
    let dem = decode_dem(&image, true);
    assert!(dem.heights.iter().all(|&h| h == 100.0));
}

fn style_layers(json: serde_json::Value) -> Arc<Vec<Arc<Layer>>> {
    Arc::new(crate::style::parse_layers(&json))
}

fn vector_source(layers: &Arc<Vec<Arc<Layer>>>) -> Rc<TileSource> {
    let style = crate::style::Style::from_json(&serde_json::json!({"sources": {"v": {
        "type": "vector",
        "tiles": ["https://example.com/{z}/{x}/{y}.pbf"],
    }}}));
    let source = style.sources["v"].clone();
    TileSource::new("v".into(), source, layers.clone(), Rc::new(|| {}))
}

fn with_loaded_tile(source: &TileSource) -> TileId {
    let id = TileId::new(0, 0, 0);
    let image = Image {
        width: 1,
        height: 1,
        pixels: vec![0; 4],
    };
    let layers = source.layers.borrow().clone();
    source.tiles.borrow_mut().insert(
        id,
        Entry {
            state: TileState::Loaded(Rc::new(LoadedTile::new(
                id,
                TileContent::Raster(image),
                layers,
            ))),
            used: 0,
            generation: 0,
            reloading: false,
            previous: None,
        },
    );
    id
}

fn fill(color: &str, filter: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "id": "fill", "type": "fill", "source": "v", "source-layer": "b",
        "filter": filter, "paint": {"fill-color": color},
    })
}

#[test]
fn a_style_edit_that_leaves_a_sources_tile_inputs_alone_keeps_its_tiles() {
    let source = vector_source(&style_layers(serde_json::json!([fill("red", true.into())])));
    let tile = with_loaded_tile(&source);
    source.restyle(style_layers(serde_json::json!([
        {"id": "route", "type": "line", "source": "g"},
        fill("blue", true.into()),
    ])));
    assert_eq!(source.generation.get(), 0);
    assert!(source.loaded_tile(tile).is_some());
}

#[test]
fn a_filter_change_remakes_the_sources_tiles_and_draws_the_old_ones_meanwhile() {
    let source = vector_source(&style_layers(serde_json::json!([fill("red", true.into())])));
    let tile = with_loaded_tile(&source);
    source.restyle(style_layers(serde_json::json!([fill(
        "red",
        serde_json::json!(["==", "kind", "park"])
    )])));
    assert_eq!(source.generation.get(), 1);
    assert!(source.loaded_tile(tile).is_some());
}

#[test]
fn a_tile_finds_its_layer_after_one_is_inserted_before_it() {
    let before = style_layers(serde_json::json!([fill("red", true.into())]));
    let after = style_layers(serde_json::json!([
        {"id": "route", "type": "line", "source": "g"},
        fill("blue", true.into()),
    ]));
    let image = Image {
        width: 1,
        height: 1,
        pixels: vec![0; 4],
    };
    let tile = LoadedTile::new(TileId::new(0, 0, 0), TileContent::Raster(image), before);
    assert_eq!(tile.built_index(&after, 1), Some(0));
    assert_eq!(tile.built_index(&after, 0), None);
}
