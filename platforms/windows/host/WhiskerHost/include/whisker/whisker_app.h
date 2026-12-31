#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct WhiskerWindowsAppOptions {
  // UTF-8, not NUL-terminated.
  const char* title;
  uintptr_t title_len;
  uint8_t background_rgb[3];
  // Ends the Rust side, on the UI thread once every window has closed. Can be null.
  void (*end)(void);
} WhiskerWindowsAppOptions;

// Initializes the Windows App Runtime and runs the app that `#[whisker::main]` exports until it ends;
// returns an HRESULT. The options are those of the window that an `app()` with an `Element` fills.
int32_t whisker_windows_run(const WhiskerWindowsAppOptions* options);

// Runs `work` on the UI thread's DispatcherQueue. Can be called from any thread, and does nothing
// while no application runs.
void whisker_windows_post(void (*work)(void));

#ifdef __cplusplus
}
#endif
