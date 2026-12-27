#if defined(__ANDROID__)

#include <jni.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "whisker_mobile.h"
#include "whisker_android_jni.h"
#include "whisker_module_android.h"

typedef struct { jobject surface; void* runtime; } WhiskerAndroidView;

static JavaVM* g_vm;
static jclass g_view_class;
static jmethodID g_request_frame, g_begin_bootstrap, g_register_element, g_finish_bootstrap;
static jmethodID g_present_frame, g_current_revision, g_measure_batch;
static jmethodID g_resource_command, g_invoke_module, g_observe_module;
static jclass g_measure_response_class;
static jfieldID g_measure_response_longs, g_measure_response_ints, g_measure_response_floats, g_measure_response_paragraphs, g_measure_response_layouts;
typedef struct { jclass cls; jmethodID init; } ValueCtor;
static jclass g_string_class, g_string_array_class, g_float_array_class, g_byte_array_class;
static jclass g_boolean_class, g_long_class, g_double_class, g_list_class, g_map_class, g_collection_class, g_map_entry_class;
static jclass g_array_list_class, g_linked_hash_map_class, g_value_class, g_value_kt_class;
static jobject g_utf8, g_value_null;
static jmethodID g_string_init, g_string_get_bytes, g_boolean_value, g_long_value, g_double_value, g_list_size, g_list_get;
static jmethodID g_map_entry_set, g_collection_to_array, g_map_entry_key, g_map_entry_value;
static jmethodID g_array_list_init, g_array_list_add, g_linked_hash_map_init, g_linked_hash_map_put, g_value_to_java, g_value_err_message;
static ValueCtor g_value_bool, g_value_int, g_value_float, g_value_str, g_value_err, g_value_bytes, g_value_array, g_value_map;
static WhiskerValueRaw object_to_raw(JNIEnv* env, jobject value);
static void release_paragraph(WhiskerValueRaw* value);
static void release_prepared_layout(void* value);
static jbyteArray raw_to_bytes(JNIEnv* env, const WhiskerValueRaw* raw);
static bool bytes_to_raw(JNIEnv* env, jbyteArray array, WhiskerValueRaw* out);

enum {
    MEASURE_REQUEST_LONG_STRIDE = 3,
    MEASURE_REQUEST_INT_STRIDE = 17,
    MEASURE_REQUEST_FLOAT_STRIDE = 11,
    MEASURE_REQUEST_STRING_STRIDE = 2,
    MEASURE_RESPONSE_LONG_STRIDE = 4,
    MEASURE_RESPONSE_INT_STRIDE = 3,
    MEASURE_RESPONSE_FLOAT_STRIDE = 4,
};

void whisker_mobile_bridge_anchor(void) {}

static JNIEnv* whisker_env(bool* attached) {
    JNIEnv* env = NULL;
    *attached = false;
    if (g_vm == NULL) return NULL;
    if ((*g_vm)->GetEnv(g_vm, (void**)&env, JNI_VERSION_1_6) == JNI_OK) return env;
    if ((*g_vm)->AttachCurrentThread(g_vm, &env, NULL) != JNI_OK) return NULL;
    *attached = true;
    return env;
}

static bool clear_exception(JNIEnv* env) {
    if (!(*env)->ExceptionCheck(env)) return false;
    (*env)->ExceptionDescribe(env);
    (*env)->ExceptionClear(env);
    return true;
}

static jobject local_view(JNIEnv* env, WhiskerAndroidView* view) {
    return view != NULL && view->surface != NULL ? (*env)->NewLocalRef(env, view->surface) : NULL;
}

static jstring new_string(JNIEnv* env, const char* bytes, size_t length) {
    if (length == 0) return (*env)->NewString(env, NULL, 0);
    if (bytes == NULL || length > INT32_MAX) return NULL;
    jbyteArray encoded = (*env)->NewByteArray(env, (jsize)length);
    if (encoded == NULL) return NULL;
    (*env)->SetByteArrayRegion(env, encoded, 0, (jsize)length, (const jbyte*)bytes);
    jstring result = (*env)->NewObject(env, g_string_class, g_string_init, encoded, g_utf8);
    (*env)->DeleteLocalRef(env, encoded);
    return result;
}

static bool valid_nonempty_string_ref(WhiskerStringRef value) {
    return value.ptr != NULL && value.len > 0 && value.len <= INT32_MAX;
}

static jobjectArray string_refs(JNIEnv* env, const WhiskerStringRef* values, size_t count) {
    if (count > 4096 || (values == NULL) != (count == 0)) return NULL;
    jobjectArray result = (*env)->NewObjectArray(env, (jsize)count, g_string_class, NULL);
    for (size_t i = 0; result != NULL && i < count; ++i) {
        if (!valid_nonempty_string_ref(values[i])) {
            (*env)->DeleteLocalRef(env, result);
            result = NULL;
            break;
        }
        jstring value = new_string(env, values[i].ptr, values[i].len);
        if (value == NULL) {
            (*env)->DeleteLocalRef(env, result);
            result = NULL;
            break;
        }
        (*env)->SetObjectArrayElement(env, result, (jsize)i, value);
        (*env)->DeleteLocalRef(env, value);
    }
    return result;
}

static jintArray member_ints(JNIEnv* env, const WhiskerMobileMemberRegistration* values,
                             size_t count, bool kinds, bool optional) {
    jintArray result = (*env)->NewIntArray(env, (jsize)count);
    if (result == NULL) return NULL;
    jint* items = malloc((count > 0 ? count : 1) * sizeof(jint));
    if (items == NULL) return result;
    for (size_t i = 0; i < count; ++i) {
        items[i] = kinds ? (optional && !values[i].optional_kind ? -1 : (jint)values[i].value_kind)
                         : (jint)values[i].id;
    }
    if (count > 0) (*env)->SetIntArrayRegion(env, result, 0, (jsize)count, items);
    free(items);
    return result;
}

static jobjectArray member_names(JNIEnv* env, const WhiskerMobileMemberRegistration* values,
                                 size_t count) {
    jobjectArray result = (*env)->NewObjectArray(env, (jsize)count, g_string_class, NULL);
    for (size_t i = 0; i < count; ++i) {
        jstring value = new_string(env, values[i].name.ptr, values[i].name.len);
        (*env)->SetObjectArrayElement(env, result, (jsize)i, value);
        (*env)->DeleteLocalRef(env, value);
    }
    return result;
}

static bool bootstrap_host(void* data, const WhiskerMobileBootstrap* bootstrap) {
    if (bootstrap == NULL || bootstrap->abi_major != WHISKER_MOBILE_ABI_MAJOR) return false;
    bool attached; JNIEnv* env = whisker_env(&attached);
    jobject view = env != NULL ? local_view(env, data) : NULL;
    if (view == NULL) return false;
    (*env)->CallVoidMethod(env, view, g_begin_bootstrap);
    bool failed = clear_exception(env);
    for (size_t i = 0; i < bootstrap->registration_count && !failed; ++i) {
        const WhiskerMobileElementRegistration* item = &bootstrap->registrations[i];
        jstring name = new_string(env, item->name.ptr, item->name.len);
        jintArray pi = member_ints(env, item->properties, item->property_count, false, false);
        jintArray pk = member_ints(env, item->properties, item->property_count, true, false);
        jobjectArray pn = member_names(env, item->properties, item->property_count);
        jintArray ei = member_ints(env, item->events, item->event_count, false, false);
        jintArray ek = member_ints(env, item->events, item->event_count, true, true);
        jobjectArray en = member_names(env, item->events, item->event_count);
        jintArray ci = member_ints(env, item->commands, item->command_count, false, false);
        jintArray ck = member_ints(env, item->commands, item->command_count, true, false);
        jobjectArray cn = member_names(env, item->commands, item->command_count);
        (*env)->CallVoidMethod(env, view, g_register_element, (jint)item->element_type, name,
            (jint)item->child_policy, (jint)item->measurement, (jint)item->text_style,
            pi, pk, pn, ei, ek, en, ci, ck, cn);
        jobject refs[] = {name, pi, pk, pn, ei, ek, en, ci, ck, cn};
        for (size_t j = 0; j < sizeof(refs) / sizeof(refs[0]); ++j) if (refs[j]) (*env)->DeleteLocalRef(env, refs[j]);
        // JNI exceptions are cleared so native resources can be released, but remain a sticky
        // transaction failure. Never finish and publish a partially registered element table.
        failed = clear_exception(env);
    }
    bool accepted = false;
    if (!failed) {
        accepted = (*env)->CallBooleanMethod(env, view, g_finish_bootstrap) == JNI_TRUE;
        if (clear_exception(env)) accepted = false;
    }
    (*env)->DeleteLocalRef(env, view);
    if (attached) (*g_vm)->DetachCurrentThread(g_vm);
    return accepted;
}

static jobject raw_to_value(JNIEnv* env, const WhiskerValueRaw* raw);

static jobject new_value(JNIEnv* env, ValueCtor ctor, jvalue* args) {
    return (*env)->NewObjectA(env, ctor.cls, ctor.init, args);
}

static jobject raw_to_value(JNIEnv* env, const WhiskerValueRaw* raw) {
    if (raw == NULL || raw->type == WHISKER_VALUE_NULL) return (*env)->NewLocalRef(env, g_value_null);
    jvalue arg = {0};
    switch (raw->type) {
        case WHISKER_VALUE_BOOL: arg.z = raw->v.b; return new_value(env, g_value_bool, &arg);
        case WHISKER_VALUE_INT: arg.j = raw->v.i; return new_value(env, g_value_int, &arg);
        case WHISKER_VALUE_FLOAT: arg.d = raw->v.f; return new_value(env, g_value_float, &arg);
        case WHISKER_VALUE_STRING: case WHISKER_VALUE_ERROR: {
            arg.l = new_string(env, raw->v.s.ptr, raw->v.s.len);
            jobject value = new_value(env, raw->type == WHISKER_VALUE_ERROR ? g_value_err : g_value_str, &arg);
            (*env)->DeleteLocalRef(env, arg.l); return value;
        }
        case WHISKER_VALUE_BYTES: {
            jbyteArray bytes = (*env)->NewByteArray(env, (jsize)raw->v.bytes.len);
            if (raw->v.bytes.len) (*env)->SetByteArrayRegion(env, bytes, 0, (jsize)raw->v.bytes.len, (const jbyte*)raw->v.bytes.ptr);
            arg.l = bytes; jobject value = new_value(env, g_value_bytes, &arg); (*env)->DeleteLocalRef(env, bytes); return value;
        }
        case WHISKER_VALUE_ARRAY: {
            jobject list = (*env)->NewObject(env, g_array_list_class, g_array_list_init, (jint)raw->v.array.count);
            for (size_t i = 0; i < raw->v.array.count; ++i) { jobject item = raw_to_value(env, &raw->v.array.items[i]); (*env)->CallBooleanMethod(env, list, g_array_list_add, item); (*env)->DeleteLocalRef(env, item); }
            arg.l = list; jobject value = new_value(env, g_value_array, &arg);
            (*env)->DeleteLocalRef(env, list); return value;
        }
        case WHISKER_VALUE_MAP: {
            jobject map = (*env)->NewObject(env, g_linked_hash_map_class, g_linked_hash_map_init);
            for (size_t i = 0; i < raw->v.map.count; ++i) { const WhiskerKeyValueRaw* entry = &raw->v.map.entries[i]; jstring key = new_string(env, entry->key.ptr, entry->key.len); jobject item = raw_to_value(env, &entry->value); (*env)->CallObjectMethod(env, map, g_linked_hash_map_put, key, item); (*env)->DeleteLocalRef(env, key); (*env)->DeleteLocalRef(env, item); }
            arg.l = map; jobject value = new_value(env, g_value_map, &arg);
            (*env)->DeleteLocalRef(env, map); return value;
        }
        default: return raw_to_value(env, NULL);
    }
}

static jfloatArray floats(JNIEnv* env, const float* values, size_t count) {
    // An empty payload clears collections such as box shadows; null means absent.
    if (values == NULL && count != 0) return NULL;
    jfloatArray result = (*env)->NewFloatArray(env, (jsize)count);
    if (result && count != 0) (*env)->SetFloatArrayRegion(env, result, 0, (jsize)count, values);
    return result;
}

static void append_color(float* out, size_t* cursor, const WhiskerMobileColor* color) {
    out[(*cursor)++] = (float)color->kind; out[(*cursor)++] = (float)color->red;
    out[(*cursor)++] = (float)color->green; out[(*cursor)++] = (float)color->blue;
    out[(*cursor)++] = color->alpha;
}

static jobjectArray color_names(JNIEnv* env, const WhiskerMobileBoxPaint* paint) {
    jobjectArray result = (*env)->NewObjectArray(env, 5, g_string_class, NULL);
    const WhiskerMobileColor* colors[] = {&paint->background, &paint->colors[0], &paint->colors[1], &paint->colors[2], &paint->colors[3]};
    for (int i = 0; i < 5; ++i) { jstring name = new_string(env, colors[i]->name.ptr, colors[i]->name.len); (*env)->SetObjectArrayElement(env, result, i, name); if (name) (*env)->DeleteLocalRef(env, name); }
    return result;
}

static jstring font_setting(JNIEnv* env, const uint8_t tag[4], double value, bool integer) {
    char buffer[64];
    int length = integer
        ? snprintf(buffer, sizeof(buffer), "%.4s=%u", (const char*)tag, (uint32_t)value)
        : snprintf(buffer, sizeof(buffer), "%.4s=%.9g", (const char*)tag, value);
    return length < 0 ? NULL : new_string(env, buffer, (size_t)length);
}

static bool valid_font_tag(const uint8_t tag[4]) {
    for (size_t i = 0; i < 4; ++i) {
        if (tag[i] < 0x20 || tag[i] > 0x7e) return false;
    }
    return true;
}

static bool valid_font_settings(const WhiskerMobileFontFeature* features, size_t feature_count,
                                const WhiskerMobileFontVariation* variations, size_t variation_count) {
    if (feature_count > 4096 || variation_count > 4096 ||
        (features == NULL) != (feature_count == 0) ||
        (variations == NULL) != (variation_count == 0) ||
        feature_count + variation_count > 4096) return false;
    for (size_t i = 0; i < feature_count; ++i) {
        if (!valid_font_tag(features[i].tag)) return false;
    }
    for (size_t i = 0; i < variation_count; ++i) {
        if (!valid_font_tag(variations[i].tag) || !isfinite(variations[i].value)) return false;
    }
    return true;
}

static jobjectArray font_settings(JNIEnv* env,
                                  const WhiskerMobileFontFeature* features, size_t feature_count,
                                  const WhiskerMobileFontVariation* variations, size_t variation_count) {
    if (!valid_font_settings(features, feature_count, variations, variation_count)) return NULL;
    jobjectArray result = (*env)->NewObjectArray(
        env, (jsize)(feature_count + variation_count), g_string_class, NULL);
    for (size_t i = 0; result != NULL && i < feature_count; ++i) {
        jstring value = font_setting(env, features[i].tag, features[i].value, true);
        (*env)->SetObjectArrayElement(env, result, (jsize)i, value);
        if (value) (*env)->DeleteLocalRef(env, value);
    }
    for (size_t i = 0; result != NULL && i < variation_count; ++i) {
        jstring value = font_setting(env, variations[i].tag, variations[i].value, false);
        (*env)->SetObjectArrayElement(env, result, (jsize)(feature_count + i), value);
        if (value) (*env)->DeleteLocalRef(env, value);
    }
    return result;
}

static bool present_frame(void* data, const WhiskerMobileFrame* frame, WhiskerMobileApplyResponse* response) {
    if (frame == NULL || response == NULL || frame->abi_major != WHISKER_MOBILE_ABI_MAJOR ||
        frame->operation_count > INT32_MAX / WHISKER_ANDROID_OPERATION_STRIDE ||
        (frame->operations == NULL) != (frame->operation_count == 0)) return false;
    bool attached; JNIEnv* env = whisker_env(&attached); jobject view = env != NULL ? local_view(env, data) : NULL;
    if (view == NULL) return false;

    const jsize operation_count = (jsize)frame->operation_count;
    const jsize metadata_count = operation_count * WHISKER_ANDROID_OPERATION_STRIDE;
    jlongArray metadata = (*env)->NewLongArray(env, metadata_count);
    jobjectArray number_batches = (*env)->NewObjectArray(env, operation_count, g_float_array_class, NULL);
    jobjectArray texts = (*env)->NewObjectArray(env, operation_count, g_string_class, NULL);
    jobjectArray name_batches = (*env)->NewObjectArray(env, operation_count, g_string_array_class, NULL);
    jobjectArray values = (*env)->NewObjectArray(env, operation_count, g_value_class, NULL);
    jlongArray result = (*env)->NewLongArray(env, 2);
    jbyteArray views = NULL;
    jlong* metadata_values = malloc(
        (metadata_count > 0 ? (size_t)metadata_count : 1) * sizeof(jlong));
    bool ok = true;
    if (metadata == NULL || number_batches == NULL || texts == NULL || name_batches == NULL ||
        values == NULL || result == NULL || metadata_values == NULL || clear_exception(env)) ok = false;
    for (size_t i = 0; i < frame->operation_count && ok; ++i) {
        const WhiskerMobileOperation* op = &frame->operations[i];
        jfloatArray numbers = NULL; jstring text = NULL; jobjectArray names = NULL; jobject value = NULL;
        uint32_t staged_flags = op->flags;
        float staged_scalar = op->scalar;
        float storage[64]; size_t count = 0;
        switch (op->tag) {
            case WHISKER_OP_LAYOUT: {
                const WhiskerMobileLayoutGeometry* p = op->payload;
                if (!p) { ok = false; break; }
                float v[] = {p->border.x,p->border.y,p->border.width,p->border.height,p->content.x,p->content.y,p->content.width,p->content.height};
                numbers = floats(env, v, 8); break;
            }
            case WHISKER_OP_PAINT: {
                const WhiskerMobileBoxPaint* p = op->payload; if (!p) { ok = false; break; }
                append_color(storage, &count, &p->background);
                for (int j=0;j<4;++j) { storage[count++]=p->widths[j].length; storage[count++]=p->widths[j].fraction; }
                for (int j=0;j<4;++j) append_color(storage, &count, &p->colors[j]);
                for (int j=0;j<4;++j) { storage[count++]=p->radii_horizontal[j].length; storage[count++]=p->radii_horizontal[j].fraction; }
                for (int j=0;j<4;++j) { storage[count++]=p->radii_vertical[j].length; storage[count++]=p->radii_vertical[j].fraction; }
                for (int j=0;j<4;++j) storage[count++]=(float)p->styles[j];
                numbers = floats(env, storage, count); names = color_names(env, p); break;
            }
            case WHISKER_OP_BOX_SHADOWS: {
                if ((op->payload == NULL) != (op->payload_count == 0) ||
                    op->payload_count > 256) { ok = false; break; }
                const WhiskerMobileBoxShadow* shadows = op->payload;
                const size_t value_count = op->payload_count * 10;
                float* values = malloc((value_count > 0 ? value_count : 1) * sizeof(float));
                names = (*env)->NewObjectArray(env, (jsize)op->payload_count, g_string_class, NULL);
                if (values == NULL || names == NULL) { free(values); ok = false; break; }
                size_t cursor = 0;
                for (size_t shadow_index = 0; shadow_index < op->payload_count; ++shadow_index) {
                    const WhiskerMobileBoxShadow* shadow = &shadows[shadow_index];
                    values[cursor++] = shadow->offset_x;
                    values[cursor++] = shadow->offset_y;
                    values[cursor++] = shadow->blur_radius;
                    values[cursor++] = shadow->spread_radius;
                    values[cursor++] = (float)shadow->inset;
                    append_color(values, &cursor, &shadow->color);
                    jstring name = new_string(env, shadow->color.name.ptr, shadow->color.name.len);
                    (*env)->SetObjectArrayElement(env, names, (jsize)shadow_index, name);
                    if (name) (*env)->DeleteLocalRef(env, name);
                }
                numbers = floats(env, values, value_count);
                free(values);
                break;
            }
            case WHISKER_OP_CLIP_PATH: {
                if (op->payload == NULL) {
                    if (op->payload_count != 0) ok = false;
                    break;
                }
                if (op->payload_count != 1) { ok = false; break; }
                const WhiskerMobileClipPath* clip = op->payload;
                if (clip->payload == NULL || clip->payload_count != 1) {
                    ok = false; break;
                }
                float *clip_values = storage;
                size_t clip_capacity = 64;
                const WhiskerMobileClipPathCommands *path = NULL;
                if (clip->shape_kind == WHISKER_CLIP_SHAPE_PATH) {
                    path = clip->payload;
                    if (path->commands == NULL || path->command_count == 0 || path->command_count > 4096 ||
                        path->command_count > (SIZE_MAX - 4) / 13) { ok = false; break; }
                    clip_capacity = 4 + path->command_count * 13;
                    clip_values = malloc(clip_capacity * sizeof(float));
                    if (clip_values == NULL) { ok = false; break; }
                }
                clip_values[count++] = (float)clip->reference_box;
                clip_values[count++] = (float)clip->shape_kind;
                if (clip->shape_kind == WHISKER_CLIP_SHAPE_INSET) {
                    const WhiskerMobileClipInset* inset = clip->payload;
                    for (int j=0;j<4;++j) { clip_values[count++]=inset->edges[j].length; clip_values[count++]=inset->edges[j].fraction; }
                    for (int j=0;j<4;++j) { clip_values[count++]=inset->radii_horizontal[j].length; clip_values[count++]=inset->radii_horizontal[j].fraction; }
                    for (int j=0;j<4;++j) { clip_values[count++]=inset->radii_vertical[j].length; clip_values[count++]=inset->radii_vertical[j].fraction; }
                } else if (clip->shape_kind == WHISKER_CLIP_SHAPE_CIRCLE) {
                    const WhiskerMobileClipCircle* circle = clip->payload;
                    const WhiskerMobileLengthPercentage values[] = {circle->radius, circle->center_x, circle->center_y};
                    for (int j=0;j<3;++j) { clip_values[count++]=values[j].length; clip_values[count++]=values[j].fraction; }
                } else if (clip->shape_kind == WHISKER_CLIP_SHAPE_ELLIPSE) {
                    const WhiskerMobileClipEllipse* ellipse = clip->payload;
                    const WhiskerMobileLengthPercentage values[] = {ellipse->radius_x, ellipse->radius_y, ellipse->center_x, ellipse->center_y};
                    for (int j=0;j<4;++j) { clip_values[count++]=values[j].length; clip_values[count++]=values[j].fraction; }
                } else if (clip->shape_kind == WHISKER_CLIP_SHAPE_PATH) {
                    clip_values[count++] = (float)path->fill_rule;
                    clip_values[count++] = (float)path->command_count;
                    for (size_t command_index = 0; command_index < path->command_count; ++command_index) {
                        const WhiskerMobilePathCommand *command = &path->commands[command_index];
                        clip_values[count++] = (float)command->kind;
                        for (int j=0;j<6;++j) {
                            clip_values[count++]=command->points[j].length;
                            clip_values[count++]=command->points[j].fraction;
                        }
                    }
                } else {
                    ok = false; break;
                }
                numbers = floats(env, clip_values, count);
                if (clip_values != storage) free(clip_values);
                break;
            }
            case WHISKER_OP_BACKGROUND_LAYERS: {
                if (op->payload == NULL) {
                    if (op->payload_count != 0) ok = false;
                    staged_flags = WHISKER_BACKGROUND_LINEAR;
                    staged_scalar = 0.0f;
                    break;
                }
                if (op->payload_count == 0 || op->payload_count > 256) { ok = false; break; }
                const WhiskerMobileBackgroundLayer* layers = op->payload;
                const size_t geometry_count = 15;
                const size_t packed_header_count = 3;
                const size_t max_exact_float_integer = 1u << 24;
                size_t total_values = 1;
                size_t total_stops = 0;
                for (size_t layer_index = 0; layer_index < op->payload_count; ++layer_index) {
                    const WhiskerMobileBackgroundLayer* layer = &layers[layer_index];
                    const WhiskerMobileGradientStop* stops = layer->image.payload;
                    size_t stop_count = layer->image.payload_count;
                    size_t image_prefix_count = 0;
                    if (layer->image.kind == WHISKER_BACKGROUND_RADIAL) {
                        if (layer->image.payload == NULL || layer->image.payload_count != 1) {
                            ok = false; break;
                        }
                        const WhiskerMobileRadialGradient* radial = layer->image.payload;
                        stops = radial->stops;
                        stop_count = radial->stop_count;
                        image_prefix_count = 8;
                    } else if (layer->image.kind == WHISKER_BACKGROUND_CONIC) {
                        if (layer->image.payload == NULL || layer->image.payload_count != 1) {
                            ok = false; break;
                        }
                        const WhiskerMobileConicGradient* conic = layer->image.payload;
                        stops = conic->stops;
                        stop_count = conic->stop_count;
                        image_prefix_count = 4;
                    } else if (layer->image.kind == WHISKER_BACKGROUND_RESOURCE) {
                        if (layer->image.payload == NULL || layer->image.payload_count != 1) {
                            ok = false; break;
                        }
                        stops = NULL;
                        stop_count = 0;
                        image_prefix_count = 4;
                    } else if (layer->image.kind != WHISKER_BACKGROUND_LINEAR) {
                        ok = false; break;
                    }
                    size_t prefix_count = geometry_count + image_prefix_count;
                    if ((stops == NULL && stop_count != 0) ||
                        stop_count > (max_exact_float_integer - prefix_count) / 7) {
                        ok = false; break;
                    }
                    size_t value_count = prefix_count + stop_count * 7;
                    if (value_count > max_exact_float_integer ||
                        packed_header_count + value_count > max_exact_float_integer - total_values ||
                        stop_count > INT32_MAX - total_stops) {
                        ok = false; break;
                    }
                    total_values += packed_header_count + value_count;
                    total_stops += stop_count;
                }
                if (!ok) break;
                float* values = malloc(total_values * sizeof(float));
                if (values == NULL) { ok = false; break; }
                names = (*env)->NewObjectArray(env, (jsize)total_stops, g_string_class, NULL);
                if (names == NULL) { free(values); ok = false; break; }
                size_t cursor = 0;
                size_t name_cursor = 0;
                values[cursor++] = (float)op->payload_count;
                for (size_t layer_index = 0; layer_index < op->payload_count; ++layer_index) {
                    const WhiskerMobileBackgroundLayer* layer = &layers[layer_index];
                    const WhiskerMobileGradientStop* stops = layer->image.payload;
                    const WhiskerMobileRadialGradient* radial = NULL;
                    const WhiskerMobileConicGradient* conic = NULL;
                    const uint64_t* resource = NULL;
                    size_t stop_count = layer->image.payload_count;
                    size_t image_prefix_count = 0;
                    if (layer->image.kind == WHISKER_BACKGROUND_RADIAL) {
                        radial = layer->image.payload;
                        stops = radial->stops;
                        stop_count = radial->stop_count;
                        image_prefix_count = 8;
                    } else if (layer->image.kind == WHISKER_BACKGROUND_CONIC) {
                        conic = layer->image.payload;
                        stops = conic->stops;
                        stop_count = conic->stop_count;
                        image_prefix_count = 4;
                    } else if (layer->image.kind == WHISKER_BACKGROUND_RESOURCE) {
                        resource = layer->image.payload;
                        stops = NULL;
                        stop_count = 0;
                        image_prefix_count = 4;
                    }
                    size_t value_count = geometry_count + image_prefix_count + stop_count * 7;
                    values[cursor++] = (float)layer->image.kind;
                    values[cursor++] = layer->image.scalar;
                    values[cursor++] = (float)value_count;
                    const WhiskerMobileLengthPercentage* geometry[] = {
                        &layer->position_x, &layer->position_y,
                        &layer->size_width, &layer->size_height
                    };
                    for (size_t j = 0; j < 4; ++j) {
                        values[cursor++] = geometry[j]->length;
                        values[cursor++] = geometry[j]->fraction;
                    }
                    values[cursor++] = (float)layer->size_kind;
                    values[cursor++] = (float)layer->repeat_x;
                    values[cursor++] = (float)layer->repeat_y;
                    values[cursor++] = (float)layer->origin;
                    values[cursor++] = (float)layer->clip;
                    values[cursor++] = (float)layer->attachment;
                    values[cursor++] = (float)layer->blend_mode;
                    if (radial != NULL) {
                        const WhiskerMobileLengthPercentage* coordinates[] = {
                            &radial->center_x, &radial->center_y,
                            &radial->radius_x, &radial->radius_y
                        };
                        for (size_t j = 0; j < 4; ++j) {
                            values[cursor++] = coordinates[j]->length;
                            values[cursor++] = coordinates[j]->fraction;
                        }
                    } else if (conic != NULL) {
                        const WhiskerMobileLengthPercentage* coordinates[] = {
                            &conic->center_x, &conic->center_y
                        };
                        for (size_t j = 0; j < 2; ++j) {
                            values[cursor++] = coordinates[j]->length;
                            values[cursor++] = coordinates[j]->fraction;
                        }
                    } else if (resource != NULL) {
                        for (size_t j = 0; j < 4; ++j) {
                            values[cursor++] = (float)((*resource >> (j * 16)) & UINT64_C(0xffff));
                        }
                    }
                    for (size_t j = 0; j < stop_count; ++j) {
                        append_color(values, &cursor, &stops[j].color);
                        values[cursor++] = stops[j].position.length;
                        values[cursor++] = stops[j].position.fraction;
                        jstring name = new_string(
                            env, stops[j].color.name.ptr, stops[j].color.name.len);
                        (*env)->SetObjectArrayElement(env, names, (jsize)name_cursor++, name);
                        if (name) (*env)->DeleteLocalRef(env, name);
                    }
                }
                numbers = floats(env, values, total_values);
                staged_flags = 256;
                staged_scalar = 0.0f;
                free(values);
                break;
            }
            case WHISKER_OP_TRANSFORM: numbers = floats(env, op->payload, op->payload_count); break;
            case WHISKER_OP_TEXT: case WHISKER_OP_TEXT_STYLE: {
                const WhiskerMobileText* p = op->payload; if (!p) { ok = false; break; }
                if (p->font_optical_sizing > 1 ||
                    p->direction > 2 || p->alignment > 4 ||
                    p->font_family_count == 0 ||
                    (p->font_families == NULL) != (p->font_family_count == 0) ||
                    (p->font_features == NULL) != (p->font_feature_count == 0) ||
                    (p->font_variations == NULL) != (p->font_variation_count == 0) ||
                    p->font_family_count > 4096 ||
                    p->font_feature_count > 4096 ||
                    p->font_variation_count > 4096 ||
                    p->font_family_count + p->font_feature_count + p->font_variation_count > 4096 ||
                    !valid_font_settings(p->font_features, p->font_feature_count,
                                         p->font_variations, p->font_variation_count)) { ok = false; break; }
                for (size_t j=0;j<p->font_family_count;++j) {
                    if (!valid_nonempty_string_ref(p->font_families[j])) { ok = false; break; }
                }
                if (!ok) break;
                text = new_string(env, p->text.ptr, p->text.len);
                if (p->paragraph) value = raw_to_value(env, p->paragraph);
                storage[0]=p->font_size; storage[1]=(float)p->font_weight; storage[2]=(float)p->font_style;
                storage[3]=(float)p->color.red; storage[4]=(float)p->color.green; storage[5]=(float)p->color.blue;
                storage[6]=p->color.alpha; storage[7]=(float)p->color.kind;
                storage[8]=(float)p->shadow_flags; storage[9]=p->shadow_offset_x; storage[10]=p->shadow_offset_y;
                storage[11]=p->shadow_blur_radius; storage[12]=(float)p->shadow_color.red;
                storage[13]=(float)p->shadow_color.green; storage[14]=(float)p->shadow_color.blue;
                storage[15]=p->shadow_color.alpha; storage[16]=(float)p->shadow_color.kind;
                storage[17]=(float)p->decoration_flags; storage[18]=(float)p->decoration_style;
                storage[19]=(float)p->decoration_color.red; storage[20]=(float)p->decoration_color.green;
                storage[21]=(float)p->decoration_color.blue; storage[22]=p->decoration_color.alpha;
                storage[23]=(float)p->decoration_color.kind;
                storage[24]=(float)p->alignment;
                storage[25]=p->indent_logical_pixels; storage[26]=p->indent_percentage;
                storage[27]=(float)p->wrap; storage[28]=(float)p->word_break;
                storage[29]=(float)p->max_lines; storage[30]=(float)p->overflow;
                storage[31]=(float)p->font_optical_sizing; storage[32]=(float)p->font_feature_count;
                storage[33]=(float)p->font_family_count;
                storage[34]=p->line_height; storage[35]=p->letter_spacing;
                storage[36]=(float)p->direction;
                numbers = floats(env, storage, 37);
                names = (*env)->NewObjectArray(env, (jsize)(3 + p->font_family_count + p->font_feature_count + p->font_variation_count), g_string_class, NULL);
                jstring color_name = new_string(env, p->color.name.ptr, p->color.name.len); (*env)->SetObjectArrayElement(env, names, 0, color_name);
                jstring shadow_name = new_string(env, p->shadow_color.name.ptr, p->shadow_color.name.len); (*env)->SetObjectArrayElement(env, names, 1, shadow_name);
                jstring decoration_name = new_string(env, p->decoration_color.name.ptr, p->decoration_color.name.len); (*env)->SetObjectArrayElement(env, names, 2, decoration_name);
                for (size_t j=0;j<p->font_family_count;++j) { jstring value=new_string(env,p->font_families[j].ptr,p->font_families[j].len); (*env)->SetObjectArrayElement(env,names,(jsize)(3+j),value); if(value)(*env)->DeleteLocalRef(env,value); }
                for (size_t j=0;j<p->font_feature_count;++j) { jstring value=font_setting(env,p->font_features[j].tag,p->font_features[j].value,true); (*env)->SetObjectArrayElement(env,names,(jsize)(3+p->font_family_count+j),value); if(value)(*env)->DeleteLocalRef(env,value); }
                for (size_t j=0;j<p->font_variation_count;++j) { jstring value=font_setting(env,p->font_variations[j].tag,p->font_variations[j].value,false); (*env)->SetObjectArrayElement(env,names,(jsize)(3+p->font_family_count+p->font_feature_count+j),value); if(value)(*env)->DeleteLocalRef(env,value); }
                if (color_name) (*env)->DeleteLocalRef(env, color_name);
                if (shadow_name) (*env)->DeleteLocalRef(env, shadow_name);
                if (decoration_name) (*env)->DeleteLocalRef(env, decoration_name);
                break;
            }
            case WHISKER_OP_PROPERTY: case WHISKER_OP_COMMAND:
            case WHISKER_OP_ACCESSIBILITY:
                value = raw_to_value(env, op->payload); break;
            case WHISKER_OP_VIEWS: {
                if (views != NULL || op->payload == NULL || op->payload_count > INT32_MAX) { ok = false; break; }
                views = (*env)->NewByteArray(env, (jsize)op->payload_count);
                if (views == NULL) { ok = false; break; }
                (*env)->SetByteArrayRegion(env, views, 0, (jsize)op->payload_count, op->payload);
                break;
            }
        }
        if (!ok) break;
        const size_t offset = i * WHISKER_ANDROID_OPERATION_STRIDE;
        uint32_t scalar_bits;
        memcpy(&scalar_bits, &staged_scalar, sizeof(scalar_bits));
        metadata_values[offset + WHISKER_ANDROID_OPERATION_TAG] = (jlong)op->tag;
        metadata_values[offset + WHISKER_ANDROID_OPERATION_FLAGS] = (jlong)staged_flags;
        metadata_values[offset + WHISKER_ANDROID_OPERATION_NODE] = (jlong)op->node;
        metadata_values[offset + WHISKER_ANDROID_OPERATION_PARENT] = (jlong)op->parent;
        metadata_values[offset + WHISKER_ANDROID_OPERATION_CHILD] = (jlong)op->child;
        metadata_values[offset + WHISKER_ANDROID_OPERATION_INDEX] = (jlong)op->index;
        metadata_values[offset + WHISKER_ANDROID_OPERATION_MEMBER] = (jlong)op->member;
        metadata_values[offset + WHISKER_ANDROID_OPERATION_INTEGER] = (jlong)op->integer;
        metadata_values[offset + WHISKER_ANDROID_OPERATION_SCALAR] = (jlong)scalar_bits;
        metadata_values[offset + WHISKER_ANDROID_OPERATION_WIDE] = (op->tag == WHISKER_OP_TEXT || op->tag == WHISKER_OP_TEXT_STYLE)
            ? (jlong)((const WhiskerMobileText*)op->payload)->prepared_content : (jlong)op->wide;
        (*env)->SetObjectArrayElement(env, number_batches, (jsize)i, numbers);
        (*env)->SetObjectArrayElement(env, texts, (jsize)i, text);
        (*env)->SetObjectArrayElement(env, name_batches, (jsize)i, names);
        (*env)->SetObjectArrayElement(env, values, (jsize)i, value);
        if (clear_exception(env)) ok = false;
        if (numbers) (*env)->DeleteLocalRef(env, numbers); if (text) (*env)->DeleteLocalRef(env, text);
        if (names) (*env)->DeleteLocalRef(env, names); if (value) (*env)->DeleteLocalRef(env, value);
    }
    if (ok && metadata_count > 0) {
        (*env)->SetLongArrayRegion(env, metadata, 0, metadata_count, metadata_values);
        if (clear_exception(env)) ok = false;
    }
    if (ok) ok = (*env)->CallBooleanMethod(env, view, g_present_frame,
        (jint)frame->mode, (jint)frame->scene_epoch,
        (jlong)frame->base_revision, (jlong)frame->target_revision,
        metadata, number_batches, texts, name_batches, values, views, result) == JNI_TRUE &&
        !clear_exception(env);
    if (ok) {
        jlong result_values[2];
        (*env)->GetLongArrayRegion(env, result, 0, 2, result_values);
        ok = !clear_exception(env) && result_values[0] >= WHISKER_APPLY_ACCEPTED &&
            result_values[0] <= WHISKER_APPLY_REJECTED;
        if (ok) {
            response->status = (uint8_t)result_values[0];
            response->revision = (uint64_t)result_values[1];
        }
    }
    if (!ok) {
        response->status = WHISKER_APPLY_REJECTED;
        response->revision = (uint64_t)(*env)->CallLongMethod(env, view, g_current_revision);
        if (clear_exception(env)) {
            ok = false;
        } else {
            ok = true;
        }
    }
    free(metadata_values);
    if (result) (*env)->DeleteLocalRef(env, result);
    if (views) (*env)->DeleteLocalRef(env, views);
    if (values) (*env)->DeleteLocalRef(env, values);
    if (name_batches) (*env)->DeleteLocalRef(env, name_batches);
    if (texts) (*env)->DeleteLocalRef(env, texts);
    if (number_batches) (*env)->DeleteLocalRef(env, number_batches);
    if (metadata) (*env)->DeleteLocalRef(env, metadata);
    (*env)->DeleteLocalRef(env, view); if (attached) (*g_vm)->DetachCurrentThread(g_vm); return ok;
}

static bool valid_measure_request(const WhiskerMobileMeasureRequest* r) {
    return r->text.len <= INT32_MAX && (r->text.ptr == NULL) == (r->text.len == 0) &&
        r->locale.len <= INT32_MAX && (r->locale.ptr == NULL) == (r->locale.len == 0) &&
        r->font_family_count <= 4096 &&
        (r->font_families == NULL) == (r->font_family_count == 0) &&
        (r->kind != WHISKER_MEASURE_TEXT || r->font_family_count != 0) &&
        r->font_feature_count <= 4096 && r->font_variation_count <= 4096 &&
        r->direction <= 2 && r->alignment <= 4 &&
        r->font_family_count + r->font_feature_count + r->font_variation_count <= 4096 &&
        valid_font_settings(r->font_features, r->font_feature_count,
                            r->font_variations, r->font_variation_count);
}

static bool measure_host(void* data, const WhiskerMobileMeasureRequest* requests, size_t count,
                         WhiskerMobileMeasureResponse* responses) {
    if (count > 4096 || (requests == NULL) != (count == 0) ||
        (responses == NULL) != (count == 0)) return false;
    for (size_t i = 0; i < count; ++i) {
        if (!valid_measure_request(&requests[i])) return false;
    }

    bool attached;
    JNIEnv* env = whisker_env(&attached);
    jobject view = env != NULL ? local_view(env, data) : NULL;
    if (view == NULL) {
        if (attached) (*g_vm)->DetachCurrentThread(g_vm);
        return false;
    }

    jlongArray request_longs = (*env)->NewLongArray(env, (jsize)(count * MEASURE_REQUEST_LONG_STRIDE));
    jintArray request_ints = (*env)->NewIntArray(env, (jsize)(count * MEASURE_REQUEST_INT_STRIDE));
    jfloatArray request_floats = (*env)->NewFloatArray(env, (jsize)(count * MEASURE_REQUEST_FLOAT_STRIDE));
    jobjectArray paragraphs = (*env)->NewObjectArray(env, (jsize)count, g_byte_array_class, NULL);
    jobjectArray request_strings = (*env)->NewObjectArray(
        env, (jsize)(count * MEASURE_REQUEST_STRING_STRIDE), g_string_class, NULL);
    jobjectArray family_batches = (*env)->NewObjectArray(env, (jsize)count, g_string_array_class, NULL);
    jobjectArray setting_batches = (*env)->NewObjectArray(env, (jsize)count, g_string_array_class, NULL);
    jobjectArray payload_batches = (*env)->NewObjectArray(env, (jsize)count, g_value_class, NULL);
    jlong* longs = calloc(count * MEASURE_REQUEST_LONG_STRIDE + 1, sizeof(jlong));
    jint* ints = calloc(count * MEASURE_REQUEST_INT_STRIDE + 1, sizeof(jint));
    jfloat* values = calloc(count * MEASURE_REQUEST_FLOAT_STRIDE + 1, sizeof(jfloat));
    bool ok = request_longs != NULL && request_ints != NULL && request_floats != NULL &&
        request_strings != NULL && family_batches != NULL && setting_batches != NULL &&
        payload_batches != NULL && paragraphs != NULL && longs != NULL && ints != NULL && values != NULL;

    for (size_t i = 0; i < count && ok; ++i) {
        const WhiskerMobileMeasureRequest* r = &requests[i];
        size_t long_base = i * MEASURE_REQUEST_LONG_STRIDE;
        longs[long_base] = (jlong)r->key;
        longs[long_base + 1] = (jlong)r->node;
        longs[long_base + 2] = (jlong)r->environment_epoch;

        size_t int_base = i * MEASURE_REQUEST_INT_STRIDE;
        ints[int_base] = (jint)r->element_type;
        ints[int_base + 1] = (jint)r->kind;
        ints[int_base + 2] = (jint)r->known_mask;
        ints[int_base + 3] = (jint)r->available_width_kind;
        ints[int_base + 4] = (jint)r->available_height_kind;
        ints[int_base + 5] = (jint)r->font_weight;
        ints[int_base + 6] = (jint)r->font_style;
        ints[int_base + 7] = (jint)r->wrap;
        ints[int_base + 8] = (jint)r->word_break;
        ints[int_base + 9] = (jint)r->overflow;
        ints[int_base + 10] = (jint)r->max_lines;
        ints[int_base + 11] = (jint)r->font_feature_count;
        ints[int_base + 12] = (jint)r->font_optical_sizing;
        ints[int_base + 13] = (jint)r->payload_version;
        ints[int_base + 14] = (jint)r->intrinsic_mask;
        ints[int_base + 15] = (jint)r->direction;
        ints[int_base + 16] = (jint)r->alignment;

        size_t float_base = i * MEASURE_REQUEST_FLOAT_STRIDE;
        values[float_base] = r->known_width;
        values[float_base + 1] = r->known_height;
        values[float_base + 2] = r->available_width;
        values[float_base + 3] = r->available_height;
        values[float_base + 4] = r->font_size;
        values[float_base + 5] = r->line_height;
        values[float_base + 6] = r->letter_spacing;
        values[float_base + 7] = r->indent_logical_pixels;
        values[float_base + 8] = r->indent_percentage;
        values[float_base + 9] = r->intrinsic_width;
        values[float_base + 10] = r->intrinsic_height;

        jstring text = new_string(env, r->text.ptr, r->text.len);
        jstring locale = new_string(env, r->locale.ptr, r->locale.len);
        jobjectArray families = string_refs(env, r->font_families, r->font_family_count);
        jobjectArray settings = font_settings(env, r->font_features, r->font_feature_count,
                                               r->font_variations, r->font_variation_count);
        jobject payload = r->payload ? raw_to_value(env, r->payload) : NULL;
        ok = text != NULL && locale != NULL && families != NULL && settings != NULL &&
            (r->payload == NULL || payload != NULL);
        if (ok) {
            (*env)->SetObjectArrayElement(env, request_strings,
                (jsize)(i * MEASURE_REQUEST_STRING_STRIDE), text);
            (*env)->SetObjectArrayElement(env, request_strings,
                (jsize)(i * MEASURE_REQUEST_STRING_STRIDE + 1), locale);
            (*env)->SetObjectArrayElement(env, family_batches, (jsize)i, families);
            (*env)->SetObjectArrayElement(env, setting_batches, (jsize)i, settings);
            (*env)->SetObjectArrayElement(env, payload_batches, (jsize)i, payload);
            if (r->paragraph) {
                jbyteArray paragraph = raw_to_bytes(env, r->paragraph);
                if (paragraph == NULL) ok = false;
                else {
                    (*env)->SetObjectArrayElement(env, paragraphs, (jsize)i, paragraph);
                    (*env)->DeleteLocalRef(env, paragraph);
                }
            }
            if (clear_exception(env)) ok = false;
        }
        if (payload) (*env)->DeleteLocalRef(env, payload);
        if (settings) (*env)->DeleteLocalRef(env, settings);
        if (families) (*env)->DeleteLocalRef(env, families);
        if (locale) (*env)->DeleteLocalRef(env, locale);
        if (text) (*env)->DeleteLocalRef(env, text);
    }

    if (ok && count > 0) {
        (*env)->SetLongArrayRegion(env, request_longs, 0,
            (jsize)(count * MEASURE_REQUEST_LONG_STRIDE), longs);
        (*env)->SetIntArrayRegion(env, request_ints, 0,
            (jsize)(count * MEASURE_REQUEST_INT_STRIDE), ints);
        (*env)->SetFloatArrayRegion(env, request_floats, 0,
            (jsize)(count * MEASURE_REQUEST_FLOAT_STRIDE), values);
        if (clear_exception(env)) ok = false;
    }
    free(values);
    free(ints);
    free(longs);

    jobject result = ok ? (*env)->CallObjectMethod(env, view, g_measure_batch,
        request_longs, request_ints, request_floats, request_strings,
        family_batches, setting_batches, payload_batches, paragraphs) : NULL;
    if (clear_exception(env) || result == NULL) ok = false;

    jlongArray response_longs = ok ? (jlongArray)(*env)->GetObjectField(
        env, result, g_measure_response_longs) : NULL;
    jintArray response_ints = ok ? (jintArray)(*env)->GetObjectField(
        env, result, g_measure_response_ints) : NULL;
    jfloatArray response_floats = ok ? (jfloatArray)(*env)->GetObjectField(
        env, result, g_measure_response_floats) : NULL;
    if (ok && (response_longs == NULL || response_ints == NULL || response_floats == NULL ||
        (*env)->GetArrayLength(env, response_longs) != (jsize)(count * MEASURE_RESPONSE_LONG_STRIDE) ||
        (*env)->GetArrayLength(env, response_ints) != (jsize)(count * MEASURE_RESPONSE_INT_STRIDE) ||
        (*env)->GetArrayLength(env, response_floats) != (jsize)(count * MEASURE_RESPONSE_FLOAT_STRIDE))) {
        ok = false;
    }

    jobjectArray response_layouts = ok ? (jobjectArray)(*env)->GetObjectField(env, result, g_measure_response_layouts) : NULL;
    if (ok && (response_layouts == NULL || (*env)->GetArrayLength(env, response_layouts) != (jsize)count)) ok = false;
    jobjectArray response_paragraphs = ok ? (jobjectArray)(*env)->GetObjectField(env, result, g_measure_response_paragraphs) : NULL;
    if (ok && (response_paragraphs == NULL || (*env)->GetArrayLength(env, response_paragraphs) != (jsize)count)) ok = false;
    jlong* returned_longs = calloc(count * MEASURE_RESPONSE_LONG_STRIDE + 1, sizeof(jlong));
    jint* returned_ints = calloc(count * MEASURE_RESPONSE_INT_STRIDE + 1, sizeof(jint));
    jfloat* returned_floats = calloc(count * MEASURE_RESPONSE_FLOAT_STRIDE + 1, sizeof(jfloat));
    if (returned_longs == NULL || returned_ints == NULL || returned_floats == NULL) ok = false;
    if (ok && count > 0) {
        (*env)->GetLongArrayRegion(env, response_longs, 0,
            (jsize)(count * MEASURE_RESPONSE_LONG_STRIDE), returned_longs);
        (*env)->GetIntArrayRegion(env, response_ints, 0,
            (jsize)(count * MEASURE_RESPONSE_INT_STRIDE), returned_ints);
        (*env)->GetFloatArrayRegion(env, response_floats, 0,
            (jsize)(count * MEASURE_RESPONSE_FLOAT_STRIDE), returned_floats);
        if (clear_exception(env)) ok = false;
    }
    for (size_t i = 0; i < count && ok; ++i) {
        size_t long_base = i * MEASURE_RESPONSE_LONG_STRIDE;
        size_t int_base = i * MEASURE_RESPONSE_INT_STRIDE;
        size_t float_base = i * MEASURE_RESPONSE_FLOAT_STRIDE;
        responses[i].key = (uint64_t)returned_longs[long_base];
        responses[i].environment_epoch = (uint64_t)returned_longs[long_base + 1];
        responses[i].request_id = (uint64_t)returned_longs[long_base + 2];
        responses[i].prepared_content = (uint64_t)returned_longs[long_base + 3];
        responses[i].status = (uint32_t)returned_ints[int_base];
        responses[i].reason = (uint32_t)returned_ints[int_base + 1];
        responses[i].metrics_mask = (uint32_t)returned_ints[int_base + 2];
        responses[i].width = returned_floats[float_base];
        responses[i].height = returned_floats[float_base + 1];
        responses[i].first_baseline = returned_floats[float_base + 2];
        responses[i].last_baseline = returned_floats[float_base + 3];
        jobject layout = (*env)->GetObjectArrayElement(env, response_layouts, (jsize)i);
        if (layout != NULL) {
            responses[i].prepared_layout = (*env)->NewGlobalRef(env, layout);
            if (responses[i].prepared_layout == NULL) ok = false;
            else responses[i].release_prepared_layout = release_prepared_layout;
            (*env)->DeleteLocalRef(env, layout);
        }
        jbyteArray geometry = (*env)->GetObjectArrayElement(env, response_paragraphs, (jsize)i);
        if (geometry != NULL) {
            WhiskerValueRaw* owned = malloc(sizeof(WhiskerValueRaw));
            if (owned == NULL || !bytes_to_raw(env, geometry, owned)) {
                free(owned);
                ok = false;
            } else {
                responses[i].paragraph = owned;
                responses[i].release_paragraph = release_paragraph;
            }
            (*env)->DeleteLocalRef(env, geometry);
        }
        if (clear_exception(env)) ok = false;
    }
    free(returned_floats);
    free(returned_ints);
    free(returned_longs);

    if (response_layouts) (*env)->DeleteLocalRef(env, response_layouts);
    if (response_paragraphs) (*env)->DeleteLocalRef(env, response_paragraphs);
    if (response_floats) (*env)->DeleteLocalRef(env, response_floats);
    if (response_ints) (*env)->DeleteLocalRef(env, response_ints);
    if (response_longs) (*env)->DeleteLocalRef(env, response_longs);
    if (result) (*env)->DeleteLocalRef(env, result);
    if (payload_batches) (*env)->DeleteLocalRef(env, payload_batches);
    if (paragraphs) (*env)->DeleteLocalRef(env, paragraphs);
    if (setting_batches) (*env)->DeleteLocalRef(env, setting_batches);
    if (family_batches) (*env)->DeleteLocalRef(env, family_batches);
    if (request_strings) (*env)->DeleteLocalRef(env, request_strings);
    if (request_floats) (*env)->DeleteLocalRef(env, request_floats);
    if (request_ints) (*env)->DeleteLocalRef(env, request_ints);
    if (request_longs) (*env)->DeleteLocalRef(env, request_longs);
    (*env)->DeleteLocalRef(env, view);
    if (attached) (*g_vm)->DetachCurrentThread(g_vm);
    return ok;
}

static char* copy_utf8(JNIEnv* env, jstring string, size_t* length) {
    *length = 0;
    if (string == NULL) return NULL;
    jbyteArray encoded = (*env)->CallObjectMethod(env, string, g_string_get_bytes, g_utf8);
    jsize count = encoded == NULL ? 0 : (*env)->GetArrayLength(env, encoded);
    char* result = malloc((size_t)count + 1);
    if (result != NULL) {
        if (count > 0) (*env)->GetByteArrayRegion(env, encoded, 0, count, (jbyte*)result);
        result[count] = 0;
        *length = (size_t)count;
    }
    if (encoded) (*env)->DeleteLocalRef(env, encoded);
    return result;
}

static WhiskerValueRaw object_to_raw(JNIEnv* env, jobject value);
static void release_raw(WhiskerValueRaw* value) {
    if (!value) return;
    if (value->type == WHISKER_VALUE_STRING || value->type == WHISKER_VALUE_ERROR) free((void*)value->v.s.ptr);
    else if (value->type == WHISKER_VALUE_BYTES) free((void*)value->v.bytes.ptr);
    else if (value->type == WHISKER_VALUE_ARRAY) { for(size_t i=0;i<value->v.array.count;++i) release_raw(&value->v.array.items[i]); free(value->v.array.items); }
    else if (value->type == WHISKER_VALUE_MAP) { for(size_t i=0;i<value->v.map.count;++i) { free((void*)value->v.map.entries[i].key.ptr); release_raw(&value->v.map.entries[i].value); } free(value->v.map.entries); }
    memset(value, 0, sizeof(*value));
}

static void release_prepared_layout(void* value) {
    if (value == NULL) return;
    bool attached;
    JNIEnv* env = whisker_env(&attached);
    if (env != NULL) (*env)->DeleteGlobalRef(env, (jobject)value);
    if (attached) (*g_vm)->DetachCurrentThread(g_vm);
}

static void release_paragraph(WhiskerValueRaw* value) {
    if (value == NULL) return;
    release_raw(value);
    free(value);
}

// Mirrors ValueBytes.kt: a tag byte, then little-endian u32 lengths and 8-byte scalars.
enum { VALUE_BYTES_MAX_DEPTH = 256 };

static size_t value_bytes_size(const WhiskerValueRaw* v) {
    switch (v->type) {
        case WHISKER_VALUE_BOOL: return 2;
        case WHISKER_VALUE_INT: case WHISKER_VALUE_FLOAT: return 9;
        case WHISKER_VALUE_STRING: case WHISKER_VALUE_ERROR: return 5 + v->v.s.len;
        case WHISKER_VALUE_BYTES: return 5 + v->v.bytes.len;
        case WHISKER_VALUE_ARRAY: {
            size_t size = 5;
            for (size_t i = 0; i < v->v.array.count; ++i) size += value_bytes_size(&v->v.array.items[i]);
            return size;
        }
        case WHISKER_VALUE_MAP: {
            size_t size = 5;
            for (size_t i = 0; i < v->v.map.count; ++i)
                size += 4 + v->v.map.entries[i].key.len + value_bytes_size(&v->v.map.entries[i].value);
            return size;
        }
        default: return 1;
    }
}

static uint8_t* put_u32(uint8_t* out, size_t value) {
    for (int shift = 0; shift < 32; shift += 8) *out++ = (uint8_t)(value >> shift);
    return out;
}

static uint8_t* put_u64(uint8_t* out, uint64_t value) {
    for (int shift = 0; shift < 64; shift += 8) *out++ = (uint8_t)(value >> shift);
    return out;
}

static uint8_t* put_slice(uint8_t* out, const void* ptr, size_t len) {
    out = put_u32(out, len);
    if (len) memcpy(out, ptr, len);
    return out + len;
}

static uint8_t* put_value(uint8_t* out, const WhiskerValueRaw* v) {
    switch (v->type) {
        case WHISKER_VALUE_BOOL: *out++ = 1; *out++ = v->v.b ? 1 : 0; return out;
        case WHISKER_VALUE_INT: *out++ = 2; return put_u64(out, (uint64_t)v->v.i);
        case WHISKER_VALUE_FLOAT: { uint64_t bits; memcpy(&bits, &v->v.f, sizeof(bits)); *out++ = 3; return put_u64(out, bits); }
        case WHISKER_VALUE_STRING: *out++ = 4; return put_slice(out, v->v.s.ptr, v->v.s.len);
        case WHISKER_VALUE_BYTES: *out++ = 5; return put_slice(out, v->v.bytes.ptr, v->v.bytes.len);
        case WHISKER_VALUE_ARRAY:
            *out++ = 6; out = put_u32(out, v->v.array.count);
            for (size_t i = 0; i < v->v.array.count; ++i) out = put_value(out, &v->v.array.items[i]);
            return out;
        case WHISKER_VALUE_MAP:
            *out++ = 7; out = put_u32(out, v->v.map.count);
            for (size_t i = 0; i < v->v.map.count; ++i) {
                out = put_slice(out, v->v.map.entries[i].key.ptr, v->v.map.entries[i].key.len);
                out = put_value(out, &v->v.map.entries[i].value);
            }
            return out;
        case WHISKER_VALUE_ERROR: *out++ = 8; return put_slice(out, v->v.s.ptr, v->v.s.len);
        default: *out++ = 0; return out;
    }
}

static jbyteArray raw_to_bytes(JNIEnv* env, const WhiskerValueRaw* raw) {
    size_t size = value_bytes_size(raw);
    if (size > INT32_MAX) return NULL;
    uint8_t* buffer = malloc(size);
    if (buffer == NULL) return NULL;
    put_value(buffer, raw);
    jbyteArray array = (*env)->NewByteArray(env, (jsize)size);
    if (array) (*env)->SetByteArrayRegion(env, array, 0, (jsize)size, (const jbyte*)buffer);
    free(buffer);
    return array;
}

typedef struct { const uint8_t* cursor; size_t left; } ValueReader;

static bool take_u32(ValueReader* r, size_t* value) {
    if (r->left < 4) return false;
    uint32_t v = 0;
    for (int i = 0; i < 4; ++i) v |= (uint32_t)r->cursor[i] << (8 * i);
    r->cursor += 4; r->left -= 4;
    *value = v;
    return true;
}

static bool take_u64(ValueReader* r, uint64_t* value) {
    if (r->left < 8) return false;
    uint64_t v = 0;
    for (int i = 0; i < 8; ++i) v |= (uint64_t)r->cursor[i] << (8 * i);
    r->cursor += 8; r->left -= 8;
    *value = v;
    return true;
}

static uint8_t* take_slice(ValueReader* r, size_t* len) {
    size_t length;
    if (!take_u32(r, &length) || length > r->left) return NULL;
    uint8_t* copy = malloc(length + 1);
    if (copy == NULL) return NULL;
    if (length) memcpy(copy, r->cursor, length);
    copy[length] = 0;
    r->cursor += length; r->left -= length;
    *len = length;
    return copy;
}

static bool take_value(ValueReader* r, WhiskerValueRaw* out, int depth) {
    memset(out, 0, sizeof(*out));
    if (r->left < 1 || depth > VALUE_BYTES_MAX_DEPTH) return false;
    uint8_t tag = *r->cursor++; r->left--;
    uint64_t bits;
    size_t count;
    switch (tag) {
        case 0: return true;
        case 1:
            if (r->left < 1) return false;
            out->type = WHISKER_VALUE_BOOL; out->v.b = *r->cursor++ != 0; r->left--;
            return true;
        case 2:
            if (!take_u64(r, &bits)) return false;
            out->type = WHISKER_VALUE_INT; out->v.i = (int64_t)bits;
            return true;
        case 3:
            if (!take_u64(r, &bits)) return false;
            out->type = WHISKER_VALUE_FLOAT; memcpy(&out->v.f, &bits, sizeof(bits));
            return true;
        case 4: case 8:
            out->v.s.ptr = (const char*)take_slice(r, &out->v.s.len);
            if (out->v.s.ptr == NULL) return false;
            out->type = tag == 4 ? WHISKER_VALUE_STRING : WHISKER_VALUE_ERROR;
            return true;
        case 5:
            out->v.bytes.ptr = take_slice(r, &out->v.bytes.len);
            if (out->v.bytes.ptr == NULL) return false;
            out->type = WHISKER_VALUE_BYTES;
            return true;
        case 6: {
            if (!take_u32(r, &count) || count > r->left) return false;
            WhiskerValueRaw* items = calloc(count ? count : 1, sizeof(*items));
            if (items == NULL) return false;
            out->type = WHISKER_VALUE_ARRAY; out->v.array.items = items; out->v.array.count = count;
            for (size_t i = 0; i < count; ++i) if (!take_value(r, &items[i], depth + 1)) return false;
            return true;
        }
        case 7: {
            if (!take_u32(r, &count) || count > r->left / 5) return false;
            WhiskerKeyValueRaw* entries = calloc(count ? count : 1, sizeof(*entries));
            if (entries == NULL) return false;
            out->type = WHISKER_VALUE_MAP; out->v.map.entries = entries; out->v.map.count = count;
            for (size_t i = 0; i < count; ++i) {
                entries[i].key.ptr = (const char*)take_slice(r, &entries[i].key.len);
                if (entries[i].key.ptr == NULL || !take_value(r, &entries[i].value, depth + 1)) return false;
            }
            return true;
        }
        default: return false;
    }
}

static bool bytes_to_raw(JNIEnv* env, jbyteArray array, WhiskerValueRaw* out) {
    memset(out, 0, sizeof(*out));
    jsize length = (*env)->GetArrayLength(env, array);
    jbyte* bytes = (*env)->GetPrimitiveArrayCritical(env, array, NULL);
    if (bytes == NULL) return false;
    ValueReader reader = { (const uint8_t*)bytes, (size_t)length };
    bool ok = take_value(&reader, out, 0) && reader.left == 0;
    (*env)->ReleasePrimitiveArrayCritical(env, array, bytes, JNI_ABORT);
    if (!ok) release_raw(out);
    return ok;
}


static WhiskerValueRaw object_to_raw(JNIEnv* env, jobject value) {
    WhiskerValueRaw out; memset(&out, 0, sizeof(out));
    if (value == NULL) return out;
    if ((*env)->IsInstanceOf(env, value, g_value_class)) {
        if ((*env)->IsInstanceOf(env, value, g_value_err.cls)) {
            jstring string = (*env)->CallObjectMethod(env, value, g_value_err_message);
            out.type = WHISKER_VALUE_ERROR;
            out.v.s.ptr = copy_utf8(env, string, &out.v.s.len);
            (*env)->DeleteLocalRef(env, string); return out;
        }
        jobject converted = (*env)->CallStaticObjectMethod(env, g_value_kt_class, g_value_to_java, value);
        out = object_to_raw(env, converted); if (converted) (*env)->DeleteLocalRef(env, converted); return out;
    }
    if ((*env)->IsInstanceOf(env,value,g_string_class)) {
        out.type=WHISKER_VALUE_STRING; out.v.s.ptr=copy_utf8(env,(jstring)value,&out.v.s.len);
    } else if ((*env)->IsInstanceOf(env,value,g_boolean_class)) {
        out.type=WHISKER_VALUE_BOOL; out.v.b=(*env)->CallBooleanMethod(env,value,g_boolean_value);
    } else if ((*env)->IsInstanceOf(env,value,g_long_class)) {
        out.type=WHISKER_VALUE_INT; out.v.i=(*env)->CallLongMethod(env,value,g_long_value);
    } else if ((*env)->IsInstanceOf(env,value,g_double_class)) {
        out.type=WHISKER_VALUE_FLOAT; out.v.f=(*env)->CallDoubleMethod(env,value,g_double_value);
    } else if ((*env)->IsInstanceOf(env,value,g_byte_array_class)) {
        jsize count=(*env)->GetArrayLength(env,(jarray)value); uint8_t* bytes=malloc(count > 0 ? (size_t)count : 1);
        if(count) (*env)->GetByteArrayRegion(env,(jbyteArray)value,0,count,(jbyte*)bytes); out.type=WHISKER_VALUE_BYTES; out.v.bytes.ptr=bytes; out.v.bytes.len=(size_t)count;
    } else if ((*env)->IsInstanceOf(env,value,g_list_class)) {
        jint count=(*env)->CallIntMethod(env,value,g_list_size); WhiskerValueRaw* items=calloc(count > 0 ? (size_t)count : 1,sizeof(*items));
        for(jint i=0;i<count;++i){ jobject item=(*env)->CallObjectMethod(env,value,g_list_get,i); items[i]=object_to_raw(env,item); if(item)(*env)->DeleteLocalRef(env,item); }
        out.type=WHISKER_VALUE_ARRAY; out.v.array.items=items; out.v.array.count=(size_t)count;
    } else if ((*env)->IsInstanceOf(env,value,g_map_class)) {
        jobject set=(*env)->CallObjectMethod(env,value,g_map_entry_set);
        jobjectArray array=(*env)->CallObjectMethod(env,set,g_collection_to_array); jsize count=(*env)->GetArrayLength(env,array); WhiskerKeyValueRaw* entries=calloc(count > 0 ? (size_t)count : 1,sizeof(*entries));
        for(jsize i=0;i<count;++i){ jobject entry=(*env)->GetObjectArrayElement(env,array,i),key=(*env)->CallObjectMethod(env,entry,g_map_entry_key),item=(*env)->CallObjectMethod(env,entry,g_map_entry_value); entries[i].key.ptr=copy_utf8(env,(jstring)key,&entries[i].key.len); entries[i].value=object_to_raw(env,item); (*env)->DeleteLocalRef(env,item);(*env)->DeleteLocalRef(env,key);(*env)->DeleteLocalRef(env,entry); }
        out.type=WHISKER_VALUE_MAP; out.v.map.entries=entries; out.v.map.count=(size_t)count;
        (*env)->DeleteLocalRef(env,array);(*env)->DeleteLocalRef(env,set);
    }
    return out;
}

static void request_frame(void* data) {
    bool attached; JNIEnv* env=whisker_env(&attached); jobject view=env?local_view(env,data):NULL;
    if(view){(*env)->CallVoidMethod(env,view,g_request_frame);clear_exception(env);(*env)->DeleteLocalRef(env,view);} if(attached)(*g_vm)->DetachCurrentThread(g_vm);
}

static bool resource_command(void* data, const WhiskerMobileResourceCommand* command) {
    if (command == NULL || command->identifier.len > INT32_MAX || command->data.len > INT32_MAX ||
        (command->identifier.len > 0 && command->identifier.ptr == NULL) ||
        (command->data.len > 0 && command->data.ptr == NULL)) return false;
    bool attached; JNIEnv* env=whisker_env(&attached); jobject view=env?local_view(env,data):NULL;
    if(!view){if(attached)(*g_vm)->DetachCurrentThread(g_vm);return false;}
    jstring identifier=new_string(env,command->identifier.ptr,command->identifier.len);
    jbyteArray bytes=(*env)->NewByteArray(env,(jsize)command->data.len);
    if(bytes&&command->data.len)(*env)->SetByteArrayRegion(
        env,bytes,0,(jsize)command->data.len,(const jbyte*)command->data.ptr);
    bool accepted=identifier&&bytes&&(*env)->CallBooleanMethod(
        env,view,g_resource_command,(jint)command->command,(jint)command->kind,
        (jint)command->source,(jlong)command->resource,(jlong)command->generation,
        identifier,bytes)==JNI_TRUE&&!clear_exception(env);
    if(bytes)(*env)->DeleteLocalRef(env,bytes);if(identifier)(*env)->DeleteLocalRef(env,identifier);
    (*env)->DeleteLocalRef(env,view);if(attached)(*g_vm)->DetachCurrentThread(g_vm);return accepted;
}

static bool invoke_module(void* data,const uint8_t* module,size_t module_len,const uint8_t* method,size_t method_len,
                          const WhiskerValueRaw* args,size_t arg_count,bool async,
                          WhiskerMobileModuleResultCallback result,void* result_data) {
    bool attached; JNIEnv* env=whisker_env(&attached); jobject view=env?local_view(env,data):NULL; if(!view)return false;
    jstring m=new_string(env,(const char*)module,module_len),f=new_string(env,(const char*)method,method_len);
    jobjectArray array=(*env)->NewObjectArray(env,(jsize)arg_count,g_value_class,NULL);
    for(size_t i=0;i<arg_count;++i){jobject item=raw_to_value(env,&args[i]);(*env)->SetObjectArrayElement(env,array,(jsize)i,item);(*env)->DeleteLocalRef(env,item);}
    bool accepted=(*env)->CallBooleanMethod(env,view,g_invoke_module,m,f,array,async?JNI_TRUE:JNI_FALSE,(jlong)(uintptr_t)result,(jlong)(uintptr_t)result_data)==JNI_TRUE&&!clear_exception(env);
    (*env)->DeleteLocalRef(env,array);(*env)->DeleteLocalRef(env,f);(*env)->DeleteLocalRef(env,m);(*env)->DeleteLocalRef(env,view);if(attached)(*g_vm)->DetachCurrentThread(g_vm);return accepted;
}

static void observe_module(void* data,const uint8_t* module,size_t module_len,const uint8_t* event,size_t event_len,bool observing){
    bool attached;JNIEnv* env=whisker_env(&attached);jobject view=env?local_view(env,data):NULL;if(!view)return;jstring m=new_string(env,(const char*)module,module_len),e=new_string(env,(const char*)event,event_len);(*env)->CallVoidMethod(env,view,g_observe_module,m,e,observing?JNI_TRUE:JNI_FALSE);clear_exception(env);(*env)->DeleteLocalRef(env,e);(*env)->DeleteLocalRef(env,m);(*env)->DeleteLocalRef(env,view);if(attached)(*g_vm)->DetachCurrentThread(g_vm);
}

static jclass global_class(JNIEnv* env, const char* name) {
    jclass local = (*env)->FindClass(env, name);
    if (local == NULL) return NULL;
    jclass global = (*env)->NewGlobalRef(env, local);
    (*env)->DeleteLocalRef(env, local);
    return global;
}

static jobject global_static_object(JNIEnv* env, const char* class_name, const char* field, const char* signature) {
    jclass cls = (*env)->FindClass(env, class_name);
    if (cls == NULL) return NULL;
    jfieldID id = (*env)->GetStaticFieldID(env, cls, field, signature);
    jobject local = id == NULL ? NULL : (*env)->GetStaticObjectField(env, cls, id);
    jobject global = local == NULL ? NULL : (*env)->NewGlobalRef(env, local);
    if (local) (*env)->DeleteLocalRef(env, local);
    (*env)->DeleteLocalRef(env, cls);
    return global;
}

static bool cache_value_refs(JNIEnv* env) {
#define CLASS(slot, name) if ((slot = global_class(env, name)) == NULL) return false;
#define MID(slot, cls, name, sig) if ((slot = (*env)->GetMethodID(env, cls, name, sig)) == NULL) return false;
#define CTOR(slot, nested, sig) CLASS(slot.cls, "rs/whisker/runtime/WhiskerValue$" nested) MID(slot.init, slot.cls, "<init>", sig)
    CLASS(g_string_class, "java/lang/String") CLASS(g_string_array_class, "[Ljava/lang/String;")
    CLASS(g_float_array_class, "[F") CLASS(g_byte_array_class, "[B")
    CLASS(g_boolean_class, "java/lang/Boolean") CLASS(g_long_class, "java/lang/Long") CLASS(g_double_class, "java/lang/Double")
    CLASS(g_list_class, "java/util/List") CLASS(g_map_class, "java/util/Map") CLASS(g_collection_class, "java/util/Collection")
    CLASS(g_map_entry_class, "java/util/Map$Entry") CLASS(g_array_list_class, "java/util/ArrayList")
    CLASS(g_linked_hash_map_class, "java/util/LinkedHashMap")
    CLASS(g_value_class, "rs/whisker/runtime/WhiskerValue") CLASS(g_value_kt_class, "rs/whisker/runtime/WhiskerValueKt")
    MID(g_string_init, g_string_class, "<init>", "([BLjava/nio/charset/Charset;)V")
    MID(g_string_get_bytes, g_string_class, "getBytes", "(Ljava/nio/charset/Charset;)[B")
    MID(g_boolean_value, g_boolean_class, "booleanValue", "()Z")
    MID(g_long_value, g_long_class, "longValue", "()J")
    MID(g_double_value, g_double_class, "doubleValue", "()D")
    MID(g_list_size, g_list_class, "size", "()I")
    MID(g_list_get, g_list_class, "get", "(I)Ljava/lang/Object;")
    MID(g_map_entry_set, g_map_class, "entrySet", "()Ljava/util/Set;")
    MID(g_collection_to_array, g_collection_class, "toArray", "()[Ljava/lang/Object;")
    MID(g_map_entry_key, g_map_entry_class, "getKey", "()Ljava/lang/Object;")
    MID(g_map_entry_value, g_map_entry_class, "getValue", "()Ljava/lang/Object;")
    MID(g_array_list_init, g_array_list_class, "<init>", "(I)V")
    MID(g_array_list_add, g_array_list_class, "add", "(Ljava/lang/Object;)Z")
    MID(g_linked_hash_map_init, g_linked_hash_map_class, "<init>", "()V")
    MID(g_linked_hash_map_put, g_linked_hash_map_class, "put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;")
    CTOR(g_value_bool, "Bool", "(Z)V") CTOR(g_value_int, "Int", "(J)V") CTOR(g_value_float, "Float", "(D)V")
    CTOR(g_value_str, "Str", "(Ljava/lang/String;)V") CTOR(g_value_err, "Err", "(Ljava/lang/String;)V")
    CTOR(g_value_bytes, "Bytes", "([B)V") CTOR(g_value_array, "Array", "(Ljava/util/List;)V") CTOR(g_value_map, "Map", "(Ljava/util/Map;)V")
    MID(g_value_err_message, g_value_err.cls, "getMessage", "()Ljava/lang/String;")
#undef CTOR
#undef MID
#undef CLASS
    g_value_to_java = (*env)->GetStaticMethodID(env, g_value_kt_class, "toJavaObject", "(Lrs/whisker/runtime/WhiskerValue;)Ljava/lang/Object;");
    g_utf8 = global_static_object(env, "java/nio/charset/StandardCharsets", "UTF_8", "Ljava/nio/charset/Charset;");
    g_value_null = global_static_object(env, "rs/whisker/runtime/WhiskerValue$Null", "INSTANCE", "Lrs/whisker/runtime/WhiskerValue$Null;");
    return g_value_to_java != NULL && g_utf8 != NULL && g_value_null != NULL;
}

JNIEXPORT jint JNICALL JNI_OnLoad(JavaVM* vm, void* reserved) {
    (void)reserved; JNIEnv* env=NULL; g_vm=vm;
    if((*vm)->GetEnv(vm,(void**)&env,JNI_VERSION_1_6)!=JNI_OK)return JNI_ERR;
    jclass local=(*env)->FindClass(env,"rs/whisker/runtime/WhiskerView"); if(!local)return JNI_ERR;
    g_view_class=(*env)->NewGlobalRef(env,local);(*env)->DeleteLocalRef(env,local);
#define METHOD(slot,name,sig) slot=(*env)->GetMethodID(env,g_view_class,name,sig); if(!slot){clear_exception(env);return JNI_ERR;}
    METHOD(g_request_frame,"requestFrameFromNative","()V")
    METHOD(g_begin_bootstrap,"beginBootstrapFromNative","()V")
    METHOD(g_register_element,"registerElementFromNative","(ILjava/lang/String;III[I[I[Ljava/lang/String;[I[I[Ljava/lang/String;[I[I[Ljava/lang/String;)V")
    METHOD(g_finish_bootstrap,"finishBootstrapFromNative","()Z")
    METHOD(g_present_frame,"presentFrameFromNative","(IIJJ[J[[F[Ljava/lang/String;[[Ljava/lang/String;[Lrs/whisker/runtime/WhiskerValue;[B[J)Z")
    METHOD(g_current_revision,"currentRevisionFromNative","()J")
    METHOD(g_measure_batch,"measureBatchFromNative","([J[I[F[Ljava/lang/String;[[Ljava/lang/String;[[Ljava/lang/String;[Lrs/whisker/runtime/WhiskerValue;[[B)Lrs/whisker/runtime/measure/HostMeasureBatchResponse;")
    METHOD(g_resource_command,"resourceCommandFromNative","(IIIJJLjava/lang/String;[B)Z")
    METHOD(g_invoke_module,"invokeModuleFromNative","(Ljava/lang/String;Ljava/lang/String;[Lrs/whisker/runtime/WhiskerValue;ZJJ)Z")
    METHOD(g_observe_module,"observeModuleFromNative","(Ljava/lang/String;Ljava/lang/String;Z)V")
#undef METHOD
    jclass measure_response_local = (*env)->FindClass(
        env, "rs/whisker/runtime/measure/HostMeasureBatchResponse");
    if (measure_response_local == NULL) return JNI_ERR;
    g_measure_response_class = (*env)->NewGlobalRef(env, measure_response_local);
    (*env)->DeleteLocalRef(env, measure_response_local);
    if (g_measure_response_class == NULL) return JNI_ERR;
    g_measure_response_longs = (*env)->GetFieldID(env, g_measure_response_class, "longs", "[J");
    g_measure_response_ints = (*env)->GetFieldID(env, g_measure_response_class, "ints", "[I");
    g_measure_response_floats = (*env)->GetFieldID(env, g_measure_response_class, "floats", "[F");
    g_measure_response_paragraphs = (*env)->GetFieldID(env, g_measure_response_class, "paragraphs", "[[B");
    g_measure_response_layouts = (*env)->GetFieldID(env, g_measure_response_class, "layouts", "[Landroid/text/StaticLayout;");
    if (g_measure_response_layouts == NULL || g_measure_response_paragraphs == NULL || g_measure_response_longs == NULL || g_measure_response_ints == NULL ||
        g_measure_response_floats == NULL) return JNI_ERR;
    if (!cache_value_refs(env)) { clear_exception(env); return JNI_ERR; }
    if (!whisker_module_init(vm, env)) { clear_exception(env); return JNI_ERR; }
    return JNI_VERSION_1_6;
}

JNIEXPORT jlong JNICALL Java_rs_whisker_runtime_WhiskerView_nativeCreate(JNIEnv* env,jobject self,jfloat width,jfloat height,jfloat scale,jlongArray raw_capabilities){
    if(!raw_capabilities||(*env)->GetArrayLength(env,raw_capabilities)!=6)return 0;
    jlong values[6]={0};(*env)->GetLongArrayRegion(env,raw_capabilities,0,6,values);if(clear_exception(env))return 0;
    if(values[0]<0||values[0]>UINT16_MAX||values[1]<0||values[1]>UINT16_MAX||values[2]<0||values[2]>UINT16_MAX||values[3]<0||values[3]>UINT16_MAX)return 0;
    WhiskerMobileHostCapabilities capabilities={(uint16_t)values[0],(uint16_t)values[1],(uint16_t)values[2],(uint16_t)values[3],(uint64_t)values[4],(uint64_t)values[5]};
    WhiskerAndroidView* view=calloc(1,sizeof(*view));if(!view)return 0;view->surface=(*env)->NewGlobalRef(env,self);if(!view->surface){free(view);return 0;}
    view->runtime=whisker_view_create(width,height,scale,&capabilities,request_frame,view,bootstrap_host,view,measure_host,view,present_frame,view,resource_command,view,invoke_module,observe_module,view);
    if(!view->runtime){(*env)->DeleteGlobalRef(env,view->surface);free(view);return 0;}return(jlong)(uintptr_t)view;
}
JNIEXPORT jboolean JNICALL Java_rs_whisker_runtime_WhiskerView_nativeTick(JNIEnv* env,jobject self,jlong handle,jdouble timestamp,jfloat width,jfloat height,jfloat scale){(void)env;(void)self;WhiskerAndroidView* view=(void*)(uintptr_t)handle;return view&&view->runtime&&whisker_view_tick(view->runtime,timestamp,width,height,scale)?JNI_TRUE:JNI_FALSE;}
JNIEXPORT jboolean JNICALL Java_rs_whisker_runtime_WhiskerView_nativePause(JNIEnv* env,jobject self,jlong handle){(void)env;(void)self;WhiskerAndroidView* view=(void*)(uintptr_t)handle;return view&&view->runtime&&whisker_view_pause(view->runtime)?JNI_TRUE:JNI_FALSE;}

JNIEXPORT void JNICALL Java_rs_whisker_runtime_WhiskerView_nativeDriveBackground(JNIEnv* env, jobject self, jlong handle) {
    (void)env;
    (void)self;
    WhiskerAndroidView* view = (void*)(uintptr_t)handle;
    if (view && view->runtime) whisker_view_drive_background(view->runtime);
}
JNIEXPORT jboolean JNICALL Java_rs_whisker_runtime_WhiskerView_nativeResume(JNIEnv* env,jobject self,jlong handle){(void)env;(void)self;WhiskerAndroidView* view=(void*)(uintptr_t)handle;return view&&view->runtime&&whisker_view_resume(view->runtime)?JNI_TRUE:JNI_FALSE;}
JNIEXPORT void JNICALL Java_rs_whisker_runtime_WhiskerView_nativeDestroy(JNIEnv* env,jobject self,jlong handle){(void)self;WhiskerAndroidView* view=(void*)(uintptr_t)handle;if(!view)return;if(view->runtime)whisker_view_destroy(view->runtime);if(view->surface)(*env)->DeleteGlobalRef(env,view->surface);free(view);}

JNIEXPORT jboolean JNICALL Java_rs_whisker_runtime_WhiskerView_nativeDispatchEvent(JNIEnv* env,jobject self,jlong handle,jlong node,jstring name,jobject detail,jdouble timestamp){
    (void)self;WhiskerAndroidView* view=(void*)(uintptr_t)handle;if(!view||!view->runtime||!name)return JNI_FALSE;
    size_t name_len=0;char* bytes=copy_utf8(env,name,&name_len);WhiskerValueRaw raw=object_to_raw(env,detail);
    bool consumed=bytes&&whisker_view_dispatch_event(view->runtime,timestamp,(uint64_t)node,(const uint8_t*)bytes,name_len,&raw);
    release_raw(&raw);free(bytes);return consumed?JNI_TRUE:JNI_FALSE;
}

JNIEXPORT jboolean JNICALL Java_rs_whisker_runtime_WhiskerView_nativeDispatchPointer(JNIEnv* env,jobject self,jlong handle,jdouble timestamp,jint event,jlong pointer_id,jint pointer_kind,jfloat x,jfloat y,jint buttons,jint changed_button,jlongArray scroll_nodes,jfloatArray scroll_offsets){
    (void)self;WhiskerAndroidView* view=(void*)(uintptr_t)handle;
    if(!view||!view->runtime||pointer_id<=0||buttons<0||changed_button<INT16_MIN||changed_button>INT16_MAX)return JNI_FALSE;
    if(!scroll_nodes||!scroll_offsets)return JNI_FALSE;
    jsize scroll_count=(*env)->GetArrayLength(env,scroll_nodes);
    if(scroll_count<0||(*env)->GetArrayLength(env,scroll_offsets)!=scroll_count*2)return JNI_FALSE;
    jlong* nodes=scroll_count?(*env)->GetLongArrayElements(env,scroll_nodes,NULL):NULL;
    jfloat* offsets=scroll_count?(*env)->GetFloatArrayElements(env,scroll_offsets,NULL):NULL;
    if(scroll_count&&(!nodes||!offsets)){if(nodes)(*env)->ReleaseLongArrayElements(env,scroll_nodes,nodes,JNI_ABORT);if(offsets)(*env)->ReleaseFloatArrayElements(env,scroll_offsets,offsets,JNI_ABORT);return JNI_FALSE;}
    bool consumed=whisker_view_dispatch_pointer(view->runtime,timestamp,(uint32_t)event,(uint64_t)pointer_id,
        (uint32_t)pointer_kind,x,y,(uint32_t)buttons,(int16_t)changed_button,
        (const uint64_t*)nodes,(const float*)offsets,(size_t)scroll_count);
    if(nodes)(*env)->ReleaseLongArrayElements(env,scroll_nodes,nodes,JNI_ABORT);
    if(offsets)(*env)->ReleaseFloatArrayElements(env,scroll_offsets,offsets,JNI_ABORT);
    return consumed?JNI_TRUE:JNI_FALSE;
}

JNIEXPORT jboolean JNICALL Java_rs_whisker_runtime_WhiskerView_nativeDispatchWheel(JNIEnv* env,jobject self,jlong handle,jdouble timestamp,jfloat x,jfloat y,jdouble delta_x,jdouble delta_y,jboolean ctrl_key,jlong scroller,jlongArray scroll_nodes,jfloatArray scroll_offsets){
    (void)self;WhiskerAndroidView* view=(void*)(uintptr_t)handle;
    if(!view||!view->runtime||scroller<0||!scroll_nodes||!scroll_offsets)return JNI_FALSE;
    jsize scroll_count=(*env)->GetArrayLength(env,scroll_nodes);
    if(scroll_count<0||(*env)->GetArrayLength(env,scroll_offsets)!=scroll_count*2)return JNI_FALSE;
    jlong* nodes=scroll_count?(*env)->GetLongArrayElements(env,scroll_nodes,NULL):NULL;
    jfloat* offsets=scroll_count?(*env)->GetFloatArrayElements(env,scroll_offsets,NULL):NULL;
    if(scroll_count&&(!nodes||!offsets)){if(nodes)(*env)->ReleaseLongArrayElements(env,scroll_nodes,nodes,JNI_ABORT);if(offsets)(*env)->ReleaseFloatArrayElements(env,scroll_offsets,offsets,JNI_ABORT);return JNI_FALSE;}
    bool caught=whisker_view_dispatch_wheel(view->runtime,timestamp,x,y,delta_x,delta_y,ctrl_key==JNI_TRUE,(uint64_t)scroller,
        (const uint64_t*)nodes,(const float*)offsets,(size_t)scroll_count);
    if(nodes)(*env)->ReleaseLongArrayElements(env,scroll_nodes,nodes,JNI_ABORT);
    if(offsets)(*env)->ReleaseFloatArrayElements(env,scroll_offsets,offsets,JNI_ABORT);
    return caught?JNI_TRUE:JNI_FALSE;
}

JNIEXPORT void JNICALL Java_rs_whisker_runtime_WhiskerView_nativeResolveModule(JNIEnv* env,jobject self,jlong callback_ptr,jlong data_ptr,jobject payload){
    (void)self;WhiskerMobileModuleResultCallback callback=(void*)(uintptr_t)callback_ptr;if(!callback)return;WhiskerValueRaw raw=object_to_raw(env,payload);callback((void*)(uintptr_t)data_ptr,&raw);release_raw(&raw);
}

JNIEXPORT jboolean JNICALL Java_rs_whisker_runtime_WhiskerView_nativeDispatchModuleEvent(JNIEnv* env,jobject self,jlong handle,jstring module,jstring event,jobject payload){
    (void)self;WhiskerAndroidView* view=(void*)(uintptr_t)handle;if(!view||!view->runtime||!module||!event)return JNI_FALSE;
    size_t m_len=0,e_len=0;char* m=copy_utf8(env,module,&m_len);char* e=copy_utf8(env,event,&e_len);WhiskerValueRaw raw=object_to_raw(env,payload);
    bool consumed=m&&e&&whisker_view_dispatch_module_event(view->runtime,(const uint8_t*)m,m_len,(const uint8_t*)e,e_len,&raw);
    release_raw(&raw);free(e);free(m);return consumed?JNI_TRUE:JNI_FALSE;
}

JNIEXPORT jboolean JNICALL Java_rs_whisker_runtime_WhiskerView_nativeDispatchResourceEvent(JNIEnv* env,jobject self,jlong handle,jint status,jint failure_code,jlong resource,jlong generation,jfloat width,jfloat height,jfloat scale,jint dimensions_mask,jstring diagnostic){
    (void)self;WhiskerAndroidView* view=(void*)(uintptr_t)handle;if(!view||!view->runtime||!diagnostic)return JNI_FALSE;
    size_t diagnostic_len=0;char* diagnostic_bytes=copy_utf8(env,diagnostic,&diagnostic_len);
    if(!diagnostic_bytes)return JNI_FALSE;
    WhiskerMobileResourceEvent event={
        .status=(uint32_t)status,.failure_code=(uint32_t)failure_code,
        .resource=(uint64_t)resource,.generation=(uint64_t)generation,
        .width=width,.height=height,.scale=scale,.dimensions_mask=(uint32_t)dimensions_mask,
        .diagnostic={.ptr=diagnostic_bytes,.len=diagnostic_len}
    };
    bool consumed=whisker_view_dispatch_resource_event(view->runtime,&event);
    free(diagnostic_bytes);return consumed?JNI_TRUE:JNI_FALSE;
}

#endif
