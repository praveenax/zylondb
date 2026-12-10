package zylondb

import "fmt"

// ZylonError represents a structured error returned by the ZylonDB native engine.
type ZylonError struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func (e *ZylonError) Error() string {
	return fmt.Sprintf("%s: %s", e.Code, e.Message)
}
