#ifndef WHISKER_HOST_CONFORMANCE_STUBS_H_
#define WHISKER_HOST_CONFORMANCE_STUBS_H_

#include <stdbool.h>

void whisker_host_conformance_stubs_link_anchor(void);

/// What `whisker_view_create` returns.
extern void *whisker_stub_view;
extern int whisker_stub_destroyed_views;

/// What `whisker_app_start` and `whisker_app_reopen` return.
extern bool whisker_stub_app_opens_window;
extern bool whisker_stub_app_reopens;

/// The functions that `whisker_app_set_host` received.
bool whisker_stub_open_window(const char *title, float width, float height);
void whisker_stub_focus_window(void *window);
void whisker_stub_close_window(void *window);

#endif
