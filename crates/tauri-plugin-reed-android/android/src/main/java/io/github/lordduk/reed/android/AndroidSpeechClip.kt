package io.github.lordduk.reed.android

import android.media.AudioAttributes
import android.media.MediaPlayer
import android.os.Bundle
import android.os.Handler
import android.speech.tts.TextToSpeech
import java.io.File

/** TTS produces the audio. The player and media session must share Reed's UID. */
internal class AndroidSpeechClip(
  cache: File,
  synthesizer: TextToSpeech,
  private val attributes: AudioAttributes,
  private val playback: SpeechPlayback,
  private val handler: Handler,
  private val id: String,
  text: String,
) : SpeechClip {
  private val timeout = Runnable { playback.failed(id) }
  private val source = openSpeechAudio(cache) { file ->
    synthesizer.synthesizeToFile(text, Bundle(), file, id) == TextToSpeech.SUCCESS
  }
  private var player: MediaPlayer? = null

  init { handler.postDelayed(timeout, 60_000L) }

  override fun prepare() {
    val media = MediaPlayer()
    player = media
    media.setAudioAttributes(attributes)
    media.setOnErrorListener { _, _, _ ->
      playback.failed(id)
      true
    }
    media.setOnPreparedListener {
      handler.removeCallbacks(timeout)
      playback.prepared(id)
    }
    media.setOnCompletionListener { playback.played(id) }
    source.use { media.setDataSource(it.fd) }
    media.prepareAsync()
  }

  override fun start() = checkNotNull(player).start()

  override fun pause() = checkNotNull(player).pause()

  override fun release() {
    handler.removeCallbacks(timeout)
    runCatching { source.close() }
    val media = player
    player = null
    runCatching { media?.release() }
  }
}
