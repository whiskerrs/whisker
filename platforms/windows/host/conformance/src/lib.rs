//! Bindings to the WinUI Host's conformance library, linked when the xtask provides it.

#![cfg(whisker_host_lib)]

use std::ffi::c_void;

use whisker_driver_sys::{
    MobileBootstrap, MobileHostCapabilities, MobileMeasureRequest, MobileMeasureResponse,
    MobileResourceCommand,
};

#[repr(C)]
pub struct WhiskerHostConformance {
    _opaque: [u8; 0],
}

#[repr(C)]
pub struct WhiskerWindowsAppOptions {
    pub title: *const u8,
    pub title_len: usize,
    pub background_rgb: [u8; 3],
}

unsafe extern "C" {
    pub fn whisker_host_conformance_create() -> *mut WhiskerHostConformance;
    pub fn whisker_host_conformance_destroy(host: *mut WhiskerHostConformance);
    pub fn whisker_host_conformance_capabilities() -> MobileHostCapabilities;
    /// `test:Card` is an orange View with `children`. `test:Forgetful` does not add its `Container()`.
    pub fn whisker_host_conformance_bootstrap(
        host: *mut WhiskerHostConformance,
        bootstrap: *const MobileBootstrap,
    ) -> bool;
    pub fn whisker_host_conformance_present(host: *mut c_void, bytes: *const u8, size: usize);
    pub fn whisker_host_conformance_measure(
        host: *mut c_void,
        requests: *const MobileMeasureRequest,
        count: usize,
        responses: *mut MobileMeasureResponse,
    ) -> bool;
    pub fn whisker_host_conformance_resource(
        host: *mut WhiskerHostConformance,
        command: *const MobileResourceCommand,
    ) -> bool;
    pub fn whisker_host_conformance_register_raster(
        host: *mut WhiskerHostConformance,
        id: u64,
        width: u32,
        height: u32,
        rgba: *const u8,
    ) -> bool;
    /// Returns 0 for an unknown generation, then loading, ready, failed, released from 1.
    pub fn whisker_host_conformance_resource_state(
        host: *mut WhiskerHostConformance,
        id: u64,
        generation: u64,
        width: *mut u32,
        height: *mut u32,
    ) -> u32;
    pub fn whisker_host_conformance_capture(
        host: *mut WhiskerHostConformance,
        width: u32,
        height: u32,
        rgba: *mut u8,
    ) -> bool;
    pub fn whisker_host_conformance_use_event_loop();
    pub fn whisker_host_conformance_turn_event_loop();
    pub fn whisker_windows_run(options: *const WhiskerWindowsAppOptions) -> i32;
    pub fn whisker_windows_post(work: extern "C" fn());
}
