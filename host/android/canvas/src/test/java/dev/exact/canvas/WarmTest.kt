package dev.exact.canvas

import android.app.Activity
import android.graphics.HardwareRenderer
import android.os.Looper
import android.widget.FrameLayout
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.annotation.LooperMode
import org.robolectric.util.ReflectionHelpers.callInstanceMethod
import org.robolectric.util.ReflectionHelpers.getField

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31], manifest = Config.NONE, shadows = [WarmTest.Host::class, WarmTest.Draw::class])
@LooperMode(LooperMode.Mode.PAUSED)
class WarmTest {
    @Implements(Native::class, isInAndroidSdk = false)
    class Host {
        companion object {
            @JvmStatic @Implementation fun __staticInitializer__() {}
        }
    }

    /** The warm frame's draw: the thread it runs on. */
    @Implements(HardwareRenderer.FrameRenderRequest::class)
    class Draw {
        @Implementation fun syncAndDraw(): Int {
            thread = Thread.currentThread()
            drawn.countDown()
            return 0
        }
        companion object {
            @Volatile var thread: Thread? = null
            var drawn = CountDownLatch(1)
        }
    }

    @Test fun pokeSkipsWhileFramesAreActivelyDrawing() {
        val warm = Warm()
        try {
            warm.onDraw()
            warm.poke()
            assertNull("an active frame keeps the GPU warm without spawning a warm worker", getField<Any?>(warm, "worker"))
        } finally {
            warm.destroy()
        }
    }

    @Test fun anIdlePokeDrawsOffTheMainThread() {
        Draw.thread = null
        Draw.drawn = CountDownLatch(1)
        val warm = Warm()
        try {
            warm.poke()
            assertTrue("the warm frame was drawn", Draw.drawn.await(5, TimeUnit.SECONDS))
            assertNotSame(Looper.getMainLooper().thread, Draw.thread)
            assertEquals("exact warm", Draw.thread?.name)
        } finally {
            warm.destroy()
        }
    }

    /** Each frame the window draws counts, though [ExactView.onDraw] runs for few of them: a retained publication or
     * a layer's sample draws only the ticker. Robolectric draws no frames, so the test dispatches the window's draw
     * listeners as `ViewRootImpl.draw` does. */
    @Test fun everyFrameTheWindowDrawsCounts() {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        // Owned and not yet started: the view's own drawing does nothing.
        val view = ExactView(activity, false) {}.also { it.owner = Owner(false, false, 0) { null } }
        activity.setContentView(FrameLayout(activity).also { it.addView(view, FrameLayout.LayoutParams(400, 800)) })
        shadowOf(Looper.getMainLooper()).idle()
        val warm = getField<Warm>(view, "warmer")
        setLastDraw(warm, Long.MIN_VALUE)
        callInstanceMethod<Unit>(view.viewTreeObserver, "dispatchOnDraw")
        assertNotEquals(Long.MIN_VALUE, getField<Long>(warm, "lastDrawNs"))
    }

    private fun setLastDraw(warm: Warm, ns: Long) {
        Warm::class.java.getDeclaredField("lastDrawNs").apply { isAccessible = true }.setLong(warm, ns)
    }
}
