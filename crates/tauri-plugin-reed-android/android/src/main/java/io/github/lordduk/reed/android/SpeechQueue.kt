package io.github.lordduk.reed.android

/** Main-looper only. Binder carries a generation, never the book contents. */
internal class SpeechStarts {
  private var issued = 0L
  private var expected = 0L
  var pending: SpeechQueue? = null
    private set

  // A rejected background start must not replace a previously accepted request.
  fun launch(queue: SpeechQueue, issue: (Long) -> Unit) {
    val ticket = ++issued
    issue(ticket)
    expected = ticket
    pending = queue
  }

  fun take(ticket: Long): SpeechQueue? {
    if (ticket != expected) return null
    return pending.also { pending = null }
  }

  fun cancel() { pending = null }
}

/** Main-thread state. A speech callback must match both this book and this exact chunk. */
internal class SpeechQueue(
  val id: String,
  val title: String,
  val blocks: List<String>,
  start: Int,
  private val boundaries: List<Int>,
  var rate: Float,
  var voice: String,
) {
  var index = start
    private set
  var paused = false
    private set
  var resumeOnFocus = false
    private set
  var sleep = 0
    private set
  var deadline = 0L
    private set
  private var chapterEnd = blocks.size
  private var offset = 0
  private var end = 0
  private var revision = 0L
  private var active: String? = null

  init {
    require(index in blocks.indices && blocks.all { it.isNotBlank() })
    require(boundaries.indices.all { i ->
      boundaries[i] in blocks.indices && (i == 0 || boundaries[i - 1] < boundaries[i])
    })
  }

  fun setTimer(minutes: Int, now: Long) {
    require(minutes in listOf(-1, 0, 15, 30, 60))
    sleep = minutes
    deadline = if (minutes > 0) now + minutes * 60_000L else 0L
    updateChapterEnd()
  }

  private fun updateChapterEnd() {
    chapterEnd = if (sleep == -1) boundaries.firstOrNull { it > index } ?: blocks.size else blocks.size
  }

  fun expired(now: Long) = deadline != 0L && now >= deadline

  fun invalidate() { active = null }

  fun pause(transientLoss: Boolean = false) {
    invalidate()
    resumeOnFocus = transientLoss && (!paused || resumeOnFocus)
    paused = true
  }

  fun resume() {
    resumeOnFocus = false
    paused = false
  }

  fun step(delta: Int): Boolean {
    val next = index + delta
    if (next !in blocks.indices || next >= chapterEnd) return false
    invalidate()
    index = next
    if (delta < 0 && sleep == -1) updateChapterEnd()
    offset = 0
    return true
  }

  private fun chunkEnd(text: String, start: Int, limit: Int): Int {
    require(limit >= 2)
    val stop = minOf(start + limit, text.length)
    if (stop < text.length) {
      val safe = if (text[stop - 1].isHighSurrogate()) stop - 1 else stop
      // Search only the current chunk, even for megabyte paragraphs without punctuation.
      for (i in safe - 1 downTo start + limit / 2 + 1) {
        if (text[i] in "。！？.!? ") return i + 1
      }
      return safe
    }
    return stop
  }

  fun chunk(limit: Int): Pair<String, String> {
    check(!paused)
    val text = blocks[index]
    end = chunkEnd(text, offset, limit)
    val token = "$id:${++revision}"
    active = token
    return token to text.substring(offset, end)
  }

  // One speculative chunk only. Synthesis must never advance the audible cursor.
  fun peekAfterChunk(limit: Int): String? {
    if (active == null) return null
    val same = end < blocks[index].length
    val next = if (same) index else index + 1
    if (next >= chapterEnd) return null
    val text = blocks[next]
    val start = if (same) end else 0
    return text.substring(start, chunkEnd(text, start, limit))
  }

  enum class Result { STALE, MORE, END, ERROR }

  fun complete(token: String, success: Boolean): Result {
    if (active != token || paused) return Result.STALE
    invalidate()
    if (!success) return Result.ERROR
    offset = end
    if (offset < blocks[index].length) return Result.MORE
    return if (step(1)) Result.MORE else Result.END
  }
}
