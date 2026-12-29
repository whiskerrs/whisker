//! Cloud Storage for Firebase for Whisker on Android and iOS (default app and bucket).
//!
//! ```ignore
//! use whisker_firebase::storage::{SettableMetadata, Storage};
//!
//! let storage = Storage::instance()?;
//! let avatar = storage.reference("users/alice/avatar.png");
//! avatar.put_bytes_with(png, &SettableMetadata::new().content_type("image/png")).await?;
//! let url = avatar.download_url().await?;
//! let bytes = avatar.get_bytes(1024 * 1024).await?;
//! ```
use std::collections::BTreeMap;
use std::path::Path;
use whisker::ModuleError;
use whisker_firebase_core::__private::describe;
use whisker_firebase_core::FirebaseApp;
pub use whisker_firebase_core::{FirebaseError, Result, Timestamp};

const SERVICE: &str = "storage";

#[whisker::module]
struct StorageClient {}

/// A path is relative to the root of the default bucket.
#[whisker::methods(StorageClient)]
trait StorageClientSpec {
    fn new() -> Result<Self, NativeError>;
    fn use_emulator(&self, host: &str, port: i32) -> Result<(), NativeError>;
    async fn put_bytes(
        &self,
        path: &str,
        data: &[u8],
        attributes: Attributes,
    ) -> Result<ObjectInfo, NativeError>;
    async fn put_file(
        &self,
        path: &str,
        file: &str,
        attributes: Attributes,
    ) -> Result<ObjectInfo, NativeError>;
    async fn get_bytes(&self, path: &str, max_size: i64) -> Result<Vec<u8>, NativeError>;
    async fn write_to_file(&self, path: &str, file: &str) -> Result<(), NativeError>;
    async fn download_url(&self, path: &str) -> Result<String, NativeError>;
    async fn get_metadata(&self, path: &str) -> Result<ObjectInfo, NativeError>;
    async fn update_metadata(
        &self,
        path: &str,
        changes: Attributes,
    ) -> Result<ObjectInfo, NativeError>;
    async fn delete(&self, path: &str) -> Result<(), NativeError>;
    async fn list_all(&self, path: &str) -> Result<Listing, NativeError>;
    async fn list(
        &self,
        path: &str,
        max_results: i32,
        page_token: Option<&str>,
    ) -> Result<Listing, NativeError>;
}

#[whisker::data]
struct Attributes {
    content_type: Option<String>,
    cache_control: Option<String>,
    content_disposition: Option<String>,
    content_encoding: Option<String>,
    content_language: Option<String>,
    custom: BTreeMap<String, String>,
}

#[whisker::data]
struct ObjectInfo {
    bucket: Option<String>,
    full_path: Option<String>,
    name: Option<String>,
    size: i64,
    generation: Option<String>,
    md5_hash: Option<String>,
    created_millis: Option<i64>,
    updated_millis: Option<i64>,
    attributes: Attributes,
}

#[whisker::data]
struct Listing {
    items: Vec<String>,
    prefixes: Vec<String>,
    next_page_token: Option<String>,
}

/// An error of the Host. Its code belongs to [`FirebaseError`], or is a number of the SDKs.
#[whisker::data]
#[derive(Clone, Debug)]
struct NativeError {
    code: String,
    message: String,
}

impl From<ModuleError> for NativeError {
    fn from(error: ModuleError) -> Self {
        let (code, message) = describe(error);
        Self { code, message }
    }
}

impl From<NativeError> for FirebaseError {
    fn from(error: NativeError) -> Self {
        normalize(Self::new(SERVICE, error.code, error.message))
    }
}

whisker::runtime_local! {
    static CLIENT: Result<StorageClient, NativeError> = StorageClient::new();
}

/// `Storage` can be sent to another thread, where nothing can reach the Host.
fn client() -> Result<StorageClient, NativeError> {
    match whisker::runtime_dispatcher() {
        Some(_) => CLIENT.with(Clone::clone),
        None => Err(ModuleError::Unavailable.into()),
    }
}

/// Both SDKs report the same numeric codes; map them to the JavaScript SDK's names.
fn normalize(mut error: FirebaseError) -> FirebaseError {
    let code = match error.code.as_str() {
        "-13000" => "unknown",
        "-13010" => "object-not-found",
        "-13011" => "bucket-not-found",
        "-13012" => "project-not-found",
        "-13013" => "quota-exceeded",
        "-13020" => "unauthenticated",
        "-13021" => "unauthorized",
        "-13030" => "retry-limit-exceeded",
        "-13031" => "invalid-checksum",
        "-13032" => "download-size-exceeded",
        "-13040" => "canceled",
        "-13050" => "invalid-argument",
        _ => return error,
    };
    error.code = code.into();
    error
}

/// Cloud Storage for the default app's default bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Storage {
    _private: (),
}

impl Storage {
    /// Initialize the default Firebase app if needed and return its Storage instance.
    /// Fails with `no-default-bucket` when the configuration file has no storage bucket.
    pub fn instance() -> Result<Self> {
        if FirebaseApp::initialize()?.storage_bucket.is_none() {
            return Err(FirebaseError::new(
                SERVICE,
                "no-default-bucket",
                "the Firebase configuration has no storage bucket",
            ));
        }
        Ok(Self { _private: () })
    }

    /// Route Storage to the Storage emulator. Call it before any other Storage operation.
    pub fn use_emulator(&self, host: &str, port: u16) -> Result<()> {
        if port == 0 {
            return Err(FirebaseError::invalid_argument(
                SERVICE,
                "expected a nonzero port",
            ));
        }
        Ok(client()?.use_emulator(host, port.into())?)
    }

    /// The bucket root.
    pub fn root(&self) -> StorageReference {
        StorageReference::new("")
    }

    /// An object or folder by slash-separated path, e.g. `"images/cat.png"`.
    pub fn reference(&self, path: &str) -> StorageReference {
        StorageReference::new(path)
    }
}

/// A location in the bucket. Creating one never contacts the server.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StorageReference {
    path: String,
}

impl StorageReference {
    fn new(path: &str) -> Self {
        Self {
            path: path
                .split('/')
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("/"),
        }
    }

    /// The path from the bucket root, without a leading slash; empty for the root.
    pub fn full_path(&self) -> &str {
        &self.path
    }

    /// The last path segment; empty for the root.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }

    /// `None` for the root.
    pub fn parent(&self) -> Option<StorageReference> {
        if self.path.is_empty() {
            return None;
        }
        Some(StorageReference::new(
            self.path.rsplit_once('/').map_or("", |(parent, _)| parent),
        ))
    }

    pub fn root(&self) -> StorageReference {
        StorageReference::new("")
    }

    pub fn child(&self, path: &str) -> StorageReference {
        StorageReference::new(&format!("{}/{path}", self.path))
    }

    fn object(&self) -> Result<&str> {
        if self.path.is_empty() {
            return Err(FirebaseError::invalid_argument(
                SERVICE,
                "the bucket root is not an object",
            ));
        }
        Ok(&self.path)
    }

    /// Upload data, replacing any existing object. Resolves when the upload completes.
    pub async fn put_bytes(&self, data: &[u8]) -> Result<FullMetadata> {
        self.put_bytes_with(data, &SettableMetadata::new()).await
    }

    pub async fn put_bytes_with(
        &self,
        data: &[u8],
        metadata: &SettableMetadata,
    ) -> Result<FullMetadata> {
        let path = self.object()?;
        Ok(client()?
            .put_bytes(path, data, metadata.into())
            .await?
            .into())
    }

    /// Upload a local file without loading it into memory.
    pub async fn put_file(&self, file: impl AsRef<Path>) -> Result<FullMetadata> {
        self.put_file_with(file, &SettableMetadata::new()).await
    }

    pub async fn put_file_with(
        &self,
        file: impl AsRef<Path>,
        metadata: &SettableMetadata,
    ) -> Result<FullMetadata> {
        let (path, file) = (self.object()?, absolute(file.as_ref())?);
        Ok(client()?
            .put_file(path, file, metadata.into())
            .await?
            .into())
    }

    /// Download the object into memory; fails if it is larger than `max_size` bytes.
    pub async fn get_bytes(&self, max_size: u64) -> Result<Vec<u8>> {
        let max = i64::try_from(max_size).unwrap_or(i64::MAX);
        Ok(client()?.get_bytes(self.object()?, max).await?)
    }

    /// Download the object to a local file, replacing it if it exists.
    pub async fn write_to_file(&self, file: impl AsRef<Path>) -> Result<()> {
        let (path, file) = (self.object()?, absolute(file.as_ref())?);
        Ok(client()?.write_to_file(path, file).await?)
    }

    /// A long-lived HTTPS URL that anyone holding it can use to download the object.
    pub async fn download_url(&self) -> Result<String> {
        Ok(client()?.download_url(self.object()?).await?)
    }

    pub async fn metadata(&self) -> Result<FullMetadata> {
        Ok(client()?.get_metadata(self.object()?).await?.into())
    }

    /// Change the given fields; unset fields are left unchanged.
    pub async fn update_metadata(&self, metadata: &SettableMetadata) -> Result<FullMetadata> {
        let path = self.object()?;
        Ok(client()?
            .update_metadata(path, metadata.into())
            .await?
            .into())
    }

    pub async fn delete(&self) -> Result<()> {
        Ok(client()?.delete(self.object()?).await?)
    }

    /// Every object and folder directly under this reference.
    pub async fn list_all(&self) -> Result<ListResult> {
        Ok(client()?.list_all(&self.path).await?.into())
    }

    /// One page of results; pass the returned `next_page_token` to continue.
    pub async fn list(&self, max_results: u32, page_token: Option<&str>) -> Result<ListResult> {
        if !(1..=1000).contains(&max_results) {
            return Err(FirebaseError::invalid_argument(
                SERVICE,
                "max_results must be between 1 and 1000",
            ));
        }
        let max = max_results as i32;
        let listing = client()?.list(&self.path, max, page_token).await?;
        Ok(listing.into())
    }
}

fn absolute(file: &Path) -> Result<&str> {
    file.to_str()
        .filter(|path| file.is_absolute() && !path.is_empty())
        .ok_or_else(|| {
            FirebaseError::invalid_argument(SERVICE, "expected an absolute UTF-8 file path")
        })
}

/// Object metadata you can set on upload or with [`StorageReference::update_metadata`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SettableMetadata {
    pub content_type: Option<String>,
    pub cache_control: Option<String>,
    pub content_disposition: Option<String>,
    pub content_encoding: Option<String>,
    pub content_language: Option<String>,
    pub custom_metadata: BTreeMap<String, String>,
}

impl SettableMetadata {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn content_type(mut self, value: &str) -> Self {
        self.content_type = Some(value.into());
        self
    }

    pub fn cache_control(mut self, value: &str) -> Self {
        self.cache_control = Some(value.into());
        self
    }

    pub fn content_disposition(mut self, value: &str) -> Self {
        self.content_disposition = Some(value.into());
        self
    }

    pub fn content_encoding(mut self, value: &str) -> Self {
        self.content_encoding = Some(value.into());
        self
    }

    pub fn content_language(mut self, value: &str) -> Self {
        self.content_language = Some(value.into());
        self
    }

    pub fn custom(mut self, key: &str, value: &str) -> Self {
        self.custom_metadata.insert(key.into(), value.into());
        self
    }
}

impl From<&SettableMetadata> for Attributes {
    fn from(metadata: &SettableMetadata) -> Self {
        let metadata = metadata.clone();
        Self {
            content_type: metadata.content_type,
            cache_control: metadata.cache_control,
            content_disposition: metadata.content_disposition,
            content_encoding: metadata.content_encoding,
            content_language: metadata.content_language,
            custom: metadata.custom_metadata,
        }
    }
}

/// Metadata of a stored object.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FullMetadata {
    pub bucket: String,
    pub full_path: String,
    pub name: String,
    pub size: u64,
    pub generation: Option<String>,
    pub md5_hash: Option<String>,
    pub time_created: Option<Timestamp>,
    pub updated: Option<Timestamp>,
    pub settable: SettableMetadata,
}

impl From<ObjectInfo> for FullMetadata {
    fn from(info: ObjectInfo) -> Self {
        let time = |millis: Option<i64>| Timestamp::from_millis(millis?).ok();
        Self {
            bucket: info.bucket.unwrap_or_default(),
            full_path: info.full_path.unwrap_or_default(),
            name: info.name.unwrap_or_default(),
            size: info.size.try_into().unwrap_or(0),
            generation: info.generation,
            md5_hash: info.md5_hash,
            time_created: time(info.created_millis),
            updated: time(info.updated_millis),
            settable: SettableMetadata {
                content_type: info.attributes.content_type,
                cache_control: info.attributes.cache_control,
                content_disposition: info.attributes.content_disposition,
                content_encoding: info.attributes.content_encoding,
                content_language: info.attributes.content_language,
                custom_metadata: info.attributes.custom,
            },
        }
    }
}

/// Objects (`items`) and folders (`prefixes`) under a reference.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListResult {
    pub items: Vec<StorageReference>,
    pub prefixes: Vec<StorageReference>,
    pub next_page_token: Option<String>,
}

impl From<Listing> for ListResult {
    fn from(listing: Listing) -> Self {
        let references = |paths: Vec<String>| {
            let paths = paths.iter();
            paths.map(|path| StorageReference::new(path)).collect()
        };
        Self {
            items: references(listing.items),
            prefixes: references(listing.prefixes),
            next_page_token: listing.next_page_token,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeStorage;

    impl StorageClientSpec for FakeStorage {
        fn new(_: whisker::ModuleContext<StorageClient>) -> Result<Self, NativeError> {
            Ok(Self)
        }
        fn use_emulator(&self, _: &str, _: i32) -> Result<(), NativeError> {
            Ok(())
        }
        async fn put_bytes(
            &self,
            path: &str,
            data: &[u8],
            attributes: Attributes,
        ) -> Result<ObjectInfo, NativeError> {
            Ok(ObjectInfo {
                bucket: Some("demo".into()),
                full_path: Some(path.into()),
                name: None,
                size: data.len() as i64,
                generation: None,
                md5_hash: None,
                created_millis: Some(1500),
                updated_millis: None,
                attributes,
            })
        }
        async fn put_file(
            &self,
            _: &str,
            _: &str,
            _: Attributes,
        ) -> Result<ObjectInfo, NativeError> {
            unreachable!()
        }
        async fn get_bytes(&self, _: &str, max_size: i64) -> Result<Vec<u8>, NativeError> {
            assert_eq!(max_size, i64::MAX);
            Err(NativeError {
                code: "-13010".into(),
                message: "gone".into(),
            })
        }
        async fn write_to_file(&self, _: &str, _: &str) -> Result<(), NativeError> {
            unreachable!()
        }
        async fn download_url(&self, _: &str) -> Result<String, NativeError> {
            unreachable!()
        }
        async fn get_metadata(&self, _: &str) -> Result<ObjectInfo, NativeError> {
            unreachable!()
        }
        async fn update_metadata(&self, _: &str, _: Attributes) -> Result<ObjectInfo, NativeError> {
            unreachable!()
        }
        async fn delete(&self, _: &str) -> Result<(), NativeError> {
            unreachable!()
        }
        async fn list_all(&self, path: &str) -> Result<Listing, NativeError> {
            assert_eq!(path, "");
            Ok(Listing {
                items: vec!["a.txt".into()],
                prefixes: vec!["b/".into()],
                next_page_token: None,
            })
        }
        async fn list(&self, _: &str, _: i32, _: Option<&str>) -> Result<Listing, NativeError> {
            unreachable!()
        }
    }

    #[whisker::test]
    async fn the_host_answers_become_public_types() {
        whisker::test::set_host::<StorageClient, FakeStorage>();
        let storage = Storage { _private: () };
        let object = storage.reference("a.txt");
        let settable = SettableMetadata::new().custom("k", "v").cache_control("x");
        let metadata = object.put_bytes_with(&[1, 2], &settable).await.unwrap();
        assert_eq!((metadata.size, metadata.full_path.as_str()), (2, "a.txt"));
        assert_eq!(metadata.settable, settable);
        assert_eq!(metadata.time_created.unwrap().to_millis(), 1500);
        assert_eq!((metadata.updated, metadata.name), (None, String::new()));
        let error = object.get_bytes(u64::MAX).await.unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("object-not-found", "gone")
        );
        let listing = storage.root().list_all().await.unwrap();
        assert_eq!(listing.items, [object]);
        assert_eq!(listing.prefixes, [storage.reference("b")]);
    }

    #[whisker::test]
    async fn requests_are_checked_before_the_host_sees_them() {
        let storage = Storage { _private: () };
        let object = storage.reference("a.txt");
        let code = |error: FirebaseError| error.code;
        let invalid = "invalid-argument";
        assert_eq!(code(storage.use_emulator("h", 0).unwrap_err()), invalid);
        assert_eq!(
            code(storage.root().put_bytes(&[]).await.unwrap_err()),
            invalid
        );
        assert_eq!(
            code(object.put_file("relative").await.unwrap_err()),
            invalid
        );
        assert_eq!(code(object.list(1001, None).await.unwrap_err()), invalid);
        assert_eq!(
            code(object.delete().await.unwrap_err()),
            "unsupported-platform"
        );
    }

    #[test]
    fn references_normalize_paths() {
        let storage = Storage { _private: () };
        let photo = storage.reference("/users//alice/photo.png/");
        assert_eq!(photo.full_path(), "users/alice/photo.png");
        assert_eq!(photo.name(), "photo.png");
        assert_eq!(photo.parent().unwrap().full_path(), "users/alice");
        assert_eq!(storage.root().child("a").child("b/c").full_path(), "a/b/c");
        assert!(storage.root().parent().is_none());
        assert!(storage.root().object().is_err());
        assert_eq!(
            normalize(FirebaseError::new(SERVICE, "-13010", "")).code,
            "object-not-found"
        );
    }
}
