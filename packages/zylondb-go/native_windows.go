//go:build windows

package zylondb

import (
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"sync"
	"syscall"
	"unsafe"
)

type nativeLib struct {
	dll        *syscall.DLL
	open       *syscall.Proc
	dispatch   *syscall.Proc
	close      *syscall.Proc
	freeString *syscall.Proc
}

var (
	libOnce sync.Once
	libInst *nativeLib
	libErr  error
)

func loadNative() (*nativeLib, error) {
	libOnce.Do(func() {
		var candidates []string
		if env := os.Getenv("ZYLON_FFI_PATH"); env != "" {
			if abs, err := filepath.Abs(env); err == nil {
				candidates = append(candidates, abs)
			}
		}

		_, file, _, ok := runtime.Caller(0)
		if ok {
			pkgDir := filepath.Dir(file)
			candidates = append(candidates,
				filepath.Join(pkgDir, "native", "zylon_ffi.dll"),
				filepath.Join(pkgDir, "..", "..", "target", "release", "zylon_ffi.dll"),
				filepath.Join(pkgDir, "..", "..", "target", "debug", "zylon_ffi.dll"),
			)
		}

		var dll *syscall.DLL
		for _, candidate := range candidates {
			if _, err := os.Stat(candidate); err == nil {
				loaded, err := syscall.LoadDLL(candidate)
				if err == nil {
					dll = loaded
					break
				}
			}
		}
		if dll == nil {
			libErr = &ZylonError{
				Code:    "NATIVE_ERROR",
				Message: "could not locate zylon_ffi.dll; build zylon-ffi or set ZYLON_FFI_PATH",
			}
			return
		}

		openProc, err := dll.FindProc("zylon_open")
		if err != nil {
			libErr = err
			return
		}
		dispatchProc, err := dll.FindProc("zylon_dispatch")
		if err != nil {
			libErr = err
			return
		}
		closeProc, err := dll.FindProc("zylon_close")
		if err != nil {
			libErr = err
			return
		}
		freeProc, err := dll.FindProc("zylon_free_string")
		if err != nil {
			libErr = err
			return
		}

		libInst = &nativeLib{
			dll:        dll,
			open:       openProc,
			dispatch:   dispatchProc,
			close:      closeProc,
			freeString: freeProc,
		}
	})
	return libInst, libErr
}

func cBytes(s string) ([]byte, uintptr) {
	b := make([]byte, len(s)+1)
	copy(b, s)
	return b, uintptr(unsafe.Pointer(&b[0]))
}

func consumeCString(lib *nativeLib, ptr uintptr) string {
	if ptr == 0 {
		return ""
	}
	defer lib.freeString.Call(ptr)

	base := unsafe.Pointer(ptr)
	length := 0
	for {
		if *(*byte)(unsafe.Add(base, length)) == 0 {
			break
		}
		length++
	}
	if length == 0 {
		return ""
	}
	out := make([]byte, length)
	copy(out, unsafe.Slice((*byte)(base), length))
	return string(out)
}

func nativeOpen(path string, configJSON string) (uint64, error) {
	lib, err := loadNative()
	if err != nil {
		return 0, err
	}

	pathBuf, pathPtr := cBytes(path)
	var cfgBuf []byte
	var cfgPtr uintptr
	if configJSON != "" {
		cfgBuf, cfgPtr = cBytes(configJSON)
	}

	ptr, _, _ := lib.open.Call(pathPtr, cfgPtr)
	runtime.KeepAlive(pathBuf)
	runtime.KeepAlive(cfgBuf)

	raw := consumeCString(lib, ptr)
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
	lib, err := loadNative()
	if err != nil {
		return err
	}

	ptr, _, _ := lib.close.Call(uintptr(handle))
	raw := consumeCString(lib, ptr)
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
	lib, err := loadNative()
	if err != nil {
		return nil, err
	}

	payloadBytes, err := json.Marshal(payload)
	if err != nil {
		return nil, &ZylonError{Code: "INVALID_INPUT", Message: err.Error()}
	}

	opBuf, opPtr := cBytes(op)
	payloadBuf, payloadPtr := cBytes(string(payloadBytes))

	ptr, _, _ := lib.dispatch.Call(uintptr(handle), opPtr, payloadPtr)
	runtime.KeepAlive(opBuf)
	runtime.KeepAlive(payloadBuf)

	raw := consumeCString(lib, ptr)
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
