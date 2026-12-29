use super::*;
use crate::batch::WriteOp;
use crate::native::{DocumentData, DocumentListener, DocumentListenerSpec, FieldData, NativeError};
use crate::ser::{to_field_data, to_fields};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Role {
    Admin,
    Member { since: i64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Profile {
    name: String,
    age: u32,
    nickname: Option<String>,
    created: Timestamp,
    home: GeoPoint,
    avatar: Bytes,
    manager: Option<DocumentReference>,
    roles: Vec<Role>,
    scores: std::collections::BTreeMap<String, f64>,
    extra: Value,
}

fn profile() -> Profile {
    Profile {
        name: "Alice".into(),
        age: 30,
        nickname: None,
        created: Timestamp::new(1_700_000_000, 123_000).unwrap(),
        home: GeoPoint::new(35.0, 139.0),
        avatar: Bytes(vec![0, 1, 255]),
        manager: Some(Firestore { _private: () }.doc("users/bob")),
        roles: vec![Role::Admin, Role::Member { since: 2020 }],
        scores: [("math".to_string(), 9.5)].into(),
        extra: Value::Map(
            [
                (
                    "when".into(),
                    Value::Timestamp(Timestamp::new(-1, 999_999_000).unwrap()),
                ),
                (
                    "type".into(),
                    Value::String("reserved keys stay plain".into()),
                ),
            ]
            .into(),
        ),
    }
}

#[test]
fn structs_round_trip_through_native_values_and_the_wire() {
    let value = to_value(&profile()).unwrap();
    let Value::Map(fields) = &value else { panic!() };
    assert!(matches!(fields["created"], Value::Timestamp(_)));
    assert!(matches!(fields["home"], Value::GeoPoint(_)));
    assert_eq!(fields["avatar"], Value::Bytes(Bytes(vec![0, 1, 255])));
    assert!(matches!(&fields["manager"], Value::Reference(r) if r.path() == "users/bob"));
    assert_eq!(fields["nickname"], Value::Null);
    assert_eq!(
        fields["roles"].as_array().unwrap()[0],
        Value::String("Admin".into())
    );

    let wire = FieldData::from(value.clone());
    wire.validate().unwrap();
    let decoded = wire.into_value().unwrap();
    assert_eq!(decoded, value);
    assert_eq!(from_value::<Profile>(decoded.clone()).unwrap(), profile());
    // `Value` itself survives a trip through serde without losing special types.
    assert_eq!(from_value::<Value>(decoded.clone()).unwrap(), decoded);
}

#[test]
fn field_values_are_write_only_and_validated() {
    let fields = to_fields(&data! {
        "count" => FieldValue::increment(1),
        "tags" => FieldValue::array_union(["a", "b"]),
        "at" => FieldValue::server_timestamp(),
    })
    .unwrap();
    assert!(matches!(fields["count"], FieldData::IncrementInteger(1)));
    assert!(to_value(&data! { "at" => FieldValue::server_timestamp() }).is_err());
    assert!(to_field_data(&vec![FieldValue::delete()]).is_err());
    assert!(to_field_data(&vec![vec![1]]).is_err());
    assert!(to_field_data(&u64::MAX).is_err());
    assert!(to_fields(&5).is_err());

    let doc = Firestore { _private: () }.doc("users/alice");
    let delete = data! { "old" => FieldValue::delete() };
    assert!(WriteOp::set(&doc, &delete, SetOptions::overwrite()).is_err());
    assert!(WriteOp::set(&doc, &delete, SetOptions::merge()).is_ok());
    assert!(WriteOp::update(&doc, &delete).is_ok());
    let nested = data! { "a" => data! { "b" => FieldValue::delete() } };
    assert!(WriteOp::update(&doc, &nested).is_err());
    assert!(WriteOp::update(&doc, &data! { "a..b" => 1 }).is_err());
    assert!(WriteOp::update(&doc, &data! {}).is_err());
    let bad_point = data! { "p" => GeoPoint::new(91.0, 0.0) };
    assert!(WriteOp::set(&doc, &bad_point, SetOptions::overwrite()).is_err());
}

#[test]
fn references_and_queries_validate_before_native_dispatch() {
    let db = Firestore { _private: () };
    let alice = db.collection("users").doc("alice");
    assert_eq!(alice.path(), "users/alice");
    assert_eq!(alice.id(), "alice");
    assert_eq!(alice.parent().path(), "users");
    assert_eq!(alice.collection("posts").parent().unwrap(), alice);
    assert!(db.collection("users").parent().is_none());

    for path in [
        "",
        "users",
        "/users/a",
        "users/a/",
        "users//a",
        "users/..",
        "users/__id__",
    ] {
        assert!(reference::validate_document_path(path).is_err(), "{path}");
    }

    let users = db.collection("users");
    assert!(
        users
            .where_field("age", FilterOp::GreaterThan, 18)
            .validated()
            .is_ok()
    );
    assert!(
        users
            .where_field("age", FilterOp::In, 18)
            .validated()
            .is_err()
    );
    assert!(
        users
            .where_field("age", FilterOp::In, Vec::<i64>::new())
            .validated()
            .is_err()
    );
    assert!(
        users
            .where_field("age", FilterOp::LessThan, Value::Null)
            .validated()
            .is_err()
    );
    assert!(
        users
            .where_field("a", FilterOp::NotIn, vec![1])
            .where_field("b", FilterOp::NotEqual, 2)
            .validated()
            .is_err()
    );
    assert!(
        users
            .where_field("a[0]", FilterOp::Equal, 1)
            .validated()
            .is_err()
    );
    assert!(users.limit_to_last(3).validated().is_err());
    assert!(
        users
            .order_by("age", Direction::Ascending)
            .limit_to_last(3)
            .validated()
            .is_ok()
    );
    assert!(
        users
            .order_by("age", Direction::Ascending)
            .start_after([1, 2])
            .validated()
            .is_err()
    );
    assert!(db.collection_group("a/b").validated().is_err());
    assert!(
        db.collection("users/alice")
            .where_field("x", FilterOp::Equal, 1)
            .validated()
            .is_err()
    );
}

#[test]
fn snapshots_decode_fields_by_path() {
    let snapshot = snapshot::DocumentSnapshot {
        reference: DocumentReference::new("users/alice".into()),
        fields: Some(
            [(
                "address".into(),
                Value::Map([("city".into(), Value::String("Tokyo".into()))].into()),
            )]
            .into(),
        ),
        metadata: Default::default(),
    };
    assert_eq!(
        snapshot.get::<String>("address.city").unwrap().as_deref(),
        Some("Tokyo")
    );
    assert_eq!(snapshot.get::<String>("address.zip").unwrap(), None);
    assert!(snapshot.get::<i64>("address.city").is_err());
    #[derive(Deserialize)]
    struct Address {
        city: String,
    }
    #[derive(Deserialize)]
    struct User {
        address: Address,
    }
    assert_eq!(
        snapshot.data::<User>().unwrap().unwrap().address.city,
        "Tokyo"
    );
}

struct FakeListener {
    handlers: whisker::Handlers<DocumentListener>,
}

impl DocumentListenerSpec for FakeListener {
    fn new(
        context: whisker::ModuleContext<DocumentListener>,
        path: &str,
        include_metadata_changes: bool,
    ) -> std::result::Result<Self, NativeError> {
        assert!(path == "users/alice" && !include_metadata_changes);
        let handlers = context.handlers;
        Ok(Self { handlers })
    }
}

impl FakeListener {
    fn change(&self, path: &str) {
        self.handlers.on_change(DocumentData {
            path: path.into(),
            fields: Some([("n".into(), FieldData::Integer(1))].into()),
            from_cache: true,
            has_pending_writes: false,
        });
    }
}

#[whisker::test]
async fn a_listener_lasts_as_long_as_its_registration() {
    use std::{cell::RefCell, rc::Rc};
    use whisker::test::{set_host, settled};

    let fakes = set_host::<DocumentListener, FakeListener>();
    let alice = Firestore { _private: () }.doc("users/alice");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let component = whisker::Owner::new(None);
    let registration = component
        .with(|| alice.on_snapshot(move |snapshot| log.borrow_mut().push(snapshot)))
        .unwrap();
    component.dispose();
    settled().await;
    fakes.alive()[0].change("users/alice");
    let error = whisker::ModuleError::Host {
        message: "offline".into(),
    };
    fakes.alive()[0].handlers.on_error(error.into());
    settled().await;
    let first = seen.borrow_mut().remove(0).unwrap();
    assert_eq!(first.get::<i64>("n").unwrap(), Some(1));
    assert!(first.metadata().from_cache && first.reference() == &alice);
    assert_eq!(seen.borrow()[0].as_ref().unwrap_err().code, "bridge-error");
    drop(registration);
    assert!(fakes.alive().is_empty());
}

#[whisker::test]
async fn a_callback_can_remove_its_own_listener() {
    use std::{cell::RefCell, rc::Rc};
    use whisker::test::{set_host, settled};

    let fakes = set_host::<DocumentListener, FakeListener>();
    let alice = Firestore { _private: () }.doc("users/alice");
    let kept = Rc::new(RefCell::new(None));
    let calls = Rc::new(RefCell::new(0));
    let (own, count) = (kept.clone(), calls.clone());
    let registration = alice.on_snapshot(move |_| {
        *count.borrow_mut() += 1;
        drop(own.borrow_mut().take());
    });
    *kept.borrow_mut() = Some(registration.unwrap());
    let fake = fakes.alive().remove(0);
    fake.change("users/alice");
    fake.change("users/alice");
    settled().await;
    assert_eq!(*calls.borrow(), 1);
    assert!(fakes.alive().is_empty());
}

#[whisker::test]
async fn no_host_and_other_threads_are_errors() {
    let alice = || Firestore { _private: () }.doc("users/alice");
    let code = |error: FirebaseError| error.code;
    let listen = move || alice().on_snapshot(|_| {}).map(drop).unwrap_err();
    assert_eq!(code(listen()), "unsupported-platform");
    assert_eq!(
        code(alice().get().await.unwrap_err()),
        "unsupported-platform"
    );
    let elsewhere = std::thread::spawn(listen).join().unwrap();
    assert_eq!(code(elsewhere), "unsupported-platform");
}

#[test]
fn what_the_sdks_would_stop_the_app_for_is_an_error() {
    let users = Firestore { _private: () }.collection("users");
    let point = Value::GeoPoint(GeoPoint::new(91.0, 0.0));
    let nested = Value::Map([("at".into(), point)].into());
    let filter = users.where_field("home", FilterOp::Equal, nested);
    assert!(native::listen_query(&filter, Default::default(), |_| {}).is_err());
    let field = data! { "__reserved__" => 1 };
    let write = WriteOp::set(&users.doc("a"), &field, SetOptions::merge()).unwrap();
    assert!(write.validate().is_err());
}
