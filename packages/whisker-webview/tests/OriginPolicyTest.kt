// Run from packages/whisker-webview:
// mkdir -p build && kotlinc android/src/main/kotlin/rs/whisker/elements/webview/OriginPolicy.kt tests/OriginPolicyTest.kt -include-runtime -d build/origin-policy.jar && java -jar build/origin-policy.jar tests
package rs.whisker.elements.webview

import java.io.File

private fun rows(dir: String, name: String, width: Int): List<List<String>> =
    File(dir, name).readLines().map { row -> row.split('\t').also { check(it.size == width) { row } } }

fun main(args: Array<String>) {
    for (f in rows(args[0], "origin-policy.tsv", 3)) {
        check(OriginPolicy.matches(f[1], f[2]) == f[0].toBooleanStrict()) { f }
    }
    for (f in rows(args[0], "origin-pattern.tsv", 2)) {
        check(OriginPolicy.isUsable(f[1]) == f[0].toBooleanStrict()) { f }
    }
    for (f in rows(args[0], "origin-url-prop.tsv", 3)) {
        check(OriginPolicy.matches(f[1], OriginPolicy.normalize(f[2])) == f[0].toBooleanStrict()) { f }
    }
    println("origin policy regression cases passed")
}
