use std::collections::BTreeMap;

use whisker::ModuleError;
use whisker::runtime::module::PlatformModule;
use whisker::runtime::value::WhiskerValue;
use whisker::task::spawn_local;

/// Loads images into the cache before an [`Image`](crate::Image) shows them.
///
/// It returns at once, and a failure is only reported by the `Image` that shows the image later.
/// Pass the same `headers` as to the `Image`, because the cache keeps the answers apart.
pub fn prefetch(urls: Vec<String>, headers: BTreeMap<String, String>) {
    if cfg!(target_os = "windows") {
        // An object cannot be written in C++.
        spawn_local(prefetch_on_windows(urls, headers));
    } else if let Some(prefetcher) = PREFETCHER.with(|prefetcher| *prefetcher) {
        prefetcher.prefetch(urls, headers);
    }
}

async fn prefetch_on_windows(urls: Vec<String>, headers: BTreeMap<String, String>) {
    let urls = urls.into_iter().map(WhiskerValue::String).collect();
    let headers = headers
        .into_iter()
        .map(|(name, value)| (name, WhiskerValue::String(value)));
    let arguments = vec![WhiskerValue::Array(urls), WhiskerValue::map(headers)];
    let _ = PlatformModule::named("whisker-image:Image")
        .invoke_async("prefetch", arguments)
        .await;
}

#[whisker::module]
pub struct Prefetcher {}

#[whisker::methods(Prefetcher)]
pub trait PrefetcherSpec {
    fn new() -> Result<Self, ModuleError>;
    fn prefetch(&self, urls: Vec<String>, headers: BTreeMap<String, String>);
}

whisker::runtime_local! {
    static PREFETCHER: Option<Prefetcher> = Prefetcher::new().ok();
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use std::cell::RefCell;

    use whisker::ModuleContext;

    use super::*;

    type Call = (Vec<String>, BTreeMap<String, String>);

    #[derive(Default)]
    struct Fake(RefCell<Vec<Call>>);

    impl PrefetcherSpec for Fake {
        fn new(_: ModuleContext<Prefetcher>) -> Result<Self, ModuleError> {
            Ok(Self::default())
        }

        fn prefetch(&self, urls: Vec<String>, headers: BTreeMap<String, String>) {
            self.0.borrow_mut().push((urls, headers));
        }
    }

    #[whisker::test]
    async fn one_object_receives_every_call() {
        let hosts = whisker::test::set_host::<Prefetcher, Fake>();
        let headers = BTreeMap::from([("Referer".to_owned(), "https://example.com/".to_owned())]);
        prefetch(vec!["a".into(), "b".into()], headers.clone());
        prefetch(vec![], BTreeMap::new());
        let hosts = hosts.alive();
        assert_eq!(hosts.len(), 1);
        assert_eq!(
            *hosts[0].0.borrow(),
            [
                (vec!["a".to_owned(), "b".to_owned()], headers),
                (vec![], BTreeMap::new())
            ]
        );
    }

    #[whisker::test]
    async fn does_nothing_without_an_implementation() {
        prefetch(vec!["a".into()], BTreeMap::new());
    }
}
