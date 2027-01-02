// `whisker.rs` for the `whisker-audio` example.

fn main() {
    whisker_cng::run(|app| {
        app.name("WhiskerAudioExample")
            .bundle_id("rs.whisker.audioexample")
            .version("0.1.0")
            .build_number(1);

        app.android(|a| {
            a.application_id("rs.whisker.audioexample")
                .min_sdk(24)
                .target_sdk(34);
        });

        app.ios(|i| {
            i.bundle_id("rs.whisker.audioexample")
                .scheme("WhiskerAudioExample")
                .deployment_target("15.0");
        });
    });
}
