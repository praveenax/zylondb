use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use zylon_index::{DistanceMetric, IndexDefinition, IndexManager};
use zylon_query::{
    Filter, GraphTraversal, Query, SortOrder, TraversalDirection, where_field,
};
use zylon_storage::{Database, Document, Value};

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "zylondb-query-{name}-{}-{id}",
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

fn sample_users() -> Vec<Document> {
    vec![
        Document::new()
            .set("_id", "u1")
            .set("name", "Alice")
            .set("age", 28)
            .set("city", "Chennai")
            .set("tags", vec!["rust", "db"]),
        Document::new()
            .set("_id", "u2")
            .set("name", "Bob")
            .set("age", 34)
            .set("city", "Bengaluru")
            .set("tags", vec!["ts", "node"]),
        Document::new()
            .set("_id", "u3")
            .set("name", "Charlie")
            .set("age", 22)
            .set("city", "Chennai")
            .set("tags", vec!["rust", "cli"]),
        Document::new()
            .set("_id", "u4")
            .set("name", "Diana")
            .set("age", 28)
            .set("city", "Mumbai")
            .set("tags", vec!["go"]),
    ]
}

#[test]
fn evaluates_boolean_ast_and_comparison_operators() {
    let docs = sample_users();

    // (city == "Chennai" AND age >= 25) OR name == "Diana"
    let query = Query::new()
        .filter(
            where_field("city")
                .eq("Chennai")
                .and(where_field("age").gte(25))
                .or(where_field("name").eq("Diana")),
        )
        .sort("age", SortOrder::Asc)
        .sort("name", SortOrder::Asc);

    let results = query.execute(&docs);
    let ids: Vec<&str> = results.iter().filter_map(Document::id).collect();
    assert_eq!(ids, vec!["u1", "u4"]);

    // NOT (city IN ["Bengaluru", "Mumbai"]) AND tags CONTAINS "rust" AND name CONTAINS "li"
    let complex = Query::new()
        .filter(Filter::negate(
            where_field("city").in_list(["Bengaluru", "Mumbai"]),
        ))
        .and_where(where_field("tags").contains("rust"))
        .and_where(where_field("name").contains("li"))
        .and_where(where_field("age").ne(99))
        .and_where(where_field("age").lt(30))
        .and_where(where_field("age").lte(28))
        .and_where(where_field("age").gt(20));

    let matched = complex.execute(&docs);
    assert_eq!(matched.len(), 2);
}

#[test]
fn supports_sorting_pagination_cursors_projections_and_aggregations() {
    let docs = sample_users();

    // Offset + limit + projection.
    let page1 = Query::new()
        .sort("age", SortOrder::Asc)
        .sort("name", SortOrder::Asc)
        .limit(2)
        .select(["name", "age"])
        .execute_page(&docs);

    assert!(page1.has_more);
    assert_eq!(page1.items.len(), 2);
    assert_eq!(
        page1.items[0].get("name").and_then(Value::as_str),
        Some("Charlie")
    );
    assert!(page1.items[0].get("city").is_none());

    // Cursor-based pagination.
    let first_page = Query::new()
        .sort("age", SortOrder::Asc)
        .sort("name", SortOrder::Asc)
        .limit(2)
        .execute_page(&docs);
    assert!(first_page.has_more);
    let cursor = first_page.next_cursor.unwrap();
    assert_eq!(cursor, "u1");

    let second_page = Query::new()
        .sort("age", SortOrder::Asc)
        .sort("name", SortOrder::Asc)
        .after_cursor(cursor)
        .limit(2)
        .execute_page(&docs);
    assert!(!second_page.has_more);
    let second_ids: Vec<&str> = second_page.items.iter().filter_map(Document::id).collect();
    assert_eq!(second_ids, vec!["u4", "u2"]);

    // Offset beyond length returns empty.
    let empty_offset = Query::new().offset(10).execute(&docs);
    assert!(empty_offset.is_empty());

    // Aggregations on filtered subset (city == "Chennai": ages 28, 22).
    let chennai = Query::new().filter(where_field("city").eq("Chennai"));
    assert_eq!(chennai.count(&docs), 2);
    assert_eq!(chennai.sum(&docs, "age"), 50.0);
    assert_eq!(chennai.avg(&docs, "age"), Some(25.0));
    assert_eq!(chennai.min(&docs, "age"), Some(Value::Int(22)));
    assert_eq!(chennai.max(&docs, "age"), Some(Value::Int(28)));
}

#[test]
fn executes_queries_against_collection_with_index_acceleration() {
    let dir = TempDir::new("collection-exec");
    let mut db = Database::open(dir.path()).unwrap();
    let docs = sample_users();

    let mut indexes = IndexManager::new();
    indexes
        .create_index(IndexDefinition::btree("idx_age", vec!["age".into()]), &[])
        .unwrap();

    {
        let mut users = db.collection("users").unwrap();
        for doc in &docs {
            let saved = users.insert(doc.clone()).unwrap();
            indexes.on_insert(&saved).unwrap();
        }

        let query = Query::new()
            .filter(where_field("age").gte(28))
            .and_where(where_field("city").eq("Chennai"))
            .sort("age", SortOrder::Desc);

        let results = query
            .execute_with_collection(&users, Some(&indexes))
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id(), Some("u1"));
    }
}

#[test]
fn executes_hybrid_vector_and_fulltext_queries_with_filters() {
    let dir = TempDir::new("hybrid");
    let mut db = Database::open(dir.path()).unwrap();

    let docs = vec![
        Document::new()
            .set("_id", "n1")
            .set("kind", "lore")
            .set("text", "dragon fire in the northern mountains")
            .set("emb", vec![1.0, 0.0]),
        Document::new()
            .set("_id", "n2")
            .set("kind", "quest")
            .set("text", "slay the dragon in the northern mountains")
            .set("emb", vec![0.95, 0.05]),
        Document::new()
            .set("_id", "n3")
            .set("kind", "lore")
            .set("text", "peaceful village market")
            .set("emb", vec![0.0, 1.0]),
    ];

    let mut indexes = IndexManager::new();
    indexes
        .create_vector_index("idx_emb", "emb", 2, DistanceMetric::Cosine, &docs)
        .unwrap();
    indexes
        .create_fulltext_index("idx_text", "text", &docs)
        .unwrap();

    {
        let mut notes = db.collection("notes").unwrap();
        for d in docs {
            notes.insert(d).unwrap();
        }
        // Unfiltered indexed vector + text search.
        let top = Query::new()
            .similar_to("emb", vec![1.0, 0.0], DistanceMetric::Cosine)
            .search_text("text", "dragon")
            .limit(2)
            .execute_with_collection(&notes, Some(&indexes))
            .unwrap();
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].id(), Some("n1"));

        // Filtered hybrid search: only kind == "lore".
        let filtered = Query::new()
            .filter(where_field("kind").eq("lore"))
            .similar_to("emb", vec![1.0, 0.0], DistanceMetric::Cosine)
            .limit(2)
            .execute_with_collection(&notes, Some(&indexes))
            .unwrap();
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].id(), Some("n1"));
        assert_eq!(filtered[1].id(), Some("n3"));
    }
}

#[test]
fn traverses_temporal_weighted_graph_with_cycle_detection() {
    let dir = TempDir::new("graph");
    let mut db = Database::open(dir.path()).unwrap();

    let mut edges = db.collection("_edges").unwrap();
    edges
        .insert(
            Document::new()
                .set("_id", "e1")
                .set("from", "alice")
                .set("to", "guild")
                .set("type", "member_of")
                .set("weight", 0.9)
                .set("validFrom", 100)
                .set("validTo", 500),
        )
        .unwrap();
    edges
        .insert(
            Document::new()
                .set("_id", "e2")
                .set("from", "guild")
                .set("to", "citadel")
                .set("type", "located_in")
                .set("weight", 0.8),
        )
        .unwrap();
    // Cycle back to alice + low-weight edge that should be filtered out.
    edges
        .insert(
            Document::new()
                .set("_id", "e3")
                .set("from", "citadel")
                .set("to", "alice")
                .set("type", "founded_by")
                .set("weight", 0.2),
        )
        .unwrap();

    let res = GraphTraversal::new("alice")
        .direction(TraversalDirection::Out)
        .max_depth(3)
        .min_weight(0.5)
        .active_at_ms(250)
        .execute(&edges, None)
        .unwrap();

    assert_eq!(res.node_ids, vec!["guild".to_string(), "citadel".to_string()]);
    assert_eq!(res.edges.len(), 2);

    // Expired at ts=600 filters out e1, leaving 0 reachable nodes.
    let expired = GraphTraversal::new("alice")
        .direction(TraversalDirection::Out)
        .active_at_ms(600)
        .execute(&edges, None)
        .unwrap();
    assert!(expired.node_ids.is_empty());
}

#[test]
fn explains_query_execution_plans() {
    let mut mgr = IndexManager::new();
    mgr.create_index(IndexDefinition::btree("idx_age", vec!["age".into()]), &[])
        .unwrap();
    mgr.create_vector_index("idx_vec", "emb", 2, DistanceMetric::Cosine, &[])
        .unwrap();

    let top_k = Query::new()
        .filter(where_field("age").gte(18))
        .sort("age", SortOrder::Desc)
        .limit(5)
        .explain(Some(&mgr));
    assert_eq!(top_k.plan, "btree_top_k");
    assert_eq!(top_k.index_name.as_deref(), Some("idx_age"));

    let vec_plan = Query::new()
        .similar_to("emb", vec![1.0, 0.0], DistanceMetric::Cosine)
        .explain(Some(&mgr));
    assert_eq!(vec_plan.plan, "vector_index");
    assert_eq!(vec_plan.index_name.as_deref(), Some("idx_vec"));

    let scan = Query::new().filter(where_field("city").eq("Chennai")).explain(Some(&mgr));
    assert_eq!(scan.plan, "collection_scan");
}
