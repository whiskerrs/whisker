// `whisker.rs` for the `whisker-icons` example.

fn main() {
    whisker_cng::run(|app| {
        app.name("WhiskerIconsExample")
            .bundle_id("rs.whisker.iconsexample")
            .version("0.1.0")
            .build_number(1);

        app.android(|a| {
            a.application_id("rs.whisker.iconsexample")
                .min_sdk(24)
                .target_sdk(34);
        });

        app.ios(|i| {
            i.bundle_id("rs.whisker.iconsexample")
                .scheme("WhiskerIconsExample")
                .deployment_target("15.0");
        });
    });
}
