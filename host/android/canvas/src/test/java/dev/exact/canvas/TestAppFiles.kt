package dev.exact.canvas

import android.os.ParcelFileDescriptor
import java.io.File
import java.nio.file.LinkOption
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption

/**
 * JVM/Robolectric stand-in for the native `openat`-backed [AppDirectory] and `Native.openApp*` entry points.
 * Compiled into unit tests only (never shipped in an APK); real Android builds execute `host/painted/src/picker_unix.rs`.
 */
object TestAppFiles {
    private val ROOTS = setOf("data", "cache", "tmp")

    /** Resolve an `app:/` path beneath [root], verifying no component beneath [root] is a symbolic link. */
    fun resolveChecked(root: File, path: String, createDirs: Boolean, expectDir: Boolean = false): File? {
        if (!path.startsWith("app:/")) return null
        val rest = path.removePrefix("app:/").trimEnd('/')
        val parts = rest.split('/')
        if (parts.isEmpty() || parts[0] !in ROOTS) return null
        if (parts.drop(1).any { it.isEmpty() || it == "." || it == ".." || '\u0000' in it }) return null
        if (!expectDir && parts.size < 2) return null
        var cur = File(root, parts[0])
        if (java.nio.file.Files.isSymbolicLink(cur.toPath())) return null
        if (!cur.exists()) {
            if (!createDirs) return if (expectDir) null else parts.drop(1).fold(cur) { acc, p -> File(acc, p) }
            if (!cur.mkdirs() && !cur.isDirectory) return null
        } else if (!cur.isDirectory) {
            return null
        }
        val last = parts.size - 1
        for (i in 1 until parts.size) {
            cur = File(cur, parts[i])
            val p = cur.toPath()
            if (java.nio.file.Files.isSymbolicLink(p)) return null
            val needDir = expectDir || i < last
            if (java.nio.file.Files.exists(p, LinkOption.NOFOLLOW_LINKS)) {
                if (needDir && !java.nio.file.Files.isDirectory(p, LinkOption.NOFOLLOW_LINKS)) return null
                if (!needDir && java.nio.file.Files.isDirectory(p, LinkOption.NOFOLLOW_LINKS)) return null
            } else if (needDir) {
                if (!createDirs) return if (expectDir) null else parts.drop(i + 1).fold(cur) { acc, seg -> File(acc, seg) }
                if (!cur.mkdir()) return null
            }
        }
        return cur
    }

    /** Wrap an existing directory [dir] as a symlink-checked [AppDirectory] for Robolectric tests. */
    fun directory(dir: File): AppDirectory = LocalDirectory(dir)

    fun openAppDir(root: File, path: String, create: Boolean, replace: Boolean): AppDirectory? {
        if (replace) {
            val (parentPath, leaf) = AppFiles.split(path) ?: return null
            val parent = resolveChecked(root, parentPath, createDirs = true, expectDir = true) ?: return null
            val target = File(parent, leaf)
            val p = target.toPath()
            if (java.nio.file.Files.exists(p, LinkOption.NOFOLLOW_LINKS)) {
                if (java.nio.file.Files.isSymbolicLink(p) || !java.nio.file.Files.isDirectory(p, LinkOption.NOFOLLOW_LINKS)) return null
                Files.removeTree(target)
            }
            if (!target.mkdir()) return null
            return LocalDirectory(target)
        }
        val dir = resolveChecked(root, path, createDirs = create, expectDir = true) ?: return null
        if (!java.nio.file.Files.isDirectory(dir.toPath(), LinkOption.NOFOLLOW_LINKS)) return null
        return LocalDirectory(dir)
    }

    fun openAppWrite(root: File, path: String, mode: Int): ParcelFileDescriptor? {
        val (parentPath, leaf) = AppFiles.split(path) ?: return null
        val dir = openAppDir(root, parentPath, create = true, replace = false) ?: return null
        return dir.use { it.open(leaf, mode) }
    }

    fun openAppRead(root: File, path: String): ParcelFileDescriptor? {
        val (parentPath, leaf) = AppFiles.split(path) ?: return null
        val dir = openAppDir(root, parentPath, create = false, replace = false) ?: return null
        return dir.use { it.open(leaf, AppFiles.READ) }
    }

    fun removeAppTree(root: File, path: String): Boolean {
        val (parentPath, leaf) = AppFiles.split(path) ?: return false
        val parent = resolveChecked(root, parentPath, createDirs = false, expectDir = true) ?: return !File(root, path.removePrefix("app:/")).exists()
        val target = File(parent, leaf)
        if (!java.nio.file.Files.exists(target.toPath(), LinkOption.NOFOLLOW_LINKS)) return true
        Files.removeTree(target)
        return !java.nio.file.Files.exists(target.toPath(), LinkOption.NOFOLLOW_LINKS)
    }

    /** A JVM directory stand-in for Robolectric unit tests; call [trackMoved] after renaming the backing directory
     * to simulate a kernel directory descriptor staying pinned to its moved inode. */
    class LocalDirectory(private var dir: File) : AppDirectory {
        private var closed = false
        private fun validName(name: String) =
            !closed && name.isNotEmpty() && name != "." && name != ".." && '/' !in name && '\\' !in name && '\u0000' !in name

        /** Redirect this handle to [moved] when a test renames the directory out from under its path,
         * matching how a kernel `dirfd` stays pinned to the moved directory inode. */
        fun trackMoved(moved: File) { dir = moved }

        override fun open(name: String, mode: Int): ParcelFileDescriptor? {
            if (!validName(name)) return null
            val target = File(dir, name)
            val p = target.toPath()
            if (java.nio.file.Files.isSymbolicLink(p)) return null
            if (java.nio.file.Files.exists(p, LinkOption.NOFOLLOW_LINKS) &&
                !java.nio.file.Files.isRegularFile(p, LinkOption.NOFOLLOW_LINKS)) return null
            return try {
                when (mode) {
                    AppFiles.READ -> {
                        if (!java.nio.file.Files.isRegularFile(p, LinkOption.NOFOLLOW_LINKS)) return null
                        ParcelFileDescriptor.open(target, ParcelFileDescriptor.MODE_READ_ONLY)
                    }
                    AppFiles.WRITE_TRUNCATE -> {
                        java.nio.file.Files.newByteChannel(p, StandardOpenOption.CREATE, StandardOpenOption.WRITE,
                            StandardOpenOption.TRUNCATE_EXISTING, LinkOption.NOFOLLOW_LINKS).close()
                        ParcelFileDescriptor.open(target, ParcelFileDescriptor.MODE_WRITE_ONLY or ParcelFileDescriptor.MODE_TRUNCATE)
                    }
                    AppFiles.WRITE_APPEND -> {
                        java.nio.file.Files.newByteChannel(p, StandardOpenOption.CREATE, StandardOpenOption.WRITE,
                            LinkOption.NOFOLLOW_LINKS).close()
                        ParcelFileDescriptor.open(target, ParcelFileDescriptor.MODE_WRITE_ONLY or ParcelFileDescriptor.MODE_APPEND)
                    }
                    AppFiles.READ_WRITE_TRUNCATE -> {
                        java.nio.file.Files.newByteChannel(p, StandardOpenOption.CREATE, StandardOpenOption.READ,
                            StandardOpenOption.WRITE, StandardOpenOption.TRUNCATE_EXISTING, LinkOption.NOFOLLOW_LINKS).close()
                        ParcelFileDescriptor.open(target, ParcelFileDescriptor.MODE_READ_WRITE or ParcelFileDescriptor.MODE_TRUNCATE)
                    }
                    AppFiles.READ_WRITE_CREATE_NEW -> {
                        java.nio.file.Files.newByteChannel(p, StandardOpenOption.CREATE_NEW, StandardOpenOption.READ,
                            StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS).close()
                        ParcelFileDescriptor.open(target, ParcelFileDescriptor.MODE_READ_WRITE)
                    }
                    AppFiles.WRITE_CREATE_NEW -> {
                        java.nio.file.Files.newByteChannel(p, StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE,
                            LinkOption.NOFOLLOW_LINKS).close()
                        ParcelFileDescriptor.open(target, ParcelFileDescriptor.MODE_WRITE_ONLY)
                    }
                    else -> null
                }
            } catch (_: Exception) { null }
        }

        override fun rename(from: String, to: String): Boolean {
            if (!validName(from) || !validName(to)) return false
            val src = File(dir, from).toPath()
            val dst = File(dir, to).toPath()
            if (java.nio.file.Files.isSymbolicLink(dst)) return false
            if (java.nio.file.Files.exists(dst, LinkOption.NOFOLLOW_LINKS) &&
                !java.nio.file.Files.isRegularFile(dst, LinkOption.NOFOLLOW_LINKS)) return false
            return try {
                java.nio.file.Files.move(src, dst, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
                true
            } catch (_: Exception) { false }
        }

        override fun unlink(name: String): Boolean {
            if (!validName(name)) return false
            val target = File(dir, name).toPath()
            if (java.nio.file.Files.isDirectory(target, LinkOption.NOFOLLOW_LINKS)) return false
            return try { java.nio.file.Files.deleteIfExists(target) } catch (_: Exception) { false }
        }

        override fun close() { closed = true }
    }
}
