fn main() -> anyhow::Result<()> {
    whisker_plugin::run_as_subprocess(whisker_firebase_crashlytics::WhiskerFirebaseCrashlytics)
}
