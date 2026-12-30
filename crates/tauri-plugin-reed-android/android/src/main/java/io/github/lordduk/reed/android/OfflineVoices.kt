package io.github.lordduk.reed.android

import java.util.Locale

/** The caller supplies only installed, offline candidates. Some engines list
 * voices which they then refuse to activate, even their own default. */
internal fun <T> selectOfflineVoice(
  available: List<T>,
  preferred: String,
  default: String?,
  name: (T) -> String,
  locale: (T) -> Locale,
  select: (T) -> Boolean,
  embedded: () -> Boolean,
): Boolean {
  val ordered = available.distinctBy(name).sortedBy {
    when {
      name(it) == preferred -> 0
      name(it) == default -> 1
      locale(it) == Locale.SIMPLIFIED_CHINESE -> 2
      locale(it).language == "zh" -> 3
      else -> 4
    }
  }
  return ordered.any { try { select(it) } catch (_: Exception) { false } } || embedded()
}
