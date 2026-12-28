import Foundation
import WhiskerModule

extension WhiskerPlatformColor {
    /// Reads `#RGB`, `#RRGGBB`, `#RRGGBBAA`, `rgb()`, `rgba()`, and a few names.
    static func css(_ text: String) -> WhiskerPlatformColor? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if text.hasPrefix("#") { return hex(text.dropFirst()) }
        if text.hasPrefix("rgb") { return function(text) }
        switch text {
        case "black": return .black
        case "white": return .white
        case "red": return .red
        case "green": return make(0, 128, 0)
        case "blue": return .blue
        case "gray", "grey": return .gray
        case "transparent": return .clear
        default: return nil
        }
    }

    private static func hex(_ digits: Substring) -> WhiskerPlatformColor? {
        guard let value = UInt32(digits, radix: 16) else { return nil }
        func byte(_ shift: UInt32) -> Double { Double((value >> shift) & 0xFF) }
        func nibble(_ shift: UInt32) -> Double { Double(((value >> shift) & 0xF) * 17) }
        switch digits.count {
        case 3: return make(nibble(8), nibble(4), nibble(0))
        case 6: return make(byte(16), byte(8), byte(0))
        case 8: return make(byte(24), byte(16), byte(8), alpha: byte(0) / 255)
        default: return nil
        }
    }

    private static func function(_ text: String) -> WhiskerPlatformColor? {
        guard let open = text.firstIndex(of: "("), let close = text.lastIndex(of: ")"), open < close
        else { return nil }
        let parts = text[text.index(after: open)..<close].split(separator: ",").map {
            Double($0.trimmingCharacters(in: .whitespaces))
        }
        guard parts.count >= 3, let red = parts[0], let green = parts[1], let blue = parts[2]
        else { return nil }
        return make(red, green, blue, alpha: parts.count >= 4 ? parts[3] ?? 1 : 1)
    }

    private static func make(
        _ red: Double, _ green: Double, _ blue: Double, alpha: Double = 1
    ) -> WhiskerPlatformColor {
        #if canImport(UIKit)
        WhiskerPlatformColor(red: red / 255, green: green / 255, blue: blue / 255, alpha: alpha)
        #else
        WhiskerPlatformColor(srgbRed: red / 255, green: green / 255, blue: blue / 255, alpha: alpha)
        #endif
    }
}
