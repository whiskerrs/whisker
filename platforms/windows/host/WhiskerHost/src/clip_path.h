#pragma once

#include <windows.h>

#include <array>
#include <vector>

#include <d2d1_1.h>
#include <winrt/base.h>

#include "background.h"
#include "frame_reader.h"
#include "paint.h"

namespace whisker {

struct PathCommand {
  uint32_t kind = 0;
  // The x and y of up to three points.
  std::array<LengthPercentage, 6> points{};
};

// A clip-path basic shape.
struct ClipPath {
  uint32_t reference_box = 0;
  uint32_t shape_kind = 0;
  // The top, right, bottom and left edges of an inset, or the two radii and the center.
  std::array<LengthPercentage, 4> values{};
  CornerRadii radii;
  bool even_odd = false;
  std::vector<PathCommand> commands;

  static ClipPath Read(FrameReader& frame);
  winrt::com_ptr<ID2D1Geometry> Geometry(ID2D1Factory* factory, const BoxGeometry& boxes) const;
};

}  // namespace whisker
