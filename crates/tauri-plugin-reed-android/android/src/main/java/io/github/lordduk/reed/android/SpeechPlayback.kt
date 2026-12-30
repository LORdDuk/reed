package io.github.lordduk.reed.android

import java.io.File
import java.io.FileInputStream

// TextToSpeech hands an open file descriptor to the synthesizer before its
// File overload returns. Keep an independent reader and unlink the cache name
// immediately. No book title, text or persistent audio file is needed.
internal fun openSpeechAudio(cache: File, enqueue: (File) -> Boolean): FileInputStream {
  val file = File.createTempFile("speech-", ".wav", cache)
  var reader: FileInputStream? = null
  try {
    reader = FileInputStream(file)
    check(enqueue(file)) { "Speech synthesis was rejected" }
    check(file.delete()) { "Cannot unlink speech audio" }
    return reader
  } catch (error: Throwable) {
    reader?.close()
    file.delete()
    throw error
  }
}

/** A clip is synthesized first, prepared asynchronously, then played by Reed. */
internal interface SpeechClip {
  fun prepare()
  fun start()
  fun pause()
  fun release()
}

/**
 * Main looper only. Synthesis callbacks use clip IDs, while the reader waits
 * for an audible chunk token. A pause can resume the very same player with a
 * new token. At most one additional clip may be warming up.
 */
internal class SpeechPlayback(
  private val render: (String, String) -> SpeechClip,
  private val cancelSynthesis: () -> Unit,
  private val complete: (String, Boolean) -> Unit,
) {
  private enum class Phase { SYNTHESIZING, PREPARING, READY, PLAYING }
  private class Part(val id: String, val text: String, val clip: SpeechClip) {
    var phase = Phase.SYNTHESIZING
  }

  private var serial = 0L
  private var current: Part? = null
  private var ahead: Part? = null
  private var token: String? = null
  private var following: String? = null

  private fun create(text: String): Part {
    val id = "reed-${++serial}"
    return Part(id, text, render(id, text))
  }

  fun speak(id: String, text: String, preview: String?) {
    check(token == null)
    if (current == null) {
      current = ahead
      ahead = null
    }
    if (current?.let { it.text != text } == true) stop()
    token = id
    following = preview
    val part = current ?: create(text).also { current = it }
    if (part.phase == Phase.READY) start(part)
  }

  private fun find(id: String) = current?.takeIf { it.id == id } ?: ahead?.takeIf { it.id == id }

  fun synthesized(id: String, success: Boolean) {
    val part = find(id) ?: return
    if (part.phase != Phase.SYNTHESIZING) return
    if (!success) return failed(id)
    part.phase = Phase.PREPARING
    try {
      part.clip.prepare()
    } catch (_: Exception) {
      failed(id)
    }
  }

  fun prepared(id: String) {
    val part = find(id) ?: return
    if (part.phase != Phase.PREPARING) return
    part.phase = Phase.READY
    if (part === current && token != null) start(part)
  }

  private fun start(part: Part) {
    try {
      part.clip.start()
      part.phase = Phase.PLAYING
    } catch (_: Exception) {
      return failed(part.id)
    }
    val next = following ?: return
    // A speculative failure is retried only if the reader reaches this chunk.
    if (ahead == null) ahead = try { create(next) } catch (_: Exception) { null }
  }

  fun played(id: String) {
    val part = current ?: return
    if (part.id != id || part.phase != Phase.PLAYING) return
    val done = token ?: return
    token = null
    following = null
    current = null
    part.clip.release()
    complete(done, true)
  }

  fun failed(id: String) {
    val part = find(id) ?: return
    if (part === ahead) {
      ahead = null
      part.clip.release()
      // A timed-out render could still block the synthesizer's queue. Only the
      // prefetched clip can be synthesizing while the current player is active.
      if (part.phase == Phase.SYNTHESIZING) cancelSynthesis()
      return
    }
    val done = token
    stop()
    if (done != null) complete(done, false)
  }

  fun pause() {
    val part = current
    if (part == null || part.phase != Phase.PLAYING) {
      if (token != null) stop()
      return
    }
    token = null
    following = null
    part.clip.pause()
    part.phase = Phase.READY
    discardAhead()
    cancelSynthesis()
  }

  private fun discardAhead() {
    val pending = ahead
    ahead = null
    pending?.clip?.release()
  }

  fun stop() {
    token = null
    following = null
    val old = current
    current = null
    old?.clip?.release()
    discardAhead()
    cancelSynthesis()
  }
}
