//! What crosses to Kotlin and Swift.
use crate::batch::WriteOp;
use crate::query::{Cursor, Query, Target};
use crate::reference::validate_document_path;
use crate::snapshot::{
    DocumentChange, DocumentChangeType, DocumentSnapshot, QuerySnapshot, SnapshotMetadata,
    SnapshotOptions,
};
use crate::{
    DocumentReference, FilterOp, FirebaseError, GeoPoint, ListenerRegistration, Map, Result, Value,
};
use std::collections::BTreeMap;
use std::rc::Rc;
use whisker::{ModuleError, Owner, RwSignal, Shared};
use whisker_firebase_core::__private::{describe, registration};
use whisker_firebase_core::Timestamp;

const SERVICE: &str = "firestore";

type HostResult<T> = std::result::Result<T, NativeError>;

/// Where a one-time read gets its data.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Source {
    /// The server when reachable, otherwise the local cache.
    #[default]
    Default,
    /// The server only; fails with `unavailable` when offline.
    Server,
    /// The local cache only; fails with `unavailable` if the document is not cached.
    Cache,
}

#[whisker::module]
struct FirestoreClient {}

#[whisker::methods(FirestoreClient)]
trait FirestoreClientSpec {
    fn new() -> Result<Self, NativeError>;
    fn use_emulator(&self, host: &str, port: i32) -> Result<(), NativeError>;
    fn new_document_id(&self, collection: &str) -> Result<String, NativeError>;
    async fn get_document(&self, path: &str, source: ReadFrom)
    -> Result<DocumentData, NativeError>;
    async fn get_query(&self, query: QuerySpec, source: ReadFrom)
    -> Result<QueryData, NativeError>;
    async fn count(&self, query: QuerySpec) -> Result<i64, NativeError>;
    async fn commit(&self, writes: Vec<WriteOp>) -> Result<(), NativeError>;
}

/// Listens until it ends.
#[whisker::module]
pub(crate) struct DocumentListener {
    callback: RwSignal<Callback<DocumentSnapshot>>,
}

#[whisker::methods(DocumentListener)]
pub(crate) trait DocumentListenerSpec {
    fn new(path: &str, include_metadata_changes: bool) -> Result<Self, NativeError>;
}

#[whisker::handlers]
impl DocumentListener {
    fn on_change(&self, document: DocumentData) {
        call(self.callback, document.try_into());
    }

    fn on_error(&self, error: NativeError) {
        call(self.callback, Err(error.into()));
    }
}

/// Listens until it ends.
#[whisker::module]
struct QueryListener {
    callback: RwSignal<Callback<QuerySnapshot>>,
}

#[whisker::methods(QueryListener)]
trait QueryListenerSpec {
    fn new(query: QuerySpec, include_metadata_changes: bool) -> Result<Self, NativeError>;
}

#[whisker::handlers]
impl QueryListener {
    fn on_change(&self, results: QueryData) {
        call(self.callback, results.try_into());
    }

    fn on_error(&self, error: NativeError) {
        call(self.callback, Err(error.into()));
    }
}

/// An error of the Host. Its code belongs to [`FirebaseError`].
#[whisker::data]
#[derive(Clone, Debug)]
pub(crate) struct NativeError {
    code: String,
    message: String,
}

#[whisker::data]
enum ReadFrom {
    ServerOrCache,
    Server,
    Cache,
}

/// A value of a document, or a change that a write makes to one.
#[whisker::data]
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FieldData {
    Null,
    Bool(bool),
    Integer(i64),
    Double(f64),
    String(String),
    Bytes(Vec<u8>),
    Timestamp { seconds: i64, nanoseconds: i32 },
    GeoPoint { latitude: f64, longitude: f64 },
    Reference(String),
    Array(Vec<FieldData>),
    Map(BTreeMap<String, FieldData>),
    ServerTimestamp,
    Delete,
    IncrementInteger(i64),
    IncrementDouble(f64),
    ArrayUnion(Vec<FieldData>),
    ArrayRemove(Vec<FieldData>),
}

#[whisker::data]
pub(crate) struct DocumentData {
    pub path: String,
    /// `None` for a missing document.
    pub fields: Option<BTreeMap<String, FieldData>>,
    pub from_cache: bool,
    pub has_pending_writes: bool,
}

#[whisker::data]
struct QueryData {
    documents: Vec<DocumentData>,
    changes: Vec<ChangeData>,
    from_cache: bool,
    has_pending_writes: bool,
}

#[whisker::data]
enum ChangeKind {
    Added,
    Modified,
    Removed,
}

#[whisker::data]
struct ChangeData {
    kind: ChangeKind,
    old_index: Option<i32>,
    new_index: Option<i32>,
    document: DocumentData,
}

#[whisker::data]
struct QuerySpec {
    /// The path of a collection, or the ID of a group.
    collection: String,
    is_group: bool,
    filters: Vec<FilterSpec>,
    order_by: Vec<OrderSpec>,
    limit: Option<LimitSpec>,
    start: Option<CursorSpec>,
    end: Option<CursorSpec>,
}

#[whisker::data]
enum Comparison {
    Equal,
    NotEqual,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
    ArrayContains,
    ArrayContainsAny,
    In,
    NotIn,
}

#[whisker::data]
struct FilterSpec {
    field: String,
    comparison: Comparison,
    value: FieldData,
}

#[whisker::data]
struct OrderSpec {
    field: String,
    descending: bool,
}

#[whisker::data]
struct LimitSpec {
    count: i64,
    from_end: bool,
}

#[whisker::data]
struct CursorSpec {
    values: Vec<FieldData>,
    inclusive: bool,
}

whisker::runtime_local! {
    static CLIENT: HostResult<FirestoreClient> = FirestoreClient::new();
}

/// `Firestore` can be sent to another thread, where nothing can reach the Host.
fn client() -> HostResult<FirestoreClient> {
    match whisker::runtime_dispatcher() {
        Some(_) => CLIENT.with(Clone::clone),
        None => Err(ModuleError::Unavailable.into()),
    }
}

pub(crate) fn use_emulator(host: &str, port: u16) -> Result<()> {
    Ok(client()?.use_emulator(host, port.into())?)
}

pub(crate) fn new_document_id(collection: &str) -> Result<String> {
    Ok(client()?.new_document_id(collection)?)
}

pub(crate) async fn get_document(path: &str, source: Source) -> Result<DocumentSnapshot> {
    let document = client()?.get_document(path, source.into()).await?;
    document.try_into()
}

pub(crate) async fn get_query(query: &Query, source: Source) -> Result<QuerySnapshot> {
    let results = client()?
        .get_query(query.try_into()?, source.into())
        .await?;
    results.try_into()
}

pub(crate) async fn count(query: &Query) -> Result<u64> {
    let count = client()?.count(query.try_into()?).await?;
    u64::try_from(count).map_err(|_| response("expected a count"))
}

/// The writes must be valid.
pub(crate) async fn commit(writes: Vec<WriteOp>) -> Result<()> {
    Ok(client()?.commit(writes).await?)
}

pub(crate) fn listen_document(
    path: &str,
    options: SnapshotOptions,
    callback: impl Fn(Result<DocumentSnapshot>) + 'static,
) -> Result<ListenerRegistration> {
    listen(|| {
        let listener = DocumentListener::new(path, options.include_metadata_changes)?;
        listener.callback.set(Callback(Some(Rc::new(callback))));
        Ok(listener.shared())
    })
}

pub(crate) fn listen_query(
    query: &Query,
    options: SnapshotOptions,
    callback: impl Fn(Result<QuerySnapshot>) + 'static,
) -> Result<ListenerRegistration> {
    let query = query.try_into()?;
    listen(|| {
        let listener = QueryListener::new(query, options.include_metadata_changes)?;
        listener.callback.set(Callback(Some(Rc::new(callback))));
        Ok(listener.shared())
    })
}

/// Only the registration keeps the listener. The component that calls this can go away.
fn listen<T: Copy + 'static>(
    start: impl FnOnce() -> HostResult<Shared<T>>,
) -> Result<ListenerRegistration> {
    if whisker::runtime_dispatcher().is_none() {
        return Err(NativeError::from(ModuleError::Unavailable).into());
    }
    let creator = Owner::detached_root();
    let listener = creator.with(start);
    creator.dispose();
    Ok(registration(listener?))
}

struct Callback<T>(Option<Rc<dyn Fn(Result<T>)>>);

impl<T> Default for Callback<T> {
    fn default() -> Self {
        Self(None)
    }
}

fn call<T: 'static>(callback: RwSignal<Callback<T>>, snapshot: Result<T>) {
    // The callback can drop its registration, which frees the signal.
    if let Some(callback) = callback.with_untracked(|callback| callback.0.clone()) {
        callback(snapshot);
    }
}

impl From<ModuleError> for NativeError {
    fn from(error: ModuleError) -> Self {
        let (code, message) = describe(error);
        Self { code, message }
    }
}

impl From<NativeError> for FirebaseError {
    fn from(error: NativeError) -> Self {
        Self::new(SERVICE, error.code, error.message)
    }
}

fn response(message: &str) -> FirebaseError {
    FirebaseError::invalid_response(SERVICE, message)
}

impl FieldData {
    /// Stored data only; `None` if a transform is present.
    pub(crate) fn into_value(self) -> Option<Value> {
        Some(match self {
            FieldData::Null => Value::Null,
            FieldData::Bool(v) => Value::Bool(v),
            FieldData::Integer(v) => Value::Integer(v),
            FieldData::Double(v) => Value::Double(v),
            FieldData::String(v) => Value::String(v),
            FieldData::Bytes(v) => Value::Bytes(v.into()),
            FieldData::Timestamp {
                seconds,
                nanoseconds,
            } => Value::Timestamp(Timestamp::new(seconds, nanoseconds.try_into().ok()?).ok()?),
            FieldData::GeoPoint {
                latitude,
                longitude,
            } => Value::GeoPoint(GeoPoint::new(latitude, longitude)),
            FieldData::Reference(v) => Value::Reference(DocumentReference::new(v)),
            FieldData::Array(v) => {
                Value::Array(v.into_iter().map(Self::into_value).collect::<Option<_>>()?)
            }
            FieldData::Map(v) => Value::Map(into_map(v)?),
            FieldData::ServerTimestamp
            | FieldData::Delete
            | FieldData::IncrementInteger(_)
            | FieldData::IncrementDouble(_)
            | FieldData::ArrayUnion(_)
            | FieldData::ArrayRemove(_) => return None,
        })
    }

    pub(crate) fn is_transform(&self) -> bool {
        matches!(
            self,
            FieldData::ServerTimestamp
                | FieldData::Delete
                | FieldData::IncrementInteger(_)
                | FieldData::IncrementDouble(_)
                | FieldData::ArrayUnion(_)
                | FieldData::ArrayRemove(_)
        )
    }

    pub(crate) fn contains_transform(&self) -> bool {
        match self {
            FieldData::Array(values) => values.iter().any(Self::contains_transform),
            FieldData::Map(fields) => fields.values().any(Self::contains_transform),
            _ => self.is_transform(),
        }
    }

    /// The SDKs stop the app for some values that are not valid.
    pub(crate) fn validate(&self) -> Result<()> {
        match self {
            FieldData::Reference(path) => validate_document_path(path),
            FieldData::GeoPoint {
                latitude,
                longitude,
            } if !GeoPoint::new(*latitude, *longitude).is_valid() => {
                Err(FirebaseError::invalid_argument(
                    SERVICE,
                    "latitude must be within ±90 and longitude within ±180",
                ))
            }
            FieldData::Array(values)
            | FieldData::ArrayUnion(values)
            | FieldData::ArrayRemove(values) => values.iter().try_for_each(Self::validate),
            FieldData::Map(fields) => validate_fields(fields),
            _ => Ok(()),
        }
    }
}

pub(crate) fn validate_fields(fields: &BTreeMap<String, FieldData>) -> Result<()> {
    fields.iter().try_for_each(|(key, value)| {
        if key.is_empty()
            || key.len() > 1500
            || (key.len() >= 4 && key.starts_with("__") && key.ends_with("__"))
        {
            return Err(FirebaseError::invalid_argument(
                SERVICE,
                format!("`{key}` is not a valid field name"),
            ));
        }
        value.validate()
    })
}

fn into_map(fields: BTreeMap<String, FieldData>) -> Option<Map> {
    let fields = fields.into_iter();
    fields.map(|(k, v)| Some((k, v.into_value()?))).collect()
}

impl From<Timestamp> for FieldData {
    fn from(time: Timestamp) -> Self {
        FieldData::Timestamp {
            seconds: time.seconds(),
            // Below one billion.
            nanoseconds: time.nanoseconds() as i32,
        }
    }
}

impl From<GeoPoint> for FieldData {
    fn from(point: GeoPoint) -> Self {
        FieldData::GeoPoint {
            latitude: point.latitude,
            longitude: point.longitude,
        }
    }
}

impl From<Value> for FieldData {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => FieldData::Null,
            Value::Bool(v) => FieldData::Bool(v),
            Value::Integer(v) => FieldData::Integer(v),
            Value::Double(v) => FieldData::Double(v),
            Value::String(v) => FieldData::String(v),
            Value::Bytes(v) => FieldData::Bytes(v.0),
            Value::Timestamp(v) => v.into(),
            Value::GeoPoint(v) => v.into(),
            Value::Reference(v) => FieldData::Reference(v.path().into()),
            Value::Array(v) => FieldData::Array(v.into_iter().map(Into::into).collect()),
            Value::Map(v) => FieldData::Map(v.into_iter().map(|(k, v)| (k, v.into())).collect()),
        }
    }
}

impl TryFrom<DocumentData> for DocumentSnapshot {
    type Error = FirebaseError;

    fn try_from(document: DocumentData) -> Result<Self> {
        let fields = document.fields.map(|fields| {
            into_map(fields).ok_or_else(|| response("a document has a value that cannot be stored"))
        });
        Ok(Self {
            reference: DocumentReference::new(document.path),
            fields: fields.transpose()?,
            metadata: SnapshotMetadata {
                from_cache: document.from_cache,
                has_pending_writes: document.has_pending_writes,
            },
        })
    }
}

impl TryFrom<QueryData> for QuerySnapshot {
    type Error = FirebaseError;

    fn try_from(results: QueryData) -> Result<Self> {
        let documents = results.documents.into_iter();
        let changes = results.changes.into_iter().map(|change| {
            let index = |index: Option<i32>| index.and_then(|index| index.try_into().ok());
            Ok(DocumentChange {
                kind: match change.kind {
                    ChangeKind::Added => DocumentChangeType::Added,
                    ChangeKind::Modified => DocumentChangeType::Modified,
                    ChangeKind::Removed => DocumentChangeType::Removed,
                },
                doc: change.document.try_into()?,
                old_index: index(change.old_index),
                new_index: index(change.new_index),
            })
        });
        Ok(Self {
            docs: documents.map(TryInto::try_into).collect::<Result<_>>()?,
            changes: changes.collect::<Result<_>>()?,
            metadata: SnapshotMetadata {
                from_cache: results.from_cache,
                has_pending_writes: results.has_pending_writes,
            },
        })
    }
}

impl From<Source> for ReadFrom {
    fn from(source: Source) -> Self {
        match source {
            Source::Default => ReadFrom::ServerOrCache,
            Source::Server => ReadFrom::Server,
            Source::Cache => ReadFrom::Cache,
        }
    }
}

impl From<FilterOp> for Comparison {
    fn from(op: FilterOp) -> Self {
        match op {
            FilterOp::Equal => Comparison::Equal,
            FilterOp::NotEqual => Comparison::NotEqual,
            FilterOp::LessThan => Comparison::LessThan,
            FilterOp::LessThanOrEqual => Comparison::LessThanOrEqual,
            FilterOp::GreaterThan => Comparison::GreaterThan,
            FilterOp::GreaterThanOrEqual => Comparison::GreaterThanOrEqual,
            FilterOp::ArrayContains => Comparison::ArrayContains,
            FilterOp::ArrayContainsAny => Comparison::ArrayContainsAny,
            FilterOp::In => Comparison::In,
            FilterOp::NotIn => Comparison::NotIn,
        }
    }
}

impl TryFrom<&Query> for QuerySpec {
    type Error = FirebaseError;

    fn try_from(query: &Query) -> Result<Self> {
        let checked = |value: &Value| {
            let value = FieldData::from(value.clone());
            value.validate().map(|()| value)
        };
        let cursor = |cursor: &Option<Cursor>| {
            let cursor = cursor.as_ref().map(|cursor| -> Result<_> {
                let values = cursor.values.iter().map(checked);
                Ok(CursorSpec {
                    values: values.collect::<Result<_>>()?,
                    inclusive: cursor.inclusive,
                })
            });
            cursor.transpose()
        };
        let filters = query.filters.iter().map(|filter| {
            Ok(FilterSpec {
                field: filter.field.clone(),
                comparison: filter.op.into(),
                value: checked(&filter.value)?,
            })
        });
        let order_by = query.order_by.iter().map(|(field, direction)| OrderSpec {
            field: field.clone(),
            descending: *direction == crate::Direction::Descending,
        });
        let (collection, is_group) = match &query.target {
            Target::Collection(path) => (path, false),
            Target::Group(id) => (id, true),
        };
        Ok(Self {
            collection: collection.clone(),
            is_group,
            filters: filters.collect::<Result<_>>()?,
            order_by: order_by.collect(),
            limit: query.limit.map(|(count, from_end)| LimitSpec {
                count: count.into(),
                from_end,
            }),
            start: cursor(&query.start)?,
            end: cursor(&query.end)?,
        })
    }
}
