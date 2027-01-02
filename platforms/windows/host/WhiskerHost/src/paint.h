#pragma once

#include <windows.h>

#include <array>
#include <string_view>
#include <vector>
#include <d2d1_1.h>
#include <winrt/base.h>

#include "frame_reader.h"

namespace whisker {

// Transparent for a name that CSS does not have.
D2D1_COLOR_F NamedColor(std::string_view name);

// In top-left, top-right, bottom-right, bottom-left order.
struct CornerRadii {
  std::array<LengthPercentage, 4> horizontal{};
  std::array<LengthPercentage, 4> vertical{};

  static CornerRadii Read(FrameReader& frame);
};

// The sides are in top, right, bottom, left order.
struct BoxPaint {
  D2D1_COLOR_F background{};
  std::array<LengthPercentage, 4> widths{};
  std::array<D2D1_COLOR_F, 4> colors{};
  std::array<uint32_t, 4> styles{};
  CornerRadii radii;

  static BoxPaint Read(FrameReader& frame);
};

// A box with elliptical corners in top-left, top-right, bottom-right, bottom-left order.
struct RoundedRect {
  D2D1_RECT_F rect{};
  std::array<D2D1_SIZE_F, 4> radii{};

  static RoundedRect From(D2D1_RECT_F rect, const CornerRadii& radii);
  void FitRadii();
  bool IsRectilinear() const;
  RoundedRect Shrink(float top, float right, float bottom, float left) const;
  winrt::com_ptr<ID2D1PathGeometry> Geometry(ID2D1Factory* factory) const;
};

// Border widths in top, right, bottom, left order; `none` and `hidden` edges are zero.
std::array<float, 4> BorderWidths(const BoxPaint& paint, float width);

// True when the paint needs more than a flat rectangle of its background color.
bool NeedsBoxSurface(const BoxPaint& paint, float width, float height);

struct BackgroundLayer;
struct BoxShadow;

// `content` is the content box in border-box space.
void PaintBox(ID2D1DeviceContext* context, const BoxPaint& paint,
              const std::vector<BackgroundLayer>& layers, const std::vector<BoxShadow>& shadows,
              uint32_t image_rendering, float width, float height, D2D1_RECT_F content);

}  // namespace whisker
