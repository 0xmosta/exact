package dev.exact.widgets

/**
 * The app's library, as the widgets call it (`exact_painted::widgets_jni!`, LLP 1126.003 D9): the same
 * `libexactcanvas.so` the reader loads, here in the `:widgets` process. Every call is made on [Widgets]' one worker
 * thread and answers JSON, or `{"error": …}`.
 */
internal object Native {
    init { System.loadLibrary("exactcanvas") }

    /** Bind the APK's [android.content.res.AssetManager] so entry-zero assets read directly from the APK. */
    @JvmStatic external fun assets(manager: android.content.res.AssetManager)

    /** Read a regular file at [rel] strictly beneath [base] via handle-based `openat(..., O_NOFOLLOW)`, or null. */
    @JvmStatic external fun readConfined(base: ByteArray, rel: ByteArray): ByteArray?

    /** Read an OTA asset [rel] under [storeBase]/[generationRel], cryptographically authenticated within [budget] ms. */
    @JvmStatic external fun readDeliveredAsset(
        storeBase: ByteArray,
        generationRel: ByteArray,
        rel: ByteArray,
        budget: Long,
    ): ByteArray?

    /** Render [kind] at each (width, height) pair of [sizes] in dp, at [now] (ms since the epoch), with [fontScale]
     * the device's font scale, [budget] ms bounding OTA verification and font reads, and optional [locale]/[timeZone]
     * overrides from the Android configuration; [props] and [configuration] are JSON (null for preview/defaults), and
     * ([storeBase], [generationRel]) identify the verified delivered OTA cohort beneath `noBackupFilesDir` (null for
     * embedded). */
    @JvmStatic external fun render(
        dir: ByteArray,
        kind: ByteArray,
        props: ByteArray?,
        configuration: ByteArray?,
        storeBase: ByteArray?,
        generationRel: ByteArray?,
        sizes: FloatArray,
        now: Double,
        fontScale: Float,
        budget: Long,
        locale: ByteArray?,
        timeZone: ByteArray?,
    ): ByteArray

    /** Run [kind]'s refresh at [now] with [configuration] (JSON, null for defaults) within [budget] ms: its timeline. */
    @JvmStatic external fun timeline(
        dir: ByteArray,
        kind: ByteArray,
        configuration: ByteArray?,
        storeBase: ByteArray?,
        generationRel: ByteArray?,
        now: Double,
        budget: Long,
    ): ByteArray
}
