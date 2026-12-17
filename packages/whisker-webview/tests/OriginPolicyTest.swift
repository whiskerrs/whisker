// Run from packages/whisker-webview:
// mkdir -p build && swiftc -parse-as-library ios/Sources/WhiskerWebview/OriginPolicy.swift tests/OriginPolicyTest.swift -o build/origin-policy && build/origin-policy tests
import Foundation

@main
struct OriginPolicyTest {
    static func rows(_ dir: String, _ name: String, _ width: Int) throws -> [[String]] {
        let input = try String(contentsOfFile: "\(dir)/\(name)", encoding: .utf8)
        return input.split(separator: "\n").map { row in
            let fields = row.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
            precondition(fields.count == width, String(row))
            return fields
        }
    }

    static func main() throws {
        let dir = CommandLine.arguments[1]
        for f in try rows(dir, "origin-policy.tsv", 3) {
            precondition(OriginPolicy.matches(f[1], f[2]) == (f[0] == "true"), f.joined(separator: " "))
        }
        for f in try rows(dir, "origin-pattern.tsv", 2) {
            precondition(OriginPolicy.isUsable(f[1]) == (f[0] == "true"), f.joined(separator: " "))
        }
        print("origin policy regression cases passed")
    }
}
