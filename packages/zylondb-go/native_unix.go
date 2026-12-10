//go:build unix

package zylondb

/*
#cgo CFLAGS: -I${SRCDIR}/../../crates/zylon-ffi/include
#cgo LDFLAGS: -L${SRCDIR}/../../target/release -L${SRCDIR}/../../target/debug -lzylon_ffi
#include <stdlib.h>
#include "zylon.h"
*/
import "C"
import (
	"encoding/json"
	"unsafe"
)

func consumeCString(ptr *C.char) string {
	if ptr == nil {
		return ""
	}
	defer C.zylon_free_string(ptr)
	return C.GoString(ptr)
}

func nativeOpen(path string, configJSON string) (uint64, error) {
	cPath := C.CString(path)
	defer C.free(unsafe.Pointer(cPath))

	var cCfg *C.char
	if configJSON != "" {
		cCfg = C.CString(configJSON)
		defer C.free(unsafe.Pointer(cCfg))
	}

	raw := consumeCString(C.zylon_open(cPath, cCfg))
	var res struct {
		OK      bool   `json:"ok"`
		Handle  uint64 `json:"handle"`
		Code    string `json:"code"`
		Message string `json:"message"`
	}
	if err := json.Unmarshal([]byte(raw), &res); err != nil {
		return 0, &ZylonError{Code: "NATIVE_ERROR", Message: err.Error()}
	}
	if !res.OK {
		return 0, &ZylonError{Code: res.Code, Message: res.Message}
	}
	return res.Handle, nil
}

func nativeClose(handle uint64) error {
	raw := consumeCString(C.zylon_close(C.uint64_t(handle)))
	var res struct {
		OK      bool   `json:"ok"`
		Code    string `json:"code"`
		Message string `json:"message"`
	}
	if err := json.Unmarshal([]byte(raw), &res); err != nil {
		return &ZylonError{Code: "NATIVE_ERROR", Message: err.Error()}
	}
	if !res.OK {
		return &ZylonError{Code: res.Code, Message: res.Message}
	}
	return nil
}

func nativeDispatch(handle uint64, op string, payload any) (json.RawMessage, error) {
	payloadBytes, err := json.Marshal(payload)
	if err != nil {
		return nil, &ZylonError{Code: "INVALID_INPUT", Message: err.Error()}
	}

	cOp := C.CString(op)
	defer C.free(unsafe.Pointer(cOp))
	cPayload := C.CString(string(payloadBytes))
	defer C.free(unsafe.Pointer(cPayload))

	raw := consumeCString(C.zylon_dispatch(C.uint64_t(handle), cOp, cPayload))
	var res struct {
		OK      bool            `json:"ok"`
		Data    json.RawMessage `json:"data"`
		Code    string          `json:"code"`
		Message string          `json:"message"`
	}
	if err := json.Unmarshal([]byte(raw), &res); err != nil {
		return nil, &ZylonError{Code: "NATIVE_ERROR", Message: err.Error()}
	}
	if !res.OK {
		return nil, &ZylonError{Code: res.Code, Message: res.Message}
	}
	return res.Data, nil
}
