// `whisker.rs` for the `whisker-secure-store` example.
//
// Tells `whisker run` how to install / launch / hot-patch this app.

fn main() {
    whisker_cng::run(|app| {
        app.name("WhiskerSecureStoreExample")
            .bundle_id("rs.whisker.securestoreexample")
            .version("0.1.0")
            .build_number(1);

        app.android(|a| {
            a.application_id("rs.whisker.securestoreexample")
                // whisker-secure-store floors at API 23 (Keystore master key).
                .min_sdk(24)
                .target_sdk(34);
        });

        app.ios(|i| {
            i.bundle_id("rs.whisker.securestoreexample")
                .scheme("WhiskerSecureStoreExample")
                .deployment_target("15.0");
        });
    });
}
