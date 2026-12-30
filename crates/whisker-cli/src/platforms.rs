//! Generated platforms of the development targets.

use whisker_dev_server::Target;

pub use whisker_cng::PlatformSync;

pub fn generation_target(target: Target) -> whisker_cng::GenerationTarget {
    match target {
        Target::Android => whisker_cng::GenerationTarget::Android,
        Target::IosSimulator => whisker_cng::GenerationTarget::Ios,
        Target::Macos => whisker_cng::GenerationTarget::Macos,
        Target::Linux => whisker_cng::GenerationTarget::Linux,
        Target::Windows => whisker_cng::GenerationTarget::Windows,
        Target::Web => whisker_cng::GenerationTarget::Web,
    }
}

/// Platform name shown in the live region header and the `Setup` section.
pub fn label(platform: whisker_cng::GenerationTarget) -> &'static str {
    match platform {
        whisker_cng::GenerationTarget::Android => "Android",
        whisker_cng::GenerationTarget::Ios => "iOS",
        whisker_cng::GenerationTarget::Macos => "macOS",
        whisker_cng::GenerationTarget::Linux => "Linux",
        whisker_cng::GenerationTarget::Windows => "Windows",
        whisker_cng::GenerationTarget::Web => "Web",
    }
}
