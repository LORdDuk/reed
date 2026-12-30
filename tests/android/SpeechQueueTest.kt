package io.github.lordduk.reed.android

// JVM-only regression checks, no Android SDK, emulator or installed voice required.
private fun chapter(id: String = "one") = SpeechQueue(
  id, "书名", listOf("章一", "😀第一段", "章二", "末段"), 0, listOf(0, 2), 1f, "",
)

fun main() {
  val q = chapter()
  val old = q.chunk(8).first
  q.pause()
  check(q.complete(old, true) == SpeechQueue.Result.STALE)
  check(q.step(1) && q.paused && q.index == 1)
  q.resume()
  val (token, text) = q.chunk(2)
  check(text == "😀")
  check(q.peekAfterChunk(2) == "第一" && q.index == 1)
  check(q.complete(token, true) == SpeechQueue.Result.MORE && q.index == 1)
  check(q.complete(token, true) == SpeechQueue.Result.STALE)
  val (next, remainder) = q.chunk(8)
  check(remainder == "第一段")
  check(q.step(-1) && !q.step(-1))
  check(q.complete(next, false) == SpeechQueue.Result.STALE)
  check(q.index == 0)

  val other = chapter("other")
  val current = other.chunk(100).first
  check(other.complete(old, true) == SpeechQueue.Result.STALE)
  check(other.complete(current, false) == SpeechQueue.Result.ERROR)
  val stopped = other.chunk(100).first
  other.invalidate()
  check(other.complete(stopped, true) == SpeechQueue.Result.STALE)

  for (minutes in listOf(15, 30, 60)) {
    q.setTimer(minutes, 1000L)
    val due = 1000L + minutes * 60_000L
    check(!q.expired(due - 1) && q.expired(due))
    q.setTimer(0, 1500L)
    check(!q.expired(due) && q.deadline == 0L)
  }
  q.setTimer(-1, 0L)
  val peek = q.chunk(100).first
  check(q.peekAfterChunk(100) == "😀第一段" && q.index == 0)
  check(q.complete(peek, true) == SpeechQueue.Result.MORE)
  val last = q.chunk(100).first
  check(q.peekAfterChunk(100) == null)
  check(q.complete(last, true) == SpeechQueue.Result.END && q.index == 1)
  q.setTimer(0, 10L)
  check(q.step(1))
  q.setTimer(-1, 10L)
  check(q.step(1))
  check(q.complete(q.chunk(100).first, true) == SpeechQueue.Result.END && q.index == 3)
  // Crossing back from chapter two must reset "end of chapter" to chapter one.
  check(q.step(-1) && q.step(-1) && q.index == 1)
  check(!q.step(1))
  check(q.complete(q.chunk(100).first, true) == SpeechQueue.Result.END)

  val slow = SpeechQueue("slow", "测试", listOf("1234567890".repeat(180)), 0, emptyList(), 0.5f, "")
  repeat(3) { i ->
    val (id, part) = slow.chunk(600)
    check(part.length == 600)
    check(slow.complete(id, true) == if (i == 2) SpeechQueue.Result.END else SpeechQueue.Result.MORE)
  }
  val long = SpeechQueue("long", "朗读", listOf("测".repeat(119) + "😀" + "甲".repeat(260), "末段"), 0, emptyList(), 1f, "")
  var (partId, spoken) = long.chunk(120)
  check(spoken.length == 119)
  val reconstructed = StringBuilder(spoken)
  while (true) {
    val preview = long.peekAfterChunk(120)
    if (long.complete(partId, true) == SpeechQueue.Result.END) {
      check(preview == null)
      break
    }
    val nextChunk = long.chunk(120)
    partId = nextChunk.first
    spoken = nextChunk.second
    check(preview == spoken)
    reconstructed.append(spoken)
  }
  check(reconstructed.toString() == long.blocks.joinToString(""))
  q.pause(transientLoss = true)
  q.pause(transientLoss = true)
  check(q.paused && q.resumeOnFocus)
  q.resume()
  check(!q.paused && !q.resumeOnFocus)
  q.pause(transientLoss = true)
  q.pause() // Manual pause or permanent loss cancels automatic resume.
  q.pause(transientLoss = true)
  check(q.paused && !q.resumeOnFocus)

  val starts = SpeechStarts()
  var first = -1L
  var second = -1L
  starts.launch(q) { first = it }
  check(runCatching { starts.launch(other) { error("background start denied") } }.isFailure)
  check(starts.pending === q)
  starts.launch(other) { second = it }
  check(starts.take(first) == null && starts.pending === other)
  check(starts.take(second) === other && starts.take(second) == null)
  starts.launch(q) { first = it }
  starts.cancel()
  starts.launch(q) { second = it } // even a reused session id cannot accept the stale start
  check(starts.take(first) == null && starts.pending === q)
  starts.cancel()
  check(starts.take(second) == null && starts.pending == null)
  println("SpeechQueue tests passed")
}
