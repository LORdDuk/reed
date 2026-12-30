package io.github.lordduk.reed.android

/** No file names, content URIs or user-controlled route parameters in launcher intents. */
object ReaderLaunch {
  const val CONTINUE = "io.github.lordduk.reed.action.CONTINUE"

  fun destination(action: String?): String? = when (action) {
    "io.github.lordduk.reed.action.SHELF" -> "shelf"
    "io.github.lordduk.reed.action.RECENT" -> "recent"
    "io.github.lordduk.reed.action.ANNOTATIONS" -> "annotations"
    CONTINUE -> "continue"
    else -> null
  }
}
