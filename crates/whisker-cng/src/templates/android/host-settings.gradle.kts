val whiskerHostSdk = file("{{whisker_host_sdk_path}}")
val localAndroidSdk = whiskerHostSdk.resolve("platforms/android")
if (localAndroidSdk.isDirectory) {
    include(":whisker-module")
    project(":whisker-module").projectDir = localAndroidSdk.resolve("module")
    include(":whisker-runtime")
    project(":whisker-runtime").projectDir = localAndroidSdk.resolve("runtime")
}
