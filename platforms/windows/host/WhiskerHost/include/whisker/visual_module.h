#pragma once

#include "whisker/module.h"

#include <winrt/Microsoft.UI.Composition.h>

namespace whisker {

// The class of a `#[whisker::view(children)]`. It adds `ViewContext::Container`, which shows the
// children, inside its visual before the constructor returns.
class VisualModuleView : public ModuleView {
 public:
  using ModuleView::ModuleView;

  // Called once, after the view is constructed. The Host sets the offset and the size of the
  // visual, which covers everything inside the border.
  virtual winrt::Microsoft::UI::Composition::Visual Visual() = 0;

  void Draw(ID2D1DeviceContext*, float, float) final {}
};

}  // namespace whisker
