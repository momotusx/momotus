# Library keep rules ship as consumer rules (core/consumer-rules.pro).

# Exception class names stay: a playback report names the player error's cause by its class (the core keeps only a
# name ending in Exception or Error), and a crash report names its exception. Renamed, both read "sr" or "ns".
-keepnames class * extends java.lang.Throwable
