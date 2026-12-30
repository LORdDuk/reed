package io.github.lordduk.reed.android

import android.content.Context
import android.os.SystemClock
import android.view.ActionMode
import android.view.View
import android.view.inputmethod.InputMethodManager

/**
 * Main-thread coordination only. WebView still owns the range, handles and clipboard.
 * hide() expires on its own if the reader stops sending visibility updates.
 */
internal class ReaderSelectionMode(private val context: Context, private val webView: () -> View?) {
  private var mode: ActionMode? = null
  private var hidden = false
  private var requestedUntil = 0L

  fun started(next: ActionMode, fromWebView: Boolean) {
    if (next.type != ActionMode.TYPE_FLOATING || !fromWebView) return
    if (mode !== next) {
      restore()
      mode = next
    }
    // The selectionchange callback and Activity notification can arrive in either order.
    val remaining = requestedUntil - SystemClock.elapsedRealtime()
    if (isEditor(next)) update(false)
    else if (remaining > 0L) suppress(next, remaining)
  }

  fun finished(previous: ActionMode) {
    if (mode !== previous) return
    mode = null
    hidden = false
    requestedUntil = 0L
  }

  fun update(visible: Boolean): Boolean {
    if (!visible) {
      requestedUntil = 0L
      restore()
      return false
    }
    val current = mode
    if (current != null && isEditor(current)) {
      update(false)
      error("Editing toolbar belongs to Android")
    }
    val duration = 2500L
    requestedUntil = SystemClock.elapsedRealtime() + duration
    if (current == null) return false
    if (!suppress(current, duration)) {
      requestedUntil = 0L
      error("Cannot hide the Android selection toolbar")
    }
    return true
  }

  fun dispose() {
    update(false)
    mode = null
  }

  private fun isEditor(current: ActionMode): Boolean {
    // Chromium uses its own menu IDs on some WebView builds. Protect edit menus
    // even when a reader selection just requested suppression for another range.
    val view = webView()
    val ime = context.getSystemService(InputMethodManager::class.java)
    if (view != null && ime != null && ime.isActive(view) && ime.isAcceptingText) return true
    val menu = current.menu
    for (index in 0 until menu.size()) {
      val item = menu.getItem(index)
      if (!item.isVisible) continue
      if (item.itemId == android.R.id.cut || item.itemId == android.R.id.paste ||
        item.alphabeticShortcut.lowercaseChar() in "xv") return true
      val title = item.title?.toString()?.trim()
      if (title == context.getString(android.R.string.cut) ||
        title == context.getString(android.R.string.paste)) return true
      val key = runCatching { context.resources.getResourceEntryName(item.itemId) }.getOrNull()
      if (key?.split('_')?.any { it.equals("cut", true) || it.equals("paste", true) } == true) return true
    }
    return false
  }

  private fun suppress(current: ActionMode, duration: Long): Boolean {
    hidden = runCatching { current.hide(duration) }.isSuccess
    return hidden
  }

  private fun restore() {
    if (hidden) runCatching { mode?.hide(0L) }
    hidden = false
  }
}
