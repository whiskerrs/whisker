use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::rc::Rc;
use whisker_plugin::project::Project;

/// The plugins that `whisker.rs` names and its own edits, in the order it is written.
///
/// Plugins run in this order, so naming one again moves it to the end. The JSON form has
/// only the plugins, because an edit is a function.
#[derive(Debug, Default, Clone)]
pub struct PluginConfigs(Vec<(String, Step)>);

#[derive(Debug, Clone)]
enum Step {
    Plugin(Value),
    Edit(ProjectEdit),
}

/// A function that `whisker.rs` passed to [`Config::project`](crate::Config::project).
#[derive(Clone)]
pub struct ProjectEdit(Rc<Edit>);

type Edit = dyn Fn(&mut Project) -> anyhow::Result<()>;

impl ProjectEdit {
    pub(crate) fn new(edit: impl Fn(&mut Project) -> anyhow::Result<()> + 'static) -> Self {
        Self(Rc::new(edit))
    }

    /// Runs the function.
    pub fn apply(&self, project: &mut Project) -> anyhow::Result<()> {
        (self.0)(project)
    }
}

impl std::fmt::Debug for ProjectEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProjectEdit")
    }
}

impl PluginConfigs {
    /// Sets the options of a plugin and makes it the last one.
    #[doc(hidden)]
    pub fn insert(&mut self, name: impl Into<String>, config: Value) {
        let name = name.into();
        self.0.retain(|(other, _)| *other != name);
        self.0.push((name, Step::Plugin(config)));
    }

    pub(crate) fn push_edit(&mut self, edit: ProjectEdit) {
        let name = match self.edits().count() {
            0 => "app.project".into(),
            earlier => format!("app.project ({})", earlier + 1),
        };
        self.0.push((name, Step::Edit(edit)));
    }

    /// The options of a plugin.
    #[doc(hidden)]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.plugins()
            .find(|(other, _)| *other == name)
            .map(|(_, config)| config)
    }

    /// The plugins and their options.
    #[doc(hidden)]
    pub fn plugins(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().filter_map(|(name, step)| match step {
            Step::Plugin(config) => Some((name.as_str(), config)),
            Step::Edit(_) => None,
        })
    }

    /// The edits of `whisker.rs`, with the names that messages use for them.
    pub fn edits(&self) -> impl Iterator<Item = (&str, &ProjectEdit)> {
        self.0.iter().filter_map(|(name, step)| match step {
            Step::Edit(edit) => Some((name.as_str(), edit)),
            Step::Plugin(_) => None,
        })
    }

    /// The names of the plugins and edits together, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }
}

impl Serialize for PluginConfigs {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.plugins())
    }
}

impl<'de> Deserialize<'de> for PluginConfigs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = PluginConfigs;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map from plugin names to options")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<PluginConfigs, A::Error> {
                let mut plugins = PluginConfigs::default();
                while let Some((name, config)) = map.next_entry::<String, Value>()? {
                    plugins.insert(name, config);
                }
                Ok(plugins)
            }
        }
        deserializer.deserialize_map(Entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn naming_a_plugin_again_moves_it_to_the_end() {
        let mut plugins = PluginConfigs::default();
        plugins.insert("b", json!(1));
        plugins.insert("a", json!(2));
        plugins.insert("b", json!(3));
        assert_eq!(plugins.names().collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(plugins.get("b"), Some(&json!(3)));
    }

    #[test]
    fn json_keeps_the_order() {
        let mut plugins = PluginConfigs::default();
        for name in ["z", "a", "m"] {
            plugins.insert(name, Value::Null);
        }
        let json = serde_json::to_string(&plugins).unwrap();
        let read: PluginConfigs = serde_json::from_str(&json).unwrap();
        assert_eq!(read.names().collect::<Vec<_>>(), ["z", "a", "m"]);
    }

    #[test]
    fn edits_keep_their_place_between_plugins() {
        let mut plugins = PluginConfigs::default();
        plugins.push_edit(ProjectEdit::new(|_| Ok(())));
        plugins.insert("a", Value::Null);
        plugins.push_edit(ProjectEdit::new(|_| Ok(())));
        assert_eq!(
            plugins.names().collect::<Vec<_>>(),
            ["app.project", "a", "app.project (2)"]
        );
        assert_eq!(serde_json::to_string(&plugins).unwrap(), r#"{"a":null}"#);
    }
}
