#include <windows.h>
#include <unknwn.h>
#undef GetCurrentTime

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <memory>
#include <string>
#include <vector>

#include <MddBootstrap.h>
#include <WindowsAppSDK-VersionInfo.h>
#include <microsoft.ui.xaml.window.h>
#include <winrt/Microsoft.UI.Windowing.h>
#include <winrt/Microsoft.UI.Xaml.Controls.h>
#include <winrt/Microsoft.UI.Xaml.Markup.h>
#include <winrt/Microsoft.UI.Xaml.Media.h>
#include <winrt/Microsoft.UI.Xaml.XamlTypeInfo.h>
#include <winrt/Microsoft.UI.Xaml.h>
#include <winrt/Microsoft.Windows.AppLifecycle.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.UI.Xaml.Interop.h>

#include "event_loop.h"
#include "view_access.h"
#include "whisker/whisker_app.h"
#include "whisker/whisker_view.h"
#include "whisker_mobile.h"

namespace {

using namespace winrt;
using namespace winrt::Microsoft::UI::Xaml;
using winrt::Microsoft::UI::Windowing::OverlappedPresenter;
using winrt::Microsoft::UI::Windowing::OverlappedPresenterState;
using winrt::Microsoft::Windows::AppLifecycle::AppInstance;
using winrt::Windows::Foundation::AsyncStatus;

struct App;

// Rust calls the Host without data, and a process has one application.
App* running = nullptr;

// How often other processes started the app since it last heard of that.
std::atomic<int> launches = 0;

void HandleLaunches();

HWND WindowHandle(Window const& window) {
  HWND handle = nullptr;
  check_hresult(window.as<IWindowNative>()->get_WindowHandle(&handle));
  return handle;
}

std::wstring Widen(const char* text, uintptr_t length) {
  if (!text || length == 0) return {};
  int count = MultiByteToWideChar(CP_UTF8, 0, text, static_cast<int>(length), nullptr, 0);
  std::wstring wide(count, L'\0');
  MultiByteToWideChar(CP_UTF8, 0, text, static_cast<int>(length), wide.data(), count);
  return wide;
}

// Runs `work` in a new turn of the event loop, because what runs now can belong to a window.
template <typename Work>
void Later(Work work) {
  winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread().TryEnqueue(
      std::move(work));
}

// Returns whether this process is to run the app. Otherwise the one that runs it already knows about
// this launch.
bool RunsApp() try {
  auto own = AppInstance::GetCurrent();
  // A launch that nobody listens for is lost, so this comes before others can find the process.
  own.Activated([](auto&&, auto&&) {
    ++launches;
    whisker_windows_post(HandleLaunches);
  });
  auto deadline = GetTickCount64() + 5000;
  while (GetTickCount64() < deadline) {
    auto runs = AppInstance::FindOrRegisterForKey(L"main");
    if (runs && runs.IsCurrent()) return true;
    if (runs) {
      handle process(OpenProcess(SYNCHRONIZE, FALSE, runs.ProcessId()));
      auto told = runs.RedirectActivationToAsync(own.GetActivatedEventArgs());
      // It never completes when the other process ends first.
      while (told.wait_for(std::chrono::milliseconds(50)) == AsyncStatus::Started) {
        bool gives_up = process ? WaitForSingleObject(process.get(), 0) == WAIT_OBJECT_0
                                : GetTickCount64() >= deadline;
        if (gives_up) break;
      }
      if (told.Status() == AsyncStatus::Completed) return false;
    }
    Sleep(20);
  }
  return true;
} catch (hresult_error const&) {
  return true;
}

struct App : ApplicationT<App, Markup::IXamlMetadataProvider> {
  App(std::wstring title, winrt::Windows::UI::Color background)
      : title_(std::move(title)), background_(background) {}

  void OnLaunched(LaunchActivatedEventArgs const&) {
    Resources().MergedDictionaries().Append(Controls::XamlControlsResources());
    running = this;
    WhiskerMobileAppHost host{};
    host.open_window = [](const WhiskerMobileWindowOptions* options) {
      return running && options && running->OpenFromRust(*options);
    };
    host.focus_window = [](void* id) {
      if (running) running->LaterWith(id, &App::Focus);
    };
    host.close_window = [](void* id) {
      if (running) running->LaterWith(id, [](Window const& window) { window.Close(); });
    };
    host.exit = [](void*) {
      Later([] {
        if (running) running->CloseAllAndExit();
      });
    };
    whisker_app_set_host(&host);
    // Rust has to end while XAML still runs, which the default does not allow.
    DispatcherShutdownMode(winrt::Microsoft::UI::Xaml::DispatcherShutdownMode::OnExplicitShutdown);
    ends_with_last_window_ = whisker_app_start();
    whisker_windows_post(HandleLaunches);
    if (!ends_with_last_window_) return;
    auto window = Open(title_).window;
    window.Activate();
    if (GetEnvironmentVariableW(L"WHISKER_MAXIMIZE", nullptr, 0) > 0) {
      window.AppWindow().Presenter().as<OverlappedPresenter>().Maximize();
    }
  }

  Markup::IXamlType GetXamlType(Windows::UI::Xaml::Interop::TypeName const& type) {
    return provider_.GetXamlType(type);
  }
  Markup::IXamlType GetXamlType(hstring const& name) { return provider_.GetXamlType(name); }
  com_array<Markup::XmlnsDefinition> GetXmlnsDefinitions() { return provider_.GetXmlnsDefinitions(); }

  void Reopen() {
    if (exiting_ || whisker_app_reopen() || windows_.empty()) return;
    auto active = Find(active_);
    Focus(active ? active->window : windows_.back().window);
  }

 private:
  struct Opened {
    Window window{nullptr};
    std::unique_ptr<whisker::WhiskerView> view;
  };

  Opened& Open(std::wstring const& title) {
    Window window;
    window.Title(title);
    Controls::Grid root;
    root.Background(Media::SolidColorBrush(background_));
    window.Content(root);
    window.Closed([weak = get_weak()](auto const& window, auto&&) {
      if (auto self = weak.get()) self->Forget(window.template as<Window>());
    });
    window.Activated([weak = get_weak()](auto const& window, auto const& change) {
      auto self = weak.get();
      if (self && change.WindowActivationState() != WindowActivationState::Deactivated) {
        self->active_ = window.template as<Window>();
      }
    });
    window.VisibilityChanged([weak = get_weak()](auto const& window, auto const& change) {
      auto self = weak.get();
      auto opened = self ? self->Find(window.template as<Window>()) : nullptr;
      if (opened) whisker::ViewAccess::SetVisible(*opened->view, change.Visible());
    });
    windows_.push_back({window, std::make_unique<whisker::WhiskerView>(root)});
    return windows_.back();
  }

  bool OpenFromRust(WhiskerMobileWindowOptions const& options) {
    if (exiting_) return false;
    Window window{nullptr};
    try {
      auto& opened = Open(Widen(options.title.ptr, options.title.len));
      window = opened.window;
      float scale = GetDpiForWindow(WindowHandle(window)) / 96.0f;
      auto app_window = window.AppWindow();
      if (options.width > 0 && options.height > 0) {
        app_window.ResizeClient({static_cast<int32_t>(std::lround(options.width * scale)),
                                 static_cast<int32_t>(std::lround(options.height * scale))});
      }
      auto size = app_window.ClientSize();
      if (whisker::ViewAccess::Start(*opened.view, size.Width / scale, size.Height / scale, scale)) {
        // Rust builds the content after its current work.
        LaterWith(whisker::ViewAccess::Id(*opened.view), [](Window const& window) { window.Activate(); });
        return true;
      }
    } catch (hresult_error const&) {
    }
    if (window) {
      window.Close();
      Forget(window);
    }
    return false;
  }

  static void Focus(Window const& window) {
    auto presenter = window.AppWindow().Presenter().try_as<OverlappedPresenter>();
    if (presenter && presenter.State() == OverlappedPresenterState::Minimized) presenter.Restore();
    window.Activate();
    SetForegroundWindow(WindowHandle(window));
  }

  // Calls `work` with the window that Rust knows by `id`, unless it has closed by then.
  template <typename Work>
  void LaterWith(void* id, Work work) {
    auto opened = std::find_if(windows_.begin(), windows_.end(),
                               [&](Opened const& opened) { return whisker::ViewAccess::Id(*opened.view) == id; });
    if (opened == windows_.end()) return;
    Later([weak = get_weak(), window = opened->window, work] {
      auto self = weak.get();
      if (self && self->Find(window)) work(window);
    });
  }

  Opened* Find(Window const& window) {
    auto opened = std::find_if(windows_.begin(), windows_.end(),
                               [&](Opened const& opened) { return opened.window == window; });
    return opened == windows_.end() ? nullptr : &*opened;
  }

  // Ends what runs in a window that has closed, and then the app when it was the last one.
  void Forget(Window const& window) {
    auto opened = Find(window);
    if (!opened) return;
    auto view = std::move(opened->view);
    windows_.erase(windows_.begin() + (opened - windows_.data()));
    if (active_ == window) active_ = nullptr;
    if (!ends_with_last_window_ || !windows_.empty()) return;
    Later([weak = get_weak()] {
      auto self = weak.get();
      if (self && self->windows_.empty()) self->CloseAllAndExit();
    });
  }

  void CloseAllAndExit() {
    while (!windows_.empty()) {
      auto window = windows_.back().window;
      window.Close();
      Forget(window);
    }
    if (exiting_) return;
    exiting_ = true;
    try {
      // From here on, a launch starts the app anew.
      AppInstance::GetCurrent().UnregisterKey();
    } catch (hresult_error const&) {
    }
    whisker_app_end();
    Exit();
  }

  std::wstring title_;
  winrt::Windows::UI::Color background_;
  XamlTypeInfo::XamlControlsXamlMetaDataProvider provider_;
  std::vector<Opened> windows_;
  // The one that the user used last.
  Window active_{nullptr};
  bool ends_with_last_window_ = false;
  bool exiting_ = false;
};

void HandleLaunches() {
  if (!running) return;
  for (int count = launches.exchange(0); count > 0; --count) running->Reopen();
}

}  // namespace

extern "C" int32_t whisker_windows_run(const WhiskerWindowsAppOptions* options) {
  if (!options) return E_INVALIDARG;
  // Generated apps have no manifest that says so, and Windows would stretch a picture of the window.
  SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
  PACKAGE_VERSION minimum{};
  minimum.Version = WINDOWSAPPSDK_RUNTIME_VERSION_UINT64;
  HRESULT hr = MddBootstrapInitialize2(WINDOWSAPPSDK_RELEASE_MAJORMINOR,
                                       WINDOWSAPPSDK_RELEASE_VERSION_TAG_W, minimum,
                                       MddBootstrapInitializeOptions_OnNoMatch_ShowUI);
  if (FAILED(hr)) return hr;
  if (!RunsApp()) return S_OK;
  std::wstring title = Widen(options->title, options->title_len);
  winrt::Windows::UI::Color background{255, options->background_rgb[0], options->background_rgb[1],
                                       options->background_rgb[2]};
  try {
    init_apartment(apartment_type::single_threaded);
    Application::Start([&](auto&&) {
      whisker::SetEventLoop(
          winrt::Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread());
      make<App>(title, background);
    });
  } catch (winrt::hresult_error const& error) {
    hr = error.code();
  }
  running = nullptr;
  whisker::SetEventLoop(nullptr);
  MddBootstrapShutdown();
  return hr;
}
