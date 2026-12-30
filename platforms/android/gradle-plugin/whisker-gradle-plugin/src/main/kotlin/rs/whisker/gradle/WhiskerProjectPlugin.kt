package rs.whisker.gradle

import com.android.build.api.dsl.CommonExtension
import com.android.build.api.variant.AndroidComponentsExtension
import com.android.build.api.variant.Variant
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.artifacts.component.ProjectComponentIdentifier
import org.gradle.api.artifacts.type.ArtifactTypeDefinition
import org.gradle.api.file.FileCollection

/**
 * Builds the Rust library of the app and finds the `AppEvents` objects of its modules.
 *
 * Applied to the generated app as `rs.whisker.gradle`, after `com.android.application`.
 */
class WhiskerProjectPlugin : Plugin<Project> {
    override fun apply(project: Project) {
        val androidComponents =
            project.extensions.findByType(AndroidComponentsExtension::class.java)
                ?: error(
                    "rs.whisker.gradle must be applied AFTER com.android.application " +
                        "(or com.android.library) — the AndroidComponentsExtension was not found.",
                )

        val whisker = project.extensions.create("whisker", WhiskerExtension::class.java)

        androidComponents.onVariants { variant ->
            val agpDsl = project.extensions.getByType(CommonExtension::class.java)
            val minSdkProvider = project.provider { agpDsl.defaultConfig.minSdk ?: 24 }

            val cargoProfile = if (variant.name.endsWith("release", ignoreCase = true)) {
                "release"
            } else {
                "debug"
            }

            val appEventsTask = project.tasks.register(
                "whiskerFindAppEvents${variant.name.titlecaseFirst()}",
                WhiskerAppEventsTask::class.java,
            ) {
                group = "whisker"
                description = "Find the AppEvents objects of the modules for ${variant.name}."
                moduleClasses.from(moduleClasses(variant))
            }
            variant.sources.java?.addGeneratedSourceDirectory(
                appEventsTask,
                WhiskerAppEventsTask::outputDir,
            )

            // Cargo + .so staging per (variant, ABI).
            val abis = listOf("arm64-v8a")
            abis.forEach { abi ->
                val taskName =
                    "whiskerBuild${variant.name.titlecaseFirst()}${abi.toCamelCase()}"
                val jniLibsDir = project.layout.buildDirectory.dir(
                    "intermediates/whisker_jni_libs/${variant.name}/$abi",
                )
                val task = project.tasks.register(taskName, WhiskerBuildTask::class.java) {
                    group = "whisker"
                    description =
                        "Cross-compile the Whisker Rust crate for $abi (${variant.name})."
                    workspace.set(whisker.workspace)
                    packageName.set(whisker.userPackage)
                    profile.set(cargoProfile)
                    this.abi.set(abi)
                    this.jniLibsDir.set(jniLibsDir)
                    minSdk.set(minSdkProvider)
                    // The Rust sources are `@Internal` (not declared inputs),
                    // so Gradle can't tell when they change and would mark this
                    // task UP-TO-DATE and skip the cargo recompile — shipping a
                    // stale `.so` (#260). Always run; cargo is the single
                    // authority and skips the actual rustc when nothing changed.
                    outputs.upToDateWhen { false }
                }
                variant.sources.jniLibs?.addGeneratedSourceDirectory(
                    task,
                    WhiskerBuildTask::jniLibsDir,
                )
            }
        }
    }

    /** The compiled classes of the Gradle projects that the app contains. */
    private fun moduleClasses(variant: Variant): FileCollection =
        variant.runtimeConfiguration.incoming.artifactView {
            componentFilter { it is ProjectComponentIdentifier }
            attributes.attribute(
                ArtifactTypeDefinition.ARTIFACT_TYPE_ATTRIBUTE,
                "android-classes-jar",
            )
        }.files
}

private fun String.titlecaseFirst(): String = replaceFirstChar { it.uppercase() }

private fun String.toCamelCase(): String =
    split('-', '_').joinToString("") { it.titlecaseFirst() }
