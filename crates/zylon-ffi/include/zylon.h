#ifndef ZYLON_FFI_H
#define ZYLON_FFI_H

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

#ifdef __cplusplus
}
#endif

#endif /* ZYLON_FFI_H */
