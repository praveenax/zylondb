use std::ops::Bound;

use zylon_index::{IndexDefinition, IndexError, IndexKey, IndexManager};
use zylon_storage::Document;

fn user_doc(id: &str, name: &str, email: &str, age: i64, city: &str) -> Document {
    Document::new()
        .set("_id", id)
        .set("name", name)
        .set("email", email)
        .set("age", age)
        .set("address", Document::new().set("city", city))
}

#[test]
fn supports_btree_range_queries_and_hash_exact_lookups() {
    let docs = vec![
        user_doc("u1", "Alice", "alice@example.com", 22, "Chennai"),
        user_doc("u2", "Bob", "bob@example.com", 28, "Bengaluru"),
        user_doc("u3", "Charlie", "charlie@example.com", 35, "Chennai"),
        user_doc("u4", "Diana", "diana@example.com", 28, "Mumbai"),
    ];

    let mut manager = IndexManager::new();
    manager
        .create_index(IndexDefinition::btree("idx_age", vec!["age".into()]), &docs)
        .unwrap();
    manager
        .create_index(
            IndexDefinition::hash("idx_city", vec!["address.city".into()]),
            &docs,
        )
        .unwrap();

    // Exact lookup on B-Tree and Hash.
    assert_eq!(
        manager.lookup("idx_age", &IndexKey::from(28)).unwrap(),
        vec!["u2".to_string(), "u4".to_string()]
    );
    assert_eq!(
        manager
            .lookup("idx_city", &IndexKey::from("Chennai"))
            .unwrap(),
        vec!["u1".to_string(), "u3".to_string()]
    );

    // Range queries on B-Tree: gt, gte, lt, lte, between.
    assert_eq!(
        manager.gt("idx_age", &IndexKey::from(28)).unwrap(),
        vec!["u3".to_string()]
    );
    assert_eq!(
        manager.gte("idx_age", &IndexKey::from(28)).unwrap(),
        vec!["u2".to_string(), "u3".to_string(), "u4".to_string()]
    );
    assert_eq!(
        manager.lt("idx_age", &IndexKey::from(28)).unwrap(),
        vec!["u1".to_string()]
    );
    assert_eq!(
        manager.lte("idx_age", &IndexKey::from(28)).unwrap(),
        vec!["u1".to_string(), "u2".to_string(), "u4".to_string()]
    );
    assert_eq!(
        manager
            .range(
                "idx_age",
                Bound::Included(&IndexKey::from(22)),
                Bound::Excluded(&IndexKey::from(35)),
            )
            .unwrap(),
        vec!["u1".to_string(), "u2".to_string(), "u4".to_string()]
    );

    // Range query on Hash index is rejected.
    let err = manager
        .gt("idx_city", &IndexKey::from("A"))
        .unwrap_err();
    assert_eq!(err, IndexError::UnsupportedRangeQuery("idx_city".into()));
}

#[test]
fn supports_compound_indexes_and_unique_constraints() {
    let mut manager = IndexManager::new();
    manager
        .create_index(
            IndexDefinition::hash("idx_email_unique", vec!["email".into()]).unique(true),
            &[],
        )
        .unwrap();
    manager
        .create_index(
            IndexDefinition::btree(
                "idx_city_age",
                vec!["address.city".into(), "age".into()],
            ),
            &[],
        )
        .unwrap();

    let u1 = user_doc("u1", "Alice", "alice@example.com", 28, "Chennai");
    let u2 = user_doc("u2", "Bob", "bob@example.com", 32, "Chennai");
    manager.on_insert(&u1).unwrap();
    manager.on_insert(&u2).unwrap();

    // Compound exact lookup.
    assert_eq!(
        manager
            .lookup(
                "idx_city_age",
                &IndexKey::compound(vec![IndexKey::from("Chennai"), IndexKey::from(28)]),
            )
            .unwrap(),
        vec!["u1".to_string()]
    );

    // Unique violation on insert must not pollute other indexes.
    let dup = user_doc("u3", "FakeAlice", "alice@example.com", 40, "Chennai");
    let err = manager.on_insert(&dup).unwrap_err();
    assert!(matches!(err, IndexError::UniqueViolation { .. }));
    assert!(
        manager
            .lookup(
                "idx_city_age",
                &IndexKey::compound(vec![IndexKey::from("Chennai"), IndexKey::from(40)]),
            )
            .unwrap()
            .is_empty()
    );

    // Updating u1 with its own email succeeds, while colliding with u2's email fails.
    let u1_updated = user_doc("u1", "Alice", "alice@example.com", 29, "Chennai");
    manager.on_update(&u1, &u1_updated).unwrap();
    assert_eq!(
        manager
            .lookup(
                "idx_city_age",
                &IndexKey::compound(vec![IndexKey::from("Chennai"), IndexKey::from(29)]),
            )
            .unwrap(),
        vec!["u1".to_string()]
    );

    let u1_collide = user_doc("u1", "Alice", "bob@example.com", 29, "Chennai");
    let update_err = manager.on_update(&u1_updated, &u1_collide).unwrap_err();
    assert!(matches!(update_err, IndexError::UniqueViolation { .. }));

    // Deleting u1 frees its unique email for reuse.
    manager.on_delete(&u1_updated);
    let u3 = user_doc("u3", "NewAlice", "alice@example.com", 25, "Mumbai");
    manager.on_insert(&u3).unwrap();
    assert_eq!(
        manager
            .lookup("idx_email_unique", &IndexKey::from("alice@example.com"))
            .unwrap(),
        vec!["u3".to_string()]
    );
}

#[test]
fn saves_and_loads_indexes_from_disk() {
    let mut manager = IndexManager::new();
    let u1 = user_doc("u1", "Alice", "alice@example.com", 28, "Chennai");
    let u2 = user_doc("u2", "Bob", "bob@example.com", 35, "Bengaluru");
    manager
        .create_index(
            IndexDefinition::btree("idx_age", vec!["age".to_string()]),
            &[u1.clone(), u2.clone()],
        )
        .unwrap();
    manager
        .create_index(
            IndexDefinition::hash("idx_email", vec!["email".to_string()]).unique(true),
            &[u1, u2],
        )
        .unwrap();

    let path = std::env::temp_dir().join(format!("zylon-idx-persist-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    manager.save_to_file(&path).unwrap();

    let loaded = IndexManager::load_from_file(&path).unwrap();
    let _ = std::fs::remove_file(&path);

    assert_eq!(loaded.list_indexes().len(), 2);
    assert_eq!(
        loaded.gte("idx_age", &IndexKey::from(30)).unwrap(),
        vec!["u2".to_string()]
    );
    let dup = user_doc("u3", "Evil", "alice@example.com", 20, "Delhi");
    let err = loaded.validate_inserts(&[dup]).unwrap_err();
    assert!(matches!(err, IndexError::UniqueViolation { .. }));
}
