package dev.exact.canvas

/**
 * The process's default uncaught exception handler, in front of the one before it, as `expo-observe`'s
 * `JvmCrashHandler` is: the launch parts record the exception (`journal::uncaught`), then the previous handler shows
 * the system's crash dialog and ends the process.
 */
internal object Uncaught {
    private val installed = java.util.concurrent.atomic.AtomicBoolean(false)

    /** Set once the library is loaded: before it, no launch part has run, and loading it here could fail too. */
    @Volatile var loaded = false

    /** The frames sent, as `expo-observe` sends. */
    const val MAX_FRAMES = 50

    fun install() {
        if (installed.compareAndSet(false, true)) Thread.setDefaultUncaughtExceptionHandler(handler(Thread.getDefaultUncaughtExceptionHandler()))
    }

    fun handler(
        previous: Thread.UncaughtExceptionHandler?,
        record: (String, String, String) -> Unit = { type, message, stack -> Native.uncaught(type, message, stack) },
    ) = Thread.UncaughtExceptionHandler { thread, error ->
        try {
            if (loaded) record(error.javaClass.name, message(error), stack(error))
        } catch (_: Throwable) {
            // Nothing here may keep the previous handler from running.
        } finally {
            previous?.uncaughtException(thread, error)
        }
    }

    /** `Throwable.toString()` and up to five `Caused by:` lines, as `expo-observe` writes the message. */
    fun message(error: Throwable): String = buildString {
        append(error)
        var cause = error.cause
        var depth = 0
        while (cause != null && depth < 5) {
            append("\nCaused by: ").append(cause)
            cause = cause.cause
            depth++
        }
    }

    /** One `StackTraceElement` per line, then how many more past [MAX_FRAMES]. */
    fun stack(error: Throwable): String {
        val frames = error.stackTrace
        val lines = frames.take(MAX_FRAMES).map { it.toString() }
        return (if (frames.size > MAX_FRAMES) lines + "… +${frames.size - MAX_FRAMES} more frames" else lines).joinToString("\n")
    }
}
