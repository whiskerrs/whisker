fn main() {
    whisker_cng::run(|app| {
        app.name("WhiskerSvgExample")
            .bundle_id("rs.whisker.svgexample")
            .version("0.1.0")
            .build_number(1);

        app.android(|a| {
            a.application_id("rs.whisker.svgexample")
                .min_sdk(24)
                .target_sdk(34);
        });

        app.ios(|i| {
            i.bundle_id("rs.whisker.svgexample")
                .scheme("WhiskerSvgExample")
                .deployment_target("15.0");
        });
    });
}
