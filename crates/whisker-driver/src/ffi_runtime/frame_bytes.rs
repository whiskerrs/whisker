//! Packs a frame into one byte buffer.
//!
//! The header ends with the length of the operations, which follow it. An operation is a
//! `WHISKER_OP_*` tag, the node and its values. Numbers are little-endian without padding, an enum
//! is a `u32`, a `bool` one byte, a text its length and its UTF-8 bytes, a list its count and its
//! items, and an optional value a `bool` and then the value if there is one.
//!
//! The rest of the buffer is for the Views of modules: a record for each prop and then each
//! operation of a `#[whisker::view]`, in the order they apply. A record is the node (`u64`), the
//! member (`u32`, with the highest bit set for an operation), the length of the rest (`u32`) and the
//! arguments. A number takes eight bytes there. A `&[u8]` is like a text. A `Vec` has four bytes for
//! its length in bytes and four for the number of its items, which are packed like the fields of
//! data. The last argument of an `async` operation is the number of the call. Member 2 cancels a
//! call.

use super::frame::{
    MobileFrameError, hsl_to_rgb, mobile_background_repeat, mobile_cursor_keyword,
    push_view_member, unsupported_text_paint,
};
use super::paragraph::paragraph_value;
use super::*;
use whisker_engine::whisker_protocol::{
    Accessibility, BackgroundLayer, BoxPaint, FontOpticalSizing, GradientStop, HitTestBehavior,
    LayoutRect, MeasureTextAlignment, NodeId, OverflowClip, PaintCoordinate, PaintCornerRadius,
    PaintCorners, TextPaint, Visibility,
};

/// Replaces the contents of `bytes` with `packet`.
pub(super) fn encode(packet: &FramePacket, bytes: &mut Vec<u8>) -> Result<(), MobileFrameError> {
    bytes.clear();
    let mut frame = Writer(bytes);
    frame.u32(u32::from(match packet.header.mode {
        FrameMode::Snapshot => FRAME_SNAPSHOT,
        FrameMode::Delta => FRAME_DELTA,
    }));
    frame.u32(packet.header.scene_epoch);
    frame.u64(packet.header.base_revision);
    frame.u64(packet.header.target_revision);
    frame.u32(0);
    let start = frame.0.len();
    let mut views = false;
    for operation in &packet.operations {
        views |= !frame.operation(operation)?;
    }
    let length = (frame.0.len() - start) as u32;
    frame.0[start - 4..start].copy_from_slice(&length.to_le_bytes());
    if views {
        frame.views(&packet.operations);
    }
    Ok(())
}

struct Writer<'a>(&'a mut Vec<u8>);

impl Writer<'_> {
    /// Returns `false` for an operation of a View, which belongs behind the others.
    fn operation(&mut self, operation: &Operation) -> Result<bool, MobileFrameError> {
        match operation {
            Operation::CreateNode { node, element_type } => {
                self.record(OP_CREATE, *node);
                self.u32(element_type.get());
            }
            Operation::DeleteNode { node } => self.record(OP_DELETE, *node),
            Operation::InsertChild {
                parent,
                child,
                index,
            } => {
                self.record(OP_INSERT, *child);
                self.u64(parent.get());
                self.u32(*index);
            }
            Operation::RemoveChild { parent, child } => {
                self.record(OP_REMOVE, *child);
                self.u64(parent.get());
            }
            Operation::MoveChild {
                parent,
                child,
                index,
            } => {
                self.record(OP_MOVE, *child);
                self.u64(parent.get());
                self.u32(*index);
            }
            Operation::SetLayout { node, geometry } => {
                self.record(OP_LAYOUT, *node);
                self.rect(geometry.border_box);
                self.rect(geometry.content_box);
            }
            Operation::SetBoxPaint { node, paint } => {
                self.record(OP_PAINT, *node);
                self.box_paint(paint);
            }
            Operation::SetBackgroundLayers { node, layers } => {
                self.record(OP_BACKGROUND_LAYERS, *node);
                self.u32(layers.len() as u32);
                for layer in layers {
                    self.background_layer(layer)?;
                }
            }
            Operation::SetVisualEffects { node, effects } => self.visual_effects(*node, effects)?,
            Operation::SetClip { node, clip } => {
                self.record(OP_CLIP, *node);
                self.bool(clip.horizontal == OverflowClip::Hidden);
                self.bool(clip.vertical == OverflowClip::Hidden);
            }
            Operation::SetTransform { node, transform } => {
                self.record(OP_TRANSFORM, *node);
                for value in transform.0 {
                    self.f32(value);
                }
            }
            Operation::SetOpacity { node, opacity } => {
                self.record(OP_OPACITY, *node);
                self.f32(*opacity);
            }
            Operation::SetVisibility { node, visibility } => {
                self.record(OP_VISIBILITY, *node);
                self.bool(*visibility == Visibility::Visible);
            }
            Operation::SetZOrder { node, z_order } => {
                self.record(OP_Z_ORDER, *node);
                self.u32(z_order.cast_unsigned());
            }
            Operation::SetText { node, content } => {
                self.record(OP_TEXT, *node);
                let payload = &content.payload;
                self.text(&payload.text);
                self.text_style(
                    &payload.style,
                    payload.direction,
                    payload.alignment,
                    &content.paint,
                )?;
                self.bool(payload.wrap != MeasureTextWrap::NoWrap);
                self.u32(match payload.word_break {
                    MeasureTextWordBreak::Normal => 0,
                    MeasureTextWordBreak::BreakAll => 1,
                    MeasureTextWordBreak::KeepAll => 2,
                });
                self.bool(payload.overflow == MeasureTextOverflow::Ellipsis);
                self.u32(payload.max_lines.unwrap_or(0));
                self.f32(payload.indent.logical_pixels);
                self.f32(payload.indent.percentage);
                self.u64(
                    content
                        .prepared_content
                        .map_or(0, |prepared| prepared.get()),
                );
                let rich = !payload.runs.is_empty() || !payload.attachments.is_empty();
                self.bool(rich);
                if rich {
                    self.value(&paragraph_value(
                        payload,
                        &content.runs,
                        content.paragraph.as_ref(),
                    ));
                }
            }
            Operation::SetTextStyle { node, style } => {
                self.record(OP_TEXT_STYLE, *node);
                self.text_style(&style.style, style.direction, style.alignment, &style.paint)?;
            }
            Operation::SetAccessibility {
                node,
                accessibility,
            } => {
                self.record(OP_ACCESSIBILITY, *node);
                self.accessibility(accessibility);
            }
            Operation::SetProperty {
                node,
                property,
                value,
            } => {
                if property.as_view_member().is_some() {
                    return Ok(false);
                }
                self.record(OP_PROPERTY, *node);
                self.u32(property.get());
                self.value(value);
            }
            Operation::ClearProperty { node, property } => {
                self.record(OP_CLEAR_PROPERTY, *node);
                self.u32(property.get());
            }
            Operation::SetEventMask { node, event_mask } => {
                self.record(OP_EVENT_MASK, *node);
                self.u64(*event_mask);
            }
            Operation::SetHitTest { node, behavior } => {
                self.record(OP_HIT_TEST, *node);
                self.u32(match behavior {
                    HitTestBehavior::Auto => 0,
                    HitTestBehavior::None => 1,
                    HitTestBehavior::BoxOnly => 2,
                    HitTestBehavior::DescendantsOnly => 3,
                });
            }
            Operation::SetCursor { node, cursor } => {
                if !cursor.resources.is_empty() {
                    return Err(MobileFrameError);
                }
                self.record(OP_CURSOR, *node);
                self.u32(mobile_cursor_keyword(cursor.fallback).cast_unsigned());
            }
            Operation::SetPointerCapture { node, pointer } => {
                self.record(OP_CAPTURE, *node);
                self.u64(pointer.get());
            }
            Operation::ReleasePointerCapture { node, pointer } => {
                self.record(OP_RELEASE_CAPTURE, *node);
                self.u64(pointer.get());
            }
            Operation::InvokeCommand {
                node,
                command,
                arguments,
            } => {
                if command.as_view_member().is_some() {
                    return Ok(false);
                }
                self.record(OP_COMMAND, *node);
                self.u32(command.get());
                self.value(arguments);
            }
        }
        Ok(true)
    }

    /// Every prop comes before the first operation.
    fn views(&mut self, operations: &[Operation]) {
        for operation in operations {
            if let Operation::SetProperty {
                node,
                property,
                value,
            } = operation
                && let Some(member) = property.as_view_member()
            {
                push_view_member(self.0, *node, member, value);
            }
        }
        for operation in operations {
            if let Operation::InvokeCommand {
                node,
                command,
                arguments,
            } = operation
                && let Some(member) = command.as_view_member()
            {
                push_view_member(
                    self.0,
                    *node,
                    member | super::frame::VIEW_OPERATION,
                    arguments,
                );
            }
        }
    }

    fn record(&mut self, tag: u32, node: NodeId) {
        self.u32(tag);
        self.u64(node.get());
    }

    fn bool(&mut self, value: bool) {
        self.0.push(u8::from(value));
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    fn text(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    fn bytes(&mut self, value: &[u8]) {
        self.u32(value.len() as u32);
        self.0.extend_from_slice(value);
    }

    fn optional_bool(&mut self, value: Option<bool>) {
        self.bool(value.is_some());
        if let Some(value) = value {
            self.bool(value);
        }
    }

    fn optional_text(&mut self, value: Option<&str>) {
        self.bool(value.is_some());
        if let Some(value) = value {
            self.text(value);
        }
    }

    fn rect(&mut self, rect: LayoutRect) {
        for value in [rect.x, rect.y, rect.width, rect.height] {
            self.f32(value);
        }
    }

    fn length(&mut self, value: PaintLengthPercentage) {
        self.f32(value.length);
        self.f32(value.fraction);
    }

    fn coordinate(&mut self, value: PaintCoordinate) {
        self.f32(value.length);
        self.f32(value.fraction);
    }

    fn position(&mut self, value: PaintPosition) {
        self.coordinate(value.x);
        self.coordinate(value.y);
    }

    /// Whether the color has no name, then the name, or `0xRRGGBB` and the opacity.
    fn color(&mut self, color: &PaintColor) {
        let (red, green, blue, alpha) = match color {
            PaintColor::Named(name) => {
                self.bool(false);
                return self.text(name);
            }
            PaintColor::Srgba {
                red,
                green,
                blue,
                alpha,
            } => (*red, *green, *blue, *alpha),
            PaintColor::Hsla {
                hue_degrees,
                saturation,
                lightness,
                alpha,
            } => {
                let (red, green, blue) =
                    hsl_to_rgb(*hue_degrees, *saturation / 100.0, *lightness / 100.0);
                (red, green, blue, *alpha)
            }
        };
        self.bool(true);
        self.u32(u32::from_be_bytes([0, red, green, blue]));
        self.f32(alpha);
    }

    fn box_paint(&mut self, paint: &BoxPaint) {
        self.color(&paint.background_color);
        let widths = &paint.border_widths;
        for width in [widths.top, widths.right, widths.bottom, widths.left] {
            self.length(width);
        }
        let colors = &paint.border_colors;
        for color in [&colors.top, &colors.right, &colors.bottom, &colors.left] {
            self.color(color);
        }
        let styles = &paint.border_styles;
        for style in [styles.top, styles.right, styles.bottom, styles.left] {
            self.u32(super::frame::border_style(style));
        }
        self.radii(&paint.border_radii);
    }

    /// The four horizontal ones, then the four vertical ones.
    fn radii(&mut self, radii: &PaintCorners<PaintCornerRadius>) {
        let corners = [
            radii.top_left,
            radii.top_right,
            radii.bottom_right,
            radii.bottom_left,
        ];
        for corner in corners {
            self.length(corner.horizontal);
        }
        for corner in corners {
            self.length(corner.vertical);
        }
    }

    fn background_layer(&mut self, layer: &BackgroundLayer) -> Result<(), MobileFrameError> {
        if layer.attachment != BackgroundAttachment::Scroll || layer.blend_mode != BlendMode::Normal
        {
            return Err(MobileFrameError);
        }
        match &layer.image {
            PaintImage::Resource(resource) => {
                self.u32(BACKGROUND_RESOURCE);
                self.u64(resource.get());
            }
            PaintImage::LinearGradient {
                angle_degrees,
                repeating: false,
                stops,
            } => {
                self.u32(BACKGROUND_LINEAR);
                self.f32(*angle_degrees);
                self.stops(stops)?;
            }
            PaintImage::RadialGradient {
                shape: RadialGradientShape::Ellipse,
                extent: RadialGradientExtent::Explicit,
                center,
                radii: Some((radius_x, radius_y)),
                repeating: false,
                stops,
            } => {
                self.u32(BACKGROUND_RADIAL);
                self.position(*center);
                self.length(*radius_x);
                self.length(*radius_y);
                self.stops(stops)?;
            }
            PaintImage::ConicGradient {
                from_degrees,
                center,
                repeating: false,
                stops,
            } if stops
                .iter()
                .all(|stop| stop.position.is_some_and(|position| position.length == 0.0)) =>
            {
                self.u32(BACKGROUND_CONIC);
                self.f32(*from_degrees);
                self.position(*center);
                self.stops(stops)?;
            }
            _ => return Err(MobileFrameError),
        }
        self.position(layer.position);
        let (kind, width, height) = match layer.size {
            BackgroundSize::Auto
            | BackgroundSize::Explicit {
                width: None,
                height: None,
            } => (BACKGROUND_SIZE_AUTO, None, None),
            BackgroundSize::Cover => (BACKGROUND_SIZE_COVER, None, None),
            BackgroundSize::Contain => (BACKGROUND_SIZE_CONTAIN, None, None),
            BackgroundSize::Explicit { width, height } => (BACKGROUND_SIZE_EXPLICIT, width, height),
        };
        self.u32(kind);
        for length in [width, height] {
            self.bool(length.is_some());
            if let Some(length) = length {
                self.length(length);
            }
        }
        self.u32(mobile_background_repeat(layer.repeat_x));
        self.u32(mobile_background_repeat(layer.repeat_y));
        self.u32(reference_box(layer.origin)?);
        self.u32(match layer.clip {
            PaintBox::BorderArea => BACKGROUND_BOX_BORDER_AREA,
            clip => reference_box(clip)?,
        });
        Ok(())
    }

    fn stops(&mut self, stops: &[GradientStop]) -> Result<(), MobileFrameError> {
        if !(2..=4_096).contains(&stops.len()) {
            return Err(MobileFrameError);
        }
        self.u32(stops.len() as u32);
        for stop in stops {
            self.color(&stop.color);
            self.coordinate(stop.position.ok_or(MobileFrameError)?);
        }
        Ok(())
    }

    fn visual_effects(
        &mut self,
        node: NodeId,
        effects: &VisualEffects,
    ) -> Result<(), MobileFrameError> {
        let defaults = VisualEffects::default();
        if effects.outline != defaults.outline
            || effects.masks != defaults.masks
            || effects.blend_mode != defaults.blend_mode
            || effects.isolation != defaults.isolation
            || effects.backface_visibility != defaults.backface_visibility
            || effects.transform_style != defaults.transform_style
        {
            return Err(MobileFrameError);
        }
        self.record(OP_BOX_SHADOWS, node);
        self.u32(effects.box_shadows.len() as u32);
        for shadow in &effects.box_shadows {
            self.f32(shadow.offset_x);
            self.f32(shadow.offset_y);
            self.f32(shadow.blur_radius);
            self.f32(shadow.spread_radius);
            self.color(&shadow.color);
            self.bool(shadow.inset);
        }
        self.record(OP_CLIP_PATH, node);
        self.bool(effects.clip_path.is_some());
        if let Some((reference, shape)) = &effects.clip_path {
            self.u32(reference_box(*reference)?);
            self.clip_shape(shape)?;
        }
        self.record(OP_BACKDROP_BLUR, node);
        self.f32(effects.backdrop_blur.unwrap_or(0.0));
        self.record(OP_IMAGE_RENDERING, node);
        self.u32(
            match effects.image_rendering {
                ImageRendering::Auto => IMAGE_RENDERING_AUTO,
                ImageRendering::Pixelated => IMAGE_RENDERING_PIXELATED,
                ImageRendering::CrispEdges => IMAGE_RENDERING_CRISP_EDGES,
                _ => return Err(MobileFrameError),
            }
            .cast_unsigned(),
        );
        Ok(())
    }

    fn clip_shape(&mut self, shape: &ClipShape) -> Result<(), MobileFrameError> {
        match shape {
            ClipShape::Inset { edges, radii } => {
                self.u32(CLIP_SHAPE_INSET);
                for edge in [edges.top, edges.right, edges.bottom, edges.left] {
                    self.coordinate(edge);
                }
                self.radii(radii);
            }
            ClipShape::Circle { radius, center } => {
                self.u32(CLIP_SHAPE_CIRCLE);
                self.length(*radius);
                self.position(*center);
            }
            ClipShape::Ellipse {
                radius_x,
                radius_y,
                center,
            } => {
                self.u32(CLIP_SHAPE_ELLIPSE);
                self.length(*radius_x);
                self.length(*radius_y);
                self.position(*center);
            }
            ClipShape::Path {
                fill_rule,
                commands,
            } => {
                self.u32(CLIP_SHAPE_PATH);
                self.bool(*fill_rule == FillRule::EvenOdd);
                self.u32(commands.len() as u32);
                for command in commands {
                    let (kind, points) = match *command {
                        PathCommand::MoveTo(point) => (PATH_MOVE_TO, [Some(point), None, None]),
                        PathCommand::LineTo(point) => (PATH_LINE_TO, [Some(point), None, None]),
                        PathCommand::QuadraticTo { control, end } => {
                            (PATH_QUADRATIC_TO, [Some(control), Some(end), None])
                        }
                        PathCommand::CubicTo {
                            control_1,
                            control_2,
                            end,
                        } => (PATH_CUBIC_TO, [Some(control_1), Some(control_2), Some(end)]),
                        PathCommand::Close => (PATH_CLOSE, [None; 3]),
                    };
                    self.u32(kind);
                    for point in points.into_iter().flatten() {
                        self.position(point);
                    }
                }
            }
            _ => return Err(MobileFrameError),
        }
        Ok(())
    }

    fn text_style(
        &mut self,
        style: &whisker_engine::whisker_protocol::TextMeasureStyle,
        direction: MeasureTextDirection,
        alignment: MeasureTextAlignment,
        paint: &TextPaint,
    ) -> Result<(), MobileFrameError> {
        if unsupported_text_paint(paint) {
            return Err(MobileFrameError);
        }
        self.u32(style.font_families.len() as u32);
        for family in &style.font_families {
            self.text(match family {
                MeasureFontFamily::System => "system",
                MeasureFontFamily::Named(name) => name,
            });
        }
        self.f32(style.font_size);
        self.u32(u32::from(style.font_weight));
        self.u32(match style.font_style {
            MeasureFontStyle::Normal => 0,
            MeasureFontStyle::Italic => 1,
            MeasureFontStyle::Oblique => 2,
        });
        self.f32(match style.line_height {
            MeasureLineHeight::Normal => 0.0,
            MeasureLineHeight::LogicalPixels(value) => value,
        });
        self.f32(style.letter_spacing);
        self.u32(style.features.len() as u32);
        for feature in &style.features {
            self.0.extend_from_slice(&feature.tag.get());
            self.u32(feature.value);
        }
        self.u32(style.variations.len() as u32);
        for variation in &style.variations {
            self.0.extend_from_slice(&variation.tag.get());
            self.f32(variation.value);
        }
        self.bool(style.optical_sizing == FontOpticalSizing::Auto);
        self.u32(match direction {
            MeasureTextDirection::Auto => 0,
            MeasureTextDirection::LeftToRight => 1,
            MeasureTextDirection::RightToLeft => 2,
        });
        self.u32(match alignment {
            MeasureTextAlignment::Start => 0,
            MeasureTextAlignment::End => 1,
            MeasureTextAlignment::Left => 2,
            MeasureTextAlignment::Right => 3,
            MeasureTextAlignment::Center => 4,
        });
        self.color(&paint.foreground);
        let lines = &paint.decoration.lines;
        self.u32(u32::from(lines.underline) | (u32::from(lines.line_through) << 1));
        if lines.underline || lines.line_through {
            self.u32(paint.decoration.style as u32);
            self.color(&paint.decoration.color);
        }
        self.bool(!paint.shadows.is_empty());
        if let Some(shadow) = paint.shadows.first() {
            self.f32(shadow.offset_x);
            self.f32(shadow.offset_y);
            self.f32(shadow.blur_radius);
            self.color(&shadow.color);
        }
        Ok(())
    }

    fn accessibility(&mut self, value: &Accessibility) {
        self.optional_text(value.label.as_deref());
        self.optional_text(value.hint.as_deref());
        self.optional_text(value.role.map(|role| role.as_str()));
        self.optional_text(value.identifier.as_deref());
        self.bool(value.hidden);
        self.bool(value.modal);
        self.optional_bool(value.state.disabled);
        self.optional_bool(value.state.selected);
        self.optional_text(value.state.checked.map(|checked| checked.as_str()));
        self.optional_bool(value.state.expanded);
    }

    /// A tag byte and then the value, as in `ValueBytes.kt`, with its length in bytes before it.
    fn value(&mut self, value: &WhiskerValue) {
        let length = self.0.len();
        self.u32(0);
        self.tagged(value);
        let count = (self.0.len() - length - 4) as u32;
        self.0[length..length + 4].copy_from_slice(&count.to_le_bytes());
    }

    fn tagged(&mut self, value: &WhiskerValue) {
        match value {
            WhiskerValue::Null => self.0.push(0),
            WhiskerValue::Bool(value) => self.0.extend([1, u8::from(*value)]),
            WhiskerValue::Int(value) => {
                self.0.push(2);
                self.u64(value.cast_unsigned());
            }
            WhiskerValue::Float(value) => {
                self.0.push(3);
                self.u64(value.to_bits());
            }
            WhiskerValue::String(value) => {
                self.0.push(4);
                self.text(value);
            }
            WhiskerValue::Bytes(value) => {
                self.0.push(5);
                self.bytes(value);
            }
            WhiskerValue::Array(values) => {
                self.0.push(6);
                self.u32(values.len() as u32);
                for value in values {
                    self.tagged(value);
                }
            }
            WhiskerValue::Map(values) => {
                self.0.push(7);
                self.u32(values.len() as u32);
                for (key, value) in values {
                    self.text(key);
                    self.tagged(value);
                }
            }
            WhiskerValue::Error(value) => {
                self.0.push(8);
                self.text(value);
            }
        }
    }
}

fn reference_box(value: PaintBox) -> Result<u32, MobileFrameError> {
    match value {
        PaintBox::Border => Ok(BACKGROUND_BOX_BORDER),
        PaintBox::Padding => Ok(BACKGROUND_BOX_PADDING),
        PaintBox::Content => Ok(BACKGROUND_BOX_CONTENT),
        _ => Err(MobileFrameError),
    }
}
