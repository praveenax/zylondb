use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use zylon_storage::{
    Database, Document, FieldType, Schema, SchemaValidator, Value, generate_ulid,
};

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "zylondb-doc-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn generates_unique_26_char_ulids() {
    let id1 = generate_ulid();
    let id2 = generate_ulid();
    assert_eq!(id1.len(), 26);
    assert_eq!(id2.len(), 26);
    assert_ne!(id1, id2);
    assert!(id1 < id2);
}

#[test]
fn roundtrips_complex_documents_through_json() {
    let mut nested = Document::new();
    nested.insert_field("city", "Chennai");
    nested.insert_field("pin", 600001);

    let doc = Document::new()
        .set("name", "Alice \"Dev\"\nLine2")
        .set("age", 28)
        .set("score", 98.5)
        .set("active", true)
        .set("tags", vec!["rust", "db"])
        .set("address", nested)
        .set("note", Value::Null);

    let json = doc.to_json();
    let parsed = Document::from_json(&json).unwrap();
    assert_eq!(parsed, doc);
}

#[test]
fn supports_namespaced_collections_crud_and_persistence() {
    let dir = TempDir::new("collections");

    let alice_id;
    {
        let mut db = Database::open(dir.path()).unwrap();

        assert_eq!(
            db.collection("bad:name").err().unwrap().kind(),
            ErrorKind::InvalidInput
        );

        let inserted = {
            let mut users = db.collection("users").unwrap();
            users
                .insert(Document::new().set("name", "Alice").set("age", 28))
                .unwrap()
        };
        alice_id = inserted.id().unwrap().to_string();
        assert_eq!(alice_id.len(), 26);

        {
            let mut users = db.collection("users").unwrap();
            let dup_err = users
                .insert(Document::new().set("_id", alice_id.as_str()).set("name", "Dup"))
                .unwrap_err();
            assert_eq!(dup_err.kind(), ErrorKind::AlreadyExists);

            users
                .upsert(
                    Document::new()
                        .set("_id", "bob-1")
                        .set("name", "Bob")
                        .set("age", 30),
                )
                .unwrap();

            let updated = users
                .update(&alice_id, |doc| {
                    doc.insert_field("age", 29);
                })
                .unwrap()
                .unwrap();
            assert_eq!(updated.get("age").and_then(Value::as_i64), Some(29));
            assert_eq!(users.count(), 2);
        }

        {
            let mut posts = db.collection("posts").unwrap();
            posts
                .insert(
                    Document::new()
                        .set("_id", "bob-1")
                        .set("title", "Same ID, Different Collection"),
                )
                .unwrap();
            assert_eq!(posts.count(), 1);
        }

        assert_eq!(
            db.collections(),
            vec!["posts".to_string(), "users".to_string()]
        );
    }

    let mut reopened = Database::open(dir.path()).unwrap();
    {
        let mut users = reopened.collection("users").unwrap();
        let alice = users.get(&alice_id).unwrap().unwrap();
        assert_eq!(alice.get("name").and_then(Value::as_str), Some("Alice"));
        assert_eq!(alice.get("age").and_then(Value::as_i64), Some(29));

        assert!(users.delete("bob-1").unwrap());
        assert!(!users.delete("bob-1").unwrap());
        assert!(!users.contains("bob-1"));
        assert_eq!(users.all().unwrap().len(), 1);
    }

    {
        let mut posts = reopened.collection("posts").unwrap();
        assert_eq!(posts.drop_collection().unwrap(), 1);
        assert_eq!(posts.count(), 0);
    }
}

#[test]
fn enforces_schema_validation_hooks_and_ttl() {
    let dir = TempDir::new("schema");
    let mut db = Database::open(dir.path()).unwrap();

    let schema = Arc::new(
        Schema::new()
            .require("name", FieldType::String)
            .require("age", FieldType::Number)
            .optional("active", FieldType::Bool)
            .strict(true),
    );

    let mut users = db.collection_with_validator("users", schema).unwrap();

    // Missing required field fails.
    let err = users.insert(Document::new().set("name", "Alice")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidInput);

    // Wrong type fails.
    let err = users
        .insert(Document::new().set("name", "Alice").set("age", "twenty-eight"))
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidInput);

    // Unknown field in strict mode fails.
    let err = users
        .insert(
            Document::new()
                .set("name", "Alice")
                .set("age", 28)
                .set("extra", true),
        )
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidInput);

    // Valid document succeeds.
    let saved = users
        .insert(
            Document::new()
                .set("name", "Alice")
                .set("age", 28)
                .set("active", true),
        )
        .unwrap();
    let id = saved.id().unwrap().to_string();

    // Update violating schema fails and preserves previous valid state.
    let update_err = users
        .update(&id, |doc| {
            doc.insert_field("age", "invalid");
        })
        .unwrap_err();
    assert_eq!(update_err.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        users
            .get(&id)
            .unwrap()
            .unwrap()
            .get("age")
            .and_then(Value::as_i64),
        Some(28)
    );

    // TTL document expires automatically.
    struct AgePositiveValidator;
    impl SchemaValidator for AgePositiveValidator {
        fn validate(&self, doc: &Document) -> Result<(), String> {
            match doc.get("age").and_then(Value::as_i64) {
                Some(age) if age > 0 => Ok(()),
                _ => Err("age must be positive".to_string()),
            }
        }
    }

    let mut sessions = db
        .collection_with_validator("sessions", Arc::new(AgePositiveValidator))
        .unwrap();
    let temp = sessions
        .insert_with_ttl(
            Document::new().set("age", 1),
            Duration::from_millis(30),
        )
        .unwrap();
    let temp_id = temp.id().unwrap().to_string();
    assert!(sessions.contains(&temp_id));
    std::thread::sleep(Duration::from_millis(60));
    assert!(!sessions.contains(&temp_id));
    assert_eq!(sessions.get(&temp_id).unwrap(), None);
}
