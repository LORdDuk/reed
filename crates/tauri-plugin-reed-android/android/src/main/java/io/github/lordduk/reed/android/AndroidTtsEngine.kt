package io.github.lordduk.reed.android

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import app.tauri.plugin.JSObject
import java.util.Locale

class AndroidTtsEngine(
  context: Context,
  private val onEvent: (type: String, utteranceId: String) -> Unit,
) {
  private val appContext = context.applicationContext
  private val audioManager =
    appContext.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
  private val lock = Any()

  private var tts: TextToSpeech? = null
  private var ready = false
  private var destroyed = false
  private var activeUtteranceId: String? = null
  private var focusRequest: AudioFocusRequest? = null

  private data class PendingSpeak(
    val text: String,
    val rate: Float,
    val voiceId: String?,
    val utteranceId: String,
  )

  private var pendingSpeak: PendingSpeak? = null

  private val focusChangeListener = AudioManager.OnAudioFocusChangeListener { change ->
    if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
      stopInternal()
    }
  }

  private fun ensureTts(): TextToSpeech {
    synchronized(lock) {
      tts?.let { return it }
      val engine = TextToSpeech(appContext) { status ->
        var toSpeak: PendingSpeak? = null
        var failedId: String? = null
        synchronized(lock) {
          if (!destroyed) {
            ready = (status == TextToSpeech.SUCCESS)
            if (ready) {
              toSpeak = pendingSpeak
              pendingSpeak = null
            } else {
              failedId = pendingSpeak?.utteranceId
              pendingSpeak = null
            }
          }
        }
        toSpeak?.let { speakNow(it.text, it.rate, it.voiceId, it.utteranceId) }
        failedId?.let { onEvent("error", it) }
      }
      engine.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
        override fun onStart(utteranceId: String?) {}
        override fun onDone(utteranceId: String?) {
          val shouldAbandon = synchronized(lock) {
            if (!utteranceId.isNullOrEmpty() && utteranceId == activeUtteranceId) {
              activeUtteranceId = null
              true
            } else {
              false
            }
          }
          if (shouldAbandon) abandonAudioFocus()
          if (!utteranceId.isNullOrEmpty()) {
            onEvent("done", utteranceId)
          }
        }

        override fun onStop(utteranceId: String?, interrupted: Boolean) {
          val shouldAbandon = synchronized(lock) {
            if (!utteranceId.isNullOrEmpty() && utteranceId == activeUtteranceId) {
              activeUtteranceId = null
              true
            } else {
              false
            }
          }
          if (shouldAbandon) abandonAudioFocus()
        }

        @Deprecated("Deprecated in Java")
        override fun onError(utteranceId: String?) {
          val shouldAbandon = synchronized(lock) {
            if (!utteranceId.isNullOrEmpty() && utteranceId == activeUtteranceId) {
              activeUtteranceId = null
              true
            } else {
              false
            }
          }
          if (shouldAbandon) abandonAudioFocus()
          if (!utteranceId.isNullOrEmpty()) {
            onEvent("error", utteranceId)
          }
        }

        override fun onError(utteranceId: String?, errorCode: Int) {
          val shouldAbandon = synchronized(lock) {
            if (!utteranceId.isNullOrEmpty() && utteranceId == activeUtteranceId) {
              activeUtteranceId = null
              true
            } else {
              false
            }
          }
          if (shouldAbandon) abandonAudioFocus()
          if (!utteranceId.isNullOrEmpty()) {
            onEvent("error", utteranceId)
          }
        }
      })
      tts = engine
      return engine
    }
  }

  private fun requestAudioFocus() {
    val am = audioManager ?: return
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
        val req = focusRequest ?: AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
          .setAudioAttributes(
            AudioAttributes.Builder()
              .setUsage(AudioAttributes.USAGE_MEDIA)
              .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
              .build(),
          )
          .setOnAudioFocusChangeListener(focusChangeListener)
          .build()
          .also { focusRequest = it }
        am.requestAudioFocus(req)
      } else {
        @Suppress("DEPRECATION")
        am.requestAudioFocus(
          focusChangeListener,
          AudioManager.STREAM_MUSIC,
          AudioManager.AUDIOFOCUS_GAIN_TRANSIENT,
        )
      }
    } catch (_: Exception) {
      // Ignore audio focus failures on restricted devices.
    }
  }

  private fun abandonAudioFocus() {
    val am = audioManager ?: return
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
        focusRequest?.let { am.abandonAudioFocusRequest(it) }
      } else {
        @Suppress("DEPRECATION")
        am.abandonAudioFocus(focusChangeListener)
      }
    } catch (_: Exception) {
      // Ignore audio focus release failures.
    }
  }

  fun getVoices(): List<JSObject> {
    val (defaultVoice, voices) = synchronized(lock) {
      if (destroyed) return emptyList()
      val engine = tts ?: return@synchronized (null to emptyList<android.speech.tts.Voice>())
      if (!ready) return emptyList()
      val def = try {
        engine.defaultVoice
      } catch (_: Exception) {
        null
      }
      val list = try {
        engine.voices?.toList().orEmpty()
      } catch (_: Exception) {
        emptyList()
      }
      def to list
    }
    if (voices.isEmpty()) {
      ensureTts()
      return emptyList()
    }
    val sorted = voices.sortedWith(
      compareByDescending<android.speech.tts.Voice> {
        it.locale.language.equals("zh", ignoreCase = true)
      }.thenBy {
        it.isNetworkConnectionRequired
      }.thenBy {
        it.name
      },
    )
    return sorted.map { voice ->
      val localeLabel = try {
        voice.locale.getDisplayName(Locale.getDefault())
      } catch (_: Exception) {
        voice.locale.toLanguageTag()
      }
      JSObject().apply {
        put("voiceURI", voice.name)
        put("name", "$localeLabel (${voice.name})")
        put("lang", voice.locale.toLanguageTag())
        put("default", defaultVoice != null && voice.name == defaultVoice.name)
      }
    }
  }

  fun speak(text: String, rate: Float, voiceId: String?, utteranceId: String) {
    val trimmed = text.trim()
    if (trimmed.isEmpty()) {
      onEvent("done", utteranceId)
      return
    }
    ensureTts()
    val isReady = synchronized(lock) {
      if (destroyed) return
      if (!ready) {
        pendingSpeak = PendingSpeak(trimmed, rate, voiceId, utteranceId)
        false
      } else {
        true
      }
    }
    if (isReady) {
      speakNow(trimmed, rate, voiceId, utteranceId)
    }
  }

  private fun speakNow(text: String, rate: Float, voiceId: String?, utteranceId: String) {
    val clampedRate = rate.coerceIn(0.5f, 2.0f)
    val failed = synchronized(lock) {
      val engine = tts
      if (destroyed || engine == null) return
      try {
        engine.setSpeechRate(clampedRate)
        if (!voiceId.isNullOrBlank()) {
          val match = engine.voices?.firstOrNull { it.name == voiceId }
          if (match != null) {
            engine.voice = match
          }
        }
        activeUtteranceId = utteranceId
        requestAudioFocus()
        val rc = engine.speak(text, TextToSpeech.QUEUE_FLUSH, null, utteranceId)
        if (rc != TextToSpeech.SUCCESS) {
          activeUtteranceId = null
          true
        } else {
          false
        }
      } catch (_: Exception) {
        activeUtteranceId = null
        true
      }
    }
    if (failed) {
      abandonAudioFocus()
      onEvent("error", utteranceId)
    }
  }

  private fun stopInternal() {
    synchronized(lock) {
      pendingSpeak = null
      activeUtteranceId = null
      try {
        tts?.stop()
      } catch (_: Exception) {
        // Ignore stop errors.
      }
    }
    abandonAudioFocus()
  }

  fun stop() {
    stopInternal()
  }

  fun shutdown() {
    val engine: TextToSpeech?
    synchronized(lock) {
      destroyed = true
      ready = false
      pendingSpeak = null
      activeUtteranceId = null
      engine = tts
      tts = null
    }
    abandonAudioFocus()
    try {
      engine?.stop()
      engine?.shutdown()
    } catch (_: Exception) {
      // Ignore shutdown errors.
    }
  }
}
