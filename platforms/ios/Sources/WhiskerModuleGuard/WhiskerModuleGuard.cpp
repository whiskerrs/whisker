#include "WhiskerModuleGuard.h"

static WhiskerModuleGuardedBody guarded_body;

void whisker_module_guard_set_body(WhiskerModuleGuardedBody body) { guarded_body = body; }

void whisker_module_guard(void *data, uint32_t method, const void *arguments, size_t count,
                          void *answer) {
    [&]() noexcept { guarded_body(data, method, arguments, count, answer); }();
}
