from typing import Any, Dict, List, Optional

from .native import native_dispatch


class FieldFilterBuilder:
    def __init__(self, query: "QueryBuilder", field: str, combiner: str = "and") -> None:
        self._query = query
        self._field = field
        self._combiner = combiner

    def _apply(self, op: str, value: Any) -> "QueryBuilder":
        node = {"type": "field", "field": self._field, "op": op, "value": value}
        if self._combiner == "and":
            return self._query.and_filter(node)
        return self._query.or_filter(node)

    def eq(self, value: Any) -> "QueryBuilder":
        return self._apply("eq", value)

    def ne(self, value: Any) -> "QueryBuilder":
        return self._apply("ne", value)

    def gt(self, value: Any) -> "QueryBuilder":
        return self._apply("gt", value)

    def gte(self, value: Any) -> "QueryBuilder":
        return self._apply("gte", value)

    def lt(self, value: Any) -> "QueryBuilder":
        return self._apply("lt", value)

    def lte(self, value: Any) -> "QueryBuilder":
        return self._apply("lte", value)

    def in_list(self, values: List[Any]) -> "QueryBuilder":
        return self._apply("in", values)

    def contains(self, value: Any) -> "QueryBuilder":
        return self._apply("contains", value)


class QueryBuilder:
    def __init__(self, handle: int, collection_name: str) -> None:
        self._handle = handle
        self._collection_name = collection_name
        self._spec: Dict[str, Any] = {"sorts": []}

    def and_filter(self, node: Dict[str, Any]) -> "QueryBuilder":
        existing = self._spec.get("filter")
        if not existing:
            self._spec["filter"] = node
        elif existing.get("type") == "and":
            existing["filters"].append(node)
        else:
            self._spec["filter"] = {"type": "and", "filters": [existing, node]}
        return self

    def or_filter(self, node: Dict[str, Any]) -> "QueryBuilder":
        existing = self._spec.get("filter")
        if not existing:
            self._spec["filter"] = node
        elif existing.get("type") == "or":
            existing["filters"].append(node)
        else:
            self._spec["filter"] = {"type": "or", "filters": [existing, node]}
        return self

    def where(self, field: str) -> FieldFilterBuilder:
        return FieldFilterBuilder(self, field, "and")

    def or_where(self, field: str) -> FieldFilterBuilder:
        return FieldFilterBuilder(self, field, "or")

    def sort(self, field: str, order: str = "asc") -> "QueryBuilder":
        self._spec["sorts"].append({"field": field, "order": order})
        return self

    def offset(self, offset: int) -> "QueryBuilder":
        self._spec["offset"] = offset
        return self

    def limit(self, limit: int) -> "QueryBuilder":
        self._spec["limit"] = limit
        return self

    def after_cursor(self, cursor_id: str) -> "QueryBuilder":
        self._spec["afterCursor"] = cursor_id
        return self

    def select(self, fields: List[str]) -> "QueryBuilder":
        self._spec["select"] = fields
        return self

    def get(self) -> List[Dict[str, Any]]:
        return native_dispatch(
            self._handle,
            "query",
            {"collection": self._collection_name, "spec": self._spec},
        )

    def first(self) -> Optional[Dict[str, Any]]:
        prev_limit = self._spec.get("limit")
        self._spec["limit"] = 1
        rows = self.get()
        if prev_limit is None:
            self._spec.pop("limit", None)
        else:
            self._spec["limit"] = prev_limit
        return rows[0] if rows else None
