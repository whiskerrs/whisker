//! Linux and Windows: the system's default browser.

use whisker::{ModuleContext, ModuleError};

use super::WebBrowserSpec;

pub struct WebBrowser;

impl WebBrowserSpec for WebBrowser {
    fn new(_: ModuleContext<super::WebBrowser>) -> Result<Self, ModuleError> {
        Ok(Self)
    }

    async fn open(&self, url: &str) -> Result<(), ModuleError> {
        open::that_detached(url).map_err(|error| ModuleError::Host {
            message: error.to_string(),
        })
    }

    async fn authenticate(&self, _: &str, _: &str, _: bool) -> Result<Option<String>, ModuleError> {
        Err(ModuleError::Unavailable)
    }
}
