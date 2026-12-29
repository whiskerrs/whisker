// `whisker-surface` (Windows): a DirectComposition surface the renderer presents to.

#include <whisker/module.h>

#include <dcomp.h>

#include <cmath>
#include <optional>
#include <utility>

#pragma comment(lib, "dcomp.lib")

namespace {

// Calls Rust only from `OnFrame`, never from a property setter inside Whisker's commit.
class TargetView final : public whisker::ModuleView {
 public:
  explicit TargetView(whisker::ViewContext& context) : ModuleView(context) { RequestFrame(); }

  ~TargetView() override {
    if (width_) Ask("destroyed");
    if (handle_) CloseHandle(handle_);
  }

  void Draw(ID2D1DeviceContext*, float, float) override {}

  void OnFrame(double timestamp, float width, float height, float scale) override {
    int pixel_width = static_cast<int>(std::lround(width * scale));
    int pixel_height = static_cast<int>(std::lround(height * scale));
    if (pixel_width <= 0 || pixel_height <= 0) {
      RequestFrame();
      return;
    }
    if (!handle_) {
      if (FAILED(DCompositionCreateSurfaceHandle(COMPOSITIONOBJECT_ALL_ACCESS, nullptr, &handle_))) {
        handle_ = nullptr;
        return;
      }
      SetCompositionSurfaceHandle(handle_);
    }
    whisker::Value::Array size{pixel_width, pixel_height, scale};
    if (!width_) {
      Ask("created", std::move(size), handle_);
    } else if (pixel_width != width_ || pixel_height != height_ || scale != scale_) {
      Ask("resized", std::move(size));
    }
    width_ = pixel_width;
    height_ = pixel_height;
    scale_ = scale;
    auto again = Ask("frame", timestamp);
    if (again && again->AsBool().value_or(false)) RequestFrame();
  }

  void Request() { RequestFrame(); }

 private:
  HANDLE handle_ = nullptr;
  int width_ = 0;
  int height_ = 0;
  float scale_ = 0;
};

class SurfaceModule final : public whisker::Module {
 public:
  whisker::ModuleDefinition Definition() override {
    return whisker::ModuleDefinition().View<TargetView>("whisker-surface:TargetView", [](auto& view) {
      view.Prop("texture-view", [](TargetView&, const whisker::Value&) {});
      view.Command("request-frame", [](TargetView& view, const whisker::Value&) { view.Request(); });
    });
  }
};

}  // namespace

WHISKER_MODULE(SurfaceModule)
