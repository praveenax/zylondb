package zylondb

import "encoding/json"

type sortSpec struct {
	Field string `json:"field"`
	Order string `json:"order"`
}

type querySpec struct {
	Filter      map[string]any `json:"filter,omitempty"`
	Sorts       []sortSpec     `json:"sorts"`
	Offset      *int           `json:"offset,omitempty"`
	Limit       *int           `json:"limit,omitempty"`
	AfterCursor string         `json:"afterCursor,omitempty"`
	Select      []string       `json:"select,omitempty"`
}

// FieldFilterBuilder constructs field-level filter predicates.
type FieldFilterBuilder struct {
	query    *QueryBuilder
	field    string
	combiner string
}

func (f *FieldFilterBuilder) apply(op string, value any) *QueryBuilder {
	node := map[string]any{
		"type":  "field",
		"field": f.field,
		"op":    op,
		"value": value,
	}
	if f.combiner == "or" {
		return f.query.orFilter(node)
	}
	return f.query.andFilter(node)
}

func (f *FieldFilterBuilder) Eq(value any) *QueryBuilder       { return f.apply("eq", value) }
func (f *FieldFilterBuilder) Ne(value any) *QueryBuilder       { return f.apply("ne", value) }
func (f *FieldFilterBuilder) Gt(value any) *QueryBuilder       { return f.apply("gt", value) }
func (f *FieldFilterBuilder) Gte(value any) *QueryBuilder      { return f.apply("gte", value) }
func (f *FieldFilterBuilder) Lt(value any) *QueryBuilder       { return f.apply("lt", value) }
func (f *FieldFilterBuilder) Lte(value any) *QueryBuilder      { return f.apply("lte", value) }
func (f *FieldFilterBuilder) In(values []any) *QueryBuilder    { return f.apply("in", values) }
func (f *FieldFilterBuilder) Contains(value any) *QueryBuilder { return f.apply("contains", value) }

// QueryBuilder builds and executes filtered, sorted, and paginated queries.
type QueryBuilder struct {
	handle     uint64
	collection string
	spec       querySpec
}

func newQueryBuilder(handle uint64, collection string) *QueryBuilder {
	return &QueryBuilder{
		handle:     handle,
		collection: collection,
		spec:       querySpec{Sorts: []sortSpec{}},
	}
}

func (q *QueryBuilder) andFilter(node map[string]any) *QueryBuilder {
	if q.spec.Filter == nil {
		q.spec.Filter = node
	} else if q.spec.Filter["type"] == "and" {
		filters := q.spec.Filter["filters"].([]map[string]any)
		q.spec.Filter["filters"] = append(filters, node)
	} else {
		q.spec.Filter = map[string]any{
			"type":    "and",
			"filters": []map[string]any{q.spec.Filter, node},
		}
	}
	return q
}

func (q *QueryBuilder) orFilter(node map[string]any) *QueryBuilder {
	if q.spec.Filter == nil {
		q.spec.Filter = node
	} else if q.spec.Filter["type"] == "or" {
		filters := q.spec.Filter["filters"].([]map[string]any)
		q.spec.Filter["filters"] = append(filters, node)
	} else {
		q.spec.Filter = map[string]any{
			"type":    "or",
			"filters": []map[string]any{q.spec.Filter, node},
		}
	}
	return q
}

func (q *QueryBuilder) Where(field string) *FieldFilterBuilder {
	return &FieldFilterBuilder{query: q, field: field, combiner: "and"}
}

func (q *QueryBuilder) OrWhere(field string) *FieldFilterBuilder {
	return &FieldFilterBuilder{query: q, field: field, combiner: "or"}
}

func (q *QueryBuilder) Sort(field string, order string) *QueryBuilder {
	if order != "desc" {
		order = "asc"
	}
	q.spec.Sorts = append(q.spec.Sorts, sortSpec{Field: field, Order: order})
	return q
}

func (q *QueryBuilder) Offset(offset int) *QueryBuilder {
	q.spec.Offset = &offset
	return q
}

func (q *QueryBuilder) Limit(limit int) *QueryBuilder {
	q.spec.Limit = &limit
	return q
}

func (q *QueryBuilder) AfterCursor(cursorID string) *QueryBuilder {
	q.spec.AfterCursor = cursorID
	return q
}

func (q *QueryBuilder) Select(fields ...string) *QueryBuilder {
	q.spec.Select = fields
	return q
}

func (q *QueryBuilder) Get() ([]Document, error) {
	raw, err := nativeDispatch(q.handle, "query", map[string]any{
		"collection": q.collection,
		"spec":       q.spec,
	})
	if err != nil {
		return nil, err
	}
	var docs []Document
	if err := json.Unmarshal(raw, &docs); err != nil {
		return nil, err
	}
	return docs, nil
}

func (q *QueryBuilder) First() (Document, error) {
	prev := q.spec.Limit
	one := 1
	q.spec.Limit = &one
	docs, err := q.Get()
	q.spec.Limit = prev
	if err != nil || len(docs) == 0 {
		return nil, err
	}
	return docs[0], nil
}
