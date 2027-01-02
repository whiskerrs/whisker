#include "event_loop.h"

#include <mutex>
#include <utility>

#include "whisker/whisker_app.h"

namespace {

std::mutex g_mutex;
winrt::Microsoft::UI::Dispatching::DispatcherQueue g_queue{nullptr};

}  // namespace

namespace whisker {

void SetEventLoop(winrt::Microsoft::UI::Dispatching::DispatcherQueue queue) {
  std::lock_guard lock(g_mutex);
  g_queue = std::move(queue);
}

}  // namespace whisker

extern "C" void whisker_windows_post(void (*work)(void)) {
  std::lock_guard lock(g_mutex);
  if (g_queue) g_queue.TryEnqueue([work] { work(); });
}
