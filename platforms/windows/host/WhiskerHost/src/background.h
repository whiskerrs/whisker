#pragma once

#include <windows.h>

#include <optional>
#include <vector>

#include <d2d1_1.h>

#include "frame_reader.h"
#include "paint.h"
#include "resources.h"

namespace whisker {

struct GradientStop {
  D2D1_COLOR_F color;
  LengthPercentage position;
};

struct BackgroundLayer {
  uint32_t kind = 0;
  float degrees = 0;
  LengthPercentage center_x;
  LengthPercentage center_y;
  LengthPercentage radius_x;
  LengthPercentage radius_y;
  std::vector<GradientStop> stops;
  std::optional<Raster> raster;
  LengthPercentage position_x;
  LengthPercentage position_y;
  uint32_t size_kind = 0;
  // Only for an explicit size, which has at least one of them.
  std::optional<LengthPercentage> width;
  std::optional<LengthPercentage> height;
  uint32_t repeat_x = 0;
  uint32_t repeat_y = 0;
  uint32_t origin = 0;
  uint32_t clip = 0;

  // A resource layer whose raster is not ready yet yields nothing.
  static std::optional<BackgroundLayer> Read(FrameReader& frame, const ResourceService& resources);
};

// The border, padding, and content boxes of one node in its own border-box space.
struct BoxGeometry {
  RoundedRect border;
  RoundedRect padding;
  RoundedRect content;
};

// `layers` are ordered front to back, as CSS lists them.
void PaintBackgroundLayers(ID2D1DeviceContext* context, const std::vector<BackgroundLayer>& layers,
                           const BoxGeometry& boxes, uint32_t image_rendering);

}  // namespace whisker
