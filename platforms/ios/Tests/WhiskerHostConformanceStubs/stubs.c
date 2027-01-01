#include <string.h>

#include "../../Sources/WhiskerCBridge/include/whisker_mobile.h"
#include "include/WhiskerHostConformanceStubs.h"

void *whisker_stub_view;
int whisker_stub_destroyed_views;

void whisker_host_conformance_stubs_link_anchor(void) {}

void *whisker_view_create(float width,
                          float height,
                          float scale,
                          const struct WhiskerMobileHostCapabilities *capabilities,
                          WhiskerMobileRequestFrameCallback request_frame,
                          void *request_frame_data,
                          WhiskerMobileBootstrapCallback bootstrap,
                          void *bootstrap_data,
                          WhiskerMobileMeasureCallback measure,
                          void *measure_data,
                          WhiskerMobilePresentFrameCallback present_frame,
                          void *present_frame_data,
                          WhiskerMobileResourceCommandCallback resource_command,
                          void *resource_data,
                          WhiskerMobileInvokeModuleCallback invoke_module,
                          WhiskerMobileObserveModuleCallback observe_module,
                          void *module_data) {
  (void)width;
  (void)height;
  (void)scale;
  (void)capabilities;
  (void)request_frame;
  (void)request_frame_data;
  (void)bootstrap;
  (void)bootstrap_data;
  (void)measure;
  (void)measure_data;
  (void)present_frame;
  (void)present_frame_data;
  (void)resource_command;
  (void)resource_data;
  (void)invoke_module;
  (void)observe_module;
  (void)module_data;
  return whisker_stub_view;
}

void whisker_view_present_bytes(void *handle,
                                WhiskerMobilePresentBytesCallback present,
                                void *data) {
  (void)handle;
  (void)present;
  (void)data;
}

bool whisker_view_tick(void *handle,
                       double timestamp_ms,
                       float width,
                       float height,
                       float scale) {
  (void)handle;
  (void)timestamp_ms;
  (void)width;
  (void)height;
  (void)scale;
  return true;
}

bool whisker_view_pause(void *handle) { (void)handle; return true; }
void whisker_view_drive_background(void *handle) { (void)handle; }
bool whisker_view_resume(void *handle) { (void)handle; return true; }

void whisker_view_destroy(void *handle) {
  (void)handle;
  whisker_stub_destroyed_views += 1;
}

bool whisker_view_dispatch_event(void *handle,
                                 double timestamp_ms,
                                 uint64_t node,
                                 const uint8_t *name,
                                 size_t name_len,
                                 const struct WhiskerValueRaw *detail) {
  (void)handle;
  (void)timestamp_ms;
  (void)node;
  (void)name;
  (void)name_len;
  (void)detail;
  return false;
}

bool whisker_view_dispatch_wheel(void *handle,
                                 double timestamp_ms,
                                 float x,
                                 float y,
                                 double delta_x,
                                 double delta_y,
                                 bool ctrl_key,
                                 uint64_t scroller,
                                 const uint64_t *scroll_nodes,
                                 const float *scroll_offsets,
                                 size_t scroll_count) {
  (void)handle;
  (void)timestamp_ms;
  (void)x;
  (void)y;
  (void)delta_x;
  (void)delta_y;
  (void)ctrl_key;
  (void)scroller;
  (void)scroll_nodes;
  (void)scroll_offsets;
  (void)scroll_count;
  return false;
}

bool whisker_view_dispatch_pointer(void *handle,
                                   double timestamp_ms,
                                   uint32_t event,
                                   uint64_t pointer_id,
                                   uint32_t pointer_kind,
                                   float x,
                                   float y,
                                   uint32_t buttons,
                                   int16_t changed_button,
                                   const uint64_t *scroll_nodes,
                                   const float *scroll_offsets,
                                   size_t scroll_count) {
  (void)handle;
  (void)timestamp_ms;
  (void)event;
  (void)pointer_id;
  (void)pointer_kind;
  (void)x;
  (void)y;
  (void)buttons;
  (void)changed_button;
  (void)scroll_nodes;
  (void)scroll_offsets;
  (void)scroll_count;
  return false;
}

bool whisker_view_dispatch_module_event(void *handle,
                                        const uint8_t *module,
                                        size_t module_len,
                                        const uint8_t *event,
                                        size_t event_len,
                                        const struct WhiskerValueRaw *payload) {
  (void)handle;
  (void)module;
  (void)module_len;
  (void)event;
  (void)event_len;
  (void)payload;
  return false;
}

bool whisker_view_dispatch_resource_event(
    void *handle,
    const struct WhiskerMobileResourceEvent *event) {
  (void)handle;
  (void)event;
  return true;
}

static WhiskerMobileAppHost app_host;
bool whisker_stub_app_opens_window;
bool whisker_stub_app_reopens;

void whisker_app_set_host(const WhiskerMobileAppHost *host) { app_host = *host; }

bool whisker_stub_open_window(const char *title, float width, float height) {
  WhiskerMobileWindowOptions options = {
      .title = {.ptr = title, .len = strlen(title)}, .width = width, .height = height};
  return app_host.open_window(&options);
}

void whisker_stub_focus_window(void *window) { app_host.focus_window(window); }

void whisker_stub_close_window(void *window) { app_host.close_window(window); }

bool whisker_app_start(void) { return whisker_stub_app_opens_window; }

bool whisker_app_reopen(void) { return whisker_stub_app_reopens; }

void whisker_module_set_resolver(WhiskerMobileResolveModuleCallback resolve) { (void)resolve; }

void whisker_module_finish(int64_t call, bool failed, int64_t integer, uint32_t kind,
                           const void *data, size_t count) {
  (void)call;
  (void)failed;
  (void)integer;
  (void)kind;
  (void)data;
  (void)count;
}

void whisker_module_notify(int64_t object, uint32_t handler, const uint8_t *arguments,
                           size_t count) {
  (void)object;
  (void)handler;
  (void)arguments;
  (void)count;
}

const uint8_t *whisker_module_ask(int64_t object, uint32_t handler, const uint8_t *arguments,
                                  size_t count, size_t *answered) {
  (void)object;
  (void)handler;
  (void)arguments;
  (void)count;
  *answered = 0;
  return NULL;
}

void whisker_module_ask_with_surface(int64_t object, uint32_t handler, const uint8_t *arguments,
                                     size_t count, void *surface) {
  (void)object;
  (void)handler;
  (void)arguments;
  (void)count;
  (void)surface;
}

void whisker_module_start_runtime(void) {}

void whisker_module_notify_class(const uint8_t *module, size_t module_len, uint64_t check,
                                 uint32_t handler, const uint8_t *arguments, size_t count) {
  (void)module;
  (void)module_len;
  (void)check;
  (void)handler;
  (void)arguments;
  (void)count;
}

const uint8_t *whisker_module_ask_class(const uint8_t *module, size_t module_len, uint64_t check,
                                        uint32_t handler, const uint8_t *arguments, size_t count,
                                        size_t *answered) {
  (void)module;
  (void)module_len;
  (void)check;
  (void)handler;
  (void)arguments;
  (void)count;
  *answered = 0;
  return NULL;
}

void whisker_module_request(const uint8_t *module, size_t module_len, uint64_t check,
                            uint32_t handler, const uint8_t *arguments, size_t count, int64_t call,
                            WhiskerMobileModuleReplyCallback reply) {
  (void)module;
  (void)module_len;
  (void)check;
  (void)handler;
  (void)arguments;
  (void)count;
  reply(call, NULL, 0);
}

void whisker_module_cancel_request(int64_t call) { (void)call; }
