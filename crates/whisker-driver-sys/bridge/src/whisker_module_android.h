#pragma once

#include <jni.h>
#include <stdbool.h>

/// Caches `rs.whisker.module.ModuleGlue` and installs the resolver of generated glue.
bool whisker_module_init(JavaVM* vm, JNIEnv* env);

/// The `WhiskerView` whose `module_data` is `data`, or NULL. The caller does not own the reference.
jobject whisker_android_view(void* data);
