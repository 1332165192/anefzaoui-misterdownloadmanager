# rustls-platform-verifier's Kotlin side, called from Rust.
-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }
# GameActivity's Java side, called from libmdm.so (android-activity).
-keep class com.google.androidgamesdk.** { *; }
-keep class com.misterdownloadmanager.android.MainActivity { *; }
-keepclasseswithmembernames class * { native <methods>; }
# Platform.call, the app's one way into Kotlin (crates/android/src/lib.rs, JavaHost::call): only
# libmdm.so calls it, by name, so R8 sees no caller and would remove it from a release build.
-keep class com.misterdownloadmanager.android.Platform {
    public java.lang.String call(java.lang.String, java.lang.String, java.lang.String, java.lang.String, java.lang.String);
}
