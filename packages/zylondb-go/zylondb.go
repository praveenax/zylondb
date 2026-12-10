package zylondb

import (
	"encoding/json"
	"time"
)

// Document represents a JSON document stored in a ZylonDB collection.
type Document map[string]any

// OpenOptions configures the segmented WAL storage engine.
type OpenOptions struct {
	SyncPolicy           string `json:"syncPolicy,omitempty"`
	SyncIntervalMs       int64  `json:"syncIntervalMs,omitempty"`
	MaxSegmentBytes      int64  `json:"maxSegmentBytes,omitempty"`
	AutoCompactThreshold *int   `json:"autoCompactThreshold,omitempty"`
}

// IndexOptions configures a secondary index on a collection.
type IndexOptions struct {
	Name   string
	Fields []string
	Kind   string // "btree" (default) or "hash"
	Unique bool
}

// StorageStats summarizes live keys and disk usage.
type StorageStats struct {
	LiveKeys         int   `json:"liveKeys"`
	FileSize         int64 `json:"fileSize"`
	LiveBytes        int64 `json:"liveBytes"`
	ReclaimableBytes int64 `json:"reclaimableBytes"`
}

// CompactionStats summarizes a compaction run.
type CompactionStats struct {
	RecordsKept int   `json:"recordsKept"`
	BytesBefore int64 `json:"bytesBefore"`
	BytesAfter  int64 `json:"bytesAfter"`
}

// DB represents an open ZylonDB database handle.
type DB struct {
	handle uint64
	closed bool
}

// Open opens or creates a ZylonDB database directory.
func Open(path string, opts ...OpenOptions) (*DB, error) {
	var cfgJSON string
	if len(opts) > 0 {
		raw, err := json.Marshal(opts[0])
		if err != nil {
			return nil, err
		}
		cfgJSON = string(raw)
	}
	handle, err := nativeOpen(path, cfgJSON)
	if err != nil {
		return nil, err
	}
	return &DB{handle: handle}, nil
}

// Collection returns a handle to a named document collection.
func (db *DB) Collection(name string) *Collection {
	return &Collection{db: db, name: name}
}

// Stats returns storage statistics for the database.
func (db *DB) Stats() (*StorageStats, error) {
	if db.closed {
		return nil, &ZylonError{Code: "CLOSED", Message: "Database is closed"}
	}
	raw, err := nativeDispatch(db.handle, "stats", map[string]any{})
	if err != nil {
		return nil, err
	}
	var stats StorageStats
	if err := json.Unmarshal(raw, &stats); err != nil {
		return nil, err
	}
	return &stats, nil
}

// Collections lists collection names containing live documents.
func (db *DB) Collections() ([]string, error) {
	if db.closed {
		return nil, &ZylonError{Code: "CLOSED", Message: "Database is closed"}
	}
	raw, err := nativeDispatch(db.handle, "collections", map[string]any{})
	if err != nil {
		return nil, err
	}
	var cols []string
	if err := json.Unmarshal(raw, &cols); err != nil {
		return nil, err
	}
	return cols, nil
}

// Compact compacts sealed WAL segments to reclaim disk space.
func (db *DB) Compact() (*CompactionStats, error) {
	if db.closed {
		return nil, &ZylonError{Code: "CLOSED", Message: "Database is closed"}
	}
	raw, err := nativeDispatch(db.handle, "compact", map[string]any{})
	if err != nil {
		return nil, err
	}
	var stats CompactionStats
	if err := json.Unmarshal(raw, &stats); err != nil {
		return nil, err
	}
	return &stats, nil
}

// Close flushes pending writes and releases the exclusive directory lock.
func (db *DB) Close() error {
	if db.closed {
		return nil
	}
	db.closed = true
	return nativeClose(db.handle)
}

// Collection provides CRUD, indexing, and query operations on a collection.
type Collection struct {
	db   *DB
	name string
}

func (c *Collection) Insert(doc Document) (Document, error) {
	raw, err := nativeDispatch(c.db.handle, "insert", map[string]any{
		"collection": c.name,
		"doc":        doc,
	})
	if err != nil {
		return nil, err
	}
	var saved Document
	if err := json.Unmarshal(raw, &saved); err != nil {
		return nil, err
	}
	return saved, nil
}

func (c *Collection) InsertWithTTL(doc Document, ttl time.Duration) (Document, error) {
	raw, err := nativeDispatch(c.db.handle, "insertWithTtl", map[string]any{
		"collection": c.name,
		"doc":        doc,
		"ttlMs":      ttl.Milliseconds(),
	})
	if err != nil {
		return nil, err
	}
	var saved Document
	if err := json.Unmarshal(raw, &saved); err != nil {
		return nil, err
	}
	return saved, nil
}

func (c *Collection) Upsert(doc Document) (Document, error) {
	raw, err := nativeDispatch(c.db.handle, "upsert", map[string]any{
		"collection": c.name,
		"doc":        doc,
	})
	if err != nil {
		return nil, err
	}
	var saved Document
	if err := json.Unmarshal(raw, &saved); err != nil {
		return nil, err
	}
	return saved, nil
}

func (c *Collection) Get(id string) (Document, error) {
	raw, err := nativeDispatch(c.db.handle, "get", map[string]any{
		"collection": c.name,
		"id":         id,
	})
	if err != nil {
		return nil, err
	}
	if string(raw) == "null" {
		return nil, nil
	}
	var doc Document
	if err := json.Unmarshal(raw, &doc); err != nil {
		return nil, err
	}
	return doc, nil
}

func (c *Collection) TTL(id string) (*time.Duration, error) {
	raw, err := nativeDispatch(c.db.handle, "ttl", map[string]any{
		"collection": c.name,
		"id":         id,
	})
	if err != nil {
		return nil, err
	}
	if string(raw) == "null" {
		return nil, nil
	}
	var ms int64
	if err := json.Unmarshal(raw, &ms); err != nil {
		return nil, err
	}
	d := time.Duration(ms) * time.Millisecond
	return &d, nil
}

func (c *Collection) Delete(id string) (bool, error) {
	raw, err := nativeDispatch(c.db.handle, "delete", map[string]any{
		"collection": c.name,
		"id":         id,
	})
	if err != nil {
		return false, err
	}
	var deleted bool
	if err := json.Unmarshal(raw, &deleted); err != nil {
		return false, err
	}
	return deleted, nil
}

func (c *Collection) Count() (int, error) {
	raw, err := nativeDispatch(c.db.handle, "count", map[string]any{
		"collection": c.name,
	})
	if err != nil {
		return 0, err
	}
	var count int
	if err := json.Unmarshal(raw, &count); err != nil {
		return 0, err
	}
	return count, nil
}

func (c *Collection) CreateIndex(opts IndexOptions) error {
	kind := opts.Kind
	if kind == "" {
		kind = "btree"
	}
	_, err := nativeDispatch(c.db.handle, "createIndex", map[string]any{
		"collection": c.name,
		"name":       opts.Name,
		"fields":     opts.Fields,
		"kind":       kind,
		"unique":     opts.Unique,
	})
	return err
}

func (c *Collection) Where(field string) *FieldFilterBuilder {
	return newQueryBuilder(c.db.handle, c.name).Where(field)
}

func (c *Collection) Query() *QueryBuilder {
	return newQueryBuilder(c.db.handle, c.name)
}
