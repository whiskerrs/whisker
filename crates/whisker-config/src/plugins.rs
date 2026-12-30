use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Options of the plugins that `whisker.rs` names, in the order it names them.
///
/// Plugins run in this order, so naming one again moves it to the end.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PluginConfigs(Vec<(String, Value)>);

impl PluginConfigs {
    /// Sets the options of a plugin and makes it the last one.
    pub fn insert(&mut self, name: impl Into<String>, config: Value) {
        let name = name.into();
        self.retain(|other| other != name);
        self.0.push((name, config));
    }

    /// The options of a plugin.
    pub fn get(&self, name: &str) -> Option<&Value> {
        let entry = self.0.iter().find(|(other, _)| other == name)?;
        Some(&entry.1)
    }

    /// The plugin names in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }

    /// Keeps the plugins whose name `keep` accepts.
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.0.retain(|(name, _)| keep(name));
    }
}

impl Serialize for PluginConfigs {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(name, config)| (name, config)))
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
        assert_eq!(
            serde_json::from_str::<PluginConfigs>(&json).unwrap(),
            plugins
        );
    }
}
