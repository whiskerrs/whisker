//! Plugins for the platform projects that Whisker generates.
//!
//! A [`Plugin`] edits a [`project::Project`], which describes everything in the
//! generated iOS, Android, macOS, Windows, Linux, or Web project. A crate that offers
//! a plugin also has a binary for it, which Whisker builds and runs:
//!
//! ```no_run
//! use std::path::Path;
//! use whisker_plugin::{Plugin, anyhow, project::Project};
//!
//! struct Camera;
//!
//! impl Plugin for Camera {
//!     const NAME: &'static str = "camera";
//!     type Config = ();
//!
//!     fn apply(&self, project: &mut Project, _: &Path, _: &()) -> anyhow::Result<()> {
//!         if let Project::Android(android) = project {
//!             android.app.manifest.element(
//!                 "uses-permission",
//!                 &[("android:name", "android.permission.CAMERA")],
//!             );
//!         }
//!         Ok(())
//!     }
//! }
//!
//! fn main() -> anyhow::Result<()> {
//!     whisker_plugin::run_as_subprocess(Camera)
//! }
//! ```
//!
//! `Cargo.toml` names the binary, under the name of the plugin:
//!
//! ```toml
//! [package.metadata.whisker.plugins.camera]
//! bin = "camera-plugin"
//! ```
//!
//! The binary writes only its answer to stdout, so messages belong on stderr.
//!
//! The sections below are bodies of [`Plugin::apply`].
//!
//! # The Android manifest
//!
//! [`XmlElement::element`](project::XmlElement::element) finds an element, or adds it if
//! there is none:
//!
//! ```
//! # use whisker_plugin::project::*;
//! # fn apply(project: &mut Project) {
//! if let Project::Android(android) = project {
//!     let manifest = &mut android.app.manifest;
//!     manifest
//!         .element("queries", &[])
//!         .element("package", &[("android:name", "com.example.maps")]);
//!
//!     let application = manifest.element("application", &[]);
//!     application
//!         .attributes
//!         .insert("android:largeHeap".into(), "true".into());
//!
//!     let activity = application.element("activity", &[("android:name", ".MainActivity")]);
//!     let mut link = XmlElement::new("intent-filter");
//!     link.element("action", &[("android:name", "android.intent.action.VIEW")]);
//!     link.element("category", &[("android:name", "android.intent.category.DEFAULT")]);
//!     link.element("category", &[("android:name", "android.intent.category.BROWSABLE")]);
//!     link.element("data", &[("android:scheme", "example")]);
//!     activity.children.push(XmlNode::Element(link));
//! }
//! # }
//! # let android = include_str!("project/fixtures/android.json");
//! # apply(&mut serde_json::from_str(android).unwrap());
//! ```
//!
//! `activity.element("intent-filter", &[])` would find the filter that puts the app in the
//! launcher, so the example pushes a new one. The name of the main Activity is
//! `.MainActivity`; any other spelling adds a second Activity.
//!
//! # `Info.plist` and entitlements
//!
//! Several plugins can need the same list, so add to the one that is there:
//!
//! ```
//! # use whisker_plugin::project::*;
//! # fn apply(project: &mut Project) {
//! if let Project::Ios(ios) = project {
//!     let modes = ios
//!         .app
//!         .info_plist
//!         .entry("UIBackgroundModes".into())
//!         .or_insert_with(|| PropertyListValue::Array(vec![]));
//!     let audio = PropertyListValue::String("audio".into());
//!     if let PropertyListValue::Array(modes) = modes
//!         && !modes.contains(&audio)
//!     {
//!         modes.push(audio);
//!     }
//!
//!     ios.app.entitlements.insert(
//!         "aps-environment".into(),
//!         PropertyListValue::String("development".into()),
//!     );
//! }
//! # }
//! # let ios = include_str!("project/fixtures/ios.json");
//! # apply(&mut serde_json::from_str(ios).unwrap());
//! ```
//!
//! # Files
//!
//! `files` has the files of the generated project by their paths in it. A
//! [`ProjectFile`](project::ProjectFile) has the contents, or names a file of the app:
//!
//! ```
//! # use whisker_plugin::project::*;
//! use whisker_plugin::FileEntry;
//!
//! # fn apply(project: &mut Project) -> anyhow::Result<()> {
//! if let Project::Android(android) = project {
//!     android.files.insert(
//!         ProjectPath::new("app/src/main/res/values/example.xml")?,
//!         ProjectFile::Generated {
//!             entry: FileEntry::text("<resources><bool name=\"example\">true</bool></resources>"),
//!         },
//!     );
//!     android.files.insert(
//!         ProjectPath::new("app/google-services.json")?,
//!         ProjectFile::AppFile {
//!             source: ProjectPath::new("google-services.json")?,
//!         },
//!     );
//! }
//! # Ok(())
//! # }
//! # let android = include_str!("project/fixtures/android.json");
//! # apply(&mut serde_json::from_str(android).unwrap()).unwrap();
//! ```
//!
//! Gradle and Xcode find the files in the folders of the standard project, such as `res`. A
//! Swift file also has to be in `sources` of its target.
//!
//! # A widget
//!
//! On iOS and macOS a widget is another target, and the app embeds its product:
//!
//! ```
//! use std::collections::BTreeMap;
//! # use whisker_plugin::project::*;
//! # fn apply(project: &mut Project) -> anyhow::Result<()> {
//! if let Project::Ios(ios) = project {
//!     let source = ProjectPath::new("Widget/Widget.swift")?;
//!     ios.files.insert(
//!         source.clone(),
//!         ProjectFile::AppFile {
//!             source: ProjectPath::new("widget/Widget.swift")?,
//!         },
//!     );
//!
//!     let extension = PropertyListValue::Dict(
//!         [(
//!             "NSExtensionPointIdentifier".into(),
//!             PropertyListValue::String("com.apple.widgetkit-extension".into()),
//!         )]
//!         .into(),
//!     );
//!     let mut build_settings: BTreeMap<_, _> = [
//!         // Xcode adds the other keys that every bundle needs.
//!         ("GENERATE_INFOPLIST_FILE", "YES"),
//!         // It has to start with the ID of the app.
//!         ("PRODUCT_BUNDLE_IDENTIFIER", "com.example.app.widget"),
//!         ("IPHONEOS_DEPLOYMENT_TARGET", "17.0"),
//!         ("SKIP_INSTALL", "YES"),
//!     ]
//!     .map(|(key, value)| (key.into(), AppleBuildSetting::String(value.into())))
//!     .into();
//!     // The versions have to match the app. With `GENERATE_INFOPLIST_FILE`, Xcode takes them
//!     // from these settings and ignores the keys in `info_plist`.
//!     for (setting, key) in [
//!         ("MARKETING_VERSION", "CFBundleShortVersionString"),
//!         ("CURRENT_PROJECT_VERSION", "CFBundleVersion"),
//!     ] {
//!         if let Some(PropertyListValue::String(version)) = ios.app.info_plist.get(key) {
//!             build_settings.insert(setting.into(), AppleBuildSetting::String(version.clone()));
//!         }
//!     }
//!
//!     ios.targets.insert(
//!         "widget".into(),
//!         AppleTarget {
//!             product_name: "ExampleWidget".into(),
//!             product_type: Some("com.apple.product-type.app-extension".into()),
//!             sources: vec![AppleSource {
//!                 path: AppleBuildPath::Project(source),
//!                 platform_filters: vec![],
//!                 compiler_flags: vec![],
//!             }],
//!             info_plist: [("NSExtension".into(), extension)].into(),
//!             build_settings,
//!             ..Default::default()
//!         },
//!     );
//!     ios.app.embeds.push(AppleEmbed {
//!         source: AppleEmbedSource::Target {
//!             target: "widget".into(),
//!         },
//!         destination: ProjectPath::new("PlugIns")?,
//!         platform_filters: vec![],
//!         code_sign_on_copy: false,
//!         remove_headers_on_copy: false,
//!     });
//! }
//! # Ok(())
//! # }
//! # let ios = include_str!("project/fixtures/ios.json");
//! # apply(&mut serde_json::from_str(ios).unwrap()).unwrap();
//! ```
//!
//! The widget is written in SwiftUI. It runs in its own process, without the Rust code of
//! the app. On macOS it also needs the entitlement `com.apple.security.app-sandbox`.
//!
//! On Android a widget is a `receiver` in the manifest, with a Kotlin class and resources in
//! `files`.

#![warn(missing_docs)]

mod file_entry;
mod plugin;
pub mod project;
#[doc(hidden)]
pub mod protocol;

pub use file_entry::FileEntry;
pub use plugin::Plugin;
pub use protocol::run_as_subprocess;

pub use anyhow;
pub use serde_json;
