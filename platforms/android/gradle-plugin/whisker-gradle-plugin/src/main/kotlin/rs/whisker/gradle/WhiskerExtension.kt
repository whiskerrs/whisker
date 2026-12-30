package rs.whisker.gradle

import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.Property

/** The `whisker` block of the app's `build.gradle.kts`. */
abstract class WhiskerExtension {
    /** Cargo workspace of the app. */
    abstract val workspace: DirectoryProperty

    /** Cargo package name of the app. */
    abstract val userPackage: Property<String>
}
