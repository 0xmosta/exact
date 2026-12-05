package dev.exact.canvas

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

/**
 * The exit reasons Android kept for the app's earlier processes ([ApplicationExitInfo], API 30), told to the launch
 * parts once they have run, when one asks: Observe reports a native crash outside Rust from them
 * (`modules/observe/android/exits.rs`).
 */
internal object Exits {
    /** As many as Observe remembers of the app's processes (`exits.rs`, `PROCESSES`). */
    private const val MAX = 16

    /** On a thread of its own: the system's answer is a Binder call, which launch does not wait for. The thread
     * waits for the launch parts, and asks only when one of them reads the answer, as Observe does. */
    fun report(app: Context) {
        if (android.os.Build.VERSION.SDK_INT < 30) return
        Thread({
            try {
                if (!Native.exitsWanted()) return@Thread
                val manager = app.getSystemService(ActivityManager::class.java) ?: return@Thread
                Native.exits(json(manager.getHistoricalProcessExitReasons(null, 0, MAX)))
            } catch (e: Exception) {
                android.util.Log.w("exact", "exit reasons: not read", e)
            }
        }, "exact-exits").start()
    }

    fun json(exits: List<ApplicationExitInfo>): String = JSONObject().put("exits", JSONArray(exits.map {
        JSONObject().put("pid", it.pid).put("timestamp", it.timestamp).put("reason", it.reason)
            .put("status", it.status).put("processName", it.processName)
    })).toString()
}
