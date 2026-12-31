#if defined(__ANDROID__)

// Calls between Rust and generated module glue. Every call into Java happens on
// the UI thread, below a Java frame, so the thread is always attached.

#include "whisker_module_android.h"

#include <android/native_window_jni.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "whisker_mobile.h"

#define MAX_ARGUMENTS 16
#define STACK_UNITS 256

typedef struct {
    jmethodID id;
    // The first character of the JNI return type, or 'S' for a String.
    char returns;
} Method;

typedef struct {
    jclass glue;
    size_t count;
    Method methods[];
} Class;

static JavaVM* g_vm;
static jclass g_glue;
static jmethodID g_resolve, g_describe, g_answered, g_exit, g_back;
static jclass g_class, g_string, g_activity;
static jfieldID g_class_check, g_class_glue, g_class_methods, g_class_view;

static JNIEnv* current_env(void) {
    JNIEnv* env = NULL;
    (*g_vm)->GetEnv(g_vm, (void**)&env, JNI_VERSION_1_6);
    return env;
}

// `NewStringUTF` expects modified UTF-8, which differs for NUL and for
// characters outside the basic plane. The input is a Rust `str`, so it is valid.
static jstring to_java(JNIEnv* env, const uint8_t* bytes, size_t length) {
    jchar stack[STACK_UNITS];
    jchar* units = length <= STACK_UNITS ? stack : malloc(length * sizeof(jchar));
    if (units == NULL) abort();
    size_t count = 0;
    for (size_t i = 0; i < length;) {
        uint32_t lead = bytes[i++];
        if (lead < 0x80) {
            units[count++] = (jchar)lead;
            continue;
        }
        int more = lead < 0xE0 ? 1 : lead < 0xF0 ? 2 : 3;
        uint32_t code = lead & (0x3Fu >> more);
        while (more-- > 0) code = (code << 6) | (bytes[i++] & 0x3Fu);
        if (code < 0x10000) {
            units[count++] = (jchar)code;
        } else {
            code -= 0x10000;
            units[count++] = (jchar)(0xD800 | (code >> 10));
            units[count++] = (jchar)(0xDC00 | (code & 0x3FF));
        }
    }
    jstring result = (*env)->NewString(env, units, (jsize)count);
    if (units != stack) free(units);
    return result;
}

static void answer_string(JNIEnv* env, WhiskerMobileModuleAnswer* answer, jstring string) {
    if (string == NULL) return;
    jsize length = (*env)->GetStringLength(env, string);
    jchar* into = answer->reserve(answer->data, WHISKER_MODULE_ANSWER_UTF16, (size_t)length);
    (*env)->GetStringRegion(env, string, 0, length, into);
    (*env)->DeleteLocalRef(env, string);
}

static void answer_bytes(JNIEnv* env, WhiskerMobileModuleAnswer* answer, jbyteArray array) {
    if (array == NULL) return;
    jsize length = (*env)->GetArrayLength(env, array);
    jbyte* into = answer->reserve(answer->data, WHISKER_MODULE_ANSWER_BYTES, (size_t)length);
    (*env)->GetByteArrayRegion(env, array, 0, length, into);
    (*env)->DeleteLocalRef(env, array);
}

static void call_module(void* data, uint32_t number,
                        const WhiskerMobileModuleArgument* arguments, size_t count,
                        WhiskerMobileModuleAnswer* answer) {
    Class* class = data;
    if (number >= class->count || count > MAX_ARGUMENTS) abort();
    JNIEnv* env = current_env();
    jvalue values[MAX_ARGUMENTS];
    for (size_t i = 0; i < count; ++i) {
        switch (arguments[i].kind) {
            case WHISKER_MODULE_ARGUMENT_BOOL:
                values[i].z = arguments[i].integer != 0;
                break;
            case WHISKER_MODULE_ARGUMENT_TEXT:
                values[i].l = to_java(env, (const uint8_t*)arguments[i].text.ptr, arguments[i].text.len);
                break;
            case WHISKER_MODULE_ARGUMENT_BYTES: {
                jsize length = (jsize)arguments[i].text.len;
                values[i].l = (*env)->NewByteArray(env, length);
                if (values[i].l != NULL) (*env)->SetByteArrayRegion(env, values[i].l, 0, length, (const jbyte*)arguments[i].text.ptr);
                break;
            }
            case WHISKER_MODULE_ARGUMENT_BORROWED:
                values[i].l = (*env)->NewDirectByteBuffer(env, (void*)arguments[i].text.ptr, (jlong)arguments[i].text.len);
                break;
            case WHISKER_MODULE_ARGUMENT_NUMBER:
                memcpy(&values[i].d, &arguments[i].integer, sizeof(jdouble));
                break;
            case WHISKER_MODULE_ARGUMENT_WINDOW:
                values[i].l = whisker_android_view((void*)(uintptr_t)arguments[i].integer);
                break;
            default:
                values[i].j = arguments[i].integer;
        }
    }

    Method method = class->methods[number];
    jobject returned = NULL;
    if (!(*env)->ExceptionCheck(env)) {
        switch (method.returns) {
            case 'V':
                (*env)->CallStaticVoidMethodA(env, class->glue, method.id, values);
                break;
            case 'Z':
                answer->integer = (*env)->CallStaticBooleanMethodA(env, class->glue, method.id, values);
                break;
            case 'J':
                answer->integer = (*env)->CallStaticLongMethodA(env, class->glue, method.id, values);
                break;
            case 'D': {
                jdouble number = (*env)->CallStaticDoubleMethodA(env, class->glue, method.id, values);
                memcpy(&answer->integer, &number, sizeof(number));
                break;
            }
            default:
                returned = (*env)->CallStaticObjectMethodA(env, class->glue, method.id, values);
        }
    }
    for (size_t i = 0; i < count; ++i) {
        if (arguments[i].kind == WHISKER_MODULE_ARGUMENT_TEXT || arguments[i].kind == WHISKER_MODULE_ARGUMENT_BYTES
            || arguments[i].kind == WHISKER_MODULE_ARGUMENT_BORROWED) {
            (*env)->DeleteLocalRef(env, values[i].l);
        }
    }

    jthrowable thrown = (*env)->ExceptionOccurred(env);
    if (thrown != NULL) {
        (*env)->ExceptionClear(env);
        answer->failed = true;
        answer_bytes(env, answer, (*env)->CallStaticObjectMethod(env, g_glue, g_describe, thrown));
        (*env)->DeleteLocalRef(env, thrown);
    } else if (method.returns == 'S') {
        answer_string(env, answer, returned);
    } else if (method.returns == '[') {
        answer_bytes(env, answer, returned);
    }
}

// `described` alternates method names and signatures, in the order of the method numbers.
static Class* load_class(JNIEnv* env, jclass glue, jobjectArray described) {
    size_t count = (size_t)(*env)->GetArrayLength(env, described) / 2;
    Class* class = malloc(sizeof(Class) + count * sizeof(Method));
    if (class == NULL) abort();
    class->glue = (*env)->NewGlobalRef(env, glue);
    class->count = count;
    for (size_t i = 0; i < count; ++i) {
        jstring name = (*env)->GetObjectArrayElement(env, described, (jsize)(2 * i));
        jstring signature = (*env)->GetObjectArrayElement(env, described, (jsize)(2 * i + 1));
        const char* name_chars = (*env)->GetStringUTFChars(env, name, NULL);
        const char* signature_chars = (*env)->GetStringUTFChars(env, signature, NULL);
        const char* returns = strrchr(signature_chars, ')') + 1;
        class->methods[i].id = (*env)->GetStaticMethodID(env, glue, name_chars, signature_chars);
        class->methods[i].returns = *returns == 'L' ? 'S' : *returns;
        // A missing method means that the glue and this file disagree. The pending exception names it.
        if (class->methods[i].id == NULL) (*env)->FatalError(env, "generated module glue has no such method");
        (*env)->ReleaseStringUTFChars(env, signature, signature_chars);
        (*env)->ReleaseStringUTFChars(env, name, name_chars);
        (*env)->DeleteLocalRef(env, signature);
        (*env)->DeleteLocalRef(env, name);
    }
    return class;
}

static bool resolve_module(const uint8_t* name, size_t length, WhiskerMobileModuleClass* into) {
    JNIEnv* env = current_env();
    jstring string = to_java(env, name, length);
    jobject found = (*env)->CallStaticObjectMethod(env, g_glue, g_resolve, string);
    (*env)->DeleteLocalRef(env, string);
    if (found == NULL) return false;
    into->check = (uint64_t)(*env)->GetLongField(env, found, g_class_check);
    into->view = (uint32_t)(*env)->GetIntField(env, found, g_class_view);
    if (into->view != 0) {
        (*env)->DeleteLocalRef(env, found);
        return true;
    }
    jclass glue = (*env)->GetObjectField(env, found, g_class_glue);
    jobjectArray methods = (*env)->GetObjectField(env, found, g_class_methods);
    into->data = load_class(env, glue, methods);
    into->call = call_module;
    (*env)->DeleteLocalRef(env, methods);
    (*env)->DeleteLocalRef(env, glue);
    (*env)->DeleteLocalRef(env, found);
    return true;
}

static void JNICALL finish(JNIEnv* env, jclass glue, jlong call, jboolean failed, jlong integer,
                          jobject value) {
    (void)glue;
    if (value == NULL) {
        whisker_module_finish(call, failed, integer, WHISKER_MODULE_ANSWER_NONE, NULL, 0);
    } else if ((*env)->IsInstanceOf(env, value, g_string)) {
        const jchar* units = (*env)->GetStringChars(env, value, NULL);
        if (units == NULL) abort();
        whisker_module_finish(call, failed, integer, WHISKER_MODULE_ANSWER_UTF16, units,
                              (size_t)(*env)->GetStringLength(env, value));
        (*env)->ReleaseStringChars(env, value, units);
    } else {
        jbyte* bytes = (*env)->GetByteArrayElements(env, value, NULL);
        if (bytes == NULL) abort();
        whisker_module_finish(call, failed, integer, WHISKER_MODULE_ANSWER_BYTES, bytes,
                              (size_t)(*env)->GetArrayLength(env, value));
        (*env)->ReleaseByteArrayElements(env, value, bytes, JNI_ABORT);
    }
}

static void JNICALL notify(JNIEnv* env, jclass glue, jlong object, jint handler, jbyteArray arguments,
                           jint count) {
    (void)glue;
    uint8_t stack[STACK_UNITS];
    uint8_t* bytes = count <= STACK_UNITS ? stack : malloc((size_t)count);
    if (bytes == NULL) abort();
    (*env)->GetByteArrayRegion(env, arguments, 0, count, (jbyte*)bytes);
    whisker_module_notify(object, (uint32_t)handler, bytes, (size_t)count);
    if (bytes != stack) free(bytes);
}

// The last answer, which `nativeAnswer` copies when it did not fit. Only used on the UI thread.
static const uint8_t* g_answer;
static size_t g_answer_length;

// Copies into `stack`, which holds `STACK_UNITS`, or into memory the caller frees.
static uint8_t* copy_arguments(JNIEnv* env, jbyteArray arguments, jint count, uint8_t* stack) {
    uint8_t* bytes = count <= STACK_UNITS ? stack : malloc((size_t)count);
    if (bytes == NULL) abort();
    (*env)->GetByteArrayRegion(env, arguments, 0, count, (jbyte*)bytes);
    return bytes;
}

// Returns the length of an answer and copies it into `answer` when it fits, or returns -1 without one.
static jint keep_answer(JNIEnv* env, const uint8_t* answered, size_t length, jbyteArray answer) {
    if (answered == NULL) return -1;
    g_answer = answered;
    g_answer_length = length;
    if ((jsize)length <= (*env)->GetArrayLength(env, answer)) {
        (*env)->SetByteArrayRegion(env, answer, 0, (jsize)length, (const jbyte*)answered);
    }
    return (jint)length;
}

static jint JNICALL ask(JNIEnv* env, jclass glue, jlong object, jint handler, jbyteArray arguments,
                        jint count, jbyteArray answer) {
    (void)glue;
    uint8_t stack[STACK_UNITS];
    uint8_t* bytes = copy_arguments(env, arguments, count, stack);
    size_t length = 0;
    const uint8_t* answered = whisker_module_ask(object, (uint32_t)handler, bytes, (size_t)count, &length);
    if (bytes != stack) free(bytes);
    return keep_answer(env, answered, length, answer);
}

static void JNICALL copy_answer(JNIEnv* env, jclass glue, jbyteArray into) {
    (void)glue;
    (*env)->SetByteArrayRegion(env, into, 0, (jsize)g_answer_length, (const jbyte*)g_answer);
}

static void JNICALL ask_with_surface(JNIEnv* env, jclass glue, jlong object, jint handler,
                                     jbyteArray arguments, jint count, jobject surface) {
    (void)glue;
    // A surface that has already been released has no window.
    ANativeWindow* window = ANativeWindow_fromSurface(env, surface);
    if (window == NULL) return;
    uint8_t stack[STACK_UNITS];
    uint8_t* bytes = copy_arguments(env, arguments, count, stack);
    whisker_module_ask_with_surface(object, (uint32_t)handler, bytes, (size_t)count, window);
    if (bytes != stack) free(bytes);
    ANativeWindow_release(window);
}

static void JNICALL start_runtime(JNIEnv* env, jclass glue) {
    (void)env;
    (void)glue;
    whisker_module_start_runtime();
}

// The arguments that all calls of handlers without `&self` start with.
typedef struct {
    jstring string;
    const char* module;
    size_t module_length;
    uint8_t stack[STACK_UNITS];
    uint8_t* bytes;
} ClassCall;

static void open_class_call(JNIEnv* env, ClassCall* call, jstring module, jbyteArray arguments, jint count) {
    call->string = module;
    call->module = (*env)->GetStringUTFChars(env, module, NULL);
    if (call->module == NULL) abort();
    call->module_length = strlen(call->module);
    call->bytes = copy_arguments(env, arguments, count, call->stack);
}

static void close_class_call(JNIEnv* env, ClassCall* call) {
    if (call->bytes != call->stack) free(call->bytes);
    (*env)->ReleaseStringUTFChars(env, call->string, call->module);
}

static void JNICALL notify_class(JNIEnv* env, jclass glue, jstring module, jlong check, jint handler,
                                 jbyteArray arguments, jint count) {
    (void)glue;
    ClassCall call;
    open_class_call(env, &call, module, arguments, count);
    whisker_module_notify_class((const uint8_t*)call.module, call.module_length, (uint64_t)check,
                                (uint32_t)handler, call.bytes, (size_t)count);
    close_class_call(env, &call);
}

static jint JNICALL ask_class(JNIEnv* env, jclass glue, jstring module, jlong check, jint handler,
                              jbyteArray arguments, jint count, jbyteArray answer) {
    (void)glue;
    ClassCall call;
    open_class_call(env, &call, module, arguments, count);
    size_t length = 0;
    const uint8_t* answered =
        whisker_module_ask_class((const uint8_t*)call.module, call.module_length, (uint64_t)check,
                                 (uint32_t)handler, call.bytes, (size_t)count, &length);
    close_class_call(env, &call);
    return keep_answer(env, answered, length, answer);
}

static void reply(int64_t call, const uint8_t* answer, size_t count) {
    JNIEnv* env = current_env();
    jbyteArray bytes = NULL;
    if (answer != NULL) {
        bytes = (*env)->NewByteArray(env, (jsize)count);
        if (bytes == NULL) abort();
        (*env)->SetByteArrayRegion(env, bytes, 0, (jsize)count, (const jbyte*)answer);
    }
    (*env)->CallStaticVoidMethod(env, g_glue, g_answered, (jlong)call, bytes);
    (*env)->DeleteLocalRef(env, bytes);
}

static void JNICALL request(JNIEnv* env, jclass glue, jstring module, jlong check, jint handler,
                            jbyteArray arguments, jint count, jlong number) {
    (void)glue;
    ClassCall call;
    open_class_call(env, &call, module, arguments, count);
    whisker_module_request((const uint8_t*)call.module, call.module_length, (uint64_t)check,
                           (uint32_t)handler, call.bytes, (size_t)count, number, reply);
    close_class_call(env, &call);
}

static void JNICALL cancel_request(JNIEnv* env, jclass glue, jlong number) {
    (void)env;
    (void)glue;
    whisker_module_cancel_request(number);
}

static void exit_app(void* window) {
    JNIEnv* env = current_env();
    (*env)->CallStaticVoidMethod(env, g_glue, g_exit, whisker_android_view(window));
}

// What AndroidX does when nothing handles back, whatever handlers the Activity has.
static void JNICALL leave_activity(JNIEnv* env, jclass glue, jobject activity) {
    (void)glue;
    (*env)->CallNonvirtualVoidMethod(env, activity, g_activity, g_back);
}

bool whisker_module_init(JavaVM* vm, JNIEnv* env) {
    g_vm = vm;
    jclass glue = (*env)->FindClass(env, "rs/whisker/module/ModuleGlue");
    if (glue == NULL) return false;
    g_glue = (*env)->NewGlobalRef(env, glue);
    (*env)->DeleteLocalRef(env, glue);
    jclass class = (*env)->FindClass(env, "rs/whisker/module/ModuleClass");
    if (class == NULL) return false;
    g_class = (*env)->NewGlobalRef(env, class);
    (*env)->DeleteLocalRef(env, class);
    jclass string = (*env)->FindClass(env, "java/lang/String");
    if (string == NULL) return false;
    g_string = (*env)->NewGlobalRef(env, string);
    (*env)->DeleteLocalRef(env, string);
    jclass activity = (*env)->FindClass(env, "android/app/Activity");
    if (activity == NULL) return false;
    g_activity = (*env)->NewGlobalRef(env, activity);
    (*env)->DeleteLocalRef(env, activity);
    static const JNINativeMethod natives[] = {
        {"nativeFinish", "(JZJLjava/lang/Object;)V", (void*)finish},
        {"nativeNotify", "(JI[BI)V", (void*)notify},
        {"nativeAsk", "(JI[BI[B)I", (void*)ask},
        {"nativeAnswer", "([B)V", (void*)copy_answer},
        {"nativeAskWithSurface", "(JI[BILandroid/view/Surface;)V", (void*)ask_with_surface},
        {"nativeStartRuntime", "()V", (void*)start_runtime},
        {"nativeNotifyClass", "(Ljava/lang/String;JI[BI)V", (void*)notify_class},
        {"nativeAskClass", "(Ljava/lang/String;JI[BI[B)I", (void*)ask_class},
        {"nativeRequest", "(Ljava/lang/String;JI[BIJ)V", (void*)request},
        {"nativeCancelRequest", "(J)V", (void*)cancel_request},
        {"nativeLeave", "(Landroid/app/Activity;)V", (void*)leave_activity},
    };
    if ((*env)->RegisterNatives(env, g_glue, natives, sizeof natives / sizeof *natives) != JNI_OK) return false;
    g_resolve = (*env)->GetStaticMethodID(env, g_glue, "resolve", "(Ljava/lang/String;)Lrs/whisker/module/ModuleClass;");
    g_describe = (*env)->GetStaticMethodID(env, g_glue, "describe", "(Ljava/lang/Throwable;)[B");
    g_answered = (*env)->GetStaticMethodID(env, g_glue, "answered", "(J[B)V");
    g_exit = (*env)->GetStaticMethodID(env, g_glue, "exit", "(Landroid/view/View;)V");
    g_back = (*env)->GetMethodID(env, g_activity, "onBackPressed", "()V");
    g_class_check = (*env)->GetFieldID(env, g_class, "check", "J");
    g_class_glue = (*env)->GetFieldID(env, g_class, "glue", "Ljava/lang/Class;");
    g_class_methods = (*env)->GetFieldID(env, g_class, "methods", "[Ljava/lang/String;");
    g_class_view = (*env)->GetFieldID(env, g_class, "view", "I");
    if (g_resolve == NULL || g_describe == NULL || g_answered == NULL || g_exit == NULL || g_back == NULL || g_class_check == NULL || g_class_glue == NULL || g_class_methods == NULL || g_class_view == NULL) return false;
    static const WhiskerMobileAppHost host = {.exit = exit_app};
    whisker_app_set_host(&host);
    whisker_module_set_resolver(resolve_module);
    return true;
}

#endif
