#pragma once

#include <winrt/Microsoft.UI.Dispatching.h>

namespace whisker {

// Chooses the queue `whisker_windows_post` uses. Null while no application runs.
void SetEventLoop(winrt::Microsoft::UI::Dispatching::DispatcherQueue queue);

}  // namespace whisker
