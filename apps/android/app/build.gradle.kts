import com.android.build.api.variant.BuildConfigField
import com.android.build.api.variant.FilterConfiguration
import com.android.build.api.variant.ResValue
import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.androidx.baselineprofile)
}

/** The app's version, bumped by release-please (release-please-config.json). */
val appVersion = "0.11.0" // x-release-please-version

/** The version this build says it is: a walk build may set an older or newer one (marquee.version) to test updates. */
val buildVersion = property("marquee.version").toString().ifEmpty { appVersion }

/** The apps' update feed on the fixed `updates` release (plans/auto-update.md). */
val updateFeed = "https://github.com/momotusx/momotus/releases/download/updates/latest.json"

/** The last digit of a split APK's versionCode, by its ABI. */
val abiCodes = mapOf("armeabi-v7a" to 1, "arm64-v8a" to 2)

/**
 * The release key (storeFile, storePassword, keyAlias, keyPassword) from keystore.local.properties, gitignored, on the
 * machine that ships releases. Without the file a release build is signed with the debug key, so every other checkout
 * still builds one.
 */
val releaseKey =
    rootProject.file("keystore.local.properties").takeIf { it.isFile }?.let { file ->
        Properties().apply { file.inputStream().use { load(it) } }
    }

android {
    namespace = "app.marquee.android"
    compileSdk = 37
    ndkVersion = "27.1.12297006"

    defaultConfig {
        applicationId = "app.momotus.android"
        minSdk = 24
        targetSdk = 36
        // MAJOR*1_000_000 + MINOR*1_000 + PATCH; the ABI loop below makes each APK's code *10 + digit, so 0.1.0
        // ships 10002 (arm64-v8a) and 10001 (armeabi-v7a). Major stays under 210 (2_100_000_000 is the ceiling).
        versionCode =
            buildVersion.split('.').map(String::toInt).let { (major, minor, patch) ->
                major * 1_000_000 + minor * 1_000 + patch
            }
        versionName = buildVersion
        // Accounts (plans/accounts.md 4.4, section 9): the hosted sync service, the link host (the passkeys' relying
        // party and the App Link host for /pair) and the Google web client id Credential Manager asks for. Each is
        // the owner's (gradle properties marquee.syncServer, marquee.linkHost, marquee.googleWebClientId); unset,
        // the first run shows today's doors, no passkey is offered and Google goes through the relay's own flow.
        // The Google web client id falls back to GOOGLE_WEB_CLIENT_ID in the repository's .env.accounts.local.
        buildConfigField("String", "SYNC_SERVER", "\"${hosted("marquee.syncServer", release = false)}\"")
        buildConfigField("String", "LINK_HOST", "\"${hosted("marquee.linkHost", release = false)}\"")
        buildConfigField("String", "GOOGLE_WEB_CLIENT_ID", "\"${googleWebClientId()}\"")
        // Which core this build packages, as scripts/build-core.sh wrote it: "own" (the torrent engine on arm64-v8a)
        // or "store" (none, STORE=1), "none" before the script has run; and the ABIs whose core carries the engine.
        val coreBuild =
            rootProject
                .file("core/core-build.properties")
                .takeIf { it.isFile }
                ?.readLines()
                .orEmpty()
                .associate { it.substringBefore('=') to it.substringAfter('=', "") }
        buildConfigField("String", "CORE_BUILD", "\"${coreBuild["kind"] ?: "none"}\"")
        buildConfigField("String", "CORE_ENGINE_ABIS", "\"${coreBuild["engine_abis"].orEmpty()}\"")
        // A host that never resolves (RFC 2606) stands in while there is none, so the App Link filter is valid.
        manifestPlaceholders["linkHost"] =
            hosted("marquee.linkHost", release = false).ifEmpty { "link.marquee.invalid" }
    }

    // One APK per ABI, so a device installs only its own core library (a TV stick has little room):
    // arm64-v8a for phones, armeabi-v7a for TV sticks with a 32-bit userland such as the Fire TV Stick 4K
    // (plans/m6-android.md D10).
    splits {
        abi {
            // Off for a bundle build: AGP refuses several APK outputs there (issuetracker 402800800), and a
            // bundle splits by ABI itself. It is off for the whole invocation, so `assembleRelease bundleRelease`
            // together make one APK with both ABIs: run them apart. The bundle keeps the base versionCode
            // without the ABI digit the APKs add; settle one scheme before a store upload.
            isEnable = gradle.startParameter.taskNames.none { it.contains("bundle", ignoreCase = true) }
            reset()
            include("arm64-v8a", "armeabi-v7a")
            isUniversalApk = false
        }
    }

    signingConfigs {
        if (releaseKey != null) {
            create("release") {
                storeFile = file(releaseKey.getProperty("storeFile"))
                storePassword = releaseKey.getProperty("storePassword")
                keyAlias = releaseKey.getProperty("keyAlias")
                keyPassword = releaseKey.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
            // A release build signs in to the hosted relay by default (plans/tv-qr-login.md Q9); debug builds,
            // walks and the suites keep the empty default unless given -P values.
            buildConfigField("String", "SYNC_SERVER", "\"${hosted("marquee.syncServer", release = true)}\"")
            buildConfigField("String", "LINK_HOST", "\"${hosted("marquee.linkHost", release = true)}\"")
            manifestPlaceholders["linkHost"] = hosted("marquee.linkHost", release = true)
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        buildConfig = true
        resValues = true
    }

    testOptions {
        // Compose tests run on Robolectric with the app's resources and manifest (its intent filters).
        unitTests.isIncludeAndroidResources = true
        unitTests.all {
            // Robolectric and Compose outgrow Gradle's 512 MB default test heap; near it the collector stalls the JVM
            // for minutes and a test's wait runs out (CI, 2026-11-14).
            it.maxHeapSize = "2g"
            // Robolectric's Android 16 sets up shared memory through JDK internals.
            // Old ISO codes ("iw", "in", "ji") as Android's Locale keeps them, so a test sees what a phone gives.
            it.jvmArgs("--add-opens=java.base/jdk.internal.access=ALL-UNNAMED", "-Djava.locale.useOldISOCodes=true")
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
            // The ABIs Marquee ships (D10). splits.abi shapes the APKs only, so a bundle would otherwise carry
            // the x86 libraries of JNA and graphics-path, and a store would offer x86 devices a build whose
            // core library is missing.
            excludes += listOf("**/x86/**", "**/x86_64/**")
        }
    }

    lint {
        // Deliberate: arm64 and armeabi-v7a, no x86 (plans/m6-android.md D10), targetSdk 36 until 37 is tested,
        // and the Gradle and AGP pins are decided in the plan.
        disable += listOf("ChromeOsAbiSupport", "OldTargetApi", "AndroidGradlePluginVersion", "GradleDependency")
    }

    sourceSets {
        // The recorded protocol traces double as the bridge benchmark input in debug builds.
        getByName("debug").assets.directories.add("../core/src/test/resources")
    }
}

// The baseline profile (plans/m6-android.md P9): :macrobenchmark records it on a connected device with
// `scripts/gw.sh :app:generateBaselineProfile`, never during a build, into src/main/generated/baselineProfiles.
// The plugin's benchmarkRelease (measured) and nonMinifiedRelease (recorded) are release builds, never shipped.
baselineProfile {
    automaticGenerationDuringBuild = false
    saveInSrc = true
    mergeIntoMain = true
}

// Run over the whole :macrobenchmark module (the frame and startup tests skipped), the Pixel's test results listed
// no profile file, the plugin collected none, and its copy step replaced the app's profile with nothing
// (2026-10-22); with the generator alone it collected the profile (2026-10-23). Why the whole-module run lost it is
// not established. :macrobenchmark now runs the generator alone for the profile, and a generation that leaves no
// profile with TV Home in it fails here, so a lost profile can never ship.
val checkBaselineProfile by tasks.registering {
    val profile = layout.projectDirectory.file("src/main/generated/baselineProfiles/baseline-prof.txt").asFile
    doLast {
        if (!profile.isFile || "Lapp/marquee/ui/tv/TvHomeKt;" !in profile.readText()) {
            throw GradleException(
                "the baseline profile is missing, empty or without TV Home ($profile): restore it with git checkout " +
                    "and generate again",
            )
        }
    }
}
tasks.matching { it.name.startsWith("generate") && it.name.endsWith("BaselineProfile") }.configureEach {
    finalizedBy(checkBaselineProfile)
}

// The plugin's release copies take the release source set (no debug screens or fakes), and say they are
// benchmark builds: only they and debug builds open a title from a launch extra.
androidComponents {
    onVariants { variant ->
        val benchmark = variant.buildType == "benchmarkRelease" || variant.buildType == "nonMinifiedRelease"
        variant.buildConfigFields?.put("BENCHMARK", BuildConfigField("boolean", "$benchmark", "a benchmark build"))
        if (benchmark) variant.sources.kotlin?.addStaticSourceDirectory("src/release/kotlin")
        // Their own package beside a device's Momotus: a benchmark run installs and uninstalls it, never the viewer's
        // app or its data.
        if (benchmark) variant.applicationId.set("app.momotus.android.benchmark")
        // A walk build's own package (gradle property marquee.applicationIdSuffix, for example .walk), so a walk
        // never installs over the owner's app (plans/accounts-social-sync.md H14). Empty for every other build.
        val walkSuffix = property("marquee.applicationIdSuffix").toString()
        if (!benchmark && walkSuffix.isNotEmpty()) variant.applicationId.set("app.momotus.android$walkSuffix")
        val walk = variant.buildType == "debug" && walkSuffix.isNotEmpty()
        variant.buildConfigFields?.put("WALK", BuildConfigField("boolean", "$walk", "a debug walk build"))
        // Error reports (plans/error-reports.md 5.1): a release build sends them; a debug or walk build only with
        // -Pmarquee.reports=true (a live check); a benchmark build never.
        val reports = !benchmark && (variant.buildType == "release" || property("marquee.reports").toString() == "true")
        variant.buildConfigFields?.put("REPORTS", BuildConfigField("boolean", "$reports", "error reports are sent"))
        // Updates (plans/auto-update.md): the GitHub feed only in a release build of the owner's package; a walk names its own.
        val feed =
            property("marquee.updateFeed").toString().ifEmpty {
                if (variant.buildType == "release" && !benchmark && walkSuffix.isEmpty()) updateFeed else ""
            }
        variant.buildConfigFields?.put("UPDATE_FEED", BuildConfigField("String", "\"$feed\"", "the update feed"))
        val key = property("marquee.updateKey").toString()
        variant.buildConfigFields?.put(
            "UPDATE_KEY",
            BuildConfigField("String", "\"$key\"", "the feed key, empty: the release key"),
        )
        // The home-screen shortcut opens the package it came with (res/xml/shortcuts.xml), never the owner's app.
        variant.resValues.put(
            variant.makeResValueKey("string", "shortcut_package"),
            variant.applicationId.map { ResValue(it, "the shortcut's own package") },
        )
        // One versionCode per ABI APK, so two APKs of one release never share one (arm64 above armeabi-v7a,
        // so a device that runs both takes arm64).
        variant.outputs.forEach { output ->
            val abi = output.filters.find { it.filterType == FilterConfiguration.FilterType.ABI }?.identifier
            val digit = abiCodes[abi] ?: return@forEach
            output.versionCode.set(output.versionCode.get() * 10 + digit)
        }
    }
}

dependencies {
    baselineProfile(project(":macrobenchmark"))
    implementation(project(":core"))
    implementation(project(":design"))
    implementation(project(":player"))
    implementation(project(":ui-phone"))
    implementation(project(":ui-tv"))
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.viewmodel.navigation3)
    implementation(libs.androidx.navigation3.ui)
    // Scanning a pairing code: CameraX frames, read by ZXing (already here for drawing codes).
    implementation(libs.camera.camera2)
    implementation(libs.camera.lifecycle)
    implementation(libs.camera.view)
    implementation(libs.zxing.core)
    // Installs the baseline profile (src/main/baseline-prof.txt) where the store does not.
    implementation(libs.androidx.profileinstaller)
    // Accounts: Google's ID token and the account passkey in one Credential Manager sheet, and the relay's
    // brokered sign-in in an Auth Tab where Chrome has one, else a Custom Tab (plans/accounts.md 4.4).
    implementation(libs.androidx.credentials)
    implementation(libs.androidx.credentials.play.services.auth)
    implementation(libs.googleid)
    implementation(libs.androidx.browser)

    testImplementation(libs.junit)
    testImplementation(testFixtures(project(":core")))
    testImplementation(libs.kotlin.test.junit)
    testImplementation(libs.robolectric)
    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.compose.ui.test.junit4)
    debugImplementation(libs.compose.ui.test.manifest)
}

/** A hosted value: the gradle property when set, else in a release build the hosted relay's (plans/tv-qr-login.md Q9). */
fun hosted(
    name: String,
    release: Boolean,
): String =
    property(name).toString().ifEmpty {
        when {
            !release -> ""
            name == "marquee.syncServer" -> "https://momotus.normalisdead.mom"
            else -> "momotus.normalisdead.mom"
        }
    }

/**
 * The Google web client id (public: Google's sheet sends it with every request): the gradle property when set, else
 * GOOGLE_WEB_CLIENT_ID from the gitignored `.env.accounts.local` at the repository root, else empty (no Google sheet,
 * Google through the relay's page). Only that one line is read; the file's secrets never reach the build.
 */
fun googleWebClientId(): String =
    property("marquee.googleWebClientId").toString().ifEmpty {
        providers
            .fileContents(rootProject.layout.projectDirectory.file("../../.env.accounts.local"))
            .asText
            .orNull
            ?.lineSequence()
            ?.map { it.trim().removePrefix("export ") }
            ?.firstOrNull { it.startsWith("GOOGLE_WEB_CLIENT_ID=") }
            ?.substringAfter('=')
            ?.trim()
            ?.trim('"', '\'')
            .orEmpty()
    }
