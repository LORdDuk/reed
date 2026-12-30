package io.github.lordduk.reed.android

interface ReaderIntentHost {
  val readerRequests: ReaderRequests
}

internal data class ReaderRequest(val action: String, val uris: List<String>)

// Stored in the Activity's ViewModel until the WebView drains it. Never keep
// an Activity or a native Intent (including its grants) in the queue.
class ReaderRequests {
  private val pending = mutableListOf<ReaderRequest>()
  private var uriCount = 0
  private var overflow = false

  internal fun add(request: ReaderRequest) {
    // Bound cold-start bursts and reject whole requests, never truncate a
    // share or turn a group of VIEWs into one multi-file import.
    if (pending.size >= 128 || uriCount + request.uris.size > 256 ||
      request.uris.any { it.length > 4096 }) {
      overflow = true
      return
    }
    pending.add(request)
    uriCount += request.uris.size
  }

  internal fun drain(): Pair<List<ReaderRequest>, Boolean> {
    val batch = pending.toList() to overflow
    pending.clear()
    uriCount = 0
    overflow = false
    return batch
  }
}
