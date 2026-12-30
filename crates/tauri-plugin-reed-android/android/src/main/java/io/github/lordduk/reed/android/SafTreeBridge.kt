package io.github.lordduk.reed.android

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import androidx.documentfile.provider.DocumentFile
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import java.util.Locale

object SafTreeBridge {
  private const val MAX_DEPTH = 12
  private const val MAX_ENTRIES = 2000
  private const val MAX_SCANNED = 20000
  private fun unsafeControl(c: Char) = c.isISOControl() || c == '\u00ad' || c == '\u061c' ||
    c in '\u200b'..'\u200f' || c in '\u2028'..'\u202e' || c in '\u2060'..'\u206f' || c == '\ufeff'

  fun literalName(value: String?): String? = value?.takeIf { name ->
    name.length in 1..512 && name.isNotBlank() && name.none(::unsafeControl) &&
      '/' !in name && '\\' !in name && name != "." && name != ".."
  }

  private val EXTENSIONS = setOf(
    "md", "markdown", "mdown", "mkd", "mdx", "txt", "log", "csv", "tsv", "html", "htm",
    "docx", "xlsx", "pptx", "epub", "mobi", "azw3", "pdf", "cbz",
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "avif",
  )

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
    val displayName = literalName(root.name)?.trim() ?: "SAF 书架"
    val entries = JSArray()
    val visited = mutableSetOf<String>()
    var count = 0
    var scanned = 0
    var complete = true
    val projection = arrayOf(
      Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
      Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED,
    )

    // DocumentFile.listFiles() can silently turn a provider failure into an empty list.
    // A partial listing must never serve as proof of deletion.
    fun walk(parentId: String, relPrefix: String, depth: Int) {
      if (depth > MAX_DEPTH || !visited.add(parentId)) {
        complete = false
        return
      }
      val children = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentId)
      val cursor = activity.contentResolver.query(children, projection, null, null, null)
      if (cursor == null) {
        complete = false
        return
      }
      cursor.use { rows ->
        if (rows.extras?.getBoolean(DocumentsContract.EXTRA_LOADING, false) == true ||
          rows.extras?.containsKey(DocumentsContract.EXTRA_ERROR) == true) complete = false
        val idColumn = rows.getColumnIndexOrThrow(Document.COLUMN_DOCUMENT_ID)
        val nameColumn = rows.getColumnIndexOrThrow(Document.COLUMN_DISPLAY_NAME)
        val mimeColumn = rows.getColumnIndexOrThrow(Document.COLUMN_MIME_TYPE)
        val sizeColumn = rows.getColumnIndex(Document.COLUMN_SIZE)
        val modifiedColumn = rows.getColumnIndex(Document.COLUMN_LAST_MODIFIED)
        while (rows.moveToNext()) {
          if (++scanned > MAX_SCANNED || count >= MAX_ENTRIES) {
            complete = false
            return
          }
          val id = rows.getString(idColumn)
          val name = rows.getString(nameColumn)
          val mime = rows.getString(mimeColumn)
          if (id.isNullOrBlank() || name.isNullOrBlank() || mime.isNullOrBlank() ||
            literalName(name) == null || name.toByteArray().size > 255 || name.endsWith(' ') ||
            name.endsWith('.') || name.any { it in ":*?\"<>|" } || id.length > 4096) {
            complete = false
            continue
          }
          val lower = name.lowercase(Locale.ROOT)
          val rel = if (relPrefix.isEmpty()) name else "$relPrefix/$name"
          if (rel.toByteArray().size > 3072) {
            complete = false
            continue
          }
          if (mime == Document.MIME_TYPE_DIR) {
            if (lower in IGNORED_DIRS || (name.startsWith(".") && lower != ".reed")) continue
            try {
              walk(id, rel, depth + 1)
            } catch (ex: Exception) {
              // A revoked subtree, a missing child or a broken provider cursor
              // must not discard its siblings. The root still reports hard errors.
              if (ex is android.os.OperationCanceledException ||
                ex is InterruptedException || Thread.currentThread().isInterrupted) throw ex
              complete = false
            }
            continue
          }
          if (name.startsWith(".")) continue
          val ext = lower.substringAfterLast('.', "")
          val lowerPrefix = relPrefix.lowercase(Locale.ROOT)
          if (lowerPrefix == ".reed/annotations") {
            if (ext != "json") continue
          } else if (lowerPrefix == ".reed" || lowerPrefix.startsWith(".reed/") || ext !in EXTENSIONS) continue
          val child = DocumentsContract.buildDocumentUriUsingTree(treeUri, id)
          entries.put(JSObject().apply {
            put("uri", child.toString())
            put("relativePath", rel)
            // Unknown length and a genuinely empty file are distinct.
            if (sizeColumn >= 0 && !rows.isNull(sizeColumn)) {
              val size = rows.getLong(sizeColumn)
              if (size >= 0L) put("size", size)
            }
            put("lastModified", if (modifiedColumn >= 0 && !rows.isNull(modifiedColumn)) rows.getLong(modifiedColumn).coerceAtLeast(0L) else 0L)
          })
          count += 1
        }
      }
    }

    walk(DocumentsContract.getTreeDocumentId(treeUri), "", 0)

    return JSObject().apply {
      put("treeUri", treeUri.toString())
      put("displayName", displayName)
      put("entries", entries)
      put("complete", complete)
    }
  }
}
