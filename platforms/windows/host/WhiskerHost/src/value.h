#pragma once

#include <windows.h>

#include <optional>
#include <string_view>

#include "whisker/module.h"
#include "whisker_mobile.h"

namespace whisker {

inline std::string_view View(const WhiskerStringRef& value) {
  return {value.ptr ? value.ptr : "", value.len};
}

inline float Number(const Value* value, float fallback = 0) {
  auto number = value ? value->AsNumber() : std::nullopt;
  return number ? static_cast<float>(*number) : fallback;
}

inline bool Flag(const Value* value) { return value && value->AsBool().value_or(false); }

}  // namespace whisker
