//! Every kind of operation in one frame, where a wrong size of one moves all that follow it.

#![cfg(whisker_host_lib)]

use std::ffi::c_void;

use whisker_driver::ffi_runtime::host_conformance::frame_sink;
use whisker_engine::FrameSink;
use whisker_protocol::*;
use whisker_windows_host_conformance::*;

const SIZE: u32 = 100;
const WHITE: [u8; 3] = [255, 255, 255];
const GREEN: [u8; 3] = [0, 128, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const RED: [u8; 3] = [255, 0, 0];

extern "C" fn present(host: *mut c_void, bytes: *const u8, size: usize) {
    // SAFETY: the driver passes the live Host this sink was built with and a frame valid for the call.
    unsafe { whisker_host_conformance_present(host, bytes, size) }
}

fn node(id: u64) -> NodeId {
    NodeId::new(id).unwrap()
}

fn color([red, green, blue]: [u8; 3]) -> PaintColor {
    PaintColor::Srgba {
        red,
        green,
        blue,
        alpha: 1.0,
    }
}

fn length(length: f32) -> PaintLengthPercentage {
    PaintLengthPercentage {
        length,
        fraction: 0.0,
    }
}

fn point(x: f32, y: f32) -> PaintPosition {
    let coordinate = |length| PaintCoordinate {
        length,
        fraction: 0.5,
    };
    PaintPosition {
        x: coordinate(x),
        y: coordinate(y),
    }
}

fn paint(background: [u8; 3]) -> BoxPaint {
    let edges = |value| PaintEdges {
        top: value,
        right: value,
        bottom: value,
        left: value,
    };
    let radius = PaintCornerRadius::circular(length(0.0));
    BoxPaint {
        background_color: color(background),
        border_widths: edges(length(0.0)),
        border_colors: PaintEdges {
            top: PaintColor::Named("rebeccapurple".into()),
            right: color(RED),
            bottom: PaintColor::Named("no-such-color".into()),
            left: PaintColor::default(),
        },
        border_styles: PaintEdges {
            top: BorderLineStyle::Solid,
            right: BorderLineStyle::Dashed,
            bottom: BorderLineStyle::Ridge,
            left: BorderLineStyle::None,
        },
        border_radii: PaintCorners {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        },
    }
}

fn layout(node: NodeId, [x, y, width, height]: [f32; 4]) -> Operation {
    Operation::SetLayout {
        node,
        geometry: LayoutGeometry {
            border_box: LayoutRect {
                x,
                y,
                width,
                height,
            },
            content_box: LayoutRect {
                x: 0.0,
                y: 0.0,
                width,
                height,
            },
        },
    }
}

fn stops() -> Vec<GradientStop> {
    [(0.0, "red"), (1.0, "blue")]
        .map(|(fraction, name)| GradientStop {
            color: PaintColor::Named(name.into()),
            position: Some(PaintCoordinate {
                length: 0.0,
                fraction,
            }),
        })
        .into()
}

fn background(image: PaintImage, size: BackgroundSize) -> BackgroundLayer {
    BackgroundLayer {
        image,
        position: point(1.0, 2.0),
        size,
        repeat_x: ImageRepeat::Round,
        repeat_y: ImageRepeat::NoRepeat,
        origin: PaintBox::Padding,
        clip: PaintBox::BorderArea,
        attachment: BackgroundAttachment::Scroll,
        blend_mode: BlendMode::Normal,
    }
}

fn backgrounds() -> Vec<BackgroundLayer> {
    let explicit = |width, height| BackgroundSize::Explicit { width, height };
    let size = Some(length(8.0));
    let resource = PaintImage::Resource(ResourceId::new(99).unwrap());
    let gradients = [
        PaintImage::LinearGradient {
            angle_degrees: 45.0,
            repeating: false,
            stops: stops(),
        },
        PaintImage::RadialGradient {
            shape: RadialGradientShape::Ellipse,
            extent: RadialGradientExtent::Explicit,
            center: point(0.0, 0.0),
            radii: Some((length(4.0), length(6.0))),
            repeating: false,
            stops: stops(),
        },
        PaintImage::ConicGradient {
            from_degrees: 30.0,
            center: point(0.0, 0.0),
            repeating: false,
            stops: stops(),
        },
    ];
    // A Host takes the other sizes of a gradient only with the `BackgroundLayers` capability.
    let resources = [
        BackgroundSize::Auto,
        BackgroundSize::Cover,
        BackgroundSize::Contain,
        explicit(size, None),
        explicit(None, size),
    ]
    .map(|size| background(resource.clone(), size));
    resources
        .into_iter()
        .chain(gradients.map(|image| background(image, explicit(size, size))))
        .collect()
}

fn effects(clip: ClipShape) -> VisualEffects {
    let shadow = |inset| BoxShadow {
        offset_x: 1.0,
        offset_y: 2.0,
        blur_radius: 3.0,
        spread_radius: 4.0,
        color: color(RED),
        inset,
    };
    VisualEffects {
        backdrop_blur: Some(5.0),
        box_shadows: vec![shadow(true), shadow(false)],
        clip_path: Some((PaintBox::Content, clip)),
        image_rendering: ImageRendering::Pixelated,
        ..VisualEffects::default()
    }
}

fn clips() -> [ClipShape; 4] {
    let edge = PaintCoordinate {
        length: 1.0,
        fraction: 0.0,
    };
    let radius = PaintCornerRadius::circular(length(2.0));
    [
        ClipShape::Inset {
            edges: PaintEdges {
                top: edge,
                right: edge,
                bottom: edge,
                left: edge,
            },
            radii: PaintCorners {
                top_left: radius,
                top_right: radius,
                bottom_right: radius,
                bottom_left: radius,
            },
        },
        ClipShape::Circle {
            radius: length(5.0),
            center: point(0.0, 0.0),
        },
        ClipShape::Ellipse {
            radius_x: length(5.0),
            radius_y: length(6.0),
            center: point(0.0, 0.0),
        },
        ClipShape::Path {
            fill_rule: FillRule::EvenOdd,
            commands: vec![
                PathCommand::MoveTo(point(0.0, 0.0)),
                PathCommand::LineTo(point(5.0, 0.0)),
                PathCommand::QuadraticTo {
                    control: point(5.0, 5.0),
                    end: point(0.0, 5.0),
                },
                PathCommand::CubicTo {
                    control_1: point(1.0, 1.0),
                    control_2: point(2.0, 2.0),
                    end: point(3.0, 3.0),
                },
                PathCommand::Close,
            ],
        },
    ]
}

fn text_style() -> TextMeasureStyle {
    let tag = |tag: &[u8; 4]| FontTag::new(*tag).unwrap();
    TextMeasureStyle {
        font_families: vec![
            MeasureFontFamily::System,
            MeasureFontFamily::Named("Consolas".into()),
        ],
        font_size: 20.0,
        font_weight: 700,
        font_style: MeasureFontStyle::Italic,
        line_height: MeasureLineHeight::LogicalPixels(24.0),
        letter_spacing: 1.0,
        features: vec![FontFeature {
            tag: tag(b"kern"),
            value: 1,
        }],
        variations: vec![FontVariation {
            tag: tag(b"wght"),
            value: 700.0,
        }],
        optical_sizing: FontOpticalSizing::None,
    }
}

fn text_paint() -> TextPaint {
    TextPaint {
        foreground: PaintColor::Named("black".into()),
        decoration: TextDecoration {
            lines: TextDecorationLines {
                underline: true,
                ..TextDecorationLines::default()
            },
            color: color(RED),
            style: TextDecorationStyle::Dotted,
            thickness: TextDecorationThickness::Auto,
        },
        shadows: vec![TextShadow {
            offset_x: 1.0,
            offset_y: 1.0,
            blur_radius: 1.0,
            color: PaintColor::Named("transparent".into()),
        }],
    }
}

/// Spaces on green, so that no glyph covers the color of the run.
fn rich_text() -> TextContent {
    let text = "\u{a0}".repeat(6);
    let range = TextByteRange {
        start: 0,
        end: text.len() as u32,
    };
    TextContent {
        paragraph: None,
        runs: vec![TextPaintRun {
            range,
            span: TextSpanId::new(7).unwrap(),
            action: None,
            paint: TextPaint::default(),
            background: Some(color(GREEN)),
            background_radii: paint(WHITE).border_radii,
        }],
        payload: TextMeasurePayload {
            runs: vec![TextMeasureRun {
                alignment: InlineAlignment::Baseline,
                range,
                style: text_style(),
            }],
            attachments: Vec::new(),
            text,
            style: text_style(),
            locale: None,
            direction: MeasureTextDirection::LeftToRight,
            alignment: MeasureTextAlignment::Left,
            indent: MeasureTextIndent::default(),
            wrap: MeasureTextWrap::NoWrap,
            word_break: MeasureTextWordBreak::BreakAll,
            max_lines: Some(1),
            overflow: MeasureTextOverflow::Clip,
        },
        paint: TextPaint::default(),
        prepared_content: None,
    }
}

fn values() -> WhiskerValue {
    WhiskerValue::Array(vec![
        WhiskerValue::Null,
        WhiskerValue::Bool(true),
        WhiskerValue::Int(-1),
        WhiskerValue::Float(0.5),
        WhiskerValue::String("値".into()),
        WhiskerValue::Bytes(vec![1, 2, 3]),
        WhiskerValue::map([("key", WhiskerValue::Array(Vec::new()))]),
        WhiskerValue::Error("error".into()),
    ])
}

fn snapshot() -> Vec<Operation> {
    let [root, odd, text, after] = [1, 2, 3, 4].map(node);
    let property = PropertyId::new(1).unwrap();
    let pointer = PointerId::new(1).unwrap();
    let mut operations = Vec::new();
    for node in [root, odd, text, after] {
        operations.push(Operation::CreateNode {
            node,
            element_type: ElementTypeId::new(1).unwrap(),
        });
    }
    for (index, child) in [odd, text, after].into_iter().enumerate() {
        operations.push(Operation::InsertChild {
            parent: root,
            child,
            index: index as u32,
        });
    }
    operations.extend([
        layout(root, [0.0, 0.0, 100.0, 100.0]),
        Operation::SetBoxPaint {
            node: root,
            paint: paint(WHITE),
        },
        layout(odd, [0.0, 0.0, 40.0, 40.0]),
        Operation::SetBoxPaint {
            node: odd,
            paint: paint(RED),
        },
        Operation::SetBackgroundLayers {
            node: odd,
            layers: backgrounds(),
        },
    ]);
    operations.extend(clips().map(|clip| Operation::SetVisualEffects {
        node: odd,
        effects: effects(clip),
    }));
    operations.extend([
        Operation::SetVisualEffects {
            node: odd,
            effects: VisualEffects::default(),
        },
        Operation::SetClip {
            node: odd,
            clip: BoxClip {
                horizontal: OverflowClip::Visible,
                vertical: OverflowClip::Hidden,
            },
        },
        Operation::SetTransform {
            node: odd,
            transform: Transform::IDENTITY,
        },
        Operation::SetOpacity {
            node: odd,
            opacity: 0.5,
        },
        Operation::SetVisibility {
            node: odd,
            visibility: Visibility::Hidden,
        },
        Operation::SetZOrder {
            node: odd,
            z_order: -1,
        },
        Operation::SetTextStyle {
            node: odd,
            style: TextStyleSnapshot {
                style: text_style(),
                locale: None,
                direction: MeasureTextDirection::RightToLeft,
                alignment: MeasureTextAlignment::Center,
                paint: text_paint(),
            },
        },
        Operation::SetAccessibility {
            node: odd,
            accessibility: Accessibility {
                hint: Some("hint".into()),
                modal: true,
                state: AccessibilityState {
                    selected: Some(false),
                    checked: Some(AccessibilityChecked::Mixed),
                    ..AccessibilityState::default()
                },
                ..Accessibility::default()
            }
            .label("label"),
        },
        Operation::SetProperty {
            node: odd,
            property,
            value: values(),
        },
        Operation::ClearProperty {
            node: odd,
            property,
        },
        Operation::SetEventMask {
            node: odd,
            event_mask: u64::MAX,
        },
        Operation::SetHitTest {
            node: odd,
            behavior: HitTestBehavior::DescendantsOnly,
        },
        Operation::SetCursor {
            node: odd,
            cursor: Cursor {
                resources: Vec::new(),
                fallback: CursorKeyword::Pointer,
            },
        },
        Operation::SetPointerCapture { node: odd, pointer },
        Operation::ReleasePointerCapture { node: odd, pointer },
        Operation::InvokeCommand {
            node: odd,
            command: CommandId::new(1).unwrap(),
            arguments: values(),
        },
        layout(text, [0.0, 50.0, 100.0, 24.0]),
        Operation::SetText {
            node: text,
            content: rich_text(),
        },
        layout(after, [50.0, 0.0, 50.0, 40.0]),
        Operation::SetBoxPaint {
            node: after,
            paint: paint(BLUE),
        },
    ]);
    operations
}

#[test]
fn a_frame_with_every_operation_is_read_to_its_end() {
    // SAFETY: this is the only test of the process, so every call is on one thread.
    let host = unsafe { whisker_host_conformance_create() };
    assert!(
        !host.is_null(),
        "WinUI Host failed to start; run from an interactive logon"
    );
    // SAFETY: the capability profile is a plain value.
    let capabilities = unsafe { whisker_host_conformance_capabilities() };
    let mut sink = frame_sink(present, host.cast(), &capabilities);
    let mut revision = 0;
    let mut show = |operations| {
        let header = FrameHeader {
            version: ProtocolVersion::CURRENT,
            surface: SurfaceId::new(1).unwrap(),
            scene_epoch: 1,
            frame_id: revision + 1,
            base_revision: revision,
            target_revision: revision + 1,
            viewport_epoch: 1,
            mode: if revision == 0 {
                FrameMode::Snapshot
            } else {
                FrameMode::Delta
            },
        };
        revision += 1;
        sink.present(&FramePacket { header, operations }).unwrap();
        let mut pixels = vec![0; (SIZE * SIZE * 4) as usize];
        // SAFETY: `pixels` holds `SIZE * SIZE` RGBA pixels and `host` is live.
        assert!(unsafe { whisker_host_conformance_capture(host, SIZE, SIZE, pixels.as_mut_ptr()) });
        move |x: u32, y: u32| -> [u8; 3] {
            let start = ((y * SIZE + x) * 4) as usize;
            pixels[start..start + 3].try_into().unwrap()
        }
    };

    let pixel = show(snapshot());
    assert_eq!(pixel(75, 20), BLUE);
    assert_eq!(pixel(10, 60), GREEN);
    assert_eq!(
        pixel(20, 20),
        WHITE,
        "the node with every operation is hidden"
    );

    let [root, text, after] = [1, 3, 4].map(node);
    let pixel = show(vec![
        Operation::MoveChild {
            parent: root,
            child: after,
            index: 0,
        },
        Operation::RemoveChild {
            parent: root,
            child: text,
        },
        Operation::DeleteNode { node: text },
        Operation::SetBoxPaint {
            node: after,
            paint: paint(RED),
        },
    ]);
    assert_eq!(pixel(75, 20), RED);
    assert_eq!(pixel(10, 60), WHITE);

    drop(sink);
    // SAFETY: `host` is live and is destroyed once.
    unsafe { whisker_host_conformance_destroy(host) };
}
