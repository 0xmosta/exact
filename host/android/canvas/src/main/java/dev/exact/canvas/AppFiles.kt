package dev.exact.canvas

import android.os.ParcelFileDescriptor
import java.io.Closeable
import java.io.FileDescriptor
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.io.OutputStream

/**
 * A held directory inside `app:/data`, `app:/cache`, or `app:/tmp` opened relative to its app root
 * (`openat` with `O_NOFOLLOW | O_DIRECTORY`). Every file operation resolves strictly beneath this
 * descriptor so replacing an ancestor directory with a symbolic link cannot redirect later writes,
 * renames, or removals.
 */
interface AppDirectory : Closeable {
    /** Open regular file [name] inside this directory under one of [AppFiles]'s mode constants, or null on refusal. */
    fun open(name: String, mode: Int): ParcelFileDescriptor?
    /** Atomically rename [from] to [to] inside this directory, refusing a symbolic link or directory at [to]. */
    fun rename(from: String, to: String): Boolean
    /** Remove a non-directory entry [name] inside this directory without following links. */
    fun unlink(name: String): Boolean

    /** Open [name] inside this directory for writing (truncate or append), throwing [IOException] on refusal. */
    fun openOutput(name: String, append: Boolean = false): OutputStream {
        val mode = if (append) AppFiles.WRITE_APPEND else AppFiles.WRITE_TRUNCATE
        val pfd = open(name, mode) ?: throw IOException("cannot open $name")
        return ParcelFileDescriptor.AutoCloseOutputStream(pfd)
    }

    /** Write or append [bytes] to [name] inside this directory, throwing [IOException] on refusal. */
    fun write(name: String, bytes: ByteArray, append: Boolean = false) =
        openOutput(name, append).use { it.write(bytes) }
}

/** Descriptor-backed [AppDirectory] delegating directly to the native `openat`/`renameat`/`unlinkat` walk. */
internal class DescriptorDirectory(private val pfd: ParcelFileDescriptor) : AppDirectory {
    override fun open(name: String, mode: Int): ParcelFileDescriptor? = Native.openAtFd(pfd.fd, name, mode)
    override fun rename(from: String, to: String): Boolean = Native.renameAt(pfd.fd, from, to)
    override fun unlink(name: String): Boolean = Native.unlinkAt(pfd.fd, name)
    override fun close() = pfd.close()
}

/** Modes and path helpers for descriptor-relative `app:/` file operations. */
object AppFiles {
    const val READ = 0
    const val WRITE_TRUNCATE = 1
    const val WRITE_APPEND = 2
    const val READ_WRITE_TRUNCATE = 3
    const val READ_WRITE_CREATE_NEW = 4
    const val WRITE_CREATE_NEW = 5

    private val ROOTS = setOf("data", "cache", "tmp")

    /** Split a canonical `app:/<root>/…/<leaf>` path into `(parentAppDir, leafName)`, or null if invalid. */
    fun split(path: String): Pair<String, String>? {
        if (!path.startsWith("app:/") || path.endsWith("/")) return null
        val rest = path.removePrefix("app:/")
        val slash = rest.lastIndexOf('/')
        if (slash <= 0 || slash == rest.length - 1) return null
        val parent = rest.substring(0, slash)
        val leaf = rest.substring(slash + 1)
        val root = parent.substringBefore('/')
        if (root !in ROOTS || leaf.isEmpty() || leaf == "." || leaf == ".." || '\u0000' in leaf) return null
        return "app:/$parent" to leaf
    }

    /** Open the parent [AppDirectory] of an `app:/` file path and return `(parentDir, leafName)`, or null. */
    fun openParent(path: String, create: Boolean): Pair<AppDirectory, String>? {
        val (parent, leaf) = split(path) ?: return null
        val dir = try { Native.openAppDir(parent, create = create, replace = false) } catch (_: UnsatisfiedLinkError) { null }
            ?: return null
        return dir to leaf
    }

    /** Open an existing parent [AppDirectory] of an `app:/` file path without creating missing directories. */
    fun openParentExisting(path: String): Pair<AppDirectory, String>? = openParent(path, create = false)

    /** Byte size of an open regular file descriptor, via `fstat` / channel size. */
    fun size(pfd: ParcelFileDescriptor): Long {
        val stat = runCatching { pfd.statSize }.getOrDefault(-1L)
        if (stat >= 0L) return stat
        return runCatching { FileInputStream(pfd.fileDescriptor).channel.size() }.getOrDefault(0L)
    }

    /** Rewind an open seekable [FileDescriptor] to offset 0. */
    fun rewind(fd: FileDescriptor) {
        FileInputStream(fd).channel.position(0L)
    }

    /** An [OutputStream] writing to [pfd] whose [OutputStream.close] flushes without closing [pfd], so the
     * caller retains the descriptor to inspect the written file (`statSize`, EXIF, bounds) without reopening by path. */
    fun borrowedOutput(pfd: ParcelFileDescriptor): OutputStream {
        val stream = FileOutputStream(pfd.fileDescriptor)
        return object : OutputStream() {
            override fun write(b: Int) = stream.write(b)
            override fun write(b: ByteArray, off: Int, len: Int) = stream.write(b, off, len)
            override fun flush() = stream.flush()
            override fun close() = stream.flush()
        }
    }
}
