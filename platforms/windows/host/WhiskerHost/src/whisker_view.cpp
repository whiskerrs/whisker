#include "whisker/whisker_view.h"

#include <array>
#include <cmath>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <tuple>
#include <utility>
#include <vector>

#include <winrt/Microsoft.UI.Dispatching.h>

#include <winrt/Microsoft.UI.Input.h>
#include <winrt/Microsoft.UI.Xaml.Hosting.h>
#include <winrt/Microsoft.UI.Xaml.Input.h>
#include <winrt/Microsoft.UI.Xaml.Media.h>
#include <winrt/Microsoft.UI.Xaml.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.System.h>

#include "capabilities.h"
#include "graphics.h"
#include "host_scene.h"
#include "view_access.h"

namespace whisker {

namespace xaml = winrt::Microsoft::UI::Xaml;
namespace input = winrt::Microsoft::UI::Input;

namespace {

constexpr uint64_t kMousePointer = 1;
constexpr float kWheelStep = 48.0f;

input::InputSystemCursorShape CursorShape(int32_t keyword) {
  using Shape = input::InputSystemCursorShape;
  switch (keyword) {
    case 4: return Shape::Help;
    case 5: case 17: case 18: return Shape::Hand;
    case 6: return Shape::AppStarting;
    case 7: return Shape::Wait;
    case 8: case 9: return Shape::Cross;
    case 10: case 11: return Shape::IBeam;
    case 14: return Shape::SizeAll;
    case 15: case 16: return Shape::UniversalNo;
    case 19: case 22: case 24: case 29: return Shape::SizeWestEast;
    case 20: case 21: case 23: case 30: return Shape::SizeNorthSouth;
    case 25: case 28: case 31: return Shape::SizeNortheastSouthwest;
    case 26: case 27: case 32: return Shape::SizeNorthwestSoutheast;
    default: return Shape::Arrow;
  }
}

// Whisker numbers buttons left, middle, right, back, forward with bits 1, 4, 2, 8, 16.
int16_t ChangedButton(input::PointerUpdateKind kind) {
  using Kind = input::PointerUpdateKind;
  switch (kind) {
    case Kind::LeftButtonPressed: case Kind::LeftButtonReleased: return 0;
    case Kind::MiddleButtonPressed: case Kind::MiddleButtonReleased: return 1;
    case Kind::RightButtonPressed: case Kind::RightButtonReleased: return 2;
    case Kind::XButton1Pressed: case Kind::XButton1Released: return 3;
    case Kind::XButton2Pressed: case Kind::XButton2Released: return 4;
    default: return -1;
  }
}

uint32_t HeldButtons(input::PointerPointProperties const& properties) {
  return (properties.IsLeftButtonPressed() ? 1u : 0u) |
         (properties.IsRightButtonPressed() ? 2u : 0u) |
         (properties.IsMiddleButtonPressed() ? 4u : 0u) |
         (properties.IsXButton1Pressed() ? 8u : 0u) | (properties.IsXButton2Pressed() ? 16u : 0u);
}

double Now() { return static_cast<double>(GetTickCount64()); }

}  // namespace

struct WhiskerView::Impl : std::enable_shared_from_this<WhiskerView::Impl> {
  xaml::Controls::Panel host;
  TextEngine text;
  ResourceService resources;
  std::vector<WhiskerMobileResourceEvent> resource_events;
  std::optional<HostScene> scene;
  std::mutex module_events_mutex;
  std::vector<std::tuple<std::string, std::string, Value>> module_events;
  winrt::Microsoft::UI::Dispatching::DispatcherQueue queue =
      winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread();
  std::optional<ModuleServices> services;
  void* handle = nullptr;
  bool creating = false;
  bool visible = true;
  bool frame_requested = true;
  float width = 0;
  float height = 0;
  float scale = 1;
  int32_t cursor = -1;
  winrt::event_token rendering{};

  explicit Impl(xaml::Controls::Panel panel) : host(std::move(panel)) {
    auto compositor = xaml::Hosting::ElementCompositionPreview::GetElementVisual(host).Compositor();
    auto root = compositor.CreateContainerVisual();
    xaml::Hosting::ElementCompositionPreview::SetElementChildVisual(host, root);
    scene.emplace(root, text, resources, CreateGraphicsDevice(compositor));
    scene->SetFrameRequester([this] { frame_requested = true; });
    scene->SetAsk(&whisker_module_ask_named);
    scene->SetParentIsland([this]() -> winrt::Microsoft::UI::Content::ContentIsland {
      auto root = host.XamlRoot();
      return root ? root.ContentIsland() : nullptr;
    });
    // Module events may come from any thread and leave on the next tick.
    services.emplace([this](std::string module, std::string event, Value payload) {
      {
        std::lock_guard lock(module_events_mutex);
        module_events.emplace_back(std::move(module), std::move(event), std::move(payload));
      }
      queue.TryEnqueue(Guarded([](Impl& self) { self.frame_requested = true; }));
    });
    // Events go out from the next tick so they never re-enter the runtime mid-command.
    resources.SetEventSink([this](const WhiskerMobileResourceEvent& event) {
      resource_events.push_back(event);
      frame_requested = true;
    });
  }

  // Runs `call` unless the view is gone by then, and keeps it until `call` returns.
  template <typename Call>
  auto Guarded(Call call) {
    return [weak = weak_from_this(), call](auto const&... arguments) {
      if (auto self = weak.lock()) call(*self, arguments...);
    };
  }

  template <typename Call>
  auto OnPointer(Call call) {
    return Guarded([call](Impl& self, auto&&, xaml::Input::PointerRoutedEventArgs const& e) {
      call(self, e);
    });
  }

  void Connect() {
    using Args = xaml::Input::PointerRoutedEventArgs;
    rendering = xaml::Media::CompositionTarget::Rendering(
        Guarded([](Impl& self, auto&&...) { self.Tick(); }));
    host.PointerPressed(OnPointer([](Impl& self, Args const& e) {
      self.scene->ReleaseViewFocus();
      self.host.CapturePointer(e.Pointer());
      self.Pointer(e, WHISKER_POINTER_DOWN);
    }));
    host.PointerMoved(
        OnPointer([](Impl& self, Args const& e) { self.Pointer(e, WHISKER_POINTER_MOVE); }));
    host.PointerReleased(OnPointer([](Impl& self, Args const& e) {
      self.Pointer(e, WHISKER_POINTER_UP);
      self.host.ReleasePointerCapture(e.Pointer());
    }));
    host.PointerCanceled(
        OnPointer([](Impl& self, Args const& e) { self.Pointer(e, WHISKER_POINTER_CANCEL); }));
    host.PointerWheelChanged(OnPointer([](Impl& self, Args const& e) { self.WheelChanged(e); }));
  }

  void Close() {
    xaml::Media::CompositionTarget::Rendering(rendering);
    if (handle) whisker_view_destroy(std::exchange(handle, nullptr));
    visible = false;
    services.reset();
  }

  bool Start() {
    if (handle || creating) return handle != nullptr;
    creating = true;
    auto capabilities = HostCapabilities();
    handle = whisker_view_create(width, height, scale, &capabilities, &OnRequestFrame, this,
                                 &OnBootstrap, this, &OnMeasure, this, &OnUnusedFrame, this,
                                 &OnResourceCommand, this, &OnInvokeModule, &OnObserveModule, this);
    creating = false;
    if (handle) whisker_view_present_bytes(handle, &OnPresent, this);
    return handle != nullptr;
  }

  void SetVisible(bool value) {
    if (visible == value) return;
    visible = value;
    if (!handle) return;
    if (value) {
      whisker_view_resume(handle);
      frame_requested = true;
    } else {
      whisker_view_pause(handle);
    }
  }

  void Tick() {
    if (!visible) {
      if (handle) DispatchModuleEvents();
      return;
    }
    float w = static_cast<float>(host.ActualWidth());
    float h = static_cast<float>(host.ActualHeight());
    if (w <= 0 || h <= 0) return;
    float s = host.XamlRoot() ? static_cast<float>(host.XamlRoot().RasterizationScale()) : 1.0f;
    if (w != width || h != height || s != scale) {
      width = w;
      height = h;
      scale = s;
      scene->SetScale(s);
      frame_requested = true;
    }
    if (!Start()) return;
    DispatchScrollEvents();
    DispatchModuleEvents();
    for (auto const& event : std::exchange(resource_events, {})) {
      whisker_view_dispatch_resource_event(handle, &event);
    }
    // View frames run first so what they publish, such as map marker positions, lands in this tick.
    scene->RunViewFrames(Now() / 1000.0);
    if (frame_requested && handle) {
      frame_requested = false;
      whisker_view_tick(handle, Now(), width, height, scale);
      scene->DrawViews();
    }
  }

  void Pointer(xaml::Input::PointerRoutedEventArgs const& e, uint32_t event) {
    // Captured pointers also receive stale moves from hosted XAML islands, in island coordinates.
    if (event == WHISKER_POINTER_MOVE && e.OriginalSource() != host) return;
    auto point = e.GetCurrentPoint(host);
    auto position = point.Position();
    float x = static_cast<float>(position.X);
    float y = static_cast<float>(position.Y);
    auto type = e.Pointer().PointerDeviceType();
    if (type == winrt::Microsoft::UI::Input::PointerDeviceType::Mouse) UpdateCursor(x, y);
    if (!handle) return;
    uint64_t id = kMousePointer;
    uint32_t kind = WHISKER_POINTER_MOUSE;
    if (type == winrt::Microsoft::UI::Input::PointerDeviceType::Touch) {
      kind = WHISKER_POINTER_TOUCH;
      id = e.Pointer().PointerId() + uint64_t{2};
    } else if (type == winrt::Microsoft::UI::Input::PointerDeviceType::Pen) {
      kind = WHISKER_POINTER_PEN;
      id = e.Pointer().PointerId() + uint64_t{2};
    }
    auto properties = point.Properties();
    uint32_t buttons = HeldButtons(properties);
    int16_t changed = event == WHISKER_POINTER_MOVE ? -1 : ChangedButton(properties.PointerUpdateKind());
    if (kind == WHISKER_POINTER_TOUCH) {
      buttons = event == WHISKER_POINTER_DOWN || event == WHISKER_POINTER_MOVE ? 1 : 0;
      changed = event == WHISKER_POINTER_MOVE ? -1 : 0;
    }
    std::vector<uint64_t> nodes;
    std::vector<float> offsets;
    for (auto const& [node, offset] : scene->TakeScrollOffsets()) {
      nodes.push_back(node);
      offsets.push_back(offset[0]);
      offsets.push_back(offset[1]);
    }
    whisker_view_dispatch_pointer(handle, Now(), event, id, kind, x, y, buttons, changed,
                                  nodes.data(), offsets.data(), nodes.size());
    e.Handled(true);
  }

  void WheelChanged(xaml::Input::PointerRoutedEventArgs const& e) {
    auto point = e.GetCurrentPoint(host);
    auto properties = point.Properties();
    float delta = -properties.MouseWheelDelta() / 120.0f * kWheelStep;
    bool horizontal = properties.IsHorizontalMouseWheel();
    auto position = point.Position();
    float x = static_cast<float>(position.X);
    float y = static_cast<float>(position.Y);
    float dx = horizontal ? -delta : 0;
    float dy = horizontal ? 0 : delta;
    auto control = winrt::Windows::System::VirtualKeyModifiers::Control;
    bool ctrl = (e.KeyModifiers() & control) == control;
    if (Wheel(x, y, dx, dy, ctrl) || scene->ScrollAt(x, y, dx, dy)) {
      frame_requested = true;
      e.Handled(true);
    }
  }

  // Returns whether a catching listener took the wheel, which leaves native scrolling alone.
  bool Wheel(float x, float y, float dx, float dy, bool ctrl) {
    if (!handle) return false;
    auto scroller = ctrl ? std::nullopt : scene->ScrollerAt(x, y, dx, dy);
    std::vector<uint64_t> nodes;
    std::vector<float> offsets;
    for (auto const& [node, offset] : scene->TakeScrollOffsets()) {
      nodes.push_back(node);
      offsets.push_back(offset[0]);
      offsets.push_back(offset[1]);
    }
    return whisker_view_dispatch_wheel(handle, Now(), x, y, dx, dy, ctrl, scroller.value_or(0),
                                       nodes.data(), offsets.data(), nodes.size());
  }

  void UpdateCursor(float x, float y) {
    int32_t keyword = scene->CursorAt(x, y);
    if (keyword == cursor) return;
    cursor = keyword;
    host.as<xaml::IUIElementProtected>().ProtectedCursor(
        input::InputSystemCursor::Create(CursorShape(keyword)));
  }

  void DispatchScrollEvents() {
    if (!handle) return;
    for (auto const& event : scene->TakeScrollEvents()) {
      constexpr std::array<std::string_view, 6> keys{"scrollLeft",   "scrollTop",
                                                     "scrollWidth",  "scrollHeight",
                                                     "viewportWidth", "viewportHeight"};
      const float values[] = {event.left,  event.top,           event.width,
                              event.height, event.viewport_width, event.viewport_height};
      std::array<WhiskerKeyValueRaw, 6> entries{};
      for (size_t i = 0; i < entries.size(); ++i) {
        entries[i].key = {keys[i].data(), keys[i].size()};
        entries[i].value.type = WHISKER_VALUE_INT;
        entries[i].value.v.i = std::llround(values[i]);
      }
      WhiskerValueRaw detail{};
      detail.type = WHISKER_VALUE_MAP;
      detail.v.map = {entries.data(), entries.size()};
      constexpr std::string_view name = "scroll";
      whisker_view_dispatch_event(handle, Now(), event.node,
                                  reinterpret_cast<const uint8_t*>(name.data()), name.size(),
                                  &detail);
    }
  }

  void DispatchModuleEvents() {
    for (auto& event : scene->TakeViewEvents()) {
      RawEncoder encoder;
      whisker_view_dispatch_event(handle, Now(), event.node,
                                  reinterpret_cast<const uint8_t*>(event.name.data()),
                                  event.name.size(), encoder.Encode(event.detail));
    }
    decltype(module_events) pending;
    {
      std::lock_guard lock(module_events_mutex);
      pending.swap(module_events);
    }
    for (auto& [module, event, payload] : pending) {
      RawEncoder encoder;
      whisker_view_dispatch_module_event(
          handle, reinterpret_cast<const uint8_t*>(module.data()), module.size(),
          reinterpret_cast<const uint8_t*>(event.data()), event.size(), encoder.Encode(payload));
    }
  }

  static void OnRequestFrame(void* data) { static_cast<Impl*>(data)->frame_requested = true; }

  static bool OnBootstrap(void* data, const WhiskerMobileBootstrap* bootstrap) {
    return static_cast<Impl*>(data)->scene->Bootstrap(*bootstrap);
  }

  static bool OnMeasure(void* data, const WhiskerMobileMeasureRequest* requests, size_t count,
                        WhiskerMobileMeasureResponse* responses) {
    auto& impl = *static_cast<Impl*>(data);
    for (size_t i = 0; i < count; ++i) {
      if (!impl.scene->MeasureView(requests[i], responses[i])) {
        impl.text.Measure(requests[i], responses[i]);
      }
    }
    return true;
  }

  static bool OnUnusedFrame(void*, const WhiskerMobileFrame*, WhiskerMobileApplyResponse*) {
    return false;
  }

  static void OnPresent(void* data, const uint8_t* bytes, size_t size) {
    static_cast<Impl*>(data)->scene->Apply(bytes, size);
  }

  static bool OnResourceCommand(void* data, const WhiskerMobileResourceCommand* command) {
    return static_cast<Impl*>(data)->resources.Apply(*command);
  }

  static bool OnInvokeModule(void* data, const uint8_t* module, size_t module_len,
                             const uint8_t* function, size_t function_len,
                             const WhiskerValueRaw* args, size_t count, bool is_async,
                             WhiskerMobileModuleResultCallback result, void* result_data) {
    auto text = [](const uint8_t* bytes, size_t len) {
      return std::string_view(reinterpret_cast<const char*>(bytes), len);
    };
    return static_cast<Impl*>(data)->services->Invoke(text(module, module_len),
                                                      text(function, function_len), args, count,
                                                      is_async, result, result_data);
  }

  static void OnObserveModule(void*, const uint8_t*, size_t, const uint8_t*, size_t, bool) {}
};

WhiskerView::WhiskerView(xaml::Controls::Panel const& host) : impl_(std::make_shared<Impl>(host)) {
  impl_->Connect();
}

WhiskerView::~WhiskerView() { impl_->Close(); }

bool ViewAccess::Start(WhiskerView& view, float width, float height, float scale) {
  auto& impl = *view.impl_;
  impl.width = width;
  impl.height = height;
  impl.scale = scale;
  impl.scene->SetScale(scale);
  return impl.Start();
}

void ViewAccess::SetVisible(WhiskerView& view, bool visible) { view.impl_->SetVisible(visible); }

void* ViewAccess::Id(WhiskerView const& view) { return view.impl_.get(); }

}  // namespace whisker
