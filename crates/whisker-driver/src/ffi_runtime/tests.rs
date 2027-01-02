use super::*;
use std::cell::{Cell, RefCell};
use whisker_engine::whisker_protocol::{
    BackgroundLayer, FontFeature, FontOpticalSizing, FontTag, FontVariation, FrameHeader,
    GradientStop, PaintCoordinate, PaintPosition, ProtocolVersion, RenderCapability, TextContent,
    TextMeasurePayload, TextMeasureStyle, TextPaint, TextShadow, TextStyleSnapshot,
};

fn encoded(operations: Vec<Operation>) -> Result<Vec<u8>, frame::MobileFrameError> {
    let packet = FramePacket {
        header: FrameHeader {
            version: ProtocolVersion::CURRENT,
            surface: SurfaceId::new(1).unwrap(),
            scene_epoch: 2,
            frame_id: 1,
            base_revision: 0,
            target_revision: 3,
            viewport_epoch: 1,
            mode: FrameMode::Snapshot,
        },
        operations,
    };
    // A frame replaces the one before it.
    let mut bytes = vec![0xff; 4];
    frame_bytes::encode(&packet, &mut bytes)?;
    Ok(bytes)
}

/// Writes out the bytes that a test expects.
#[derive(Default)]
struct Expected(Vec<u8>);

impl Expected {
    fn raw(mut self, bytes: &[u8]) -> Self {
        self.0.extend(bytes);
        self
    }

    fn bool(self, value: bool) -> Self {
        self.raw(&[u8::from(value)])
    }

    fn u32(self, value: u32) -> Self {
        self.raw(&value.to_le_bytes())
    }

    fn u64(self, value: u64) -> Self {
        self.raw(&value.to_le_bytes())
    }

    fn f32s(self, values: &[f32]) -> Self {
        values
            .iter()
            .fold(self, |bytes, value| bytes.raw(&value.to_le_bytes()))
    }

    fn text(self, value: &str) -> Self {
        self.u32(value.len() as u32).raw(value.as_bytes())
    }

    fn named(self, color: &str) -> Self {
        self.bool(false).text(color)
    }

    fn srgba(self, rgb: u32, alpha: f32) -> Self {
        self.bool(true).u32(rgb).f32s(&[alpha])
    }

    /// The start of an operation on node 1.
    fn operation(self, tag: u32) -> Self {
        self.u32(tag).u64(1)
    }

    /// Puts the header of a frame from [`encoded`] before the operations.
    fn frame(self) -> Vec<u8> {
        Self::default()
            .u32(u32::from(FRAME_SNAPSHOT))
            .u32(2)
            .u64(0)
            .u64(3)
            .u32(self.0.len() as u32)
            .raw(&self.0)
            .0
    }
}

fn node() -> NodeId {
    NodeId::new(1).unwrap()
}

#[test]
fn an_empty_frame_is_only_a_header() {
    assert_eq!(encoded(Vec::new()).unwrap(), Expected::default().frame());
}

#[test]
fn mobile_pointer_input_decodes_without_host_specific_types() {
    let event = mobile_pointer_event(42.5, 0, 7, 1, 24.0, 16.0, 1, -1).unwrap();
    assert_eq!(event.kind, InputEventKind::PointerDown);
    assert_eq!(event.target, None);
    let pointer = event.pointer.unwrap();
    assert_eq!(pointer.id.get(), 7);
    assert_eq!(pointer.kind, PointerKind::Touch);
    assert_eq!(pointer.position, InputPoint { x: 24.0, y: 16.0 });
    assert_eq!(pointer.buttons, 1);
    assert_eq!(pointer.changed_button, -1);

    assert!(mobile_pointer_event(0.0, 4, 1, 0, 0.0, 0.0, 0, -1).is_none());
    assert!(mobile_pointer_event(0.0, 0, 0, 0, 0.0, 0.0, 0, -1).is_none());
    assert!(mobile_pointer_event(0.0, 0, 1, 4, 0.0, 0.0, 0, -1).is_none());
    assert!(mobile_pointer_event(f64::NAN, 0, 1, 0, 0.0, 0.0, 0, -1).is_none());
    assert!(mobile_pointer_event(0.0, 0, 1, 0, f32::NAN, 0.0, 0, -1).is_none());
}

fn linear_background(name: &str) -> BackgroundLayer {
    BackgroundLayer {
        image: PaintImage::LinearGradient {
            angle_degrees: 180.0,
            repeating: false,
            stops: [0.0, 1.0]
                .into_iter()
                .map(|fraction| GradientStop {
                    color: PaintColor::Named(name.into()),
                    position: Some(PaintCoordinate {
                        length: 0.0,
                        fraction,
                    }),
                })
                .collect(),
        },
        position: PaintPosition::default(),
        size: BackgroundSize::Auto,
        repeat_x: ImageRepeat::Repeat,
        repeat_y: ImageRepeat::Repeat,
        origin: PaintBox::Padding,
        clip: PaintBox::Border,
        attachment: BackgroundAttachment::Scroll,
        blend_mode: BlendMode::Normal,
    }
}

fn text_with_shadow(shadows: Vec<TextShadow>) -> TextContent {
    TextContent {
        paragraph: None,
        runs: Vec::new(),
        payload: TextMeasurePayload {
            runs: Vec::new(),
            attachments: Vec::new(),
            text: "shadow".into(),
            style: TextMeasureStyle::default(),
            locale: None,
            direction: whisker_engine::whisker_protocol::MeasureTextDirection::Auto,
            alignment: Default::default(),
            indent: Default::default(),
            wrap: MeasureTextWrap::Wrap,
            word_break: Default::default(),
            max_lines: None,
            overflow: MeasureTextOverflow::Clip,
        },
        paint: TextPaint {
            foreground: PaintColor::Named("black".into()),
            shadows,
            ..TextPaint::default()
        },
        prepared_content: None,
    }
}

#[test]
fn viewport_rejects_invalid_host_metrics() {
    assert!(Viewport::new(320.0, 640.0, 2.0).is_some());
    assert!(Viewport::new(-1.0, 640.0, 2.0).is_none());
    assert!(Viewport::new(320.0, 640.0, 0.0).is_none());
}

#[test]
fn mobile_host_profile_negotiates_protocol_and_support_masks() {
    let raw = MobileHostCapabilities {
        abi_major: MOBILE_ABI_MAJOR,
        abi_minor: MOBILE_ABI_MINOR,
        protocol_major: 1,
        protocol_minor: 3,
        native: CAPABILITY_VISUAL_EFFECTS,
        emulated: CAPABILITY_BACKDROP_BLUR,
    };

    let profile = decode_host_capabilities(&raw).unwrap();

    assert_eq!(profile.protocol(), ProtocolVersion { major: 1, minor: 3 });
    assert_eq!(
        profile.support(RenderCapability::VisualEffects),
        whisker_engine::whisker_protocol::CapabilitySupport::Native
    );
    assert_eq!(
        profile.support(RenderCapability::BackdropBlur),
        whisker_engine::whisker_protocol::CapabilitySupport::Emulated
    );
}

#[test]
fn mobile_capability_constants_match_the_semantic_protocol() {
    assert_eq!(FRAME_PROTOCOL_MAJOR, ProtocolVersion::CURRENT.major);
    assert_eq!(FRAME_PROTOCOL_MINOR, ProtocolVersion::CURRENT.minor);
    let expected = [
        (
            RenderCapability::EllipticalBorderRadius,
            CAPABILITY_ELLIPTICAL_BORDER_RADIUS,
        ),
        (
            RenderCapability::BackgroundLayers,
            CAPABILITY_BACKGROUND_LAYERS,
        ),
        (RenderCapability::VisualEffects, CAPABILITY_VISUAL_EFFECTS),
        (RenderCapability::TextEffects, CAPABILITY_TEXT_EFFECTS),
        (RenderCapability::TextTypography, CAPABILITY_TEXT_TYPOGRAPHY),
        (RenderCapability::RichText, CAPABILITY_RICH_TEXT),
        (RenderCapability::Cursor, CAPABILITY_CURSOR),
        (
            RenderCapability::ResourceLifecycle,
            CAPABILITY_RESOURCE_LIFECYCLE,
        ),
        (
            RenderCapability::LinearGradients,
            CAPABILITY_LINEAR_GRADIENTS,
        ),
        (
            RenderCapability::RadialGradients,
            CAPABILITY_RADIAL_GRADIENTS,
        ),
        (RenderCapability::ConicGradients, CAPABILITY_CONIC_GRADIENTS),
        (
            RenderCapability::BackgroundGeometry,
            CAPABILITY_BACKGROUND_GEOMETRY,
        ),
        (
            RenderCapability::BackgroundLayerStacking,
            CAPABILITY_BACKGROUND_LAYER_STACKING,
        ),
        (
            RenderCapability::BackgroundImageResources,
            CAPABILITY_BACKGROUND_IMAGE_RESOURCES,
        ),
        (RenderCapability::BackdropBlur, CAPABILITY_BACKDROP_BLUR),
    ];

    assert_eq!(expected.len(), RenderCapability::ALL.len());
    for (capability, wire) in expected {
        assert_eq!(capability.mask(), wire, "{}", capability.as_str());
    }
}

extern "C" fn count_present_calls(data: *mut c_void, _: *const u8, _: usize) {
    let calls = unsafe { &*data.cast::<Cell<usize>>() };
    calls.set(calls.get() + 1);
}

#[test]
fn unsupported_mobile_capability_is_rejected_before_crossing_the_host_seam() {
    let calls = Cell::new(0_usize);
    let capabilities = RenderCapabilities::new(
        ProtocolVersion::CURRENT,
        [whisker_engine::whisker_protocol::CapabilityEntry {
            capability: RenderCapability::VisualEffects,
            support: whisker_engine::whisker_protocol::CapabilitySupport::Native,
        }],
    )
    .unwrap();
    let mut sink = MobileFrameSink {
        present: count_present_calls,
        data: (&calls as *const Cell<usize>).cast_mut().cast(),
        capabilities,
        host: HostConnection::new(),
        bytes: Vec::new(),
    };
    let effects = VisualEffects {
        backdrop_blur: Some(12.0),
        ..VisualEffects::default()
    };
    let packet = FramePacket {
        header: FrameHeader {
            version: ProtocolVersion::CURRENT,
            surface: SurfaceId::new(1).unwrap(),
            scene_epoch: 1,
            frame_id: 7,
            base_revision: 0,
            target_revision: 1,
            viewport_epoch: 1,
            mode: FrameMode::Snapshot,
        },
        operations: vec![Operation::SetVisualEffects {
            node: NodeId::new(1).unwrap(),
            effects,
        }],
    };

    let error = sink.present(&packet).unwrap_err();

    assert_eq!(calls.get(), 0);
    assert_eq!(
        error.to_string(),
        "mobile Host does not advertise capability backdrop-blur required by frame 7"
    );
}
#[test]
fn hsla_is_lowered_without_host_string_parsing() {
    assert_eq!(hsl_to_rgb(0.0, 1.0, 0.5), (255, 0, 0));
    assert_eq!(hsl_to_rgb(120.0, 1.0, 0.5), (0, 255, 0));
}

#[derive(Debug, PartialEq, Eq)]
struct CapturedResourceCommand {
    command: u32,
    kind: u32,
    source: u32,
    resource: u64,
    generation: u64,
    identifier: Vec<u8>,
    data: Vec<u8>,
}

extern "C" fn capture_resource_command(
    data: *mut c_void,
    command: *const MobileResourceCommand,
) -> bool {
    let commands = unsafe { &*(data.cast::<RefCell<Vec<CapturedResourceCommand>>>()) };
    let command = unsafe { &*command };
    let identifier = if command.identifier.len == 0 {
        Vec::new()
    } else {
        unsafe {
            std::slice::from_raw_parts(command.identifier.ptr.cast::<u8>(), command.identifier.len)
                .to_vec()
        }
    };
    let bytes = if command.data.len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(command.data.ptr, command.data.len).to_vec() }
    };
    commands.borrow_mut().push(CapturedResourceCommand {
        command: command.command,
        kind: command.kind,
        source: command.source,
        resource: command.resource,
        generation: command.generation,
        identifier,
        data: bytes,
    });
    true
}

#[test]
fn mobile_resource_commands_are_typed_and_borrowed_only_for_the_callback() {
    let captured = RefCell::new(Vec::new());
    let host = MobileResourceHost {
        callback: capture_resource_command,
        data: (&captured as *const RefCell<Vec<CapturedResourceCommand>>)
            .cast_mut()
            .cast(),
    };
    let resource = ResourceId::new(42).unwrap();
    host.send(&ResourceCommand::Load(
        whisker_engine::whisker_protocol::ResourceRequest {
            resource,
            generation: 3,
            kind: ResourceKind::RasterImage,
            source: ResourceSource::Bytes {
                media_type: "image/png".into(),
                data: vec![1, 2, 3],
            },
        },
    ));
    host.send(&ResourceCommand::Release {
        resource,
        generation: 3,
    });

    assert_eq!(
        captured.into_inner(),
        vec![
            CapturedResourceCommand {
                command: RESOURCE_COMMAND_LOAD,
                kind: RESOURCE_RASTER_IMAGE,
                source: RESOURCE_SOURCE_BYTES,
                resource: 42,
                generation: 3,
                identifier: b"image/png".to_vec(),
                data: vec![1, 2, 3],
            },
            CapturedResourceCommand {
                command: RESOURCE_COMMAND_RELEASE,
                kind: 0,
                source: RESOURCE_SOURCE_NONE,
                resource: 42,
                generation: 3,
                identifier: Vec::new(),
                data: Vec::new(),
            },
        ]
    );
}

#[test]
fn mobile_resource_events_decode_without_json() {
    let diagnostic = b"offline";
    let failed = MobileResourceEvent {
        status: RESOURCE_EVENT_FAILED,
        failure_code: RESOURCE_FAILURE_NETWORK,
        resource: 9,
        generation: 2,
        width: 0.0,
        height: 0.0,
        scale: 0.0,
        dimensions_mask: 0,
        diagnostic: WhiskerStringRef {
            ptr: diagnostic.as_ptr().cast(),
            len: diagnostic.len(),
        },
    };
    assert_eq!(
        decode_resource_event(&failed),
        Some(ResourceEvent::Failed {
            resource: ResourceId::new(9).unwrap(),
            generation: 2,
            code: ResourceFailureCode::Network,
            diagnostic: Some("offline".into()),
        })
    );

    let ready = MobileResourceEvent {
        status: RESOURCE_EVENT_READY,
        failure_code: RESOURCE_FAILURE_NONE,
        resource: 9,
        generation: 2,
        width: 20.0,
        height: 10.0,
        scale: 2.0,
        dimensions_mask: RESOURCE_DIMENSIONS_PRESENT,
        diagnostic: WhiskerStringRef {
            ptr: std::ptr::null(),
            len: 0,
        },
    };
    assert_eq!(
        decode_resource_event(&ready),
        Some(ResourceEvent::Ready {
            resource: ResourceId::new(9).unwrap(),
            generation: 2,
            dimensions: Some(ResourceDimensions {
                width: 20.0,
                height: 10.0,
                scale: 2.0,
            }),
        })
    );
}

#[test]
fn a_frame_has_the_horizontal_radii_before_the_vertical_ones() {
    let mut paint = whisker_engine::whisker_protocol::BoxPaint::default();
    let length = |length| PaintLengthPercentage {
        length,
        fraction: 0.0,
    };
    paint.border_radii.top_left = whisker_engine::whisker_protocol::PaintCornerRadius {
        horizontal: length(40.0),
        vertical: length(10.0),
    };
    let bytes = encoded(vec![Operation::SetBoxPaint {
        node: node(),
        paint,
    }])
    .unwrap();
    let mut radii = [0.0; 16];
    radii[0] = 40.0;
    radii[8] = 10.0;
    assert!(bytes.ends_with(&Expected::default().f32s(&radii).0));
}

#[test]
fn a_frame_has_a_keyword_cursor_but_no_resource_cursor() {
    use whisker_engine::whisker_protocol::{Cursor, CursorKeyword, CursorResource};

    let bytes = encoded(vec![Operation::SetCursor {
        node: node(),
        cursor: Cursor {
            resources: Vec::new(),
            fallback: CursorKeyword::ZoomOut,
        },
    }]);
    assert_eq!(
        bytes.unwrap(),
        Expected::default().operation(OP_CURSOR).u32(34).frame()
    );

    let rejected = encoded(vec![Operation::SetCursor {
        node: node(),
        cursor: Cursor {
            resources: vec![CursorResource {
                resource: ResourceId::new(1).unwrap(),
                hotspot: Some((1, 2)),
            }],
            fallback: CursorKeyword::Pointer,
        },
    }]);
    assert!(rejected.is_err());
}

#[test]
fn a_frame_has_every_value_of_a_text() {
    let shadow = TextShadow {
        offset_x: 3.0,
        offset_y: -2.0,
        blur_radius: 5.0,
        color: PaintColor::Srgba {
            red: 10,
            green: 20,
            blue: 30,
            alpha: 0.4,
        },
    };
    let mut content = text_with_shadow(vec![shadow]);
    content.payload.wrap = MeasureTextWrap::NoWrap;
    content.payload.word_break = MeasureTextWordBreak::KeepAll;
    content.payload.max_lines = Some(2);
    content.payload.overflow = MeasureTextOverflow::Ellipsis;
    content.payload.direction = MeasureTextDirection::RightToLeft;
    content.payload.alignment = whisker_engine::whisker_protocol::MeasureTextAlignment::End;
    content.payload.style.features = vec![FontFeature {
        tag: FontTag::new(*b"kern").unwrap(),
        value: 0,
    }];
    content.payload.style.variations = vec![FontVariation {
        tag: FontTag::new(*b"wght").unwrap(),
        value: 650.0,
    }];
    content.payload.style.font_families = vec![
        MeasureFontFamily::Named("Whisker Fixture Sans".into()),
        MeasureFontFamily::System,
    ];
    content.payload.style.font_style = MeasureFontStyle::Italic;
    content.payload.style.line_height = MeasureLineHeight::LogicalPixels(28.0);
    content.payload.style.letter_spacing = 1.5;
    content.payload.style.optical_sizing = FontOpticalSizing::Auto;
    let (font_size, font_weight) = (
        content.payload.style.font_size,
        content.payload.style.font_weight,
    );

    let expected = Expected::default()
        .operation(OP_TEXT)
        .text("shadow")
        .u32(2)
        .text("Whisker Fixture Sans")
        .text("system")
        .f32s(&[font_size])
        .u32(u32::from(font_weight))
        .u32(1)
        .f32s(&[28.0, 1.5])
        .u32(1)
        .raw(b"kern")
        .u32(0)
        .u32(1)
        .raw(b"wght")
        .f32s(&[650.0])
        .bool(true)
        // Right to left, aligned to the end.
        .u32(2)
        .u32(1)
        .named("black")
        // No decoration.
        .u32(0)
        .bool(true)
        .f32s(&[3.0, -2.0, 5.0])
        .srgba(0x0a141e, 0.4)
        // No wrapping, `keep-all`, an ellipsis, two lines.
        .bool(false)
        .u32(2)
        .bool(true)
        .u32(2)
        .f32s(&[0.0, 0.0])
        .u64(0)
        .bool(false);
    let bytes = encoded(vec![Operation::SetText {
        node: node(),
        content,
    }]);
    assert_eq!(bytes.unwrap(), expected.frame());
}

#[test]
fn a_frame_has_a_text_style_as_its_own_operation() {
    let content = text_with_shadow(Vec::new());
    let style = TextStyleSnapshot {
        style: content.payload.style,
        locale: content.payload.locale,
        direction: MeasureTextDirection::LeftToRight,
        alignment: whisker_engine::whisker_protocol::MeasureTextAlignment::Center,
        paint: content.paint,
    };
    let bytes = encoded(vec![Operation::SetTextStyle {
        node: node(),
        style,
    }])
    .unwrap();

    let header = Expected::default().frame().len();
    assert!(bytes[header..].starts_with(&Expected::default().operation(OP_TEXT_STYLE).0));
    let end = Expected::default()
        .u32(1)
        .u32(4)
        .named("black")
        .u32(0)
        .bool(false);
    assert!(bytes.ends_with(&end.0));
}

#[test]
fn mobile_measure_batch_owns_ordered_font_fallbacks() {
    let mut payload = text_with_shadow(Vec::new()).payload;
    payload.style.font_families = vec![
        MeasureFontFamily::Named("Whisker Fixture Sans".into()),
        MeasureFontFamily::System,
    ];
    payload.direction = MeasureTextDirection::LeftToRight;
    payload.alignment = whisker_engine::whisker_protocol::MeasureTextAlignment::Center;
    let request = MeasurementRequest {
        key: whisker_engine::whisker_protocol::MeasurementKey::new(1).unwrap(),
        node: NodeId::new(1).unwrap(),
        element_type: whisker_engine::whisker_protocol::ElementTypeId::new(2).unwrap(),
        environment_epoch: 3,
        constraints: whisker_engine::whisker_protocol::MeasureConstraints {
            known_dimensions: [None, None],
            available_space: [AvailableSpace::Definite(240.0), AvailableSpace::MaxContent],
        },
        payload: MeasurementPayload::Text(payload),
    };

    let batch = MobileMeasureBatch::new(&[request]);
    let raw = &batch.requests[0];
    assert_eq!(raw.font_family_count, 2);
    let families = unsafe { std::slice::from_raw_parts(raw.font_families, raw.font_family_count) };
    let decode = |value: WhiskerStringRef| unsafe {
        String::from_utf8(std::slice::from_raw_parts(value.ptr.cast::<u8>(), value.len).to_vec())
            .unwrap()
    };
    assert_eq!(decode(families[0]), "Whisker Fixture Sans");
    assert_eq!(decode(families[1]), "system");
    assert_eq!(raw.direction, 1);
    assert_eq!(raw.alignment, 4);
}

#[test]
fn a_frame_with_two_shadows_on_a_text_is_an_error() {
    let shadow = TextShadow {
        offset_x: 0.0,
        offset_y: 1.0,
        blur_radius: 0.0,
        color: PaintColor::default(),
    };
    let rejected = encoded(vec![Operation::SetText {
        node: node(),
        content: text_with_shadow(vec![shadow.clone(), shadow]),
    }]);
    assert!(rejected.is_err());
}

#[test]
fn a_frame_has_four_operations_for_the_effects_of_a_node() {
    let effects = VisualEffects {
        box_shadows: vec![
            whisker_engine::whisker_protocol::BoxShadow {
                offset_x: 4.0,
                offset_y: 5.0,
                blur_radius: 0.0,
                spread_radius: 2.0,
                color: PaintColor::Named("black".into()),
                inset: false,
            },
            whisker_engine::whisker_protocol::BoxShadow {
                offset_x: -1.0,
                offset_y: 3.0,
                blur_radius: 6.0,
                spread_radius: -2.0,
                color: PaintColor::Srgba {
                    red: 10,
                    green: 20,
                    blue: 30,
                    alpha: 0.5,
                },
                inset: true,
            },
        ],
        backdrop_blur: Some(7.0),
        image_rendering: ImageRendering::Pixelated,
        ..Default::default()
    };
    let bytes = encoded(vec![
        Operation::SetVisualEffects {
            node: node(),
            effects,
        },
        Operation::SetVisualEffects {
            node: node(),
            effects: VisualEffects::default(),
        },
    ]);

    let expected = Expected::default()
        .operation(OP_BOX_SHADOWS)
        .u32(2)
        .f32s(&[4.0, 5.0, 0.0, 2.0])
        .named("black")
        .bool(false)
        .f32s(&[-1.0, 3.0, 6.0, -2.0])
        .srgba(0x0a141e, 0.5)
        .bool(true)
        .operation(OP_CLIP_PATH)
        .bool(false)
        .operation(OP_BACKDROP_BLUR)
        .f32s(&[7.0])
        .operation(OP_IMAGE_RENDERING)
        .u32(IMAGE_RENDERING_PIXELATED.cast_unsigned())
        .operation(OP_BOX_SHADOWS)
        .u32(0)
        .operation(OP_CLIP_PATH)
        .bool(false)
        .operation(OP_BACKDROP_BLUR)
        .f32s(&[0.0])
        .operation(OP_IMAGE_RENDERING)
        .u32(IMAGE_RENDERING_AUTO.cast_unsigned());
    assert_eq!(bytes.unwrap(), expected.frame());
}

fn clip_path(reference: PaintBox, shape: ClipShape) -> Vec<u8> {
    encoded(vec![Operation::SetVisualEffects {
        node: node(),
        effects: VisualEffects {
            clip_path: Some((reference, shape)),
            ..Default::default()
        },
    }])
    .unwrap()
}

/// The bytes around a clip path in the operations of [`clip_path`].
fn expected_clip_path(clip: impl FnOnce(Expected) -> Expected) -> Vec<u8> {
    let start = Expected::default()
        .operation(OP_BOX_SHADOWS)
        .u32(0)
        .operation(OP_CLIP_PATH)
        .bool(true);
    clip(start)
        .operation(OP_BACKDROP_BLUR)
        .f32s(&[0.0])
        .operation(OP_IMAGE_RENDERING)
        .u32(IMAGE_RENDERING_AUTO.cast_unsigned())
        .frame()
}

#[test]
fn a_frame_has_the_edges_and_radii_of_an_inset() {
    use whisker_engine::whisker_protocol::{PaintCornerRadius, PaintCorners, PaintEdges};

    let edge = |length| PaintCoordinate {
        length,
        fraction: 0.1,
    };
    let radius = |length| {
        PaintCornerRadius::circular(PaintLengthPercentage {
            length,
            fraction: 0.2,
        })
    };
    let bytes = clip_path(
        PaintBox::Padding,
        ClipShape::Inset {
            edges: PaintEdges {
                top: edge(1.0),
                right: edge(2.0),
                bottom: edge(3.0),
                left: edge(4.0),
            },
            radii: PaintCorners {
                top_left: radius(5.0),
                top_right: radius(6.0),
                bottom_right: radius(7.0),
                bottom_left: radius(8.0),
            },
        },
    );

    let radii = [5.0, 0.2, 6.0, 0.2, 7.0, 0.2, 8.0, 0.2];
    let expected = expected_clip_path(|clip| {
        clip.u32(BACKGROUND_BOX_PADDING)
            .u32(CLIP_SHAPE_INSET)
            .f32s(&[1.0, 0.1, 2.0, 0.1, 3.0, 0.1, 4.0, 0.1])
            .f32s(&radii)
            .f32s(&radii)
    });
    assert_eq!(bytes, expected);
}

#[test]
fn a_frame_has_only_the_points_that_a_path_command_uses() {
    let coordinate = |length| PaintCoordinate {
        length,
        fraction: 0.0,
    };
    let position = |x, y| PaintPosition {
        x: coordinate(x),
        y: coordinate(y),
    };
    let bytes = clip_path(
        PaintBox::Border,
        ClipShape::Path {
            fill_rule: FillRule::EvenOdd,
            commands: vec![
                PathCommand::MoveTo(position(1.0, 2.0)),
                PathCommand::QuadraticTo {
                    control: position(3.0, 4.0),
                    end: position(5.0, 6.0),
                },
                PathCommand::CubicTo {
                    control_1: position(7.0, 8.0),
                    control_2: position(9.0, 10.0),
                    end: position(11.0, 12.0),
                },
                PathCommand::Close,
            ],
        },
    );

    let expected = expected_clip_path(|clip| {
        clip.u32(BACKGROUND_BOX_BORDER)
            .u32(CLIP_SHAPE_PATH)
            .bool(true)
            .u32(4)
            .u32(PATH_MOVE_TO)
            .f32s(&[1.0, 0.0, 2.0, 0.0])
            .u32(PATH_QUADRATIC_TO)
            .f32s(&[3.0, 0.0, 4.0, 0.0, 5.0, 0.0, 6.0, 0.0])
            .u32(PATH_CUBIC_TO)
            .f32s(&[
                7.0, 0.0, 8.0, 0.0, 9.0, 0.0, 10.0, 0.0, 11.0, 0.0, 12.0, 0.0,
            ])
            .u32(PATH_CLOSE)
    });
    assert_eq!(bytes, expected);
}

#[test]
fn a_frame_has_every_background_size() {
    let length = |length| {
        Some(PaintLengthPercentage {
            length,
            fraction: 0.0,
        })
    };
    let explicit = |width, height| BackgroundSize::Explicit { width, height };
    let mut layers: Vec<_> = [
        BackgroundSize::Auto,
        BackgroundSize::Cover,
        BackgroundSize::Contain,
        explicit(length(60.0), None),
        explicit(None, length(30.0)),
        explicit(None, None),
    ]
    .into_iter()
    .map(|size| BackgroundLayer {
        size,
        ..linear_background("red")
    })
    .collect();
    layers[0].position.x.length = 3.0;
    layers[0].repeat_x = ImageRepeat::NoRepeat;
    layers[0].image = PaintImage::Resource(ResourceId::new(u64::MAX - 1).unwrap());

    let linear = |bytes: Expected| {
        bytes
            .u32(BACKGROUND_LINEAR)
            .f32s(&[180.0])
            .u32(2)
            .named("red")
            .f32s(&[0.0, 0.0])
            .named("red")
            .f32s(&[0.0, 1.0])
            .f32s(&[0.0; 4])
    };
    let end = |bytes: Expected, repeat_x| {
        bytes
            .u32(repeat_x)
            .u32(BACKGROUND_REPEAT_REPEAT)
            .u32(BACKGROUND_BOX_PADDING)
            .u32(BACKGROUND_BOX_BORDER)
    };
    let mut expected = Expected::default()
        .operation(OP_BACKGROUND_LAYERS)
        .u32(6)
        .u32(BACKGROUND_RESOURCE)
        .u64(u64::MAX - 1)
        .f32s(&[3.0, 0.0, 0.0, 0.0])
        .u32(BACKGROUND_SIZE_AUTO)
        .bool(false)
        .bool(false);
    expected = end(expected, BACKGROUND_REPEAT_NO_REPEAT);
    for (kind, width, height) in [
        (BACKGROUND_SIZE_COVER, None, None),
        (BACKGROUND_SIZE_CONTAIN, None, None),
        (BACKGROUND_SIZE_EXPLICIT, Some(60.0), None),
        (BACKGROUND_SIZE_EXPLICIT, None, Some(30.0)),
        (BACKGROUND_SIZE_AUTO, None, None),
    ] {
        expected = linear(expected).u32(kind);
        for length in [width, height] {
            expected = expected.bool(length.is_some());
            if let Some(length) = length {
                expected = expected.f32s(&[length, 0.0]);
            }
        }
        expected = end(expected, BACKGROUND_REPEAT_REPEAT);
    }

    let bytes = encoded(vec![Operation::SetBackgroundLayers {
        node: node(),
        layers,
    }]);
    assert_eq!(bytes.unwrap(), expected.frame());
}

#[test]
fn paragraph_geometry_is_released_on_rejected_and_malformed_measurement_batches() {
    use std::cell::Cell;
    use std::rc::Rc;
    use whisker_engine::MeasurementProvider;

    struct HostState {
        released: Rc<Cell<usize>>,
        accept: bool,
    }
    #[repr(C)]
    struct Geometry {
        raw: WhiskerValueRaw,
        released: Rc<Cell<usize>>,
    }

    extern "C" fn release(pointer: *mut WhiskerValueRaw) {
        // SAFETY: the callback receives the first repr(C) field of its unique Geometry allocation.
        let geometry = unsafe { Box::from_raw(pointer.cast::<Geometry>()) };
        geometry.released.set(geometry.released.get() + 1);
    }
    extern "C" fn measure(
        data: *mut c_void,
        requests: *const MobileMeasureRequest,
        count: usize,
        responses: *mut MobileMeasureResponse,
    ) -> bool {
        // SAFETY: the test retains HostState and both batch buffers for this synchronous call.
        let state = unsafe { &*(data.cast::<HostState>()) };
        for index in 0..count {
            // SAFETY: both buffers contain count entries supplied by MobileMeasurementHost.
            let (request, response) =
                unsafe { (&*requests.add(index), &mut *responses.add(index)) };
            response.key = request.key;
            response.environment_epoch = request.environment_epoch;
            response.status = MEASURE_READY;
            let geometry = Box::new(Geometry {
                raw: RawValueArena::default().encode(&WhiskerValue::Null),
                released: state.released.clone(),
            });
            response.paragraph = Box::into_raw(geometry).cast();
            response.release_paragraph = Some(release);
        }
        state.accept
    }
    let request = MeasurementRequest {
        key: whisker_engine::whisker_protocol::MeasurementKey::new(1).unwrap(),
        node: NodeId::new(1).unwrap(),
        element_type: whisker_engine::whisker_protocol::ElementTypeId::new(2).unwrap(),
        environment_epoch: 3,
        constraints: whisker_engine::whisker_protocol::MeasureConstraints {
            known_dimensions: [None, None],
            available_space: [AvailableSpace::Definite(240.0), AvailableSpace::MaxContent],
        },
        payload: MeasurementPayload::Text(text_with_shadow(Vec::new()).payload),
    };
    for accept in [false, true] {
        let released = Rc::new(Cell::new(0));
        let mut state = HostState {
            released: released.clone(),
            accept,
        };
        let mut host = super::measurement::MobileMeasurementHost {
            prepared: std::collections::HashMap::new(),
            host: HostConnection::new(),
            callback: measure,
            data: (&mut state as *mut HostState).cast(),
        };
        let result = host.measure_batch(
            SurfaceId::new(1).unwrap(),
            &[request.clone(), request.clone()],
            &mut Vec::new(),
        );
        assert!(result.is_err());
        assert_eq!(released.get(), 2);
    }
}

#[test]
fn mobile_measure_batch_retains_structured_payloads_and_native_bytes() {
    use whisker_engine::whisker_protocol::{
        CustomMeasurePayload, ElementTypeId, MeasureConstraints, MeasurementKey,
        NativeControlMeasurePayload,
    };
    let value = WhiskerValue::map([
        ("text", WhiskerValue::String("こんにちは".into())),
        (
            "metrics",
            WhiskerValue::Array(vec![
                WhiskerValue::Float(24.5),
                WhiskerValue::Bool(true),
                WhiskerValue::Null,
            ]),
        ),
        ("opaque", WhiskerValue::Bytes(vec![0, 255])),
    ]);
    let request = |index, payload| MeasurementRequest {
        key: MeasurementKey::new(index).unwrap(),
        node: NodeId::new(index).unwrap(),
        element_type: ElementTypeId::new(9).unwrap(),
        environment_epoch: 1,
        constraints: MeasureConstraints {
            known_dimensions: [None, None],
            available_space: [AvailableSpace::MaxContent; 2],
        },
        payload,
    };
    let mut requests: Vec<_> = (1..65)
        .map(|index| {
            request(
                index,
                MeasurementPayload::Custom(CustomMeasurePayload {
                    version: 3,
                    data: value.clone(),
                }),
            )
        })
        .collect();
    requests.push(request(
        65,
        MeasurementPayload::NativeControl(NativeControlMeasurePayload {
            control_type: 1,
            version: 2,
            state: vec![1, 2, 3],
        }),
    ));
    let batch = MobileMeasureBatch::new(&requests);
    drop(requests);
    for raw in &batch.requests[..64] {
        assert_eq!(raw.payload_version, 3);
        // SAFETY: the batch owns each value tree until it is dropped.
        assert_eq!(unsafe { decode_value(raw.payload) }, value);
    }
    // SAFETY: the batch owns the native-control value until it is dropped.
    assert_eq!(
        unsafe { decode_value(batch.requests[64].payload) },
        WhiskerValue::Bytes(vec![1, 2, 3])
    );
}

#[test]
fn members_of_views_come_last_with_every_prop_before_the_operations() {
    let node = |id| NodeId::new(id).unwrap();
    let set = |id, member, value| Operation::SetProperty {
        node: node(id),
        property: whisker_engine::whisker_protocol::PropertyId::view_member(member),
        value,
    };
    let bytes = encoded(vec![
        Operation::InvokeCommand {
            node: node(1),
            command: whisker_engine::whisker_protocol::CommandId::view_member(3),
            arguments: WhiskerValue::Null,
        },
        set(1, 1, WhiskerValue::Bool(true)),
        set(
            2,
            0,
            WhiskerValue::Array(vec![WhiskerValue::Int(5), WhiskerValue::Int(1)]),
        ),
        set(2, 2, WhiskerValue::String("é".into())),
        set(2, 4, WhiskerValue::Bytes(vec![7, 0])),
    ])
    .unwrap();
    let mut expected = Expected::default().frame();
    let mut record = |node: u64, member: u32, value: &[u8]| {
        expected.extend(node.to_le_bytes());
        expected.extend(member.to_le_bytes());
        expected.extend((value.len() as u32).to_le_bytes());
        expected.extend(value);
    };
    record(1, 1, &[1]);
    record(2, 0, &[5, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    record(2, 2, &[2, 0, 0, 0, 0xc3, 0xa9]);
    record(2, 4, &[2, 0, 0, 0, 7, 0]);
    record(1, 3 | 1 << 31, &[]);
    assert_eq!(bytes, expected);
}
