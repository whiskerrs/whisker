//! Standard browser Host, document, and Cargo integration declarations.
use super::*;
use std::collections::BTreeMap;
use whisker_plugin::{FileEntry, project::*};

impl WebInputs {
    /// The standard project, before any plugin edits it.
    pub fn project(&self) -> Result<Project> {
        Ok(Project::Web(Box::new(declarations(self)?)))
    }
}
fn element(
    id: &str,
    name: &str,
    attributes: &[(&str, Option<&str>)],
    text: Option<String>,
) -> WebHtmlContribution {
    WebHtmlContribution {
        id: id.into(),
        element: HtmlElement {
            name: name.into(),
            attributes: attributes
                .iter()
                .map(|(k, v)| ((*k).into(), v.map(str::to_owned)))
                .collect(),
            children: text.into_iter().map(HtmlNode::Text).collect(),
        },
    }
}
pub(super) fn declarations(inputs: &WebInputs) -> Result<WebProject> {
    validate(inputs)?;
    let vars = template_vars(inputs);
    let mut head = vec![
        element("charset", "meta", &[("charset", Some("utf-8"))], None),
        element(
            "viewport",
            "meta",
            &[
                ("name", Some("viewport")),
                ("content", Some("width=device-width, initial-scale=1")),
            ],
            None,
        ),
        element(
            "router-base",
            "meta",
            &[
                ("name", Some("whisker-base-path")),
                ("content", Some(&inputs.base_path)),
            ],
            None,
        ),
        element(
            "background",
            "style",
            &[],
            Some(format!(
                "html, body, #whisker-root {{ width: 100%; height: 100%; margin: 0; background: {}; }}",
                inputs.background
            )),
        ),
    ];
    if let Some(url) = &inputs.favicon_data_url {
        head.push(element(
            "favicon",
            "link",
            &[("rel", Some("icon")), ("href", Some(url))],
            None,
        ));
    }
    let mut files = BTreeMap::new();
    for (path, template) in [("Cargo.toml", CARGO_TOML), ("src/lib.rs", LIB_RS)] {
        files.insert(
            ProjectPath::new(path)?,
            ProjectFile::Generated {
                entry: FileEntry::text(render(template, &vars)?),
            },
        );
    }
    let resources = module_glue::add(&mut files, &inputs.typescript_modules)?;
    Ok(WebProject {
        wasm: RustBuild {
            manifest: ProjectPath::new("Cargo.toml")?,
            package: inputs.generated_package.clone(),
            target: inputs.generated_package.replace('-', "_"),
            kind: RustArtifactKind::Cdylib,
            features: vec![],
            default_features: true,
        },
        document: ProjectPath::new("index.html")?,
        generated_artifacts: [
            ("js".into(), ProjectPath::new("whisker_app.js")?),
            ("wasm".into(), ProjectPath::new("whisker_app_bg.wasm")?),
        ]
        .into(),
        title: inputs.app_name.clone(),
        lang: "en".into(),
        base_path: inputs.base_path.clone(),
        head,
        body: vec![
            element("mount", "div", &[("id", Some("whisker-root"))], None),
            element(
                "development-error",
                "pre",
                &[("id", Some("whisker-dev-error")), ("hidden", None)],
                None,
            ),
            element(
                "bootstrap",
                "script",
                &[("type", Some("module"))],
                Some(render(
                    include_str!("../templates/web/bootstrap.js"),
                    &vars,
                )?),
            ),
        ],
        files,
        resources,
        html_attributes: BTreeMap::new(),
        body_before: vec![],
        body_after: vec![],
        manifest: None,
        service_workers: BTreeMap::new(),
        response_headers: vec![],
    })
}
