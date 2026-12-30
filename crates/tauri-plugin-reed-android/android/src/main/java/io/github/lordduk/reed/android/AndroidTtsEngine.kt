package io.github.lordduk.reed.android

import android.content.Context
import android.media.AudioAttributes
import android.os.Handler
import android.os.Looper
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import android.speech.tts.Voice
import java.util.Locale

/** Owns one system synthesizer. All state transitions happen on the main looper. */
internal class AndroidTtsEngine(
  context: Context,
  private val onReady: (Boolean) -> Unit,
  onComplete: (String, Boolean) -> Unit,
) {
  private val app = context.applicationContext
  private val handler = Handler(Looper.getMainLooper())
  private var closed = false
  private lateinit var playbackAttributes: AudioAttributes
  private val engine = TextToSpeech(app) { status ->
    handler.post { if (!closed) onReady(status == TextToSpeech.SUCCESS) }
  }
  private val playback = SpeechPlayback(::render, { runCatching { engine.stop() } }, onComplete)

  private fun render(id: String, text: String): SpeechClip =
    AndroidSpeechClip(app.cacheDir, engine, playbackAttributes, playback, handler, id, text)

  init {
    engine.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
      override fun onStart(utteranceId: String?) = Unit
      override fun onDone(utteranceId: String?) = finish(utteranceId, true)
      @Deprecated("Required for older speech engines")
      override fun onError(utteranceId: String?) = finish(utteranceId, false)
      override fun onError(utteranceId: String?, errorCode: Int) = finish(utteranceId, false)
      override fun onStop(utteranceId: String?, interrupted: Boolean) = finish(utteranceId, false)
    })
  }

  private fun finish(id: String?, success: Boolean) {
    if (id != null) handler.post { if (!closed) playback.synthesized(id, success) }
  }

  private fun offline(voice: Voice?): Boolean = voice?.locale != null &&
    !voice.isNetworkConnectionRequired &&
    TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED !in voice.features.orEmpty()

  private fun defaultVoice() = runCatching { engine.defaultVoice?.takeIf(::offline) }.getOrNull()

  fun voices(): List<Voice> = runCatching {
    (engine.voices.orEmpty().filter(::offline) + listOfNotNull(defaultVoice()))
      .distinctBy { it.name }
      .sortedWith(compareByDescending<Voice> { it.locale.language == "zh" }.thenBy { it.name })
  }.getOrDefault(emptyList())

  fun defaultName(): String? = defaultVoice()?.name

  // Old engines may advertise embedded languages without a Voice list. Never
  // select a language unless the engine confirms offline synthesis is available.
  @Suppress("DEPRECATION")
  private fun useEmbeddedLanguage(): Boolean {
    return listOf(Locale.getDefault(), Locale.SIMPLIFIED_CHINESE, Locale.CHINESE, Locale.US)
      .distinct().any { locale ->
        val features = engine.getFeatures(locale).orEmpty()
        TextToSpeech.Engine.KEY_FEATURE_EMBEDDED_SYNTHESIS in features &&
          TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED !in features &&
          engine.setLanguage(locale) >= TextToSpeech.LANG_AVAILABLE &&
          (engine.voice?.let(::offline) ?: true)
      }
  }

  enum class Configuration { READY, NO_OFFLINE_VOICE, ERROR }

  fun configure(voice: String, rate: Float, attributes: AudioAttributes): Configuration = runCatching {
    if (engine.setAudioAttributes(attributes) != TextToSpeech.SUCCESS) return Configuration.ERROR
    val selected = selectOfflineVoice(
      voices(), voice, defaultName(), { it.name }, { it.locale },
      select = { engine.setVoice(it) == TextToSpeech.SUCCESS },
      embedded = ::useEmbeddedLanguage,
    )
    if (!selected) return Configuration.NO_OFFLINE_VOICE
    if (engine.setSpeechRate(rate.coerceIn(0.5f, 2.0f)) != TextToSpeech.SUCCESS) return Configuration.ERROR
    playbackAttributes = attributes
    Configuration.READY
  }.getOrDefault(Configuration.ERROR)

  fun speak(id: String, text: String, following: String?) = playback.speak(id, text, following)
  fun pause() = playback.pause()
  fun stop() = playback.stop()

  fun shutdown() {
    if (closed) return
    closed = true
    handler.removeCallbacksAndMessages(null)
    stop()
    runCatching { engine.shutdown() }
  }
}
