//! The plugin as a program, which generation runs in every app that depends on this crate.

fn main() -> anyhow::Result<()> {
    whisker_plugin::run_as_subprocess(whisker_splash_screen::WhiskerSplashScreen)
}
