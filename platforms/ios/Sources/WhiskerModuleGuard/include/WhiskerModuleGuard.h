#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef void (*WhiskerModuleGuardedBody)(void *data, uint32_t method, const void *arguments,
                                         size_t count, void *answer);

/// Set once, before Rust can call `whisker_module_guard`.
void whisker_module_guard_set_body(WhiskerModuleGuardedBody body);

/// An `NSException` ends the app here, before it reaches Rust, so the crash
/// report keeps the place where it was thrown.
void whisker_module_guard(void *data, uint32_t method, const void *arguments, size_t count,
                          void *answer);

#ifdef __cplusplus
}
#endif
