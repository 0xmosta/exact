package dev.exact.canvas

import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Test

class UncaughtTest {
    @Test
    fun messageAddsTheCauseChainAsExpoObserveDoes() {
        val error = IllegalStateException("outer", IllegalArgumentException("middle", RuntimeException("root")))
        assertEquals(
            "java.lang.IllegalStateException: outer\n" +
                "Caused by: java.lang.IllegalArgumentException: middle\n" +
                "Caused by: java.lang.RuntimeException: root",
            Uncaught.message(error),
        )
    }

    @Test
    fun messageStopsAfterFiveCauses() {
        var error: Throwable = RuntimeException("0")
        for (i in 1..8) error = RuntimeException("$i", error)
        assertEquals(6, Uncaught.message(error).lines().size)
    }

    @Test
    fun stackIsOneFramePerLineThenTheCountLeftOut() {
        val error = RuntimeException("deep")
        error.stackTrace = Array(60) { StackTraceElement("dev.exact.App", "f$it", "App.kt", it + 1) }
        val lines = Uncaught.stack(error).lines()
        assertEquals("dev.exact.App.f0(App.kt:1)", lines.first())
        assertEquals(Uncaught.MAX_FRAMES + 1, lines.size)
        assertEquals("… +10 more frames", lines.last())
    }

    @Test
    fun thePreviousHandlerRunsOnceWhenRecordingFails() {
        val seen = mutableListOf<Pair<Thread, Throwable>>()
        // A recorder that throws stands in for the native call: calling Native in a unit test would fail its
        // class's initialization for every later test in this JVM that reaches it.
        Uncaught.loaded = true
        try {
            val error = RuntimeException("boom")
            Uncaught.handler({ thread, e -> seen += thread to e }) { _, _, _ -> throw UnsatisfiedLinkError() }
                .uncaughtException(Thread.currentThread(), error)
            assertEquals(1, seen.size)
            assertSame(Thread.currentThread(), seen[0].first)
            assertSame(error, seen[0].second)
        } finally {
            Uncaught.loaded = false
        }
    }
}
