#pragma once

#include <jni.h>
#include <stdbool.h>

/// Caches `rs.whisker.module.ModuleGlue` and installs the resolver of generated glue.
bool whisker_module_init(JavaVM* vm, JNIEnv* env);
