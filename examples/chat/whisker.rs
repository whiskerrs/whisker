fn main() {
    whisker_cng::run(|app| {
        app.name("Whisker Chat")
            .bundle_id("rs.whisker.chat")
            .version("0.1.0")
            .build_number(1);
        app.plugin::<whisker_cng::AppIcon>(|icon| {
            icon.source("assets/icon.png");
        });
        app.web(|web| {
            web.base_path("/examples/chat/")
                .favicon("assets/favicon.svg");
        });
        app.android(|android| {
            android
                .application_id("rs.whisker.chat")
                .min_sdk(24)
                .target_sdk(36);
        });
        app.ios(|ios| {
            ios.bundle_id("rs.whisker.chat")
                .scheme("WhiskerChat")
                .deployment_target("15.0");
        });
    });
}
