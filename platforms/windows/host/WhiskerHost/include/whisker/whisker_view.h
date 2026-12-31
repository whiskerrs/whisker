#pragma once

#include <memory>

#include <winrt/Microsoft.UI.Xaml.Controls.h>

namespace whisker {

// Drives the Rust runtime linked into the app and presents its frames inside `host`. Rust builds
// the content once `host` has a size, unless `Start` ran before.
class WhiskerView {
 public:
  explicit WhiskerView(winrt::Microsoft::UI::Xaml::Controls::Panel const& host);
  ~WhiskerView();
  WhiskerView(WhiskerView const&) = delete;
  WhiskerView& operator=(WhiskerView const&) = delete;

  // Creates the Rust side, which builds the content after its current work. The size is in logical
  // pixels. Returns whether it exists.
  bool Start(float width, float height, float scale);
  // A hidden view shows no frames. Its tasks go on.
  void SetVisible(bool visible);
  // What Rust knows the view by.
  void* Id() const;

 private:
  struct Impl;
  // Rust can close the view from an event that the view still handles.
  std::shared_ptr<Impl> impl_;
};

}  // namespace whisker
