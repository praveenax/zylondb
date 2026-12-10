package main

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	zylondb "github.com/zylondb/zylondb-go"
)

func loadEnv(sampleRoot string) {
	candidates := []string{
		filepath.Join(sampleRoot, ".env"),
		".env",
	}
	for _, envFile := range candidates {
		data, err := os.ReadFile(envFile)
		if err != nil {
			continue
		}
		for _, rawLine := range strings.Split(string(data), "\n") {
			line := strings.TrimSpace(rawLine)
			if line == "" || strings.HasPrefix(line, "#") || !strings.Contains(line, "=") {
				continue
			}
			parts := strings.SplitN(line, "=", 2)
			key := strings.TrimSpace(parts[0])
			val := strings.Trim(strings.TrimSpace(parts[1]), `"'`)
			if os.Getenv(key) == "" {
				_ = os.Setenv(key, val)
			}
		}
		return
	}
}

func resolveDBDir(sampleRoot, override string) string {
	raw := strings.TrimSpace(override)
	if raw == "" {
		raw = strings.TrimSpace(os.Getenv("ZYLONDB_DIR"))
	}
	if raw == "" {
		return ""
	}
	if filepath.IsAbs(raw) {
		return raw
	}
	abs, err := filepath.Abs(filepath.Join(sampleRoot, raw))
	if err != nil {
		return raw
	}
	return abs
}

func parseScalar(raw string) any {
	switch raw {
	case "true":
		return true
	case "false":
		return false
	case "null":
		return nil
	}
	if i, err := strconv.ParseInt(raw, 10, 64); err == nil {
		return i
	}
	if f, err := strconv.ParseFloat(raw, 64); err == nil {
		return f
	}
	return raw
}

func extractDBFlag(args []string) (string, []string) {
	var override string
	var rest []string
	for i := 0; i < len(args); i++ {
		if args[i] == "--db" && i+1 < len(args) {
			override = args[i+1]
			i++
		} else {
			rest = append(rest, args[i])
		}
	}
	return override, rest
}

func printHelp() {
	fmt.Println(strings.Join([]string{
		"ZylonDB Sample Go CLI",
		"",
		"Configuration:",
		"  Set ZYLONDB_DIR in examples/go-sample/.env (or pass --db <dir>).",
		"",
		"Usage:",
		"  go run . demo [--db <dir>]",
		"  go run . add <collection> <json> [--db <dir>]",
		"  go run . list <collection> [field=value] [--db <dir>]",
		"  go run . get <collection> <id> [--db <dir>]",
		"  go run . remove <collection> <id> [--db <dir>]",
		"  go run . stats [--db <dir>]",
	}, "\n"))
}

func printJSON(v any) {
	b, _ := json.MarshalIndent(v, "", "  ")
	fmt.Println(string(b))
}

func runDemo(sampleRoot, override string) error {
	dbDir := resolveDBDir(sampleRoot, override)
	isTemp := dbDir == ""
	if isTemp {
		tmp, err := os.MkdirTemp("", "zylondb-go-sample-*")
		if err != nil {
			return err
		}
		dbDir = tmp
		defer os.RemoveAll(dbDir)
	}

	fmt.Printf("Opening ZylonDB at: %s\n", dbDir)
	threshold := 4
	db, err := zylondb.Open(dbDir, zylondb.OpenOptions{
		SyncPolicy:           "always",
		MaxSegmentBytes:      4 * 1024 * 1024,
		AutoCompactThreshold: &threshold,
	})
	if err != nil {
		return err
	}
	defer db.Close()

	tasks := db.Collection("tasks")
	if err := tasks.CreateIndex(zylondb.IndexOptions{
		Name:   "idx_priority",
		Fields: []string{"priority"},
		Kind:   "btree",
	}); err != nil {
		return err
	}

	t1, err := tasks.Insert(zylondb.Document{
		"title":    "Initialize ZylonDB",
		"priority": 1,
		"done":     true,
	})
	if err != nil {
		return err
	}
	if _, err := tasks.Insert(zylondb.Document{
		"title":    "Build Go sample",
		"priority": 3,
		"done":     false,
	}); err != nil {
		return err
	}
	if _, err := tasks.Insert(zylondb.Document{
		"title":    "Verify queries",
		"priority": 2,
		"done":     false,
	}); err != nil {
		return err
	}
	fmt.Println("Inserted 3 sample tasks.")

	openTasks, err := tasks.Where("done").Eq(false).Where("priority").Gte(2).Sort("priority", "desc").Limit(10).Get()
	if err != nil {
		return err
	}
	fmt.Print("High-priority open tasks: ")
	printJSON(openTasks)

	fetched, err := tasks.Get(t1["_id"].(string))
	if err != nil {
		return err
	}
	fmt.Print("Fetched by _id: ")
	printJSON(fetched)

	stats, err := db.Stats()
	if err != nil {
		return err
	}
	fmt.Print("Database stats: ")
	printJSON(stats)
	return nil
}

func run() error {
	wd, err := os.Getwd()
	if err != nil {
		return err
	}
	sampleRoot := wd
	if _, err := os.Stat(filepath.Join(wd, "examples", "go-sample", "go.mod")); err == nil {
		sampleRoot = filepath.Join(wd, "examples", "go-sample")
	}

	loadEnv(sampleRoot)
	override, rest := extractDBFlag(os.Args[1:])

	if len(rest) == 0 || rest[0] == "help" || rest[0] == "--help" {
		printHelp()
		return nil
	}

	cmd := rest[0]
	if cmd == "demo" {
		return runDemo(sampleRoot, override)
	}

	dbDir := resolveDBDir(sampleRoot, override)
	if dbDir == "" {
		return fmt.Errorf("missing database directory: set ZYLONDB_DIR in .env or pass --db <dir>")
	}

	db, err := zylondb.Open(dbDir)
	if err != nil {
		return err
	}
	defer db.Close()

	switch cmd {
	case "stats":
		stats, err := db.Stats()
		if err != nil {
			return err
		}
		cols, err := db.Collections()
		if err != nil {
			return err
		}
		printJSON(map[string]any{
			"dbDir":       dbDir,
			"stats":       stats,
			"collections": cols,
		})
	case "add":
		if len(rest) < 3 {
			return fmt.Errorf("usage: add <collection> <json> [--db <dir>]")
		}
		var doc zylondb.Document
		if err := json.Unmarshal([]byte(rest[2]), &doc); err != nil {
			return err
		}
		saved, err := db.Collection(rest[1]).Insert(doc)
		if err != nil {
			return err
		}
		printJSON(saved)
	case "list":
		if len(rest) < 2 {
			return fmt.Errorf("usage: list <collection> [field=value] [--db <dir>]")
		}
		q := db.Collection(rest[1]).Query()
		if len(rest) >= 3 {
			parts := strings.SplitN(rest[2], "=", 2)
			if len(parts) != 2 {
				return fmt.Errorf("filter must be field=value")
			}
			q = q.Where(parts[0]).Eq(parseScalar(parts[1]))
		}
		docs, err := q.Get()
		if err != nil {
			return err
		}
		printJSON(docs)
	case "get":
		if len(rest) < 3 {
			return fmt.Errorf("usage: get <collection> <id> [--db <dir>]")
		}
		doc, err := db.Collection(rest[1]).Get(rest[2])
		if err != nil {
			return err
		}
		printJSON(doc)
	case "remove":
		if len(rest) < 3 {
			return fmt.Errorf("usage: remove <collection> <id> [--db <dir>]")
		}
		deleted, err := db.Collection(rest[1]).Delete(rest[2])
		if err != nil {
			return err
		}
		printJSON(map[string]bool{"deleted": deleted})
	default:
		return fmt.Errorf("unknown command '%s'", cmd)
	}
	return nil
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintf(os.Stderr, "Error: %v\n", err)
		os.Exit(1)
	}
}
