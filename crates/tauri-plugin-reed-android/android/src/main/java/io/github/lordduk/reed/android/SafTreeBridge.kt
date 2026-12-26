package io.github.lordduk.reed.android

import android.app.Activity
import android.content.Intent
import android.net.Uri
import androidx.documentfile.provider.DocumentFile
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import java.util.Locale

object SafTreeBridge {
  private const val MAX_DEPTH = 12
  private const val MAX_ENTRIES = 2000

  private val IGNORED_DIRS = setOf(
    ".git",
    "node_modules",
    "target",
    ".svn",
    ".hg",
    "__pycache__",
  )

  fun buildPickDirectoryIntent(): Intent {
    return Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
      addFlags(
        Intent.FLAG_GRANT_READ_URI_PERMISSION or
          Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION or
          Intent.FLAG_GRANT_PREFIX_URI_PERMISSION,
      )
    }
  }

  fun takeReadPermission(activity: Activity, treeUri: Uri) {
    try {
      activity.contentResolver.takePersistableUriPermission(
        treeUri,
        Intent.FLAG_GRANT_READ_URI_PERMISSION,
      )
    } catch (_: SecurityException) {
      // Some providers return non-persistable read grants; continue best-effort.
    } catch (_: IllegalArgumentException) {
      // Ignore unsupported persist flags.
    }
  }

  fun enumerateTree(activity: Activity, treeUri: Uri): JSObject {
    val root = DocumentFile.fromTreeUri(activity, treeUri)
      ?: throw IllegalArgumentException("无法访问所选文件夹。")
    val displayName = root.name?.trim().takeUnless { it.isNullOrEmpty() } ?: "SAF 书架"
    val entries = JSArray()
    val visited = mutableSetOf<String>()
    var count = 0

    fun walk(dir: DocumentFile, relPrefix: String, depth: Int) {
      if (depth > MAX_DEPTH || count >= MAX_ENTRIES) return
      val dirKey = dir.uri.toString()
      if (!visited.add(dirKey)) return
      val children = try {
        dir.listFiles()
      } catch (_: Exception) {
        return
      }
      for (child in children) {
        if (count >= MAX_ENTRIES) break
        val name = child.name?.trim() ?: continue
        if (name.isEmpty() || name == "." || name == "..") continue
        val lower = name.lowercase(Locale.ROOT)
        val rel = if (relPrefix.isEmpty()) name else "$relPrefix/$name"
        if (child.isDirectory) {
          if (IGNORED_DIRS.contains(lower)) continue
          if (name.startsWith(".") && lower != ".reed") continue
          walk(child, rel, depth + 1)
        } else if (child.isFile) {
          if (name.startsWith(".")) continue
          val obj = JSObject().apply {
            put("uri", child.uri.toString())
            put("relativePath", rel)
            put("size", child.length().coerceAtLeast(0L))
            put("lastModified", child.lastModified().coerceAtLeast(0L))
          }
          entries.put(obj)
          count += 1
        }
      }
    }

    walk(root, "", 0)

    return JSObject().apply {
      put("treeUri", treeUri.toString())
      put("displayName", displayName)
      put("entries", entries)
    }
  }
}
