//! Reports values of one plugin that a later plugin changed or removed.

use crate::Overwrite;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use whisker_plugin::project::Project;

type Path = Vec<String>;
type Leaves = BTreeMap<Path, Value>;

/// The plugin that last wrote each value. Values of the standard project have none.
pub(crate) struct Writers {
    leaves: Leaves,
    writers: BTreeMap<Path, String>,
    overwrites: Vec<Overwrite>,
}

impl Writers {
    pub(crate) fn new(project: &Project) -> serde_json::Result<Self> {
        Ok(Self {
            leaves: leaves(project)?,
            writers: BTreeMap::new(),
            overwrites: Vec::new(),
        })
    }

    pub(crate) fn record(&mut self, plugin: &str, project: &Project) -> serde_json::Result<()> {
        let next = leaves(project)?;
        let mut reported = BTreeSet::new();
        for (path, value) in &self.leaves {
            if next.get(path) == Some(value) {
                continue;
            }
            let Some(writer) = self.writers.remove(path) else {
                continue;
            };
            let path = replaced_part(path, &self.leaves, &next).join(".");
            if reported.insert((path.clone(), writer.clone())) {
                self.overwrites.push(Overwrite {
                    path,
                    written_by: writer,
                    overwritten_by: plugin.into(),
                });
            }
        }
        for (path, value) in &next {
            if self.leaves.get(path) != Some(value) {
                self.writers.insert(path.clone(), plugin.into());
            }
        }
        self.leaves = next;
        Ok(())
    }

    pub(crate) fn finish(self) -> Vec<Overwrite> {
        self.overwrites
    }
}

/// `path`, or the outermost value around it that is gone or of another kind in `next`.
/// A gone value that held only one other value gives way to that value.
fn replaced_part<'a>(path: &'a [String], previous: &Leaves, next: &Leaves) -> &'a [String] {
    let gone = |prefix: &[String]| {
        !next
            .range(prefix.to_vec()..)
            .next()
            .is_some_and(|(path, _)| path.starts_with(prefix))
    };
    let held_several = |prefix: &[String]| {
        previous
            .range(prefix.to_vec()..)
            .take_while(|(other, _)| other.starts_with(prefix))
            .any(|(other, _)| other.get(prefix.len()) != path.get(prefix.len()))
    };
    let other_kind = |prefix: &[String]| {
        let kind = [prefix, &["kind".to_owned()]].concat();
        previous.get(&kind) != next.get(&kind)
    };
    (1..path.len())
        .map(|length| &path[..length])
        .find(|prefix| gone(prefix) && held_several(prefix) || other_kind(prefix))
        .unwrap_or(path)
}

fn leaves(project: &Project) -> serde_json::Result<Leaves> {
    let mut out = Leaves::new();
    collect(
        Path::new(),
        &serde_json::to_value(project)?["project"],
        &mut out,
    );
    Ok(out)
}

fn collect(path: Path, value: &Value, out: &mut Leaves) {
    let child = |key: &str| {
        let mut path = path.clone();
        path.push(key.to_owned());
        path
    };
    match value {
        Value::Object(fields) => match tagged_content(value) {
            Some(content) if content.is_object() || content.is_array() => {
                collect(path, content, out);
            }
            Some(_) => {
                out.insert(path, value.clone());
            }
            None => {
                for (key, value) in fields {
                    collect(child(key), value, out);
                }
            }
        },
        Value::Array(items) if items.iter().any(Value::is_number) => {
            out.insert(path, value.clone());
        }
        Value::Array(items) => {
            let mut seen = BTreeMap::<String, usize>::new();
            for item in items {
                let mut key = identity(item);
                let count = seen.entry(key.clone()).or_default();
                *count += 1;
                if *count > 1 {
                    key = format!("{key}#{count}");
                }
                let path = child(&key);
                match xml_element(item) {
                    Some(element) => {
                        out.insert(path.clone(), Value::Null);
                        let mut attributes = path.clone();
                        attributes.push("attributes".into());
                        collect(attributes, &element["attributes"], out);
                        collect(path, &element["children"], out);
                    }
                    None if item.is_object() && has_name(item) => collect(path, item, out),
                    None => {
                        out.insert(path, item.clone());
                    }
                }
            }
        }
        Value::Null => {}
        _ => {
            out.insert(path, value.clone());
        }
    }
}

/// The content of an enum value written as a tag beside its content.
fn tagged_content(value: &Value) -> Option<&Value> {
    let fields = value.as_object()?;
    (fields.len() == 2 && (fields.contains_key("kind") || fields.contains_key("type")))
        .then(|| fields.get("value").or_else(|| fields.get("config")))?
}

fn xml_element(item: &Value) -> Option<&Value> {
    let element = tagged_content(item)?;
    (element.get("attributes").is_some() && element.get("children").is_some()).then_some(element)
}

fn has_name(item: &Value) -> bool {
    item["id"].is_string() || item["name"].is_string()
}

/// What tells one entry of a list from the others, so that its position does not matter.
fn identity(item: &Value) -> String {
    if let Some(element) = xml_element(item) {
        let name = element["name"].as_str().unwrap_or_default();
        return match element["attributes"]["android:name"].as_str() {
            Some(id) => format!("<{name} {id}>"),
            None => format!("<{name}>"),
        };
    }
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        value => value.to_string(),
    };
    match tagged_content(item) {
        Some(content) => text(content),
        None => text(
            ["id", "name"]
                .iter()
                .map(|key| &item[*key])
                .find(|value| value.is_string())
                .unwrap_or(item),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whisker_plugin::project::*;

    fn fixture(source: &str) -> Project {
        serde_json::from_str(source).unwrap()
    }

    type Edit = fn(&mut Project);

    fn run(mut project: Project, edits: &[(&str, Edit)]) -> Vec<String> {
        let mut writers = Writers::new(&project).unwrap();
        for (plugin, edit) in edits {
            edit(&mut project);
            writers.record(plugin, &project).unwrap();
        }
        writers.finish().iter().map(ToString::to_string).collect()
    }

    fn app(project: &mut Project) -> &mut AppleTarget {
        let Project::Ios(ios) = project else {
            unreachable!()
        };
        &mut ios.app
    }

    fn script(name: &str) -> AppleBuildScript {
        serde_json::from_value(serde_json::json!({
            "name": name, "position": "before_sources", "shell": "/bin/sh", "script": name,
        }))
        .unwrap()
    }

    #[test]
    fn fields_and_list_entries_of_one_target_belong_to_their_own_plugins() {
        let project = fixture(include_str!(
            "../../whisker-plugin/src/project/fixtures/ios.json"
        ));
        let reports = run(
            project,
            &[
                ("a", |p| {
                    let app = app(p);
                    app.scripts.push(script("one"));
                    app.info_plist
                        .insert("Key".into(), PropertyListValue::Boolean(true));
                }),
                ("b", |p| {
                    let app = app(p);
                    app.scripts.insert(0, script("two"));
                    app.build_settings
                        .insert("Key".into(), AppleBuildSetting::String("b".into()));
                }),
            ],
        );
        assert!(reports.is_empty(), "{reports:?}");
    }

    #[test]
    fn a_changed_or_removed_value_names_both_plugins() {
        let project = fixture(include_str!(
            "../../whisker-plugin/src/project/fixtures/ios.json"
        ));
        let reports = run(
            project,
            &[
                ("a", |p| {
                    let app = app(p);
                    app.scripts.push(script("one"));
                    app.info_plist
                        .insert("Key".into(), PropertyListValue::Boolean(true));
                }),
                ("b", |p| {
                    let app = app(p);
                    app.scripts.retain(|script| script.name != "one");
                    app.info_plist
                        .insert("Key".into(), PropertyListValue::Boolean(false));
                }),
            ],
        );
        assert_eq!(
            reports,
            [
                "`b` overwrote app.info_plist.Key of `a`",
                "`b` overwrote app.scripts.one of `a`",
            ]
        );
    }

    #[test]
    fn a_removed_target_is_one_report_and_a_shared_list_is_none() {
        let project = fixture(include_str!(
            "../../whisker-plugin/src/project/fixtures/macos.json"
        ));
        fn macos(project: &mut Project) -> &mut AppleProject {
            let Project::Macos(macos) = project else {
                unreachable!()
            };
            macos
        }
        fn add_feature(project: &mut Project, feature: &str) {
            let rust = macos(project).app.rust.as_mut().unwrap();
            rust.features.push(feature.into());
        }
        let reports = run(
            project,
            &[
                ("a", |p| {
                    let target = macos(p).app.clone();
                    macos(p).targets.insert("helper".into(), target);
                    add_feature(p, "a");
                }),
                ("b", |p| {
                    macos(p).targets.remove("helper");
                    add_feature(p, "b");
                }),
            ],
        );
        assert_eq!(reports, ["`b` overwrote targets.helper of `a`"]);
    }

    #[test]
    fn manifest_attributes_are_reported_by_element() {
        let project = fixture(include_str!(
            "../../whisker-plugin/src/project/fixtures/android.json"
        ));
        fn set(project: &mut Project, name: &str, value: &str) {
            let Project::Android(android) = project else {
                unreachable!()
            };
            let application = android.app.manifest.element("application", &[]);
            application
                .element("meta-data", &[("android:name", name)])
                .attributes
                .insert("android:value".into(), value.into());
        }
        let reports = run(
            project,
            &[
                ("a", |p| set(p, "shared", "1")),
                ("b", |p| set(p, "other", "1")),
                ("c", |p| set(p, "shared", "2")),
            ],
        );
        assert_eq!(reports.len(), 1, "{reports:?}");
        assert!(reports[0].contains("<meta-data shared>"), "{reports:?}");
        assert!(reports[0].contains("`a`") && reports[0].contains("`c`"));
    }
}
