#include "background.h"

#include <algorithm>
#include <cmath>
#include <numbers>
#include <string>

#include "whisker_mobile.h"

namespace whisker {

namespace {

float Width(const D2D1_RECT_F& rect) { return rect.right - rect.left; }
float Height(const D2D1_RECT_F& rect) { return rect.bottom - rect.top; }

struct ResolvedStop {
  D2D1_COLOR_F color;
  float position;
};

D2D1_COLOR_F Mix(const D2D1_COLOR_F& a, const D2D1_COLOR_F& b, float t) {
  return {a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t,
          a.a + (b.a - a.a) * t};
}

D2D1_COLOR_F ColorAt(const std::vector<ResolvedStop>& stops, float position) {
  if (position <= stops.front().position) return stops.front().color;
  for (size_t i = 1; i < stops.size(); ++i) {
    if (position > stops[i].position) continue;
    float distance = stops[i].position - stops[i - 1].position;
    if (distance <= 0) return stops[i].color;
    return Mix(stops[i - 1].color, stops[i].color, (position - stops[i - 1].position) / distance);
  }
  return stops.back().color;
}

// Positions along a gradient line of `length`, made non-decreasing as CSS requires.
std::vector<ResolvedStop> ResolveStops(const std::vector<GradientStop>& stops, float length) {
  std::vector<ResolvedStop> resolved;
  float previous = -INFINITY;
  for (auto const& stop : stops) {
    float position = length > 0 ? stop.position.length / length + stop.position.fraction
                                : stop.position.fraction;
    previous = std::max(previous, position);
    resolved.push_back({stop.color, previous});
  }
  return resolved;
}

winrt::com_ptr<ID2D1GradientStopCollection1> StopCollection(
    ID2D1DeviceContext* context, const std::vector<ResolvedStop>& stops, float start, float end) {
  std::vector<D2D1_GRADIENT_STOP> raw;
  for (auto const& stop : stops) raw.push_back({(stop.position - start) / (end - start), stop.color});
  winrt::com_ptr<ID2D1GradientStopCollection1> collection;
  winrt::check_hresult(context->CreateGradientStopCollection(
      raw.data(), static_cast<UINT32>(raw.size()), D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB,
      D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP,
      D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED, collection.put()));
  return collection;
}

void PaintLinear(ID2D1DeviceContext* context, const BackgroundLayer& layer, D2D1_RECT_F tile) {
  float radians = layer.degrees * std::numbers::pi_v<float> / 180;
  float dx = std::sin(radians);
  float dy = -std::cos(radians);
  float length = std::abs(Width(tile) * dx) + std::abs(Height(tile) * dy);
  if (length <= 0) return;
  auto stops = ResolveStops(layer.stops, length);
  float start = std::min(0.0f, stops.front().position);
  float end = std::max(1.0f, stops.back().position);
  if (end <= start) return;
  D2D1_POINT_2F center{(tile.left + tile.right) / 2, (tile.top + tile.bottom) / 2};
  auto point = [&](float t) {
    return D2D1_POINT_2F{center.x + dx * length * (t - 0.5f), center.y + dy * length * (t - 0.5f)};
  };
  winrt::com_ptr<ID2D1LinearGradientBrush> brush;
  winrt::check_hresult(context->CreateLinearGradientBrush(
      D2D1::LinearGradientBrushProperties(point(start), point(end)),
      StopCollection(context, stops, start, end).get(), brush.put()));
  context->FillRectangle(tile, brush.get());
}

void PaintRadial(ID2D1DeviceContext* context, const BackgroundLayer& layer, D2D1_RECT_F tile) {
  float rx = layer.radius_x.Resolve(Width(tile));
  float ry = layer.radius_y.Resolve(Height(tile));
  if (rx <= 0 || ry <= 0) return;
  auto stops = ResolveStops(layer.stops, rx);
  if (stops.front().position < 0) {
    auto first = ColorAt(stops, 0);
    std::erase_if(stops, [](const ResolvedStop& stop) { return stop.position < 0; });
    stops.insert(stops.begin(), {first, 0});
  }
  float end = std::max(1.0f, stops.back().position);
  D2D1_POINT_2F center{tile.left + layer.center_x.Resolve(Width(tile)),
                       tile.top + layer.center_y.Resolve(Height(tile))};
  winrt::com_ptr<ID2D1RadialGradientBrush> brush;
  winrt::check_hresult(context->CreateRadialGradientBrush(
      D2D1::RadialGradientBrushProperties(center, {0, 0}, rx * end, ry * end),
      StopCollection(context, stops, 0, end).get(), brush.put()));
  context->FillRectangle(tile, brush.get());
}

// Direct2D has no conic brush, so the tile is rasterized per device pixel.
void PaintConic(ID2D1DeviceContext* context, const BackgroundLayer& layer, D2D1_RECT_F tile) {
  std::vector<ResolvedStop> ordered = ResolveStops(layer.stops, 0);
  std::vector<ResolvedStop> stops{{ColorAt(ordered, 0), 0}};
  for (auto const& stop : ordered) {
    if (stop.position >= 0 && stop.position <= 1) stops.push_back(stop);
  }
  stops.push_back({ColorAt(ordered, 1), 1});
  float dpi_x = 96;
  float dpi_y = 96;
  context->GetDpi(&dpi_x, &dpi_y);
  float scale = dpi_x / 96;
  UINT32 width = std::max(1u, static_cast<UINT32>(std::ceil(Width(tile) * scale)));
  UINT32 height = std::max(1u, static_cast<UINT32>(std::ceil(Height(tile) * scale)));
  float cx = layer.center_x.Resolve(Width(tile)) * scale;
  float cy = layer.center_y.Resolve(Height(tile)) * scale;
  float start = layer.degrees / 360;
  std::vector<uint8_t> pixels(static_cast<size_t>(width) * height * 4);
  auto byte = [](float v) { return static_cast<uint8_t>(std::lround(std::clamp(v, 0.0f, 1.0f) * 255)); };
  for (UINT32 y = 0; y < height; ++y) {
    for (UINT32 x = 0; x < width; ++x) {
      float turn = std::atan2(x + 0.5f - cx, cy - (y + 0.5f)) / (2 * std::numbers::pi_v<float>) - start;
      turn -= std::floor(turn);
      auto color = ColorAt(stops, turn);
      float alpha = std::clamp(color.a, 0.0f, 1.0f);
      auto* pixel = &pixels[(static_cast<size_t>(y) * width + x) * 4];
      pixel[0] = byte(color.b * alpha);
      pixel[1] = byte(color.g * alpha);
      pixel[2] = byte(color.r * alpha);
      pixel[3] = byte(alpha);
    }
  }
  winrt::com_ptr<ID2D1Bitmap1> bitmap;
  winrt::check_hresult(context->CreateBitmap(
      D2D1::SizeU(width, height), pixels.data(), width * 4,
      D2D1::BitmapProperties1(D2D1_BITMAP_OPTIONS_NONE,
                              D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM,
                                                D2D1_ALPHA_MODE_PREMULTIPLIED),
                              dpi_x, dpi_y),
      bitmap.put()));
  context->DrawBitmap(bitmap.get(), tile);
}

float RoundTile(float tile, float extent, uint32_t repeat) {
  if (repeat != WHISKER_BACKGROUND_ROUND || tile <= 0 || extent <= 0) return tile;
  float count = std::round(extent / tile);
  return count > 65536 ? 0 : extent / std::max(1.0f, count);
}

std::vector<float> TileOrigins(float base, float tile, float lo, float hi, float cover_lo,
                               float cover_hi, uint32_t repeat) {
  if (tile <= 0 || lo >= hi || cover_lo >= cover_hi) return {};
  switch (repeat) {
    case WHISKER_BACKGROUND_NO_REPEAT:
      return {base};
    case WHISKER_BACKGROUND_SPACE: {
      float count = std::floor((hi - lo) / tile);
      if (count > 65536) return {};
      if (count < 2) return {base};
      float gap = (hi - lo - count * tile) / (count - 1);
      std::vector<float> origins;
      for (int i = 0; i < static_cast<int>(count); ++i) origins.push_back(lo + i * (tile + gap));
      return origins;
    }
    default: {
      float first = base + std::floor((cover_lo - base) / tile) * tile;
      float count = std::ceil((cover_hi - first) / tile);
      if (!(count > 0) || count > 65536) return {};
      std::vector<float> origins;
      for (int i = 0; i < static_cast<int>(count); ++i) origins.push_back(first + i * tile);
      return origins;
    }
  }
}

void PaintRaster(ID2D1DeviceContext* context, const Raster& raster, D2D1_RECT_F tile,
                 uint32_t image_rendering) {
  winrt::com_ptr<ID2D1Bitmap> bitmap;
  if (FAILED(context->CreateBitmapFromWicBitmap(raster.pixels.get(), nullptr, bitmap.put()))) return;
  auto size = bitmap->GetSize();
  // Cubic filtering rings past sharp edges when magnifying, so it is kept for minification.
  bool minifying = Width(tile) < size.width || Height(tile) < size.height;
  auto mode = image_rendering != WHISKER_IMAGE_RENDERING_AUTO ? D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
              : minifying ? D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
                          : D2D1_INTERPOLATION_MODE_LINEAR;
  context->DrawBitmap(bitmap.get(), tile, 1, mode, D2D1::RectF(0, 0, size.width, size.height));
}

// `natural` is the intrinsic size of a raster image, when there is one.
D2D1_RECT_F ImageBounds(const BackgroundLayer& layer, D2D1_RECT_F box,
                        std::optional<D2D1_SIZE_F> natural) {
  float box_w = Width(box);
  float box_h = Height(box);
  float w = natural ? natural->width : box_w;
  float h = natural ? natural->height : box_h;
  bool explicit_size = layer.size_kind == WHISKER_BACKGROUND_SIZE_EXPLICIT;
  if (explicit_size) {
    if (layer.width) w = layer.width->Resolve(box_w);
    if (layer.height) h = layer.height->Resolve(box_h);
    if (natural && !layer.height) h = w * natural->height / natural->width;
    if (natural && !layer.width) w = h * natural->width / natural->height;
  } else if (natural && layer.size_kind != WHISKER_BACKGROUND_SIZE_AUTO) {
    float sx = box_w / natural->width;
    float sy = box_h / natural->height;
    float s = layer.size_kind == WHISKER_BACKGROUND_SIZE_COVER ? std::max(sx, sy) : std::min(sx, sy);
    w = natural->width * s;
    h = natural->height * s;
  }
  float tile_w = RoundTile(w, box_w, layer.repeat_x);
  float tile_h = RoundTile(h, box_h, layer.repeat_y);
  bool round_x = layer.repeat_x == WHISKER_BACKGROUND_ROUND;
  bool round_y = layer.repeat_y == WHISKER_BACKGROUND_ROUND;
  bool natural_size = natural && layer.size_kind == WHISKER_BACKGROUND_SIZE_AUTO;
  bool auto_height = natural_size || (explicit_size && !layer.height);
  bool auto_width = natural_size || (explicit_size && !layer.width);
  if (auto_height && round_x && !round_y && w > 0) {
    tile_h = h * tile_w / w;
  } else if (auto_width && round_y && !round_x && h > 0) {
    tile_w = w * tile_h / h;
  }
  float x = box.left + layer.position_x.length + layer.position_x.fraction * (box_w - tile_w);
  float y = box.top + layer.position_y.length + layer.position_y.fraction * (box_h - tile_h);
  return {x, y, x + tile_w, y + tile_h};
}

const RoundedRect& BoxFor(uint32_t value, const BoxGeometry& boxes) {
  switch (value) {
    case WHISKER_BACKGROUND_BOX_PADDING: return boxes.padding;
    case WHISKER_BACKGROUND_BOX_CONTENT: return boxes.content;
    default: return boxes.border;
  }
}

void PaintLayer(ID2D1DeviceContext* context, ID2D1Factory* factory, const BackgroundLayer& layer,
                const BoxGeometry& boxes, uint32_t image_rendering) {
  auto positioning = BoxFor(layer.origin, boxes).rect;
  std::optional<D2D1_SIZE_F> natural;
  if (layer.raster) {
    natural = D2D1::SizeF(static_cast<float>(layer.raster->width),
                          static_cast<float>(layer.raster->height));
  }
  auto image = ImageBounds(layer, positioning, natural);
  if (Width(image) <= 0 || Height(image) <= 0) return;
  auto const& clip = BoxFor(layer.clip, boxes);
  winrt::com_ptr<ID2D1Geometry> mask;
  if (layer.clip == WHISKER_BACKGROUND_BOX_BORDER_AREA) {
    auto outer = boxes.border.Geometry(factory);
    auto inner = boxes.padding.Geometry(factory);
    ID2D1Geometry* parts[] = {outer.get(), inner.get()};
    winrt::com_ptr<ID2D1GeometryGroup> ring;
    winrt::check_hresult(factory->CreateGeometryGroup(D2D1_FILL_MODE_ALTERNATE, parts, 2, ring.put()));
    mask = ring;
  } else {
    mask = clip.Geometry(factory);
  }
  float dpi_x = 96;
  float dpi_y = 96;
  context->GetDpi(&dpi_x, &dpi_y);
  // Keeps a gradient tile's antialiased leading edge from bleeding into the pixel before it.
  float inset = layer.raster ? 0 : 0.5f / std::max(dpi_x / 96, 1.0f);
  auto cover = clip.rect;
  auto xs = TileOrigins(image.left, Width(image), positioning.left, positioning.right, cover.left,
                        cover.right, layer.repeat_x);
  auto ys = TileOrigins(image.top, Height(image), positioning.top, positioning.bottom, cover.top,
                        cover.bottom, layer.repeat_y);
  if (xs.empty() || ys.empty() || xs.size() > 65536 / ys.size()) return;
  context->PushLayer(D2D1::LayerParameters1(D2D1::InfiniteRect(), mask.get()), nullptr);
  for (float x : xs) {
    for (float y : ys) {
      D2D1_RECT_F tile{x, y, x + Width(image), y + Height(image)};
      auto tile_clip = tile;
      if (layer.repeat_x == WHISKER_BACKGROUND_NO_REPEAT && tile.left > positioning.left) {
        tile_clip.left = std::min(tile_clip.right, tile_clip.left + inset);
      }
      if (layer.repeat_y == WHISKER_BACKGROUND_NO_REPEAT && tile.top > positioning.top) {
        tile_clip.top = std::min(tile_clip.bottom, tile_clip.top + inset);
      }
      context->PushAxisAlignedClip(tile_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
      switch (layer.kind) {
        case WHISKER_BACKGROUND_LINEAR: PaintLinear(context, layer, tile); break;
        case WHISKER_BACKGROUND_RADIAL: PaintRadial(context, layer, tile); break;
        case WHISKER_BACKGROUND_CONIC: PaintConic(context, layer, tile); break;
        case WHISKER_BACKGROUND_RESOURCE:
          PaintRaster(context, *layer.raster, tile, image_rendering);
          break;
        default: break;
      }
      context->PopAxisAlignedClip();
    }
  }
  context->PopLayer();
}

}  // namespace

std::optional<BackgroundLayer> BackgroundLayer::Read(FrameReader& frame,
                                                     const ResourceService& resources) {
  BackgroundLayer layer;
  layer.kind = frame.U32();
  switch (layer.kind) {
    case WHISKER_BACKGROUND_RESOURCE:
      layer.raster = resources.Find(frame.U64());
      break;
    case WHISKER_BACKGROUND_LINEAR:
      layer.degrees = frame.F32();
      break;
    case WHISKER_BACKGROUND_RADIAL:
      layer.center_x = frame.Length();
      layer.center_y = frame.Length();
      layer.radius_x = frame.Length();
      layer.radius_y = frame.Length();
      break;
    case WHISKER_BACKGROUND_CONIC:
      layer.degrees = frame.F32();
      layer.center_x = frame.Length();
      layer.center_y = frame.Length();
      break;
    default:
      StopApp("a frame has the unknown background image " + std::to_string(layer.kind));
  }
  if (layer.kind != WHISKER_BACKGROUND_RESOURCE) {
    layer.stops = frame.List([](FrameReader& item) {
      GradientStop stop;
      stop.color = item.Color();
      stop.position = item.Length();
      return stop;
    });
  }
  layer.position_x = frame.Length();
  layer.position_y = frame.Length();
  layer.size_kind = frame.U32();
  if (frame.Bool()) layer.width = frame.Length();
  if (frame.Bool()) layer.height = frame.Length();
  layer.repeat_x = frame.U32();
  layer.repeat_y = frame.U32();
  layer.origin = frame.U32();
  layer.clip = frame.U32();
  if (layer.kind == WHISKER_BACKGROUND_RESOURCE && !layer.raster) return std::nullopt;
  return layer;
}

void PaintBackgroundLayers(ID2D1DeviceContext* context, const std::vector<BackgroundLayer>& layers,
                           const BoxGeometry& boxes, uint32_t image_rendering) {
  winrt::com_ptr<ID2D1Factory> factory;
  context->GetFactory(factory.put());
  for (auto it = layers.rbegin(); it != layers.rend(); ++it) {
    PaintLayer(context, factory.get(), *it, boxes, image_rendering);
  }
}

}  // namespace whisker
