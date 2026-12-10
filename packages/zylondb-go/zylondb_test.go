package zylondb_test

import (
	"errors"
	"testing"
	"time"

	zylondb "github.com/zylondb/zylondb-go"
)

func TestZylonDBGo(t *testing.T) {
	dir := t.TempDir()

	db, err := zylondb.Open(dir, zylondb.OpenOptions{SyncPolicy: "always"})
	if err != nil {
		t.Fatalf("Open failed: %v", err)
	}

	users := db.Collection("users")
	if err := users.CreateIndex(zylondb.IndexOptions{
		Name:   "idx_email",
		Fields: []string{"email"},
		Kind:   "hash",
		Unique: true,
	}); err != nil {
		t.Fatalf("CreateIndex(email) failed: %v", err)
	}
	if err := users.CreateIndex(zylondb.IndexOptions{
		Name:   "idx_age",
		Fields: []string{"age"},
		Kind:   "btree",
	}); err != nil {
		t.Fatalf("CreateIndex(age) failed: %v", err)
	}

	alice, err := users.Insert(zylondb.Document{
		"name":  "Alice",
		"age":   28,
		"city":  "Chennai",
		"email": "alice@example.com",
	})
	if err != nil {
		t.Fatalf("Insert Alice failed: %v", err)
	}
	id, _ := alice["_id"].(string)
	if len(id) != 26 {
		t.Fatalf("expected 26-char ULID, got %q", id)
	}

	if _, err := users.Insert(zylondb.Document{
		"name":  "Bob",
		"age":   16,
		"city":  "Mumbai",
		"email": "bob@example.com",
	}); err != nil {
		t.Fatalf("Insert Bob failed: %v", err)
	}
	if _, err := users.Insert(zylondb.Document{
		"name":  "Charlie",
		"age":   35,
		"city":  "Chennai",
		"email": "charlie@example.com",
	}); err != nil {
		t.Fatalf("Insert Charlie failed: %v", err)
	}

	// Unique constraint violation maps to UNIQUE_VIOLATION.
	_, dupErr := users.Insert(zylondb.Document{
		"name":  "Dup",
		"age":   40,
		"email": "alice@example.com",
	})
	var zErr *zylondb.ZylonError
	if !errors.As(dupErr, &zErr) || zErr.Code != "UNIQUE_VIOLATION" {
		t.Fatalf("expected UNIQUE_VIOLATION, got %v", dupErr)
	}

	// Fluent query API.
	adults, err := users.Where("age").Gte(18).Sort("age", "desc").Limit(10).Get()
	if err != nil {
		t.Fatalf("Query failed: %v", err)
	}
	if len(adults) != 2 || adults[0]["name"] != "Charlie" || adults[1]["name"] != "Alice" {
		t.Fatalf("unexpected query results: %+v", adults)
	}

	// Concurrent open fails with LOCKED.
	_, lockErr := zylondb.Open(dir)
	if !errors.As(lockErr, &zErr) || zErr.Code != "LOCKED" {
		t.Fatalf("expected LOCKED, got %v", lockErr)
	}

	// TTL insert & inspection.
	tempDoc, err := users.InsertWithTTL(zylondb.Document{
		"name":  "Temp",
		"age":   21,
		"email": "temp@example.com",
	}, 60*time.Second)
	if err != nil {
		t.Fatalf("InsertWithTTL failed: %v", err)
	}
	tempID := tempDoc["_id"].(string)
	ttl, err := users.TTL(tempID)
	if err != nil || ttl == nil || *ttl <= 0 {
		t.Fatalf("expected positive TTL, got %v (err=%v)", ttl, err)
	}
	if deleted, err := users.Delete(tempID); err != nil || !deleted {
		t.Fatalf("Delete failed: %v (deleted=%v)", err, deleted)
	}

	stats, err := db.Stats()
	if err != nil || stats.LiveKeys != 3 {
		t.Fatalf("unexpected stats: %+v (err=%v)", stats, err)
	}
	cols, err := db.Collections()
	if err != nil || len(cols) != 1 || cols[0] != "users" {
		t.Fatalf("unexpected collections: %+v (err=%v)", cols, err)
	}

	if err := db.Close(); err != nil {
		t.Fatalf("Close failed: %v", err)
	}

	// Reopen and verify persistence.
	reopened, err := zylondb.Open(dir)
	if err != nil {
		t.Fatalf("Reopen failed: %v", err)
	}
	defer reopened.Close()

	count, err := reopened.Collection("users").Count()
	if err != nil || count != 3 {
		t.Fatalf("expected count 3 after reopen, got %d (err=%v)", count, err)
	}
}
