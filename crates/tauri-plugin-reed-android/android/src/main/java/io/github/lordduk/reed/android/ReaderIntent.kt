package io.github.lordduk.reed.android

import android.content.Intent
import android.net.Uri
import android.os.Build

// Keep the overflow entry so Rust rejects an oversized selection atomically.
private const val MAX_INTENT_URIS = 101

internal fun extractReaderIntent(intent: Intent?): ReaderRequest? {
  if (intent == null || intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return null
  val action = intent.action ?: return null
  fun consume() {
    // Do not replay a share on rotation, on a shortcut or from the recents screen.
    intent.action = Intent.ACTION_MAIN
    intent.data = null
    intent.clipData = null
    intent.removeExtra(Intent.EXTRA_STREAM)
  }
  ReaderLaunch.destination(action)?.let { route ->
    consume()
    return ReaderRequest(route, emptyList())
  }
  val collected = linkedSetOf<String>()

  fun addIfContent(uri: Uri?) {
    if (uri == null || collected.size >= MAX_INTENT_URIS) return
    if (uri.scheme.equals("content", ignoreCase = true)) {
      collected.add(uri.normalizeScheme().toString())
    }
  }

  val normalizedAction = when (action) {
    Intent.ACTION_VIEW -> {
      addIfContent(intent.data)
      "view"
    }
    Intent.ACTION_SEND -> {
      val streamUri: Uri? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
      } else {
        @Suppress("DEPRECATION")
        intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)
      }
      addIfContent(streamUri)
      intent.clipData?.let { clip ->
        for (i in 0 until clip.itemCount) {
          addIfContent(clip.getItemAt(i)?.uri)
        }
      }
      "send"
    }
    Intent.ACTION_SEND_MULTIPLE -> {
      val streamUris: List<Uri>? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
      } else {
        @Suppress("DEPRECATION")
        intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM)
      }
      streamUris?.forEach { addIfContent(it) }
      intent.clipData?.let { clip ->
        for (i in 0 until clip.itemCount) {
          addIfContent(clip.getItemAt(i)?.uri)
        }
      }
      "send_multiple"
    }
    else -> return null
  }

  if (collected.isEmpty()) return null
  consume()
  return ReaderRequest(normalizedAction, collected.toList())
}
