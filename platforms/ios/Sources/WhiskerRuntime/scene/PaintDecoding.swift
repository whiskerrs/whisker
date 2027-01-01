import WhiskerModule

func hostBackgroundRepeat(_ value: UInt32) -> HostBackgroundRepeat {
    switch value {
    case UInt32(WHISKER_BACKGROUND_NO_REPEAT): .noRepeat
    case UInt32(WHISKER_BACKGROUND_SPACE): .space
    case UInt32(WHISKER_BACKGROUND_ROUND): .round
    default: .repeat
    }
}

func hostBackgroundBox(_ value: UInt32) -> HostBackgroundBox {
    switch value {
    case UInt32(WHISKER_BACKGROUND_BOX_BORDER): .border
    case UInt32(WHISKER_BACKGROUND_BOX_CONTENT): .content
    case UInt32(WHISKER_BACKGROUND_BOX_BORDER_AREA): .borderArea
    default: .padding
    }
}
