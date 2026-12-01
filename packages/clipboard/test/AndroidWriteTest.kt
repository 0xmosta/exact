package exact.clipboard

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.os.Looper
import android.os.TransactionTooLargeException
import dev.exact.canvas.ExtensionContext
import dev.exact.canvas.ExtensionInvokeTest.Host
import dev.exact.canvas.Extensions
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowClipboardManager

/** The Android writes (LLP 1133.006 D7, expo/exact#1588): what lands on the clip, and each refusal. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE, shadows = [Host::class, AndroidWriteTest.Board::class])
class AndroidWriteTest {
    /** The clipboard service, which a test can make refuse the next clip as Binder or the system would. */
    @Implements(ClipboardManager::class)
    class Board : ShadowClipboardManager() {
        companion object { var failure: RuntimeException? = null }
        @Implementation override fun setPrimaryClip(clip: ClipData) {
            failure?.let { failure = null; throw it }
            super.setPrimaryClip(clip)
        }
    }

    private val window = Robolectric.buildActivity(Activity::class.java).setup()
    private val activity = window.get()
    private val board = activity.getSystemService(ClipboardManager::class.java)
    private val module = ClipboardModule(ExtensionContext(activity.applicationContext, "clipboard"))
    private val label = activity.applicationInfo.loadLabel(activity.packageManager)

    init {
        Extensions.front = { activity }
        window.windowFocusChanged(true)
    }

    @After fun leave() {
        Extensions.front = { null }
        Board.failure = null
    }

    private fun call(name: String, args: JSONObject): JSONObject {
        var result: JSONObject? = null
        module.later(name, args) { result = it }
        shadowOf(Looper.getMainLooper()).idle()
        return result!!
    }

    private fun write(vararg items: JSONObject) = call("write", JSONObject().put("data", JSONArray(items.toList())))
    private fun writeText(text: Any) = call("writeText", JSONObject().put("data", text))
    private fun refusal(answer: JSONObject) = "${answer.optString("error")}: ${answer.optString("message")}"
    private fun clipText() = board.primaryClip?.getItemAt(0)?.text?.toString()

    @Test fun writeTextAndAPlainItemLandAsTheAppsLabelledPlainClip() {
        assertEquals("{}", writeText("Copied from the fixture").toString())
        assertEquals("Copied from the fixture", clipText())
        assertEquals(label.toString(), board.primaryClipDescription!!.label.toString())
        assertEquals(listOf("text/plain"), (0 until board.primaryClipDescription!!.mimeTypeCount).map(board.primaryClipDescription!!::getMimeType))
        assertEquals("{}", write(JSONObject().put("text/plain", "line\n\"🍋\"")).toString())
        assertEquals("line\n\"🍋\"", clipText())
        assertEquals("{}", writeText("").toString())
        assertEquals("", clipText())
    }

    @Test fun anEmptyWriteResolvesAndLeavesTheClipboard() {
        writeText("kept")
        assertEquals("{}", call("write", JSONObject().put("data", JSONArray())).toString())
        assertEquals("kept", clipText())
    }

    @Test fun eachShapeRefusalLeavesTheClipboard() {
        writeText("kept")
        assertEquals("TypeError: write takes a list of ClipboardItem", refusal(call("write", JSONObject().put("data", "text"))))
        assertEquals("TypeError: writeText takes a string", refusal(writeText(7)))
        assertEquals("NotAllowedError: Support for multiple ClipboardItems is not implemented.",
            refusal(write(JSONObject().put("text/plain", "a"), JSONObject().put("text/plain", "b"))))
        assertEquals("TypeError: a ClipboardItem has at least one type", refusal(write(JSONObject())))
        assertEquals("TypeError: text/plain is a string", refusal(write(JSONObject().put("text/plain", 7))))
        assertEquals("NotAllowedError: Type image/jpeg not supported on write.",
            refusal(write(JSONObject().put("text/plain", "a").put("image/jpeg", "app:/tmp/a.jpg"))))
        assertEquals("kept", clipText())
    }

    @Test fun theOneMiBCheckComesBeforeTheParcelBound() {
        assertEquals("DataError: text/plain is over 1 MiB", refusal(writeText("é".repeat((1 shl 19) + 1))))
        assertEquals("DataError: $OVER_PARCEL", refusal(writeText("é".repeat(1 shl 19))))
    }

    @Test fun textAtTheParcelBoundLandsAndOneUnitOverIsRefused() {
        // ASCII weighs two bytes a character (UTF-16), CJK three (UTF-8), an emoji four either way; ASCII after CJK adds
        // one byte, so the CJK text reaches the bound exactly.
        for ((unit, character) in listOf(2 to "a", 3 to "語", 4 to "🍋")) {
            var at = character.repeat(((MOST_PARCEL - parcelWeight(label)) / unit).toInt())
            while (parcelWeight(label) + parcelWeight(at + "a") <= MOST_PARCEL) at += "a"
            val over = at + "a"
            val weight = parcelWeight(label) + parcelWeight(at)
            assert(weight <= MOST_PARCEL && parcelWeight(label) + parcelWeight(over) > MOST_PARCEL)
            if (unit == 3) assertEquals(MOST_PARCEL.toLong(), weight)
            assertEquals("$character at the bound", "{}", writeText(at).toString())
            assertEquals(at, clipText())
            assertEquals("$character over the bound", "DataError: $OVER_PARCEL", refusal(writeText(over)))
            assertEquals(at, clipText())
        }
    }

    @Test fun parcelWeightIsTheLargerOfUtf8AndUtf16() {
        assertEquals(0L, parcelWeight(null))
        assertEquals(6L, parcelWeight("abc"))
        assertEquals(5L, parcelWeight("é語"))
        assertEquals(9L, parcelWeight("語語語"))
        assertEquals(4L, parcelWeight("🍋"))
        // A lone surrogate is U+FFFD as TextEncoder counts it: three bytes, against two for its one UTF-16 unit.
        assertEquals(3L, parcelWeight("\uD83C"))
        assertEquals(6L, parcelWeight("\uDF4B\uD83C"))
    }

    @Test fun theClipboardServicesRefusalsMapToDomErrors() {
        writeText("kept")
        Board.failure = RuntimeException(TransactionTooLargeException("data parcel size 1048808 bytes"))
        assertEquals("DataError: the clipboard item is too large for Binder", refusal(writeText("x")))
        Board.failure = SecurityException("not the owner")
        assertEquals("NotAllowedError: clipboard access was denied", refusal(writeText("x")))
        Board.failure = IllegalStateException("gone")
        assertEquals("UnknownError: could not write the clipboard item", refusal(writeText("x")))
        assertEquals("kept", clipText())
    }

    @Test fun aWriteNeedsNoFocus() {
        window.windowFocusChanged(false)
        Extensions.front = { null }
        assertEquals("{}", writeText("from the background").toString())
        assertEquals("from the background", clipText())
        assertNull(board.primaryClip?.getItemAt(0)?.htmlText)
    }
}
