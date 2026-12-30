package io.github.lordduk.reed.android

import java.io.FileOutputStream
import java.nio.file.Files

private class TestClip(val id: String, val text: String) : SpeechClip {
  var prepared = 0
  var starts = 0
  var pauses = 0
  var released = false
  var failStart = false
  override fun prepare() { check(!released); prepared++ }
  override fun start() {
    check(!released && prepared == 1)
    if (failStart) error("player unavailable")
    starts++
  }
  override fun pause() { check(!released); pauses++ }
  override fun release() { check(!released); released = true }
}

private class Harness {
  val clips = mutableListOf<TestClip>()
  val events = mutableListOf<Pair<String, Boolean>>()
  var cancelCount = 0
  var reject = false
  val output = SpeechPlayback(
    { id, text ->
      if (reject) error("synthesis not queued")
      check(clips.count { !it.released } < 2)
      TestClip(id, text).also { clips.add(it) }
    },
    { cancelCount++ },
    { id, success -> events.add(id to success) },
  )
  fun ready(clip: TestClip) {
    output.synthesized(clip.id, true)
    output.prepared(clip.id)
  }
}

private fun audibleProgressOnly() = with(Harness()) {
  output.speak("first", "one", "two")
  val one = clips.single()
  output.prepared(one.id)
  output.played(one.id)
  check(events.isEmpty() && one.starts == 0)
  output.synthesized(one.id, true)
  output.synthesized(one.id, true)
  check(one.prepared == 1 && one.starts == 0)
  output.prepared(one.id)
  val two = clips.last()
  ready(two)
  check(one.starts == 1 && two.text == "two" && two.starts == 0)
  output.played(two.id)
  check(events.isEmpty())
  output.played(one.id)
  output.failed(one.id)
  check(one.released && events == listOf("first" to true))
  output.speak("second", "two", null)
  check(two.starts == 1 && clips.size == 2)
  output.played(two.id)
  check(two.released && events.last() == ("second" to true))
}

private fun pauseResumeAndStaleCallbacks() = with(Harness()) {
  output.speak("first", "one", "two")
  val one = clips.single()
  ready(one)
  val warm = clips.last()
  output.pause()
  output.pause()
  output.played(one.id)
  ready(warm)
  check(events.isEmpty() && one.pauses == 1 && warm.released && warm.starts == 0)
  output.speak("resume", "one", "two")
  check(one.starts == 2 && !one.released && clips.size == 3)
  output.stop()
  clips.forEach {
    check(it.released)
    output.played(it.id)
    output.failed(it.id)
  }
  // Cancelling before audio is ready must not let the old callback start it.
  output.speak("early", "one", null)
  val cancelled = clips.last()
  output.pause()
  output.speak("replacement", "one", null)
  ready(cancelled)
  check(cancelled.released && cancelled.starts == 0 && events.isEmpty())
  val replacement = clips.last()
  ready(replacement)
  output.played(replacement.id)
  check(events == listOf("replacement" to true))
}

private fun failures() = with(Harness()) {
  output.speak("one", "a", "b")
  val a = clips.single()
  ready(a)
  val b = clips.last()
  output.failed(b.id)
  check(cancelCount == 1 && b.released && !a.released && events.isEmpty())
  output.synthesized(b.id, true)
  output.failed(b.id)
  check(b.prepared == 0 && cancelCount == 1)
  output.played(a.id)
  output.speak("two", "b", "c")
  val retry = clips.last()
  check(retry !== b && retry.text == "b")
  retry.failStart = true
  ready(retry)
  output.played(retry.id)
  check(retry.released && events == listOf("one" to true, "two" to false))
  output.speak("three", "c", null)
  val error = clips.last()
  output.synthesized(error.id, false)
  output.prepared(error.id)
  check(error.released && events.last() == ("three" to false))
  output.speak("four", "d", "e")
  val d = clips.last()
  reject = true
  ready(d)
  output.played(d.id)
  check(events.last() == ("four" to true))
  check(runCatching { output.speak("five", "e", null) }.isFailure)
  output.stop()
  check(clips.all { it.released })
}

private fun ephemeralFile() {
  val dir = Files.createTempDirectory("reed-speech").toFile()
  try {
    lateinit var writer: FileOutputStream
    openSpeechAudio(dir) { file ->
      writer = FileOutputStream(file)
      true
    }.use { reader ->
      writer.use {
        check(dir.listFiles()!!.isEmpty())
        it.write(byteArrayOf(11, 22, 33))
      }
      check(reader.readBytes().contentEquals(byteArrayOf(11, 22, 33)))
    }
    check(runCatching { openSpeechAudio(dir) { false } }.isFailure)
    check(runCatching { openSpeechAudio(dir) { error("rejected") } }.isFailure)
    check(dir.listFiles()!!.isEmpty())
  } finally {
    check(dir.delete())
  }
}

fun main() {
  audibleProgressOnly()
  pauseResumeAndStaleCallbacks()
  failures()
  // Android follows POSIX unlink semantics. The Windows JVM holds open files.
  if (java.io.File.separatorChar == '/') ephemeralFile()
  println("Speech playback checks passed")
}
