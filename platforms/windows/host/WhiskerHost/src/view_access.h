#pragma once

#include "whisker/whisker_view.h"

namespace whisker {

// What the application does with the view of a window.
struct ViewAccess {
  // Creates the Rust side before the view has a size, which builds the content after its current
  // work. The size is in logical pixels. Returns whether it exists.
  static bool Start(WhiskerView& view, float width, float height, float scale);
  // A hidden view shows no frames. Its tasks go on.
  static void SetVisible(WhiskerView& view, bool visible);
  // What Rust knows the view by.
  static void* Id(WhiskerView const& view);
};

}  // namespace whisker
