# ZylonDB Go SDK

Go bindings for ZylonDB powered by `zylon_ffi`:
- **Windows:** Pure Go runtime loading via `syscall.LoadDLL` (no C compiler / `cgo` required).
- **Linux / macOS:** `cgo` linking against `libzylon_ffi` using `crates/zylon-ffi/include/zylon.h`.

## Usage

```go
package main

import (
	"fmt"
	"log"

	zylondb "github.com/zylondb/zylondb-go"
)

func main() {
	db, err := zylondb.Open("./data")
	if err != nil {
		log.Fatal(err)
	}
	defer db.Close()

	users := db.Collection("users")
	_, err = users.Insert(zylondb.Document{
		"name": "Alice",
		"age":  28,
		"city": "Chennai",
	})
	if err != nil {
		log.Fatal(err)
	}

	results, err := users.Where("age").Gte(18).Sort("age", "desc").Limit(10).Get()
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println(results)
}
```

## Running Tests

```powershell
cargo build -p zylon-ffi
cd packages\zylondb-go
go test -v ./...
```
