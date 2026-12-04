package dev.exact.canvas

import java.io.File
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements

/**
 * With no activity to act on a request ([Requests.detached]), exact2 still hears back about every kind it waits on:
 * nothing else settles a share, a picker or a drag it asked for then. [asked] has a row for each kind exact2 writes,
 * so a new kind is given its answer here or is said to have none.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE, shadows = [DetachedRequestsTest.Host::class])
class DetachedRequestsTest {
    /** exact2, as the reader reaches it with no owner: each call that settles something it waits on, with all that
     * names what it settles. */
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            val heard = ArrayList<String>()
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun answer(id: Int, answer: String?) { heard += if (answer == null) "cancel $id" else "answer $id: $answer" }
            @JvmStatic @Implementation fun refuseModule(id: Int, error: String, message: String?) { heard += "refused $id: $error" }
            @JvmStatic @Implementation fun presence(answer: String) { heard += "presence ${JSONObject(answer).getLong("call")}" }
            /** A send's answer carries its ticket; the list that follows it answers nothing. */
            @JvmStatic @Implementation fun activities(report: String) {
                val answer = JSONObject(report)
                if (answer.has("ticket")) heard += "activity ${answer.getLong("ticket")}: ${answer.getInt("status")}"
            }
            @JvmStatic @Implementation fun media(id: Int, slot: Int, generation: Int, session: Long, event: String, payload: String, state: String) {
                heard += "media $id, slot $slot, generation $generation, session $session: $event: $payload"
            }
            @JvmStatic @Implementation fun journal(line: String) { heard += "journal: $line" }
            @JvmStatic @Implementation fun liftEnded(lift: Int, taken: Boolean) { heard += "lift $lift ended, taken $taken" }
        }
    }

    private val owner = Exact.owner
    private val application = Activities.application

    @Before fun begin() {
        Exact.owner = null
        Activities.application = RuntimeEnvironment.getApplication()
    }

    @After fun end() {
        Exact.owner = owner
        Activities.application = application
    }

    /** A string as a request carries it ([Requests.string]). */
    private fun string(text: String): IntArray {
        val bytes = text.toByteArray(Charsets.UTF_8)
        val words = IntArray((bytes.size + 3) / 4)
        bytes.forEachIndexed { i, b -> words[i / 4] = words[i / 4] or ((b.toInt() and 255) shl (8 * (i % 4))) }
        return intArrayOf(bytes.size) + words
    }

    private class Ask(val words: IntArray, vararg val heard: String)

    /** Each kind by its variant in `presenter::Request`: its words as exact2 writes them (`requests::encode`) in
     * request [ID], and what exact2 hears of it with no activity: nothing for a kind it waits on nothing for. */
    private val asked = mapOf(
        "Open" to Ask(string("https://example.com/"), "answer $ID: failed"),
        "Share" to Ask(intArrayOf(0b010) + string("") + string("A note") + string(""), "answer $ID: activity unavailable"),
        "ShowFile" to Ask(string("app:/data/report.pdf") + string("Report"), "answer $ID: activity unavailable"),
        // A picker is cancelled when it is dismissed: any text would be the control's new value.
        "Pick" to Ask(intArrayOf(7) + string("date") + string("2026-12-04") + string("") + string("") + string("") + intArrayOf(0, 0), "cancel $ID"),
        "Files" to Ask(intArrayOf(7, 0, 0), "answer $ID: file picker: activity unavailable"),
        "Auth" to Ask(string("https://example.com/authorize") + string("https://example.com/callback") + string("state") + intArrayOf(0), "answer $ID: cancelled"),
        // The extensions outlive the activity and answer for themselves: here, that no module takes the call.
        "Module" to Ask(string("""{"op":"ping"}"""), "refused $ID: NotSupportedError"),
        // A check that is no person's act is refused before any authenticator is asked.
        "Presence" to Ask(string("""{"call":5}"""), "presence 5"),
        "Activity" to Ask(string("""{"ticket":6,"command":"unknown","args":[]}"""), "activity 6: 400"),
        // Node 7's allocation, slot 1 of generation 2, in the session whose low word is 3 and high word 4.
        "VideoPictureInPicture" to Ask(intArrayOf(7, 1, 2, 3, 4),
            "media 7, slot 1, generation 2, session ${3L or (4L shl 32)}: pictureinpictureerror: activity unavailable"),
        // Node 7's box and finger, no service, its text, no URL, file, formatted text or picture, and lift 8.
        "Drag" to Ask(intArrayOf(7, 10, 20, 30, 40, 15, 25, 0) + string("A note") + string("") + intArrayOf(0) + string("") + intArrayOf(0, 8),
            "journal: drag: not begun: activity unavailable", "lift 8 ended, taken false"),
        // These end a wait of the reader's own.
        "AuthEnd" to Ask(intArrayOf(40)),
        "CancelPicture" to Ask(intArrayOf(40)),
        // The rest are told: exact2 waits on nothing for them.
        "Haptic" to Ask(intArrayOf(1)),
        "Copy" to Ask(string("A note")),
        "Back" to Ask(intArrayOf(1)),
        "Keyboard" to Ask(intArrayOf(1, 0)),
        "Surface" to Ask(intArrayOf(1, 0)),
        "KeepScreenOn" to Ask(intArrayOf(1)),
        "Hatch" to Ask(intArrayOf(6, 1)),
        "Orientation" to Ask(intArrayOf(0)),
        "PadInput" to Ask(intArrayOf(1)),
        "SurfaceHaptic" to Ask(intArrayOf(7) + string("{}")),
        "Sound" to Ask(string("""{"ops":[]}""")),
        "Assets" to Ask(string("")),
        "WindowTitle" to Ask(string("Inbox")),
    )

    /** Each variant's number on the wire, read from the arms of `Request::kind`. An arm that is not
     * `Request::Name(…) => number,` fails the test, and so does a variant with two arms or a number with two
     * variants, where a row could not send the one request its variant writes. The desktop's file dialog is left
     * out, as it is never sent to this reader. */
    private fun written(): Map<String, Int> {
        val arms = File("../../painted/src/presenter/requests.rs").readText()
            .substringAfter("fn kind(&self) -> i32 {", "").substringAfter("match self {", "").substringBefore("}")
        val arm = Regex("""Request::(\w+)(?:\(.*\))? => (\d+),""")
        val read = arms.lines().map { it.trim() }.filter { it.isNotEmpty() && !it.startsWith("//") }.map {
            val parts = arm.matchEntire(it) ?: throw AssertionError("an arm of `Request::kind` this test cannot read: $it")
            parts.groupValues[1] to parts.groupValues[2].toInt()
        }
        assertEquals("variants with more than one arm in `Request::kind`", emptySet<String>(),
            read.groupBy { it.first }.filterValues { it.size > 1 }.keys)
        assertEquals("numbers `Request::kind` gives more than one variant", emptySet<Int>(),
            read.groupBy { it.second }.filterValues { it.size > 1 }.keys)
        return read.toMap() - "FileDialog"
    }

    @Test fun everyKindExact2WaitsOnIsAnsweredWithNoActivity() {
        val kinds = written()
        assertEquals("every kind exact2 writes has a row in `asked`", kinds.keys.sorted(), asked.keys.sorted())
        val heard = asked.mapValues { (name, ask) ->
            Host.heard.clear()
            Requests.detached(intArrayOf(kinds.getValue(name), ID, ask.words.size) + ask.words, null)
            Host.heard.toList()
        }
        assertEquals(asked.mapValues { it.value.heard.toList() }, heard)
    }

    private companion object {
        const val ID = 41
    }
}
