# The Rust core is reached through JNA, by reflection on the generated
# bindings: keep both whole.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class uniffi.** { *; }
-dontwarn java.awt.**
