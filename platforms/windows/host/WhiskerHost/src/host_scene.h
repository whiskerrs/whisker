#pragma once

#include <array>
#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "background.h"
#include "clip_path.h"
#include "frame_reader.h"
#include "graphics.h"
#include "module_runtime.h"
#include "resources.h"
#include "shadow.h"
#include "text.h"
#include "whisker/visual_module.h"
#include "whisker/xaml_module.h"
#include "whisker_mobile.h"

#include <winrt/Microsoft.UI.Content.h>

namespace whisker {

// In logical pixels relative to the parent's border box.
struct Rect {
  float x = 0;
  float y = 0;
  float width = 0;
  float height = 0;

  static Rect Read(FrameReader& frame);
};

// The content box is relative to the border box.
struct Geometry {
  Rect border;
  Rect content;
};

// Mirrors the Rust scene as one Composition visual subtree per node.
class HostScene {
 public:
  HostScene(winrt::Microsoft::UI::Composition::ContainerVisual root, const TextEngine& text,
            const ResourceService& resources,
            winrt::Microsoft::UI::Composition::CompositionGraphicsDevice graphics);

  struct ViewEvent {
    uint64_t node;
    std::string name;
    Value detail;
  };

  struct ScrollEvent {
    uint64_t node;
    float left, top, width, height, viewport_width, viewport_height;
  };

  void SetFrameRequester(std::function<void()> request_frame);
  // XAML module views connect beneath this island once it exists.
  void SetParentIsland(std::function<winrt::Microsoft::UI::Content::ContentIsland()> parent);
  using AskFunction = decltype(&whisker_module_ask_named);
  // Set by the owner, because a library without an application has no such symbol to link.
  void SetAsk(AskFunction ask);
  bool Bootstrap(const WhiskerMobileBootstrap& bootstrap);
  void SetScale(float scale);
  // Stops the app if the frame does not fit what is on the screen.
  void Apply(const uint8_t* bytes, size_t size);

  // Points are logical pixels relative to the surface.
  int32_t CursorAt(float x, float y) const;
  // Scrolls the innermost enabled ScrollView under the point that can still move.
  bool ScrollAt(float x, float y, float dx, float dy);
  // The innermost enabled ScrollView under the point that can still move by the delta.
  std::optional<uint64_t> ScrollerAt(float x, float y, float dx, float dy) const;
  std::vector<ScrollEvent> TakeScrollEvents();
  std::vector<ViewEvent> TakeViewEvents();
  // Paints module views invalidated outside a frame.
  void DrawViews();
  // Runs `OnFrame` for every module view that requested one; returns whether any did.
  bool RunViewFrames(double timestamp);
  // Answers the request from the element's module view `Measurement`, if it declares one.
  bool MeasureView(const WhiskerMobileMeasureRequest& request,
                   WhiskerMobileMeasureResponse& response) const;
  // Takes keyboard focus back from any XAML module view.
  void ReleaseViewFocus();
  std::vector<std::pair<uint64_t, std::array<float, 2>>> TakeScrollOffsets();

 private:
  enum class Kind { View, ScrollView };

  struct Element {
    Kind kind = Kind::View;
    std::unordered_map<uint32_t, std::string> properties;
    std::unordered_map<uint32_t, std::string> commands;
    const ViewDefinition* view = nullptr;
    bool has_children = false;
    uint64_t scroll_event_mask = 0;
  };

  struct Scroll {
    bool horizontal = false;
    bool enabled = true;
    std::array<float, 2> offset{};
  };

  class NodeViewContext final : public ViewContext {
   public:
    NodeViewContext(HostScene& scene, uint64_t id) : scene_(scene), id_(id) {}
    winrt::Microsoft::UI::Composition::ContainerVisual Container() override;
    void Emit(std::string_view event, Value detail) override;
    std::optional<Value> Ask(std::string_view handler, Value arguments, HANDLE surface) override;
    void Invalidate() override;
    void SetCompositionSurfaceHandle(HANDLE handle) override;
    void RequestFrame() override;
    void SetObject(int64_t object) { object_ = object; }

   private:
    HostScene& scene_;
    uint64_t id_;
    int64_t object_ = 0;
  };

  // Hosts a `XamlModuleView` element in its own island linked under the node's visual.
  struct XamlSite {
    winrt::Microsoft::UI::Composition::ContainerVisual placement{nullptr};
    winrt::Microsoft::UI::Content::ChildSiteLink link{nullptr};
    winrt::Microsoft::UI::Xaml::XamlIsland island{nullptr};
    XamlSite() = default;
    XamlSite(XamlSite const&) = delete;
    XamlSite& operator=(XamlSite const&) = delete;
    ~XamlSite();
  };

  struct Node {
    winrt::Microsoft::UI::Composition::ContainerVisual visual{nullptr};
    winrt::Microsoft::UI::Composition::ContainerVisual group{nullptr};
    winrt::Microsoft::UI::Composition::CompositionVisualSurface group_surface{nullptr};
    winrt::Microsoft::UI::Composition::SpriteVisual group_sprite{nullptr};
    winrt::Microsoft::UI::Composition::SpriteVisual shadow{nullptr};
    winrt::Microsoft::UI::Composition::SpriteVisual background{nullptr};
    winrt::Microsoft::UI::Composition::SpriteVisual text_sprite{nullptr};
    winrt::Microsoft::UI::Composition::SpriteVisual view_sprite{nullptr};
    // Holds the visual of a `VisualModuleView`, which the Host only moves and sizes.
    winrt::Microsoft::UI::Composition::ContainerVisual visual_site{nullptr};
    winrt::Microsoft::UI::Composition::Visual module_visual{nullptr};
    // What the class of a view with children places inside `module_visual`, around `children_visual`.
    winrt::Microsoft::UI::Composition::ContainerVisual container{nullptr};
    // Declared before `view` so the view is destroyed first.
    std::unique_ptr<NodeViewContext> view_context;
    std::unique_ptr<ModuleView> view;
    // Declared after `view` so the island releases the element before the view is destroyed.
    std::unique_ptr<XamlSite> xaml;
    const ViewDefinition* view_definition = nullptr;
    winrt::Microsoft::UI::Composition::ContainerVisual children_visual{nullptr};
    winrt::Microsoft::UI::Composition::ContainerVisual scroll_content{nullptr};
    std::vector<uint64_t> children;
    uint64_t parent = 0;
    int32_t z_order = 0;
    uint32_t element_type = 0;
    std::optional<Scroll> scroll;
    uint64_t event_mask = 0;
    int32_t cursor = 0;
    int32_t hit_test = 0;
    std::array<float, 6> transform{1, 0, 0, 1, 0, 0};
    Geometry geometry;
    std::optional<BoxPaint> paint;
    std::vector<BackgroundLayer> layers;
    uint32_t image_rendering = 0;
    std::vector<BoxShadow> shadows;
    std::optional<ClipPath> clip_path;
    bool box_dirty = false;
    bool clip_horizontal = false;
    bool clip_vertical = false;
    bool visible = true;
    bool has_text = false;
    bool composition_surface = false;
    bool text_dirty = false;
    TextContent text;
  };

  void Clear();
  void ApplyOperation(FrameReader& frame);
  void Create(uint64_t id, uint32_t element_type);
  void Delete(uint64_t id);
  void Insert(uint64_t parent, uint64_t child, uint32_t index);
  void Detach(uint64_t child);
  void Layout(Node& node, const Geometry& geometry);
  void Flatten(Node& node);
  void FitGroup(Node& node);
  // Node-local bounds of everything the node and its unclipped descendants paint.
  D2D1_RECT_F PaintBounds(const Node& node) const;
  void UpdateClip(Node& node);
  void UpdateClipPath(Node& node);
  void SyncChildren(uint64_t parent);
  void DrawBox(Node& node);
  void DrawShadow(Node& node);
  void DrawText(Node& node);
  void CreateView(uint64_t id, const Element& element);
  void DrawView(uint64_t id, Node& node);
  void PlaceXaml(uint64_t id, Node& node);
  void PlaceVisual(Node& node);
  void SetProperty(uint64_t id, Node& node, uint32_t property, const Value& value);
  void Invoke(uint64_t id, uint32_t command, const Value& arguments);
  bool ScrollTo(uint64_t id, std::array<float, 2> offset);
  std::array<float, 2> ContentExtent(const Node& node) const;
  std::array<float, 2> MaxScrollOffset(const Node& node) const;
  std::vector<uint64_t> PaintOrder(const std::vector<uint64_t>& ids) const;
  std::optional<uint64_t> HitTest(const std::vector<uint64_t>& ids, float x, float y) const;
  const Element* ElementOf(const Node& node) const;

  winrt::Microsoft::UI::Composition::Compositor compositor_;
  winrt::Microsoft::UI::Composition::ContainerVisual root_;
  winrt::Microsoft::UI::Composition::CompositionGraphicsDevice graphics_;
  const TextEngine& text_;
  const ResourceService& resources_;
  std::unordered_map<uint64_t, Node> nodes_;
  std::vector<uint64_t> roots_;
  std::unordered_set<uint64_t> dirty_children_;
  std::unordered_map<uint32_t, Element> elements_;
  std::vector<ScrollEvent> scroll_events_;
  std::vector<ViewEvent> view_events_;
  std::unordered_set<uint64_t> dirty_views_;
  std::unordered_set<uint64_t> frame_views_;
  std::function<void()> request_frame_;
  AskFunction ask_ = nullptr;
  std::function<winrt::Microsoft::UI::Content::ContentIsland()> parent_island_;
  std::unordered_map<uint64_t, std::array<float, 2>> scroll_offsets_;
  uint64_t revision_ = 0;
  uint32_t scene_epoch_ = 0;
  float scale_ = 1;
};

}  // namespace whisker
