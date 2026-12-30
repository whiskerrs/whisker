//! `whisker-splash-screen-plugin` subprocess plugin binary.
//!
//! The Whisker engine discovers this via the
//! `[package.metadata.whisker.plugins.whisker-splash-screen]` table in
//! this crate's `Cargo.toml`, builds it, and spawns it with
//! versioned project JSON on stdin and stdout. The plugin logic lives in [`whisker_splash_screen::WhiskerSplashScreen`].

fn main() -> anyhow::Result<()> {
    whisker_plugin::project::protocol::run_as_subprocess(whisker_splash_screen::WhiskerSplashScreen)
}
