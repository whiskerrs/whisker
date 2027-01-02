use super::*;

#[derive(Debug)]
pub(super) struct MobileFrameError;
impl std::fmt::Display for MobileFrameError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a mobile Host cannot show an operation of the frame")
    }
}
impl std::error::Error for MobileFrameError {}

#[derive(Debug)]
pub(super) enum MobilePresentError {
    Encoding(MobileFrameError),
    IncompatibleProtocol {
        packet: whisker_engine::whisker_protocol::ProtocolVersion,
        host: whisker_engine::whisker_protocol::ProtocolVersion,
    },
    UnsupportedCapability {
        capability: whisker_engine::whisker_protocol::RenderCapability,
        frame_id: u64,
    },
    HostClosed {
        frame_id: u64,
    },
}

impl From<MobileFrameError> for MobilePresentError {
    fn from(error: MobileFrameError) -> Self {
        Self::Encoding(error)
    }
}

impl std::fmt::Display for MobilePresentError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Encoding(error) => error.fmt(formatter),
            Self::IncompatibleProtocol { packet, host } => write!(
                formatter,
                "mobile Host protocol {}.{} cannot accept frame protocol {}.{}",
                host.major, host.minor, packet.major, packet.minor
            ),
            Self::UnsupportedCapability {
                capability,
                frame_id,
            } => write!(
                formatter,
                "mobile Host does not advertise capability {} required by frame {frame_id}",
                capability.as_str()
            ),
            Self::HostClosed { frame_id } => {
                write!(formatter, "mobile Host closed before frame {frame_id}")
            }
        }
    }
}

impl std::error::Error for MobilePresentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Encoding(error) => Some(error),
            _ => None,
        }
    }
}

pub(super) struct MobileFrameSink {
    pub(super) present: PresentFrameCallback,
    pub(super) data: *mut c_void,
    pub(super) capabilities: whisker_engine::whisker_protocol::RenderCapabilities,
    pub(super) host: HostConnection,
    /// Kept between frames, so that a frame usually allocates nothing.
    pub(super) bytes: Vec<u8>,
}

impl FrameSink for MobileFrameSink {
    type Error = MobilePresentError;
    fn capabilities(&self) -> whisker_engine::whisker_protocol::RenderCapabilities {
        self.capabilities
    }
    fn present(&mut self, packet: &FramePacket) -> Result<ApplyResult, Self::Error> {
        let capabilities = self.capabilities();
        if !capabilities.supports_protocol(packet.header.version) {
            return Err(MobilePresentError::IncompatibleProtocol {
                packet: packet.header.version,
                host: capabilities.protocol(),
            });
        }
        if let Some(capability) = capabilities.first_unsupported(packet) {
            return Err(MobilePresentError::UnsupportedCapability {
                capability,
                frame_id: packet.header.frame_id,
            });
        }
        super::frame_bytes::encode(packet, &mut self.bytes)?;
        if !self.host.is_open() {
            return Err(MobilePresentError::HostClosed {
                frame_id: packet.header.frame_id,
            });
        }
        (self.present)(self.data, self.bytes.as_ptr(), self.bytes.len());
        Ok(ApplyResult::Accepted {
            revision: packet.header.target_revision,
        })
    }
}

pub(super) const fn mobile_cursor_keyword(
    keyword: whisker_engine::whisker_protocol::CursorKeyword,
) -> i32 {
    use whisker_engine::whisker_protocol::CursorKeyword;
    match keyword {
        CursorKeyword::Auto => 0,
        CursorKeyword::Default => 1,
        CursorKeyword::None => 2,
        CursorKeyword::ContextMenu => 3,
        CursorKeyword::Help => 4,
        CursorKeyword::Pointer => 5,
        CursorKeyword::Progress => 6,
        CursorKeyword::Wait => 7,
        CursorKeyword::Cell => 8,
        CursorKeyword::Crosshair => 9,
        CursorKeyword::Text => 10,
        CursorKeyword::VerticalText => 11,
        CursorKeyword::Alias => 12,
        CursorKeyword::Copy => 13,
        CursorKeyword::Move => 14,
        CursorKeyword::NoDrop => 15,
        CursorKeyword::NotAllowed => 16,
        CursorKeyword::Grab => 17,
        CursorKeyword::Grabbing => 18,
        CursorKeyword::ColResize => 19,
        CursorKeyword::RowResize => 20,
        CursorKeyword::NResize => 21,
        CursorKeyword::EResize => 22,
        CursorKeyword::SResize => 23,
        CursorKeyword::WResize => 24,
        CursorKeyword::NeResize => 25,
        CursorKeyword::NwResize => 26,
        CursorKeyword::SeResize => 27,
        CursorKeyword::SwResize => 28,
        CursorKeyword::EwResize => 29,
        CursorKeyword::NsResize => 30,
        CursorKeyword::NeswResize => 31,
        CursorKeyword::NwseResize => 32,
        CursorKeyword::ZoomIn => 33,
        CursorKeyword::ZoomOut => 34,
    }
}

/// Marks a record of a View as an operation.
pub(super) const VIEW_OPERATION: u32 = 1 << 31;

pub(super) fn push_view_member(
    into: &mut Vec<u8>,
    node: whisker_engine::whisker_protocol::NodeId,
    member: u32,
    value: &WhiskerValue,
) {
    into.extend(node.get().to_le_bytes());
    into.extend(member.to_le_bytes());
    let length = into.len();
    into.extend([0; 4]);
    push_view_value(into, value);
    let count = (into.len() - length - 4) as u32;
    into[length..length + 4].copy_from_slice(&count.to_le_bytes());
}

fn push_view_value(into: &mut Vec<u8>, value: &WhiskerValue) {
    match value {
        WhiskerValue::Bool(value) => into.push(u8::from(*value)),
        WhiskerValue::Int(value) => into.extend(value.to_le_bytes()),
        WhiskerValue::Float(value) => into.extend(value.to_le_bytes()),
        WhiskerValue::String(value) => {
            into.extend((value.len() as u32).to_le_bytes());
            into.extend(value.as_bytes());
        }
        WhiskerValue::Bytes(value) => {
            into.extend((value.len() as u32).to_le_bytes());
            into.extend(value);
        }
        WhiskerValue::Array(values) => {
            for value in values {
                push_view_value(into, value);
            }
        }
        // No arguments. A contract has no other types.
        _ => {}
    }
}

pub(super) fn mobile_background_repeat(value: ImageRepeat) -> u32 {
    match value {
        ImageRepeat::Repeat => BACKGROUND_REPEAT_REPEAT,
        ImageRepeat::NoRepeat => BACKGROUND_REPEAT_NO_REPEAT,
        ImageRepeat::Space => BACKGROUND_REPEAT_SPACE,
        ImageRepeat::Round => BACKGROUND_REPEAT_ROUND,
    }
}
pub(super) fn unsupported_text_paint(paint: &whisker_engine::whisker_protocol::TextPaint) -> bool {
    let decoration = &paint.decoration;
    decoration.lines.overline
        || (decoration.lines.underline && decoration.lines.line_through)
        || !matches!(
            decoration.thickness,
            whisker_engine::whisker_protocol::TextDecorationThickness::Auto
        )
        || paint.shadows.len() > 1
}

pub(super) fn hsl_to_rgb(hue: f32, saturation: f32, lightness: f32) -> (u8, u8, u8) {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let h = hue.rem_euclid(360.0) / 60.0;
    let x = chroma * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = lightness - chroma / 2.0;
    (
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8,
    )
}
pub(super) fn border_style(value: BorderLineStyle) -> u32 {
    match value {
        BorderLineStyle::None => 0,
        BorderLineStyle::Hidden => 1,
        BorderLineStyle::Solid => 2,
        BorderLineStyle::Dashed => 3,
        BorderLineStyle::Dotted => 4,
        BorderLineStyle::Double => 5,
        BorderLineStyle::Groove => 6,
        BorderLineStyle::Ridge => 7,
        BorderLineStyle::Inset => 8,
        BorderLineStyle::Outset => 9,
    }
}
