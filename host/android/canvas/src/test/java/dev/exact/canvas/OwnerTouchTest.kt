package dev.exact.canvas

import android.view.MotionEvent
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.annotation.LooperMode

/**
 * The touches [Owner] queues for exact2's thread, as that thread tells them to exact2: in the order the main thread
 * sent them, with a primary move joining only the batch directly before it, and every point told once.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE, shadows = [OwnerTouchTest.Host::class])
@LooperMode(LooperMode.Mode.PAUSED)
class OwnerTouchTest {
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            /** What exact2 heard, in order: "<source> <action> <x>". */
            val told: MutableList<String> = java.util.Collections.synchronizedList(ArrayList())
            /** Run on exact2's thread as it hears each touch, before recording it. */
            @Volatile var hearing: ((Int) -> Unit)? = null
            @JvmStatic @Implementation fun __staticInitializer__() {}
            @JvmStatic @Implementation fun touch(action: Int, x: Float, y: Float, tool: Int, at: Long, crossing: Int): IntArray? {
                hearing?.invoke(action)
                told.add("touch $action ${x.toInt()}")
                return null
            }
            @JvmStatic @Implementation fun finger(action: Int, id: Int, x: Float, y: Float, tool: Int, at: Long, peer: Int, peerX: Float, peerY: Float) {
                told.add("finger $action ${x.toInt()}")
            }
            @JvmStatic @Implementation fun bar(which: Int, what: Int, x: Float, y: Float, tool: Int) {
                told.add("bar $what ${x.toInt()}")
            }
            @JvmStatic @Implementation fun surface(serial: Int, what: Int, x: Float, y: Float, tool: Int) {
                told.add("surface $what ${x.toInt()}")
            }
            /** What exact2 heard last when it decides what a pair is ([Native.paired]). */
            var deciding: String? = null
            @JvmStatic @Implementation fun paired(): IntArray? =
                if (told.lastOrNull() != deciding) null else { deciding = null; intArrayOf(1) }
            @JvmStatic @Implementation fun touching(on: Boolean) = false
            @JvmStatic @Implementation fun background(applying: Boolean) = -1.0
            @JvmStatic @Implementation fun requests(): IntArray? = null
        }
    }

    private lateinit var owner: Owner
    private val busy = CountDownLatch(1)

    @Before fun setUp() {
        Host.told.clear()
        Host.hearing = null
        Host.deciding = null
        owner = Owner(false, false, 0) { null }
        // exact2's thread is busy until the test has sent what it queues.
        owner.tell { check(busy.await(5, TimeUnit.SECONDS)) }
    }

    @After fun tearDown() { busy.countDown() }

    private fun touch(action: Int, x: Int, history: MotionEvent? = null, paired: Paired? = null) =
        owner.touch(action, x.toFloat(), 0f, 1, 0L, x.toLong(), history, null, paired)

    private fun finger(action: Int, x: Int) = owner.finger(action, 1, x.toFloat(), 0f, 1, x.toLong(), -1, 0f, 0f, 0L)

    /** A move to [x] whose batch carries the earlier points [earlier]. */
    private fun moveWith(x: Int, vararg earlier: Int): MotionEvent {
        val e = MotionEvent.obtain(0, 0, MotionEvent.ACTION_MOVE, earlier[0].toFloat(), 0f, 0)
        for (h in earlier.drop(1)) e.addBatch(0, h.toFloat(), 0f, 1f, 1f, 0)
        e.addBatch(0, x.toFloat(), 0f, 1f, 1f, 0)
        return e
    }

    private fun heard(): List<String> {
        busy.countDown()
        owner.sync(publish = false) {}
        return Host.told.toList()
    }

    @Test fun movesQueuedTogetherAreOneMoveAfterTheirSamples() {
        touch(0, 0)
        touch(2, 3, moveWith(3, 1, 2))
        touch(2, 4)
        touch(1, 5)
        assertEquals(listOf("touch 0 0", "touch 5 1", "touch 5 2", "touch 5 3", "touch 2 4", "touch 1 5"), heard())
    }

    @Test fun aMoveDoesNotJoinABatchQueuedBeforeAnotherFingersEvent() {
        touch(2, 1)
        finger(0, 50)
        touch(2, 2)
        finger(1, 50)
        touch(2, 3)
        assertEquals(listOf("touch 2 1", "finger 0 50", "touch 2 2", "finger 1 50", "touch 2 3"), heard())
    }

    @Test fun aMoveAfterAPressIsToldAfterIt() {
        touch(0, 0)
        touch(2, 1)
        assertEquals(listOf("touch 0 0", "touch 2 1"), heard())
    }

    @Test fun penHoverKeepsOnlyTheLatestMoveBeforeEachContactBoundary() {
        fun hover(x: Int) = owner.hoverMove(x.toFloat(), 0f, MotionEvent.TOOL_TYPE_STYLUS, x.toLong())
        touch(6, 0)
        for (x in 1..100) hover(x)
        touch(7, 100)
        finger(0, 100)
        finger(1, 100)
        touch(6, 100)
        hover(101)
        hover(102)
        touch(0, 103)
        assertEquals(listOf("touch 6 0", "touch 6 100", "touch 7 100", "finger 0 100", "finger 1 100",
            "touch 6 100", "touch 6 102", "touch 0 103"), heard())
    }

    @Test fun barAndSurfaceEventsCloseThePendingHoverBatch() {
        fun hover(x: Int) = owner.hoverMove(x.toFloat(), 0f, MotionEvent.TOOL_TYPE_STYLUS, x.toLong())
        val previous = Exact.owner
        Exact.owner = owner
        try {
            hover(5)
            Exact.bar(1, 0, 10f, 0f)
            Exact.bar(1, 1, 10f, 0f)
            hover(20)
            Exact.surface(1, 0, 30f, 0f)
            Exact.surface(1, 1, 30f, 0f)
            hover(40)
            assertEquals(listOf("touch 6 5", "bar 0 10", "bar 1 10", "touch 6 20",
                "surface 0 30", "surface 1 30", "touch 6 40"), heard())
        } finally {
            Exact.owner = previous
        }
    }

    /** exact2's word for a pair goes where the move that sent the point it came after asked, with that point's sample,
     * though the move joined a batch queued before it. */
    @Test fun aPairsWordNamesThePointItCameAfter() {
        Host.deciding = "touch 5 3"
        val got = ArrayList<String>()
        touch(2, 2, moveWith(2, 1)) { h, w, _ -> got.add("first $h ${w[0]}") }
        touch(2, 4, moveWith(4, 3)) { h, w, _ -> got.add("second $h ${w[0]}") }
        assertEquals(listOf("touch 5 1", "touch 5 2", "touch 5 3", "touch 2 4"), heard())
        org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()
        assertEquals(listOf("second 0 1"), got)
    }

    /** Moves the main thread sends while exact2's thread tells a batch form the next batch, each point told once. */
    @Test fun movesSentWhileABatchIsToldFormTheNext() {
        val telling = CountDownLatch(1)
        val sent = CountDownLatch(1)
        Host.hearing = { action ->
            if (action == 2 && telling.count > 0) { telling.countDown(); check(sent.await(5, TimeUnit.SECONDS)) }
        }
        touch(2, 1)
        busy.countDown()
        assertTrue(telling.await(5, TimeUnit.SECONDS))
        touch(2, 4, moveWith(4, 2, 3))
        touch(2, 5)
        sent.countDown()
        assertEquals(listOf("touch 2 1", "touch 5 2", "touch 5 3", "touch 5 4", "touch 2 5"), heard())
    }
}
