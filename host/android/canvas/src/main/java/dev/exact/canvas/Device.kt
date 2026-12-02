package dev.exact.canvas

import android.app.UiModeManager
import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.view.View
import android.view.accessibility.AccessibilityManager

/**
 * The device's settings as the app is told them (LLP 1115.001 D3.1): read whole, and told whole in one call
 * ([Native.configure]) before the host boots and again whenever one of them is not what was last told. exact2 does
 * with each what it has a door for (`host/painted/src/presenter/device.rs`).
 */
internal data class Device(
    /** Night mode. */
    val night: Boolean,
    /** The person's font scale (Settings, Display size and text). */
    val fontScale: Float,
    /** The first of the device's locales, a BCP 47 tag, and whether it is laid out right to left. */
    val locale: String,
    val rtl: Boolean,
    /** The 24-hour clock. */
    val hour24: Boolean,
    /** "Remove animations": the animator duration scale is 0. */
    val noAnimations: Boolean,
    /** Bold text: a font weight adjustment above 0. */
    val boldText: Boolean,
    /** High contrast: the system's contrast level above standard (Android 14), or high contrast text (Android 16). */
    val highContrast: Boolean,
    /** The screen is a finger's, and how far one moves before its touch is a drag, in dp (the system's touch slop). */
    val touch: Boolean,
    /** The device is a television (LLP 1115.001.003 D2): its UI mode's type, which a TV's launcher sets. */
    val tv: Boolean,
    val touchSlop: Float,
    /** Touch exploration is a proxy for a screen reader: 0 unknown, 1 off, 2 on (LLP 1039 D10). */
    val screenReader: Int,
    val orientation: Int,
    private val javaLocale: java.util.Locale = java.util.Locale.forLanguageTag(locale),
) {
    /** How the device writes a date and a time, computed lazily off the UI thread when [tell] runs on [Owner]. */
    val dates: String get() = cachedLocaleInfo(javaLocale, hour24).first
    /** The device's locale with the forced hour cycle as its `hc` keyword, computed lazily alongside [dates]. */
    val formatLocale: String get() = cachedLocaleInfo(javaLocale, hour24).second

    /** Tell exact2: on the thread that holds the host, or on any before it boots. */
    fun tell() {
        val (d, fl) = cachedLocaleInfo(javaLocale, hour24)
        Native.configure(night, fontScale, locale, rtl, hour24, noAnimations, boldText, highContrast, touch, tv, touchSlop, d, fl, screenReader, orientation)
    }

    companion object {
        @Volatile private var localeCache: Triple<String, Boolean, Pair<String, String>>? = null

        private fun cachedLocaleInfo(device: java.util.Locale, hour24: Boolean): Pair<String, String> {
            val tag = device.toLanguageTag()
            localeCache?.let { if (it.first == tag && it.second == hour24) return it.third }
            val computed = dates(device, hour24) to formatLocale(device, hour24)
            localeCache = Triple(tag, hour24, computed)
            return computed
        }

        fun read(context: Context): Device {
            val config = context.resources.configuration
            var contrast = false
            if (Build.VERSION.SDK_INT >= 34) contrast = (context.getSystemService(UiModeManager::class.java)?.contrast ?: 0f) > 0f
            if (Build.VERSION.SDK_INT >= 36) contrast = contrast || context.getSystemService(AccessibilityManager::class.java)?.isHighContrastTextEnabled == true
            val hour24 = android.text.format.DateFormat.is24HourFormat(context)
            val primaryLocale = config.locales[0]
            return Device(
                night = config.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES,
                fontScale = config.fontScale,
                locale = primaryLocale.toLanguageTag(),
                rtl = config.layoutDirection == View.LAYOUT_DIRECTION_RTL,
                hour24 = hour24,
                noAnimations = !android.animation.ValueAnimator.areAnimatorsEnabled(),
                // Bold Text is Android 12's.
                boldText = Build.VERSION.SDK_INT >= 31 && config.fontWeightAdjustment.let { it != Configuration.FONT_WEIGHT_ADJUSTMENT_UNDEFINED && it > 0 },
                highContrast = contrast,
                touch = config.touchscreen == Configuration.TOUCHSCREEN_FINGER,
                tv = tv(context),
                touchSlop = android.view.ViewConfiguration.get(context).scaledTouchSlop / scale(context),
                orientation = orientation(context),
                screenReader = context.getSystemService(AccessibilityManager::class.java)?.let { if (it.isTouchExplorationEnabled) 2 else 1 } ?: 0,
                javaLocale = primaryLocale,
            )
        }

        /** Chrome derives the natural orientation from the rotated display bounds, including a logical size override. */
        @Suppress("DEPRECATION")
        fun orientation(context: Context): Int {
            val associated = if (Build.VERSION.SDK_INT >= 30) {
                try { context.display } catch (_: UnsupportedOperationException) { null }
            } else {
                context.getSystemService(android.view.WindowManager::class.java)?.defaultDisplay
            }
            val display = associated ?: context.getSystemService(android.hardware.display.DisplayManager::class.java)?.getDisplay(android.view.Display.DEFAULT_DISPLAY)
                ?: return 0
            val turns = display.rotation
            val size = android.graphics.Point()
            display.getRealSize(size)
            val naturalPortrait = if (turns % 2 == 0) size.y >= size.x else size.x >= size.y
            val kind = (turns + if (naturalPortrait) 0 else 1) % 4
            return 16 or (turns shl 2) or kind
        }

        /** The device is a television: its UI mode's type, which a TV's launcher sets (LLP 1115.001.003 D2). */
        fun tv(context: Context) =
            context.resources.configuration.uiMode and Configuration.UI_MODE_TYPE_MASK == Configuration.UI_MODE_TYPE_TELEVISION

        /**
         * How many pixels a CSS pixel is: the display's density, except on a TV (LLP 1115.001.003 D6), where the page is
         * [TV_HEIGHT] CSS pixels tall, as Apple TV's is that many points, so an app's TV layout is the same on both.
         */
        fun scale(context: Context): Float {
            val metrics = context.resources.displayMetrics
            if (!tv(context)) return metrics.density
            return minOf(metrics.widthPixels, metrics.heightPixels) / TV_HEIGHT
        }

        private const val TV_HEIGHT = 1080f

        /**
         * `exactTime().formatLocale` (LLP 1027.000.000): the device's locale with the hour cycle its clock keeps
         * ([hour24]: Settings' "Use 24-hour format", else the locale's) as its `hc` keyword, `-u-hc-h12` or
         * `-u-hc-h23`, where that differs from the locale's own preferred hour, as Apple's
         * `SessionFacts.currentFormatLocale` reads it. Empty, which the host reads as the locale, where the two agree
         * or the tag would pass the 64 characters the runner holds.
         */
        internal fun formatLocale(device: java.util.Locale, hour24: Boolean): String {
            // The `j` skeleton's hour letter outside a quoted literal: `h` or `K` is the 12-hour cycle (fr-CA's
            // `HH 'h'` is 24-hour).
            val regional = android.text.format.DateFormat.getBestDateTimePattern(device, "j")
            val twelve = regional.split('\'').filterIndexed { i, _ -> i % 2 == 0 }.any { part -> part.any { it == 'h' || it == 'K' } }
            if (regional.isEmpty() || hour24 != twelve) return ""
            val tag = java.util.Locale.Builder().setLocale(device).setUnicodeLocaleKeyword("hc", if (hour24) "h23" else "h12").build().toLanguageTag()
            return if (tag.length <= 64) tag else ""
        }

        /**
         * The lines `host/painted/src/paint/dates.rs` reads: the patterns Android's formatter picks for the locale for a
         * medium date, the time on the person's clock with and without seconds, and the two together; the day
         * periods, the zero digit, and the months' and weekdays' names, short and full, and the eras. ICU's, as a
         * Views app's `DateFormat` writes them.
         */
        private fun dates(device: java.util.Locale, hour24: Boolean): String {
            // An HTML value is a Gregorian date: written in the Gregorian calendar whatever the locale's own (a Thai
            // phone's is Buddhist), as Material's picker writes its headline.
            val locale = android.icu.util.ULocale.forLocale(device).setKeywordValue("calendar", "gregorian").toLocale()
            val best = { skeleton: String -> android.text.format.DateFormat.getBestDateTimePattern(locale, skeleton) }
            val clock = if (hour24) "Hm" else "hm"
            val symbols = android.icu.text.DateFormatSymbols(android.icu.util.GregorianCalendar(locale), locale)
            val format = android.icu.text.DateFormatSymbols.FORMAT
            val (short, full) = android.icu.text.DateFormatSymbols.ABBREVIATED to android.icu.text.DateFormatSymbols.WIDE
            // ICU counts weekdays from Sunday, at 1.
            val week = { names: Array<String> -> (2..8).map { names[(it - 1) % 7 + 1] } }
            val zero = android.icu.text.DecimalFormatSymbols.getInstance(locale).zeroDigit
            val lines = listOf(best("yMMMd"), best(clock), best(clock + "s"), best("yMMMd$clock"), best("yMMMd${clock}s")) +
                symbols.amPmStrings.take(2) + zero.toString() +
                symbols.getMonths(format, short).take(12) + symbols.getMonths(format, full).take(12) +
                symbols.getMonths(android.icu.text.DateFormatSymbols.STANDALONE, short).take(12) +
                symbols.getMonths(android.icu.text.DateFormatSymbols.STANDALONE, full).take(12) +
                week(symbols.getWeekdays(format, short)) + week(symbols.getWeekdays(format, full)) + symbols.eras.take(2)
            return lines.joinToString("\n")
        }
    }
}
