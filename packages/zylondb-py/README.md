# ZylonDB Python SDK

Python bindings for ZylonDB using `ctypes` over `zylon_ffi` (`zylon_ffi.dll` / `libzylon_ffi.so` / `libzylon_ffi.dylib`).

## Usage

```python
from zylondb import ZylonDB

with ZylonDB.open("./data") as db:
    users = db.collection("users")
    users.insert({"name": "Alice", "age": 28, "city": "Chennai"})

    results = (
        users.where("age")
        .gte(18)
        .sort("age", "desc")
        .limit(10)
        .get()
    )
    print(results)
```

## Running Tests

```powershell
cargo build --release -p zylon-ffi
python -m unittest discover -s packages/zylondb-py/tests
```
