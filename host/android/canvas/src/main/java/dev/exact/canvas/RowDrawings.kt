package dev.exact.canvas

import android.graphics.RenderNode
import java.nio.IntBuffer
import java.util.WeakHashMap

/** Run [block] inside an Android systrace section only when systrace is active. */
internal inline fun <T> traceSection(name: String, block: () -> T): T {
    val enabled = android.os.Trace.isEnabled()
    if (enabled) android.os.Trace.beginSection(name)
    return try {
        block()
    } finally {
        if (enabled) android.os.Trace.endSection()
    }
}

/** Bulk-copy [len] ints starting at [from] without per-word IntBuffer calls. */
internal fun IntBuffer.copyRange(from: Int, len: Int): IntArray {
    val out = IntArray(len)
    if (len == 0) return out
    if (hasArray()) {
        System.arraycopy(array(), arrayOffset() + from, out, 0, len)
    } else {
        val dup = duplicate()
        dup.position(from)
        dup.get(out, 0, len)
    }
    return out
}

/** HWUI may discard the display list of a row that leaves the frame during a reorder lift.
 * The row's next draw can name the same node without sending its commands again. */
internal class RowDrawings(private val player: () -> Player) {
    private val commands = WeakHashMap<RenderNode, IntArray>()

    /** Copy the body while its stream is live. The worker can replay the same copy. */
    fun save(node: RenderNode, stream: IntBuffer, from: Int, to: Int): IntArray =
        stream.copyRange(from, to - from).also { commands[node] = it }

    fun record(node: RenderNode, stream: IntBuffer, from: Int, to: Int, player: Player) {
        save(node, stream, from, to)
        val canvas = node.beginRecording()
        try { player.replay(canvas, stream, from, to, into = node) } finally { node.endRecording() }
    }

    fun drawn(node: RenderNode): RenderNode {
        if (!node.hasDisplayList()) commands[node]?.let { words ->
            // A row can be requested from inside another player's replay.
            val canvas = node.beginRecording()
            try { player().replay(canvas, IntBuffer.wrap(words), 0, words.size, into = node) }
            finally { node.endRecording() }
        }
        return node
    }
}
