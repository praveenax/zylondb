#ifndef ZYLON_FFI_H
#define ZYLON_FFI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Open a ZylonDB database directory.
 * Returns a JSON string: {"ok":true,"handle":<u64>} or {"ok":false,"code":"...","message":"..."}.
 * The caller must free the returned string with zylon_free_string().
 */
char* zylon_open(const char* path, const char* config_json);

/**
 * Dispatch an operation on an open database handle.
 * Returns a JSON string: {"ok":true,"data":...} or {"ok":false,"code":"...","message":"..."}.
 * The caller must free the returned string with zylon_free_string().
 */
char* zylon_dispatch(uint64_t handle, const char* op, const char* payload_json);

/**
 * Close an open database handle and release its lock.
 * Returns a JSON string: {"ok":true} or {"ok":false,"code":"...","message":"..."}.
 * The caller must free the returned string with zylon_free_string().
 */
char* zylon_close(uint64_t handle);

/**
 * Free a string previously returned by zylon_open, zylon_dispatch, or zylon_close.
 */
void zylon_free_string(char* ptr);

/**
 * Store a raw binary blob without JSON serialization overhead.
 * Returns 0 on success, -1 on error.
 */
int32_t zylon_put_blob(
    uint64_t handle,
    const char* collection,
    const char* id,
    const uint8_t* data,
    size_t len
);

/**
 * Retrieve a raw binary blob without JSON serialization overhead.
 * Returns 1 if found (sets *out_data and *out_len; free with zylon_free_bytes),
 * 0 if not found, or -1 on error.
 */
int32_t zylon_get_blob(
    uint64_t handle,
    const char* collection,
    const char* id,
    uint8_t** out_data,
    size_t* out_len
);

/**
 * Delete a raw binary blob.
 * Returns 1 if deleted, 0 if not found, or -1 on error.
 */
int32_t zylon_delete_blob(
    uint64_t handle,
    const char* collection,
    const char* id
);

/**
 * Free a byte buffer previously returned by zylon_get_blob.
 */
void zylon_free_bytes(uint8_t* ptr, size_t len);

#ifdef __cplusplus
}
#endif

#endif /* ZYLON_FFI_H */
