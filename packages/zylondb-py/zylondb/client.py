from typing import Any, Dict, List, Optional

from .errors import ZylonError
from .native import native_close, native_dispatch, native_open
from .query import FieldFilterBuilder, QueryBuilder


class Collection:
    def __init__(self, handle: int, name: str) -> None:
        self._handle = handle
        self.name = name

    def insert(self, doc: Dict[str, Any]) -> Dict[str, Any]:
        return native_dispatch(
            self._handle,
            "insert",
            {"collection": self.name, "doc": doc},
        )

    def insert_with_ttl(self, doc: Dict[str, Any], ttl_ms: int) -> Dict[str, Any]:
        return native_dispatch(
            self._handle,
            "insertWithTtl",
            {"collection": self.name, "doc": doc, "ttlMs": ttl_ms},
        )

    def upsert(self, doc: Dict[str, Any]) -> Dict[str, Any]:
        return native_dispatch(
            self._handle,
            "upsert",
            {"collection": self.name, "doc": doc},
        )

    def get(self, doc_id: str) -> Optional[Dict[str, Any]]:
        return native_dispatch(
            self._handle,
            "get",
            {"collection": self.name, "id": doc_id},
        )

    def ttl(self, doc_id: str) -> Optional[int]:
        return native_dispatch(
            self._handle,
            "ttl",
            {"collection": self.name, "id": doc_id},
        )

    def delete(self, doc_id: str) -> bool:
        return bool(
            native_dispatch(
                self._handle,
                "delete",
                {"collection": self.name, "id": doc_id},
            )
        )

    def count(self) -> int:
        return int(
            native_dispatch(self._handle, "count", {"collection": self.name})
        )

    def create_index(
        self,
        name: str,
        fields: List[str],
        *,
        kind: str = "btree",
        unique: bool = False,
    ) -> None:
        native_dispatch(
            self._handle,
            "createIndex",
            {
                "collection": self.name,
                "name": name,
                "fields": fields,
                "kind": kind,
                "unique": unique,
            },
        )

    def where(self, field: str) -> FieldFilterBuilder:
        return QueryBuilder(self._handle, self.name).where(field)

    def query(self) -> QueryBuilder:
        return QueryBuilder(self._handle, self.name)


class ZylonDB:
    def __init__(self, handle: int) -> None:
        self._handle = handle
        self._closed = False

    @classmethod
    def open(
        cls,
        path: str,
        *,
        sync_policy: Optional[str] = None,
        sync_interval_ms: Optional[int] = None,
        max_segment_bytes: Optional[int] = None,
        auto_compact_threshold: Optional[int] = None,
    ) -> "ZylonDB":
        config: Dict[str, Any] = {}
        if sync_policy is not None:
            config["syncPolicy"] = sync_policy
        if sync_interval_ms is not None:
            config["syncIntervalMs"] = sync_interval_ms
        if max_segment_bytes is not None:
            config["maxSegmentBytes"] = max_segment_bytes
        if auto_compact_threshold is not None:
            config["autoCompactThreshold"] = auto_compact_threshold

        handle = native_open(path, config if config else None)
        return cls(handle)

    def collection(self, name: str) -> Collection:
        if self._closed:
            raise ZylonError("CLOSED", "Database is closed")
        return Collection(self._handle, name)

    def stats(self) -> Dict[str, Any]:
        return native_dispatch(self._handle, "stats", {})

    def collections(self) -> List[str]:
        return native_dispatch(self._handle, "collections", {})

    def compact(self) -> Dict[str, Any]:
        return native_dispatch(self._handle, "compact", {})

    def close(self) -> None:
        if not self._closed:
            native_close(self._handle)
            self._closed = True

    def __enter__(self) -> "ZylonDB":
        return self

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        self.close()
