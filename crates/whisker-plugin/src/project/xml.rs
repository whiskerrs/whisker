//! Structured XML for native manifests and metadata

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// An XML element retaining attributes and ordered mixed content
///
/// Names use qualified spelling, such as `android:name`; namespace declarations
/// are explicit `xmlns` attributes. A renderer escapes values and validates
/// namespace bindings. This model does not parse XML or apply Android's manifest
/// merger rules. Keeping child order allows repeated tags and mixed text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct XmlElement {
    /// Qualified element name, such as `manifest` or `uap:Extension`.
    pub name: String,
    /// Attributes, including namespace declarations when required.
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
    /// Child nodes in document order.
    #[serde(default)]
    pub children: Vec<XmlNode>,
}

impl XmlElement {
    /// Create an empty element with the supplied qualified name
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            attributes: BTreeMap::new(),
            children: Vec::new(),
        }
    }

    /// The first child element with this name and these attributes, added at the end if
    /// there is none
    pub fn element(&mut self, name: &str, attributes: &[(&str, &str)]) -> &mut XmlElement {
        let found = self.children.iter().position(|node| {
            matches!(node, XmlNode::Element(element) if element.name == name
            && attributes.iter().all(|(key, value)| {
                element.attributes.get(*key).is_some_and(|current| current == value)
            }))
        });
        let index = found.unwrap_or_else(|| {
            let mut element = XmlElement::new(name);
            element.attributes = attributes
                .iter()
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect();
            self.children.push(XmlNode::Element(element));
            self.children.len() - 1
        });
        match &mut self.children[index] {
            XmlNode::Element(element) => element,
            XmlNode::Text(_) => unreachable!("the index is of an element"),
        }
    }
}

/// An element or text node within structured XML
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum XmlNode {
    /// A nested element.
    Element(XmlElement),
    /// Text content, escaped by the renderer.
    Text(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_finds_a_child_by_its_attributes_or_adds_it_last() {
        let mut manifest = XmlElement::new("manifest");
        let camera = [("android:name", "android.permission.CAMERA")];
        manifest.element("uses-permission", &camera);
        manifest
            .element("application", &[])
            .element("activity", &[("android:name", ".MainActivity")]);
        manifest
            .element("application", &[])
            .attributes
            .insert("android:label".into(), "Notes".into());
        manifest
            .element("application", &[])
            .element("activity", &[("android:name", ".MainActivity")])
            .attributes
            .insert("android:exported".into(), "true".into());
        manifest.element("uses-permission", &camera);
        manifest.element(
            "uses-permission",
            &[("android:name", "android.permission.INTERNET")],
        );

        let XmlNode::Element(application) = &manifest.children[1] else {
            panic!()
        };
        assert_eq!(manifest.children.len(), 3);
        assert_eq!(application.attributes["android:label"], "Notes");
        assert_eq!(application.children.len(), 1);
    }
}
