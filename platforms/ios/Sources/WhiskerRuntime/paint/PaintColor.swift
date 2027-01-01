#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerModule

func namedPaintColor(_ name: String) -> WhiskerPlatformColor {
    switch name.lowercased() {
    case "black": return .black
    case "white": return .white
    case "red": return .red
    // UIKit's `.green` is #00ff00; CSS named `green` is #008000.
    case "green": return WhiskerPlatformColor(red: 0, green: 128 / 255, blue: 0, alpha: 1)
    case "gold": return WhiskerPlatformColor(red: 1, green: 215 / 255, blue: 0, alpha: 1)
    case "blue": return .blue
    default: return .clear
    }
}
