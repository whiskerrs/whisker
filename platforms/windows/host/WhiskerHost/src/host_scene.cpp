#include "host_scene.h"

#include "paint.h"
#include "value.h"

#include <algorithm>
#include <cmath>
#include <functional>
#include <string_view>
#include <utility>

#include <windows.graphics.interop.h>
#include <winrt/Microsoft.Graphics.DirectX.h>
#include <winrt/Windows.Graphics.h>
#include <winrt/Windows.Foundation.Numerics.h>
#include <winrt/Windows.UI.h>
#include <winrt/Microsoft.UI.Input.h>

namespace whisker {

namespace comp = winrt::Microsoft::UI::Composition;
namespace dx = winrt::Microsoft::Graphics::DirectX;

namespace {

constexpr float kUnclipped = 1.0e5f;
constexpr uint64_t kRoot = 0;
constexpr uint32_t kScrollToCommand = 1;
constexpr uint32_t kScrollByCommand = 2;
constexpr int32_t kHitTestNone = 1;
constexpr int32_t kHitTestBoxOnly = 2;
constexpr int32_t kHitTestDescendantsOnly = 3;

winrt::Windows::UI::Color ToColor(const D2D1_COLOR_F& c) {
  auto byte = [](float v) { return static_cast<uint8_t>(std::lround(v * 255.0f)); };
  return {byte(c.a), byte(c.r), byte(c.g), byte(c.b)};
}

TextStyle ViewTextStyle(const FrameTextStyle& text) {
  TextStyle style;
  style.font_families.assign(text.families.begin(), text.families.end());
  style.font_size = text.size;
  style.font_weight = static_cast<uint16_t>(text.weight);
  style.italic = text.style != 0;
  if (text.line_height > 0) style.line_height = text.line_height;
  style.letter_spacing = text.letter_spacing;
  style.color = text.color;
  bool rtl = text.direction == 2;
  style.direction = rtl ? TextDirection::Rtl : TextDirection::Ltr;
  switch (text.alignment) {
    case 1:
      style.alignment = TextAlignment::End;
      break;
    case 2:
      style.alignment = rtl ? TextAlignment::End : TextAlignment::Start;
      break;
    case 3:
      style.alignment = rtl ? TextAlignment::Start : TextAlignment::End;
      break;
    case 4:
      style.alignment = TextAlignment::Center;
      break;
    default:
      break;
  }
  return style;
}

// Composition may ask for the geometry in its own factory, so it is rebuilt on demand.
struct GeometrySource
    : winrt::implements<GeometrySource, winrt::Windows::Graphics::IGeometrySource2D,
                        ABI::Windows::Graphics::IGeometrySource2DInterop> {
  using Build = std::function<winrt::com_ptr<ID2D1Geometry>(ID2D1Factory*)>;
  explicit GeometrySource(Build build) : build_(std::move(build)) {}
  HRESULT __stdcall GetGeometry(ID2D1Geometry** value) override;
  HRESULT __stdcall TryGetGeometryUsingFactory(ID2D1Factory* factory,
                                               ID2D1Geometry** value) override try {
    build_(factory).copy_to(value);
    return S_OK;
  } catch (...) {
    *value = nullptr;
    return winrt::to_hresult();
  }
  Build build_;
};

ID2D1Factory* SharedFactory() {
  static winrt::com_ptr<ID2D1Factory> factory = [] {
    winrt::com_ptr<ID2D1Factory> created;
    winrt::check_hresult(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, created.put()));
    return created;
  }();
  return factory.get();
}

HRESULT __stdcall GeometrySource::GetGeometry(ID2D1Geometry** value) {
  return TryGetGeometryUsingFactory(SharedFactory(), value);
}

RoundedRect BorderShape(const std::optional<BoxPaint>& paint, const Rect& border) {
  return RoundedRect::From(D2D1::RectF(0, 0, border.width, border.height),
                           paint ? paint->radii : CornerRadii{});
}

BoxGeometry Boxes(const std::optional<BoxPaint>& paint, const Geometry& geometry) {
  auto const& border = geometry.border;
  auto const& content = geometry.content;
  auto rounded = BorderShape(paint, border);
  auto widths = paint ? BorderWidths(*paint, border.width) : std::array<float, 4>{};
  return {rounded, rounded.Shrink(widths[0], widths[1], widths[2], widths[3]),
          rounded.Shrink(content.y, border.width - content.x - content.width,
                         border.height - content.y - content.height, content.x)};
}

// Windows has no accessibility tree for the views that Rust draws.
void SkipAccessibility(FrameReader& frame) {
  auto text = [&] {
    if (frame.Bool()) frame.Text();
  };
  auto flag = [&] {
    if (frame.Bool()) frame.Bool();
  };
  text();
  text();
  text();
  text();
  frame.Bool();
  frame.Bool();
  flag();
  flag();
  text();
  flag();
}

// The `ChildPolicy::Elements` of the bootstrap.
constexpr uint8_t kElements = 1;

bool Contains(const comp::Visual& ancestor, comp::Visual visual) {
  while (visual && visual != ancestor) visual = visual.Parent();
  return visual != nullptr;
}

bool HasInsetShadow(const std::vector<BoxShadow>& shadows) {
  return std::any_of(shadows.begin(), shadows.end(), [](auto const& s) { return s.inset; });
}

}  // namespace

bool HostScene::Bootstrap(const WhiskerMobileBootstrap& bootstrap) {
  if (bootstrap.abi_major != WHISKER_MOBILE_ABI_MAJOR ||
      (bootstrap.registration_count && !bootstrap.registrations)) {
    return false;
  }
  elements_.clear();
  for (size_t i = 0; i < bootstrap.registration_count; ++i) {
    auto const& raw = bootstrap.registrations[i];
    Element element;
    element.kind = View(raw.name) == "whisker.ui/ScrollView" ? Kind::ScrollView : Kind::View;
    for (size_t p = 0; p < raw.property_count; ++p) {
      element.properties.emplace(raw.properties[p].id, std::string(View(raw.properties[p].name)));
    }
    for (size_t c = 0; c < raw.command_count; ++c) {
      element.commands.emplace(raw.commands[c].id, std::string(View(raw.commands[c].name)));
    }
    element.view = FindModuleView(View(raw.name));
    element.has_children = raw.child_policy == kElements;
    for (size_t e = 0; e < raw.event_count; ++e) {
      auto id = raw.events[e].id;
      if (View(raw.events[e].name) == "scroll" && id >= 1 && id <= 64) {
        element.scroll_event_mask = uint64_t{1} << (id - 1);
      }
    }
    elements_.emplace(raw.element_type, std::move(element));
  }
  return true;
}

HostScene::HostScene(comp::ContainerVisual root, const TextEngine& text,
                     const ResourceService& resources, comp::CompositionGraphicsDevice graphics)
    : compositor_(root.Compositor()),
      root_(std::move(root)),
      graphics_(std::move(graphics)),
      text_(text),
      resources_(resources) {}

void HostScene::SetFrameRequester(std::function<void()> request_frame) {
  request_frame_ = std::move(request_frame);
}

void HostScene::SetParentIsland(
    std::function<winrt::Microsoft::UI::Content::ContentIsland()> parent) {
  parent_island_ = std::move(parent);
}

void HostScene::SetAsk(AskFunction ask) { ask_ = ask; }

void HostScene::SetScale(float scale) {
  if (scale == scale_) return;
  scale_ = scale;
  for (auto& [id, node] : nodes_) {
    node.box_dirty = true;
    if (node.has_text) node.text_dirty = true;
    if (node.view) dirty_views_.insert(id);
  }
}

Rect Rect::Read(FrameReader& frame) {
  Rect rect;
  rect.x = frame.F32();
  rect.y = frame.F32();
  rect.width = frame.F32();
  rect.height = frame.F32();
  return rect;
}

void HostScene::Apply(const uint8_t* bytes, size_t size) try {
  FrameReader frame(bytes, size);
  bool snapshot = frame.U32() == WHISKER_FRAME_SNAPSHOT;
  auto epoch = frame.U32();
  auto base = frame.U64();
  auto target = frame.U64();
  if (snapshot) {
    Clear();
  } else if (epoch != scene_epoch_ || base != revision_) {
    StopApp("a frame is for another state of the screen");
  }
  auto operations = frame.Take(frame.U32());
  while (!operations.AtEnd()) ApplyOperation(operations);
  if (!frame.AtEnd()) StopApp("a frame has properties that only other Hosts take by number");
  for (auto parent : dirty_children_) SyncChildren(parent);
  dirty_children_.clear();
  for (auto& [id, node] : nodes_) {
    if (node.box_dirty) DrawBox(node);
    if (node.text_dirty) DrawText(node);
  }
  DrawViews();
  for (auto& [id, node] : nodes_) {
    if (node.group) FitGroup(node);
  }
  scene_epoch_ = epoch;
  revision_ = target;
} catch (winrt::hresult_error const& error) {
  StopApp("a frame failed: " + winrt::to_string(error.message()));
} catch (std::exception const& error) {
  StopApp("a frame failed: " + std::string(error.what()));
}

void HostScene::Clear() {
  root_.Children().RemoveAll();
  nodes_.clear();
  roots_.clear();
  dirty_children_.clear();
  scroll_events_.clear();
  scroll_offsets_.clear();
  view_events_.clear();
  dirty_views_.clear();
}

void HostScene::ApplyOperation(FrameReader& frame) {
  auto tag = frame.U32();
  auto id = frame.U64();
  if (tag == WHISKER_OP_CREATE) {
    Create(id, frame.U32());
    return;
  }
  auto it = nodes_.find(id);
  if (it == nodes_.end()) StopApp("operation " + std::to_string(tag) + " without a node");
  auto& node = it->second;
  switch (tag) {
    case WHISKER_OP_DELETE:
      Delete(id);
      break;
    case WHISKER_OP_INSERT:
    case WHISKER_OP_MOVE: {
      auto parent = frame.U64();
      Insert(parent, id, frame.U32());
      break;
    }
    case WHISKER_OP_REMOVE:
      frame.U64();
      Detach(id);
      break;
    case WHISKER_OP_LAYOUT: {
      auto border = Rect::Read(frame);
      Layout(node, {border, Rect::Read(frame)});
      if (node.view) dirty_views_.insert(id);
      break;
    }
    case WHISKER_OP_PAINT:
      node.paint = BoxPaint::Read(frame);
      node.box_dirty = true;
      UpdateClip(node);
      UpdateClipPath(node);
      PlaceVisual(node);
      break;
    case WHISKER_OP_BACKGROUND_LAYERS:
      node.layers.clear();
      for (auto count = frame.U32(); count > 0; --count) {
        if (auto layer = BackgroundLayer::Read(frame, resources_)) {
          node.layers.push_back(std::move(*layer));
        }
      }
      node.box_dirty = true;
      break;
    case WHISKER_OP_BOX_SHADOWS:
      node.shadows = frame.List(BoxShadow::Read);
      node.box_dirty = true;
      break;
    case WHISKER_OP_IMAGE_RENDERING:
      node.image_rendering = frame.U32();
      node.box_dirty = true;
      break;
    case WHISKER_OP_CLIP_PATH:
      node.clip_path.reset();
      if (frame.Bool()) node.clip_path = ClipPath::Read(frame);
      UpdateClipPath(node);
      break;
    case WHISKER_OP_CLIP:
      node.clip_horizontal = frame.Bool();
      node.clip_vertical = frame.Bool();
      UpdateClip(node);
      break;
    case WHISKER_OP_TRANSFORM: {
      std::array<float, 16> m;
      for (auto& value : m) value = frame.F32();
      node.transform = {m[0], m[1], m[4], m[5], m[12], m[13]};
      node.visual.TransformMatrix({m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9],
                                   m[10], m[11], m[12], m[13], m[14], m[15]});
      break;
    }
    case WHISKER_OP_OPACITY: {
      auto opacity = frame.F32();
      if (opacity < 1 && !node.group) Flatten(node);
      if (node.group) {
        node.group_sprite.Opacity(opacity);
      } else {
        node.visual.Opacity(opacity);
      }
      break;
    }
    case WHISKER_OP_VISIBILITY:
      node.visible = frame.Bool();
      node.background.IsVisible(node.visible);
      if (node.shadow) node.shadow.IsVisible(node.visible);
      if (node.text_sprite) node.text_sprite.IsVisible(node.visible);
      if (node.view_sprite) node.view_sprite.IsVisible(node.visible);
      if (node.visual_site) node.visual_site.IsVisible(node.visible);
      if (node.xaml) node.xaml->placement.IsVisible(node.visible);
      break;
    case WHISKER_OP_Z_ORDER:
      node.z_order = frame.I32();
      dirty_children_.insert(node.parent);
      break;
    case WHISKER_OP_PROPERTY: {
      auto property = frame.U32();
      SetProperty(id, node, property, frame.Value());
      break;
    }
    case WHISKER_OP_CLEAR_PROPERTY:
      SetProperty(id, node, frame.U32(), {});
      break;
    case WHISKER_OP_EVENT_MASK:
      node.event_mask = frame.U64();
      break;
    case WHISKER_OP_HIT_TEST:
      node.hit_test = frame.I32();
      break;
    case WHISKER_OP_CURSOR:
      node.cursor = frame.I32();
      break;
    case WHISKER_OP_COMMAND: {
      auto command = frame.U32();
      Invoke(id, command, frame.Value());
      break;
    }
    case WHISKER_OP_TEXT:
      node.text = TextContent::Read(frame);
      node.has_text = true;
      node.text_dirty = true;
      break;
    case WHISKER_OP_TEXT_STYLE: {
      auto style = FrameTextStyle::Read(frame);
      if (node.view) {
        if (node.view_definition->text_style) {
          node.view_definition->text_style(*node.view, ViewTextStyle(style));
        }
        break;
      }
      auto text = std::move(node.text.text);
      node.text = TextContent::From(style);
      node.text.text = std::move(text);
      node.has_text = true;
      node.text_dirty = true;
      break;
    }
    case WHISKER_OP_ACCESSIBILITY:
      SkipAccessibility(frame);
      break;
    case WHISKER_OP_BACKDROP_BLUR:
      frame.F32();
      break;
    case WHISKER_OP_CAPTURE:
    case WHISKER_OP_RELEASE_CAPTURE:
      frame.U64();
      break;
    default:
      StopApp("a frame has the unknown operation " + std::to_string(tag));
  }
}

void HostScene::Create(uint64_t id, uint32_t element_type) {
  Node node;
  node.element_type = element_type;
  node.visual = compositor_.CreateContainerVisual();
  node.background = compositor_.CreateSpriteVisual();
  node.children_visual = compositor_.CreateContainerVisual();
  node.visual.Children().InsertAtTop(node.background);
  node.visual.Children().InsertAtTop(node.children_visual);
  auto [created, is_new] = nodes_.emplace(id, std::move(node));
  if (!is_new) StopApp("a frame creates a node twice");
  roots_.push_back(id);
  dirty_children_.insert(kRoot);
  auto element = ElementOf(created->second);
  if (!element) return;
  if (element->kind == Kind::ScrollView) {
    auto& scroller = created->second;
    scroller.scroll.emplace();
    scroller.scroll_content = compositor_.CreateContainerVisual();
    scroller.children_visual.Children().InsertAtTop(scroller.scroll_content);
    UpdateClip(scroller);
  }
  if (element->view) CreateView(id, *element);
}

// Composition fades each child separately (even under a LayerVisual), so translucent nodes draw
// their subtree into one surface and fade that.
void HostScene::Flatten(Node& node) {
  auto size = node.visual.Size();
  node.visual.Children().RemoveAll();
  node.group = compositor_.CreateContainerVisual();
  node.group.Size(size);
  auto children = node.group.Children();
  if (node.shadow) children.InsertAtTop(node.shadow);
  children.InsertAtTop(node.background);
  if (node.view_sprite) children.InsertAtTop(node.view_sprite);
  if (node.visual_site) children.InsertAtTop(node.visual_site);
  if (node.text_sprite) children.InsertAtTop(node.text_sprite);
  if (!node.container) children.InsertAtTop(node.children_visual);
  node.group_surface = compositor_.CreateVisualSurface();
  node.group_surface.SourceVisual(node.group);
  node.group_surface.SourceSize(size);
  node.group_sprite = compositor_.CreateSpriteVisual();
  node.group_sprite.Size(size);
  node.group_sprite.Brush(compositor_.CreateSurfaceBrush(node.group_surface));
  node.visual.Children().InsertAtTop(node.group_sprite);
  FitGroup(node);
}

void HostScene::FitGroup(Node& node) {
  auto bounds = PaintBounds(node);
  D2D1_SIZE_F size{std::max(0.0f, bounds.right - bounds.left), std::max(0.0f, bounds.bottom - bounds.top)};
  node.group_surface.SourceOffset({bounds.left, bounds.top});
  node.group_surface.SourceSize({size.width, size.height});
  node.group_sprite.Offset({bounds.left, bounds.top, 0});
  node.group_sprite.Size({size.width, size.height});
}

D2D1_RECT_F HostScene::PaintBounds(const Node& node) const {
  auto const& border = node.geometry.border;
  float extent = OuterShadowExtent(node.shadows);
  D2D1_RECT_F bounds{-extent, -extent, border.width + extent, border.height + extent};
  auto unite = [&bounds](D2D1_RECT_F r) {
    if (r.right <= r.left || r.bottom <= r.top) return;
    bounds = {std::min(bounds.left, r.left), std::min(bounds.top, r.top),
              std::max(bounds.right, r.right), std::max(bounds.bottom, r.bottom)};
  };
  if (node.has_text) {
    auto const& content = node.geometry.content;
    float overflow = node.text.PaintOverflow();
    unite({content.x - overflow, content.y - overflow, content.x + content.width + overflow,
           content.y + content.height + overflow});
  }
  bool clip_x = node.clip_horizontal || node.scroll;
  bool clip_y = node.clip_vertical || node.scroll;
  for (auto id : node.children) {
    auto const& child = nodes_.at(id);
    auto r = PaintBounds(child);
    auto const& m = child.transform;
    float xs[4];
    float ys[4];
    D2D1_POINT_2F corners[] = {{r.left, r.top}, {r.right, r.top}, {r.left, r.bottom}, {r.right, r.bottom}};
    for (int i = 0; i < 4; ++i) {
      xs[i] = corners[i].x * m[0] + corners[i].y * m[2] + m[4] + child.geometry.border.x;
      ys[i] = corners[i].x * m[1] + corners[i].y * m[3] + m[5] + child.geometry.border.y;
    }
    D2D1_RECT_F mapped{*std::min_element(xs, xs + 4), *std::min_element(ys, ys + 4),
                       *std::max_element(xs, xs + 4), *std::max_element(ys, ys + 4)};
    if (clip_x) {
      mapped.left = std::max(mapped.left, 0.0f);
      mapped.right = std::min(mapped.right, border.width);
    }
    if (clip_y) {
      mapped.top = std::max(mapped.top, 0.0f);
      mapped.bottom = std::min(mapped.bottom, border.height);
    }
    unite(mapped);
  }
  return bounds;
}

void HostScene::Delete(uint64_t id) {
  auto it = nodes_.find(id);
  if (it == nodes_.end()) return;
  for (auto child : std::vector<uint64_t>(it->second.children)) Delete(child);
  Detach(id);
  roots_.erase(std::remove(roots_.begin(), roots_.end(), id), roots_.end());
  dirty_children_.insert(kRoot);
  dirty_children_.erase(id);
  dirty_views_.erase(id);
  nodes_.erase(id);
  scroll_offsets_.erase(id);
}

void HostScene::Detach(uint64_t child) {
  auto& node = nodes_.at(child);
  if (node.parent == kRoot) return;
  auto& siblings = nodes_.at(node.parent).children;
  siblings.erase(std::remove(siblings.begin(), siblings.end(), child), siblings.end());
  dirty_children_.insert(node.parent);
  node.parent = kRoot;
  roots_.push_back(child);
  dirty_children_.insert(kRoot);
}

void HostScene::Insert(uint64_t parent, uint64_t child, uint32_t index) {
  auto& node = nodes_.at(child);
  if (node.parent == kRoot) {
    roots_.erase(std::remove(roots_.begin(), roots_.end(), child), roots_.end());
    dirty_children_.insert(kRoot);
  } else {
    auto& siblings = nodes_.at(node.parent).children;
    siblings.erase(std::remove(siblings.begin(), siblings.end(), child), siblings.end());
    dirty_children_.insert(node.parent);
  }
  auto& children = nodes_.at(parent).children;
  index = std::min<uint32_t>(index, static_cast<uint32_t>(children.size()));
  children.insert(children.begin() + index, child);
  node.parent = parent;
  dirty_children_.insert(parent);
}

void HostScene::SyncChildren(uint64_t parent) {
  std::vector<uint64_t> order;
  comp::VisualCollection collection{nullptr};
  if (parent == kRoot) {
    order = roots_;
    collection = root_.Children();
  } else {
    auto it = nodes_.find(parent);
    if (it == nodes_.end()) return;
    order = it->second.children;
    auto const& node = it->second;
    collection = (node.scroll_content ? node.scroll_content : node.children_visual).Children();
  }
  order = PaintOrder(order);
  collection.RemoveAll();
  for (auto id : order) {
    auto visual = nodes_.at(id).visual;
    if (auto old = visual.Parent()) old.Children().Remove(visual);
    collection.InsertAtTop(visual);
  }
}

void HostScene::Layout(Node& node, const Geometry& geometry) {
  node.geometry = geometry;
  auto const& border = geometry.border;
  node.visual.Offset({border.x, border.y, 0});
  node.visual.Size({border.width, border.height});
  node.background.Size({border.width, border.height});
  node.children_visual.Size({border.width, border.height});
  if (node.scroll_content) node.scroll_content.Size({border.width, border.height});
  if (node.group) node.group.Size({border.width, border.height});
  UpdateClip(node);
  UpdateClipPath(node);
  node.box_dirty = true;
  if (node.has_text) node.text_dirty = true;
  PlaceVisual(node);
}

void HostScene::UpdateClip(Node& node) {
  auto const& clipped = node.container ? node.visual_site : node.children_visual;
  bool horizontal = node.clip_horizontal || node.scroll;
  bool vertical = node.clip_vertical || node.scroll;
  if (!horizontal && !vertical) {
    clipped.Clip(nullptr);
    return;
  }
  auto const& border = node.geometry.border;
  auto padding = Boxes(node.paint, node.geometry).padding;
  if (horizontal && vertical && !padding.IsRectilinear()) {
    auto source = winrt::make<GeometrySource>(
        [padding](ID2D1Factory* factory) { return padding.Geometry(factory).as<ID2D1Geometry>(); });
    auto geometry = compositor_.CreatePathGeometry(comp::CompositionPath(source));
    clipped.Clip(compositor_.CreateGeometricClip(geometry));
    return;
  }
  auto const& box = padding.rect;
  clipped.Clip(compositor_.CreateInsetClip(horizontal ? box.left : -kUnclipped,
                                           vertical ? box.top : -kUnclipped,
                                           horizontal ? border.width - box.right : -kUnclipped,
                                           vertical ? border.height - box.bottom : -kUnclipped));
}

void HostScene::UpdateClipPath(Node& node) {
  if (!node.clip_path) {
    node.visual.Clip(nullptr);
    return;
  }
  auto source = winrt::make<GeometrySource>(
      [clip = *node.clip_path, boxes = Boxes(node.paint, node.geometry)](ID2D1Factory* factory) {
        return clip.Geometry(factory, boxes);
      });
  auto geometry = compositor_.CreatePathGeometry(comp::CompositionPath(source));
  node.visual.Clip(compositor_.CreateGeometricClip(geometry));
}

void HostScene::DrawBox(Node& node) {
  node.box_dirty = false;
  DrawShadow(node);
  auto const& border = node.geometry.border;
  if (!node.paint && node.layers.empty() && !HasInsetShadow(node.shadows)) {
    node.background.Brush(nullptr);
    return;
  }
  auto const paint = node.paint.value_or(BoxPaint{});
  if ((node.layers.empty() && !HasInsetShadow(node.shadows) &&
       !NeedsBoxSurface(paint, border.width, border.height)) ||
      border.width <= 0 || border.height <= 0) {
    node.background.Brush(compositor_.CreateColorBrush(ToColor(paint.background)));
    return;
  }
  winrt::Windows::Graphics::SizeInt32 pixels{
      static_cast<int32_t>(std::ceil(border.width * scale_)),
      static_cast<int32_t>(std::ceil(border.height * scale_))};
  auto surface = graphics_.CreateDrawingSurface2(pixels, dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,
                                                 dx::DirectXAlphaMode::Premultiplied);
  auto brush = compositor_.CreateSurfaceBrush(surface);
  brush.Stretch(comp::CompositionStretch::Fill);
  node.background.Brush(brush);
  DrawSurface(surface, scale_, [&](ID2D1DeviceContext* context) {
    auto const& content = node.geometry.content;
    PaintBox(context, paint, node.layers, node.shadows, node.image_rendering, border.width,
             border.height,
             {content.x, content.y, content.x + content.width, content.y + content.height});
  });
}

void HostScene::DrawShadow(Node& node) {
  auto const& border = node.geometry.border;
  float extent = OuterShadowExtent(node.shadows);
  bool outer = std::any_of(node.shadows.begin(), node.shadows.end(),
                           [](auto const& s) { return !s.inset; });
  if (!outer || border.width <= 0 || border.height <= 0) {
    if (node.shadow) node.shadow.Brush(nullptr);
    return;
  }
  if (!node.shadow) {
    node.shadow = compositor_.CreateSpriteVisual();
    node.shadow.IsVisible(node.visible);
    (node.group ? node.group : node.visual).Children().InsertAtBottom(node.shadow);
  }
  float width = border.width + extent * 2;
  float height = border.height + extent * 2;
  winrt::Windows::Graphics::SizeInt32 pixels{static_cast<int32_t>(std::ceil(width * scale_)),
                                             static_cast<int32_t>(std::ceil(height * scale_))};
  auto surface = graphics_.CreateDrawingSurface2(pixels, dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,
                                                 dx::DirectXAlphaMode::Premultiplied);
  auto brush = compositor_.CreateSurfaceBrush(surface);
  brush.Stretch(comp::CompositionStretch::Fill);
  node.shadow.Brush(brush);
  node.shadow.Offset({-extent, -extent, 0});
  node.shadow.Size({width, height});
  auto rounded = BorderShape(node.paint, border);
  DrawSurface(surface, scale_, [&](ID2D1DeviceContext* context) {
    D2D1_MATRIX_3X2_F transform;
    context->GetTransform(&transform);
    context->SetTransform(D2D1::Matrix3x2F::Translation(extent, extent) * transform);
    PaintOuterShadows(context, node.shadows, rounded);
  });
}

void HostScene::DrawText(Node& node) {
  node.text_dirty = false;
  auto const& content = node.geometry.content;
  if (content.width <= 0 || content.height <= 0 || node.text.text.empty()) {
    if (node.text_sprite) node.text_sprite.Brush(nullptr);
    return;
  }
  if (!node.text_sprite) {
    node.text_sprite = compositor_.CreateSpriteVisual();
    node.text_sprite.IsVisible(node.visible);
    auto parent = node.group ? node.group : node.visual;
    parent.Children().InsertAbove(node.text_sprite, node.background);
  }
  float overflow = node.text.PaintOverflow();
  float width = content.width + overflow * 2;
  float height = content.height + overflow * 2;
  winrt::Windows::Graphics::SizeInt32 pixels{static_cast<int32_t>(std::ceil(width * scale_)),
                                             static_cast<int32_t>(std::ceil(height * scale_))};
  auto surface = graphics_.CreateDrawingSurface2(pixels, dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,
                                                 dx::DirectXAlphaMode::Premultiplied);
  auto brush = compositor_.CreateSurfaceBrush(surface);
  brush.Stretch(comp::CompositionStretch::Fill);
  node.text_sprite.Brush(brush);
  node.text_sprite.Offset({content.x - overflow, content.y - overflow, 0});
  node.text_sprite.Size({width, height});
  DrawSurface(surface, scale_, [&](ID2D1DeviceContext* context) {
    D2D1_MATRIX_3X2_F transform;
    context->GetTransform(&transform);
    context->SetTransform(D2D1::Matrix3x2F::Translation(overflow, overflow) * transform);
    text_.Draw(context, node.text, content.width);
  });
}

const HostScene::Element* HostScene::ElementOf(const Node& node) const {
  auto it = elements_.find(node.element_type);
  return it == elements_.end() ? nullptr : &it->second;
}

void HostScene::SetProperty(uint64_t id, Node& node, uint32_t property, const Value& value) {
  auto element = ElementOf(node);
  if (!element) return;
  auto name = element->properties.find(property);
  if (name == element->properties.end()) return;
  if (node.view) {
    if (name->second == "whisker-object") {
      node.view_context->SetObject(value.AsInt().value_or(0));
      return;
    }
    auto handler = node.view_definition->properties.find(name->second);
    if (handler != node.view_definition->properties.end()) {
      handler->second(*node.view, value);
      dirty_views_.insert(id);
    }
    return;
  }
  if (!node.scroll) return;
  if (name->second == "scroll-orientation") {
    node.scroll->horizontal = value.AsString() == "horizontal";
  } else if (name->second == "enable-scroll") {
    node.scroll->enabled = value.AsBool().value_or(true);
  }
}

void HostScene::Invoke(uint64_t id, uint32_t command, const Value& arguments) {
  auto& node = nodes_.at(id);
  if (node.view) {
    auto element = ElementOf(node);
    if (!element) return;
    auto name = element->commands.find(command);
    if (name == element->commands.end()) return;
    auto handler = node.view_definition->commands.find(name->second);
    if (handler != node.view_definition->commands.end()) {
      handler->second(*node.view, arguments);
      dirty_views_.insert(id);
    }
    return;
  }
  if (!node.scroll || (command != kScrollToCommand && command != kScrollByCommand)) return;
  float distance = Number(arguments.Get("offset"));
  auto offset = node.scroll->offset;
  size_t axis = node.scroll->horizontal ? 0 : 1;
  offset[axis] = command == kScrollByCommand ? offset[axis] + distance : distance;
  ScrollTo(id, offset);
}

std::array<float, 2> HostScene::ContentExtent(const Node& node) const {
  auto const& border = node.geometry.border;
  auto const& content = node.geometry.content;
  float trailing_x = border.width - content.x - content.width;
  float trailing_y = border.height - content.y - content.height;
  std::array<float, 2> extent{border.width, border.height};
  for (auto child : node.children) {
    auto const& rect = nodes_.at(child).geometry.border;
    extent[0] = std::max(extent[0], rect.x + rect.width + trailing_x);
    extent[1] = std::max(extent[1], rect.y + rect.height + trailing_y);
  }
  return extent;
}

std::array<float, 2> HostScene::MaxScrollOffset(const Node& node) const {
  if (!node.scroll) return {0, 0};
  auto extent = ContentExtent(node);
  auto const& border = node.geometry.border;
  std::array<float, 2> max{std::max(0.0f, extent[0] - border.width),
                           std::max(0.0f, extent[1] - border.height)};
  max[node.scroll->horizontal ? 1 : 0] = 0;
  return max;
}

bool HostScene::ScrollTo(uint64_t id, std::array<float, 2> offset) {
  auto& node = nodes_.at(id);
  if (!node.scroll) return false;
  auto max = MaxScrollOffset(node);
  std::array<float, 2> clamped{std::clamp(offset[0], 0.0f, max[0]),
                               std::clamp(offset[1], 0.0f, max[1])};
  if (clamped == node.scroll->offset) return false;
  node.scroll->offset = clamped;
  node.scroll_content.Offset({-clamped[0], -clamped[1], 0});
  scroll_offsets_[id] = clamped;
  auto element = ElementOf(node);
  if (element && (node.event_mask & element->scroll_event_mask)) {
    auto extent = ContentExtent(node);
    scroll_events_.push_back({id, clamped[0], clamped[1], extent[0], extent[1],
                              node.geometry.border.width, node.geometry.border.height});
  }
  return true;
}

std::vector<uint64_t> HostScene::PaintOrder(const std::vector<uint64_t>& ids) const {
  auto order = ids;
  std::stable_sort(order.begin(), order.end(), [this](uint64_t a, uint64_t b) {
    return nodes_.at(a).z_order < nodes_.at(b).z_order;
  });
  return order;
}

std::optional<uint64_t> HostScene::HitTest(const std::vector<uint64_t>& ids, float x,
                                           float y) const {
  auto order = PaintOrder(ids);
  for (auto it = order.rbegin(); it != order.rend(); ++it) {
    auto const& node = nodes_.at(*it);
    if (!node.visible || node.hit_test == kHitTestNone) continue;
    auto const& border = node.geometry.border;
    auto const& m = node.transform;
    float px = x - border.x - m[4];
    float py = y - border.y - m[5];
    float determinant = m[0] * m[3] - m[1] * m[2];
    if (determinant == 0) continue;
    float lx = (px * m[3] - py * m[2]) / determinant;
    float ly = (py * m[0] - px * m[1]) / determinant;
    bool inside = lx >= 0 && ly >= 0 && lx < border.width && ly < border.height;
    bool clips = node.scroll || (node.clip_horizontal && node.clip_vertical);
    if (node.hit_test != kHitTestBoxOnly && (inside || !clips)) {
      float sx = node.scroll ? node.scroll->offset[0] : 0;
      float sy = node.scroll ? node.scroll->offset[1] : 0;
      if (auto hit = HitTest(node.children, lx + sx, ly + sy)) return hit;
    }
    if (inside && node.hit_test != kHitTestDescendantsOnly) return *it;
  }
  return std::nullopt;
}

int32_t HostScene::CursorAt(float x, float y) const {
  auto hit = HitTest(roots_, x, y);
  for (auto id = hit; id && *id != kRoot;) {
    auto const& node = nodes_.at(*id);
    if (node.cursor != 0) return node.cursor;
    id = node.parent;
  }
  return 0;
}

bool HostScene::ScrollAt(float x, float y, float dx, float dy) {
  auto id = ScrollerAt(x, y, dx, dy);
  if (!id) return false;
  auto const& scroll = *nodes_.at(*id).scroll;
  size_t axis = scroll.horizontal ? 0 : 1;
  std::array<float, 2> delta{dx, dy};
  auto offset = scroll.offset;
  offset[axis] += delta[axis] == 0 ? delta[1 - axis] : delta[axis];
  return ScrollTo(*id, offset);
}

std::optional<uint64_t> HostScene::ScrollerAt(float x, float y, float dx, float dy) const {
  auto hit = HitTest(roots_, x, y);
  for (auto id = hit; id && *id != kRoot;) {
    auto const& node = nodes_.at(*id);
    if (node.scroll && node.scroll->enabled) {
      size_t axis = node.scroll->horizontal ? 0 : 1;
      std::array<float, 2> delta{dx, dy};
      float amount = delta[axis] == 0 ? delta[1 - axis] : delta[axis];
      float current = node.scroll->offset[axis];
      if (std::clamp(current + amount, 0.0f, MaxScrollOffset(node)[axis]) != current) return *id;
    }
    id = node.parent;
  }
  return std::nullopt;
}

void HostScene::CreateView(uint64_t id, const Element& element) {
  auto const& definition = *element.view;
  auto& node = nodes_.at(id);
  node.view_definition = &definition;
  node.view_context = std::make_unique<NodeViewContext>(*this, id);
  if (element.has_children) {
    node.visual.Children().Remove(node.children_visual);
    node.container = compositor_.CreateContainerVisual();
    node.container.RelativeSizeAdjustment({1, 1});
    node.container.Children().InsertAtTop(node.children_visual);
  }
  node.view = definition.create(*node.view_context);
  auto visual_view = dynamic_cast<VisualModuleView*>(node.view.get());
  if (!visual_view != !node.container) {
    StopApp("the class of `" + definition.name +
            "` has to be a `VisualModuleView` if it has `children`, and only then");
  }
  if (visual_view) {
    node.module_visual = visual_view->Visual();
    if (!Contains(node.module_visual, node.container)) {
      StopApp("the class of `" + definition.name +
              "` did not add `Container()` to its visual in the constructor");
    }
    node.module_visual.RelativeSizeAdjustment({0, 0});
    node.visual_site = compositor_.CreateContainerVisual();
    node.visual_site.IsVisible(node.visible);
    node.visual_site.Children().InsertAtTop(node.module_visual);
    node.visual.Children().InsertAbove(node.visual_site, node.background);
    return;
  }
  if (dynamic_cast<XamlModuleView*>(node.view.get())) {
    node.xaml = std::make_unique<XamlSite>();
    node.xaml->placement = compositor_.CreateContainerVisual();
    node.xaml->placement.IsVisible(node.visible);
    node.visual.Children().InsertAbove(node.xaml->placement, node.background);
    dirty_views_.insert(id);
    return;
  }
  node.view_sprite = compositor_.CreateSpriteVisual();
  node.view_sprite.IsVisible(node.visible);
  node.visual.Children().InsertAbove(node.view_sprite, node.background);
}

HostScene::XamlSite::~XamlSite() {
  if (link) link.Close();
  if (island) island.Close();
}

void HostScene::PlaceVisual(Node& node) {
  if (!node.visual_site) return;
  auto const& border = node.geometry.border;
  auto padding = Boxes(node.paint, node.geometry).padding.rect;
  node.visual_site.Size({border.width, border.height});
  node.module_visual.Offset({padding.left, padding.top, 0});
  node.module_visual.Size({padding.right - padding.left, padding.bottom - padding.top});
  // Keeps the children in the coordinates of this node.
  node.children_visual.Offset({-padding.left, -padding.top, 0});
}

void HostScene::PlaceXaml(uint64_t id, Node& node) {
  auto& site = *node.xaml;
  auto const& content = node.geometry.content;
  site.placement.Offset({content.x, content.y, 0});
  site.placement.Size({content.width, content.height});
  if (!site.link) {
    auto parent = parent_island_ ? parent_island_() : nullptr;
    if (!parent) {
      // The Host's own island appears once its XAML root is loaded; retry on the next frame.
      dirty_views_.insert(id);
      if (request_frame_) request_frame_();
      return;
    }
    site.link = winrt::Microsoft::UI::Content::ChildSiteLink::Create(parent, site.placement);
    site.island = winrt::Microsoft::UI::Xaml::XamlIsland();
    site.island.Content(static_cast<XamlModuleView&>(*node.view).Element());
    site.link.Connect(site.island.ContentIsland());
  }
  site.link.ActualSize({content.width, content.height});
}

bool HostScene::MeasureView(const WhiskerMobileMeasureRequest& request,
                            WhiskerMobileMeasureResponse& response) const {
  if (request.kind == WHISKER_MEASURE_TEXT) return false;
  auto element = elements_.find(request.element_type);
  if (element == elements_.end() || !element->second.view || !element->second.view->measure) {
    return false;
  }
  response.key = request.key;
  response.environment_epoch = request.environment_epoch;
  MeasureRequest measure;
  if (request.available_width_kind == 0) measure.available_width = request.available_width;
  if (request.available_height_kind == 0) measure.available_height = request.available_height;
  if (request.known_mask & 1) measure.known_width = request.known_width;
  if (request.known_mask & 2) measure.known_height = request.known_height;
  measure.payload_version = request.payload_version;
  measure.payload = FromRaw(request.payload);
  auto size = element->second.view->measure(measure);
  if (!size) {
    response.status = WHISKER_MEASURE_UNSUPPORTED;
    response.reason = 1;
    return true;
  }
  response.status = WHISKER_MEASURE_READY;
  response.width = request.known_mask & 1 ? request.known_width : size->width;
  response.height = request.known_mask & 2 ? request.known_height : size->height;
  return true;
}

void HostScene::ReleaseViewFocus() {
  auto parent = parent_island_ ? parent_island_() : nullptr;
  if (!parent) return;
  for (auto& [id, node] : nodes_) {
    if (!node.xaml || !node.xaml->island) continue;
    auto focus = winrt::Microsoft::UI::Input::InputFocusController::GetForIsland(
        node.xaml->island.ContentIsland());
    if (focus.HasFocus()) {
      winrt::Microsoft::UI::Input::InputFocusController::GetForIsland(parent).TrySetFocus();
      return;
    }
  }
}

void HostScene::DrawViews() {
  for (auto id : std::exchange(dirty_views_, {})) {
    auto it = nodes_.find(id);
    if (it != nodes_.end() && it->second.view) DrawView(id, it->second);
  }
}

void HostScene::DrawView(uint64_t id, Node& node) {
  if (node.visual_site) return;
  if (node.xaml) {
    PlaceXaml(id, node);
    return;
  }
  auto const& content = node.geometry.content;
  if (node.composition_surface) {
    node.view_sprite.Offset({content.x, content.y, 0});
    node.view_sprite.Size({content.width, content.height});
    frame_views_.insert(id);
    return;
  }
  if (content.width <= 0 || content.height <= 0) {
    node.view_sprite.Brush(nullptr);
    return;
  }
  winrt::Windows::Graphics::SizeInt32 pixels{static_cast<int32_t>(std::ceil(content.width * scale_)),
                                             static_cast<int32_t>(std::ceil(content.height * scale_))};
  auto surface = graphics_.CreateDrawingSurface2(pixels, dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,
                                                 dx::DirectXAlphaMode::Premultiplied);
  auto brush = compositor_.CreateSurfaceBrush(surface);
  brush.Stretch(comp::CompositionStretch::Fill);
  node.view_sprite.Brush(brush);
  node.view_sprite.Offset({content.x, content.y, 0});
  node.view_sprite.Size({content.width, content.height});
  DrawSurface(surface, scale_, [&](ID2D1DeviceContext* context) {
    node.view->Draw(context, content.width, content.height);
  });
}

comp::ContainerVisual HostScene::NodeViewContext::Container() {
  auto const& node = scene_.nodes_.at(id_);
  if (!node.container) StopApp("only a `#[whisker::view(children)]` has a `Container()`");
  return node.container;
}

void HostScene::NodeViewContext::Emit(std::string_view event, Value detail) {
  scene_.view_events_.push_back({id_, std::string(event), std::move(detail)});
  if (scene_.request_frame_) scene_.request_frame_();
}

std::optional<Value> HostScene::NodeViewContext::Ask(std::string_view handler, Value arguments,
                                                     HANDLE surface) {
  if (!object_ || !scene_.ask_) return std::nullopt;
  std::optional<Value> answer;
  RawEncoder encoder;
  scene_.ask_(
      object_, reinterpret_cast<const uint8_t*>(handler.data()), handler.size(),
      encoder.Encode(arguments), surface,
      [](void* answer, const WhiskerValueRaw* value) {
        *static_cast<std::optional<Value>*>(answer) = FromRaw(value);
      },
      &answer);
  return answer;
}

bool HostScene::RunViewFrames(double timestamp) {
  if (frame_views_.empty()) return false;
  for (auto id : std::exchange(frame_views_, {})) {
    auto it = nodes_.find(id);
    if (it == nodes_.end() || !it->second.view) continue;
    auto const& content = it->second.geometry.content;
    it->second.view->OnFrame(timestamp, content.width, content.height, scale_);
  }
  return true;
}

void HostScene::NodeViewContext::SetCompositionSurfaceHandle(HANDLE handle) {
  auto it = scene_.nodes_.find(id_);
  if (it == scene_.nodes_.end() || !it->second.view_sprite) return;
  winrt::com_ptr<::IUnknown> raw;
  winrt::check_hresult(scene_.compositor_.as<ICompositorSwapChainInterop>()
                           ->CreateCompositionSurfaceForHandle(handle, raw.put()));
  auto brush = scene_.compositor_.CreateSurfaceBrush(
      raw.as<winrt::Microsoft::UI::Composition::ICompositionSurface>());
  brush.Stretch(winrt::Microsoft::UI::Composition::CompositionStretch::Fill);
  it->second.view_sprite.Brush(brush);
  it->second.composition_surface = true;
  scene_.dirty_views_.insert(id_);
  if (scene_.request_frame_) scene_.request_frame_();
}

void HostScene::NodeViewContext::RequestFrame() {
  scene_.frame_views_.insert(id_);
}

void HostScene::NodeViewContext::Invalidate() {
  scene_.dirty_views_.insert(id_);
  if (scene_.request_frame_) scene_.request_frame_();
}

std::vector<HostScene::ViewEvent> HostScene::TakeViewEvents() { return std::exchange(view_events_, {}); }

std::vector<HostScene::ScrollEvent> HostScene::TakeScrollEvents() {
  return std::exchange(scroll_events_, {});
}

std::vector<std::pair<uint64_t, std::array<float, 2>>> HostScene::TakeScrollOffsets() {
  std::vector<std::pair<uint64_t, std::array<float, 2>>> offsets(scroll_offsets_.begin(),
                                                                 scroll_offsets_.end());
  scroll_offsets_.clear();
  return offsets;
}

}  // namespace whisker
