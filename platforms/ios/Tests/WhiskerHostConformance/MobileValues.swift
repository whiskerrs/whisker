#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerModule
@testable import WhiskerRuntime

func parsePaintColor(_ value: WhiskerMobileColor) -> WhiskerPlatformColor {
    if value.kind == 1 {
        return WhiskerPlatformColor(
            red: CGFloat(value.red) / 255,
            green: CGFloat(value.green) / 255,
            blue: CGFloat(value.blue) / 255,
            alpha: CGFloat(value.alpha)
        )
    }
    return namedPaintColor(hostString(value.name))
}

extension HostBoxPaint {
    init(_ raw: WhiskerMobileBoxPaint) {
        self.init(
            background: parsePaintColor(raw.background),
            widths: tupleArray(raw.widths),
            colors: tupleArray(raw.colors).map(parsePaintColor),
            styles: tupleArray(raw.styles),
            radiiHorizontal: tupleArray(raw.radii_horizontal),
            radiiVertical: tupleArray(raw.radii_vertical)
        )
    }
}

extension HostLinearGradientStop {
    init(_ raw: WhiskerMobileGradientStop) {
        self.init(color: parsePaintColor(raw.color), position: raw.position)
    }
}

func tupleArray<T>(_ value: (T, T, T, T)) -> [T] {
    [value.0, value.1, value.2, value.3]
}

func tupleArray<T>(_ value: (T, T, T, T, T, T)) -> [T] {
    [value.0, value.1, value.2, value.3, value.4, value.5]
}

extension HostAccessibility {
    init?(_ raw: WhiskerValue) {
        guard case .map(let value) = raw else { return nil }
        let state: [String: WhiskerValue]
        if case .map(let map) = value["state"] { state = map } else { state = [:] }
        self.init(
            label: value["label"]?.asString,
            hint: value["hint"]?.asString,
            role: value["role"]?.asString,
            identifier: value["identifier"]?.asString,
            hidden: value["hidden"]?.asBool ?? false,
            modal: value["modal"]?.asBool ?? false,
            disabled: state["disabled"]?.asBool,
            selected: state["selected"]?.asBool,
            checked: state["checked"]?.asString,
            expanded: state["expanded"]?.asBool
        )
    }
}
