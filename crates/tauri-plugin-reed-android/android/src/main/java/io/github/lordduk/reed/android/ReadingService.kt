package io.github.lordduk.reed.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.speech.tts.TextToSpeech

internal data class SpeechControl(val action: String, val rate: Float, val voice: String, val sleep: Int)
internal data class SpeechEvent(
  val sessionId: String, val type: String, val index: Int, val sleep: Int,
  val attachment: SpeechAttachment? = null,
)

internal data class SpeechAttachment(
  val requestId: String, val total: Int, val rate: Float, val voice: String, val title: String,
)

/** The service owns the chapter and synthesizer. Neither WebView timers nor a bound Activity
 * are required to advance playback. Queue, focus and media callbacks share the main looper. */
class ReadingService : Service() {
  companion object {
    private const val CHANNEL = "reed-reading"
    private const val NOTICE = 3902
    private const val START = "start"
    private const val CONTROL = "control"
    private val starts = SpeechStarts()
    private var live: ReadingService? = null
    internal var publish: ((SpeechEvent) -> Unit)? = null

    internal fun start(context: Context, queue: SpeechQueue) {
      val previous = starts.pending
      starts.launch(queue) { ticket ->
        val intent = Intent(context, ReadingService::class.java).putExtra(START, ticket)
        val component = if (Build.VERSION.SDK_INT >= 26) context.startForegroundService(intent)
          else context.startService(intent)
        checkNotNull(component)
      }
      live?.releaseSession("stopped")
      previous?.let { emit(it, "stopped") }
    }

    internal fun control(id: String, command: SpeechControl) {
      val service = live
      val waiting = starts.pending
      if (command.action == "attach") {
        val q = waiting ?: service?.queue
        if (q == null) {
          publish?.invoke(SpeechEvent(id, "stopped", 0, 0, SpeechAttachment(id, 0, 1f, "", "")))
          return
        }
        emit(q, if (q.paused) "paused" else "playing",
          SpeechAttachment(id, q.blocks.size, q.rate, q.voice, q.title))
        return
      }
      if (waiting?.id == id) {
        when (command.action) {
          "stop" -> { starts.cancel(); emit(waiting, "stopped") }
          "pause" -> waiting.pause()
          "play" -> waiting.resume()
          "next" -> waiting.step(1)
          "previous" -> waiting.step(-1)
          "settings" -> { waiting.rate = command.rate; waiting.voice = command.voice }
          "timer" -> waiting.setTimer(command.sleep, SystemClock.elapsedRealtime())
          "sync" -> emit(waiting, if (waiting.paused) "paused" else "playing")
        }
      } else if (service?.queue?.id == id) {
        service.handle(command)
      } else if (command.action == "sync") {
        // The service is gone. Block zero is a real position, not a missing snapshot.
        publish?.invoke(SpeechEvent(id, "stopped", -1, 0))
      }
    }

    internal fun stopAll() {
      starts.pending?.let { emit(it, "stopped") }
      starts.cancel()
      live?.finishReading("stopped")
    }

    private fun emit(q: SpeechQueue, type: String, attachment: SpeechAttachment? = null) {
      runCatching { publish?.invoke(SpeechEvent(q.id, type, q.index, q.sleep, attachment)) }
    }
  }

  private var lastStartId = 0
  private var foreground = false
  private var focusOwner: AudioManager.OnAudioFocusChangeListener? = null
  private val utteranceTimeout = Runnable { finishReading("error") }
  private val main = Handler(Looper.getMainLooper())
  private val attributes = AudioAttributes.Builder()
    .setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()
  private val audio by lazy { getSystemService(AUDIO_SERVICE) as AudioManager }
  private val notifications by lazy { getSystemService(NOTIFICATION_SERVICE) as NotificationManager }
  private var queue: SpeechQueue? = null
  private var media: MediaSession? = null
  private var engine: AndroidTtsEngine? = null
  private var ready = false
  private var configured = false
  private var wake: PowerManager.WakeLock? = null
  private var abandon: (() -> Unit)? = null
  private var receiver: BroadcastReceiver? = null
  private val timeout = Runnable { finishReading("done") }
  private val initTimeout = Runnable { if (!ready) finishReading("error") }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    live = this
    lastStartId = startId
    val next = starts.take(intent?.getLongExtra(START, -1L) ?: -1L)
    try {
      // Even a request cancelled before delivery came from startForegroundService.
      // A stale delivery cannot replace the live media notification or stop a newer start.
      if (!foreground) promote()
      if (next != null) {
        releaseSession("stopped")
        queue = next
        begin(next)
      } else {
        stopIfIdle()
      }
    } catch (_: Exception) {
      if (next != null && queue !== next) emit(next, "error")
      finishReading("error")
    }
    return START_NOT_STICKY
  }

  @Suppress("DEPRECATION")
  private fun promote() {
    val builder = if (Build.VERSION.SDK_INT >= 26) {
      notifications.createNotificationChannel(NotificationChannel(CHANNEL, "听书播放", NotificationManager.IMPORTANCE_LOW))
      Notification.Builder(this, CHANNEL)
    } else Notification.Builder(this)
    startForeground(NOTICE, builder.setSmallIcon(android.R.drawable.ic_media_play)
      .setOnlyAlertOnce(true).setContentTitle("正在准备听书").build())
    foreground = true
  }

  @Suppress("DEPRECATION")
  private fun begin(next: SpeechQueue) {
    if (next.expired(SystemClock.elapsedRealtime())) return finishReading("done")
    val session = MediaSession(this, "ReedSpeech")
    media = session
    session.setPlaybackToLocal(attributes)
    if (Build.VERSION.SDK_INT < 26) {
      session.setFlags(MediaSession.FLAG_HANDLES_MEDIA_BUTTONS or MediaSession.FLAG_HANDLES_TRANSPORT_CONTROLS)
    }
    session.setCallback(object : MediaSession.Callback() {
      private fun send(action: String) {
        if (queue === next) handle(SpeechControl(action, 1f, "", 0))
      }
      override fun onPlay() = send("play")
      override fun onPause() = send("pause")
      override fun onSkipToNext() = send("next")
      override fun onSkipToPrevious() = send("previous")
      override fun onStop() = send("stop")
    }, main)
    session.isActive = true
    registerControls(next)
    update()
    armTimer(next)
    main.postDelayed(initTimeout, 15_000L)
    engine = AndroidTtsEngine(this, { success ->
      if (queue === next) {
        main.removeCallbacks(initTimeout)
        ready = success
        if (!success) finishReading("unavailable") else if (!next.paused) speak()
      }
    }, { token, success ->
      if (queue === next) {
        when (next.complete(token, success)) {
          SpeechQueue.Result.STALE -> Unit
          SpeechQueue.Result.END -> finishReading("done")
          SpeechQueue.Result.ERROR -> finishReading("error")
          SpeechQueue.Result.MORE -> speak()
        }
      }
    })
  }

  @Suppress("DEPRECATION")
  private fun registerControls(q: SpeechQueue) {
    val listener = object : BroadcastReceiver() {
      override fun onReceive(context: Context?, intent: Intent?) {
        if (q !== queue) return
        val action = when (intent?.action) {
          AudioManager.ACTION_AUDIO_BECOMING_NOISY -> "pause"
          "$packageName.speech.${q.id}" -> intent.getStringExtra(CONTROL) ?: return
          else -> return
        }
        control(q.id, SpeechControl(action, 1f, "", 0))
      }
    }
    val filter = IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY).apply {
      addAction("$packageName.speech.${q.id}")
    }
    if (Build.VERSION.SDK_INT >= 33) registerReceiver(listener, filter, RECEIVER_NOT_EXPORTED)
    else registerReceiver(listener, filter)
    receiver = listener
  }

  @Suppress("DEPRECATION")
  private fun notification(q: SpeechQueue): Notification {
    val builder = if (Build.VERSION.SDK_INT >= 26) Notification.Builder(this, CHANNEL) else Notification.Builder(this)
    fun button(code: Int, icon: Int, label: String, action: String): Notification.Action {
      val intent = Intent("$packageName.speech.${q.id}").setPackage(packageName).putExtra(CONTROL, action)
      val pending = PendingIntent.getBroadcast(this, code, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
      return Notification.Action.Builder(icon, label, pending).build()
    }
    packageManager.getLaunchIntentForPackage(packageName)?.let {
      builder.setContentIntent(PendingIntent.getActivity(this, 0, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
    }
    return builder.setSmallIcon(android.R.drawable.ic_media_play)
      .setContentTitle(q.title).setContentText(description(q))
      .setCategory(Notification.CATEGORY_TRANSPORT).setOnlyAlertOnce(true).setShowWhen(false)
      .setOngoing(true).setVisibility(Notification.VISIBILITY_PRIVATE)
      .setStyle(Notification.MediaStyle().setMediaSession(media!!.sessionToken).setShowActionsInCompactView(0, 1, 2))
      .addAction(button(1, android.R.drawable.ic_media_previous, "上一段", "previous"))
      .addAction(if (q.paused) button(2, android.R.drawable.ic_media_play, "继续", "play")
        else button(3, android.R.drawable.ic_media_pause, "暂停", "pause"))
      .addAction(button(4, android.R.drawable.ic_media_next, "下一段", "next"))
      .addAction(button(5, android.R.drawable.ic_menu_close_clear_cancel, "停止听书", "stop")).build()
  }

  private fun description(q: SpeechQueue) = "第 ${q.index + 1} / ${q.blocks.size} 段" + when {
    q.sleep == -1 -> " · 本章完停止"
    q.sleep > 0 -> " · 已定时"
    else -> ""
  }

  private fun update() {
    val q = queue ?: return
    val state = if (q.paused) PlaybackState.STATE_PAUSED else PlaybackState.STATE_PLAYING
    val actions = PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or
      PlaybackState.ACTION_SKIP_TO_PREVIOUS or PlaybackState.ACTION_SKIP_TO_NEXT or PlaybackState.ACTION_STOP
    media?.setMetadata(MediaMetadata.Builder().putString(MediaMetadata.METADATA_KEY_TITLE, q.title)
      .putString(MediaMetadata.METADATA_KEY_ARTIST, description(q)).build())
    media?.setPlaybackState(PlaybackState.Builder().setActions(actions)
      .setState(state, PlaybackState.PLAYBACK_POSITION_UNKNOWN, if (q.paused) 0f else q.rate).build())
    notifications.notify(NOTICE, notification(q))
    emit(q, if (q.paused) "paused" else "playing")
  }

  private fun handle(command: SpeechControl, transientLoss: Boolean = false) {
    val q = queue ?: return
    try {
      if (q.expired(SystemClock.elapsedRealtime())) return finishReading("done")
      when (command.action) {
        "stop" -> finishReading("stopped")
        "pause" -> {
          q.pause(transientLoss)
          engine?.pause()
          dropAudio(keepFocus = transientLoss)
          update()
        }
        "play" -> {
          if (!q.paused) return
          // A manual resume during an interruption must request a fresh focus grant.
          if (q.resumeOnFocus) dropAudio()
          q.resume()
          speak()
        }
        "previous", "next" -> {
          if (!q.step(if (command.action == "previous") -1 else 1)) return
          engine?.stop()
          speak()
        }
        "settings" -> {
          q.invalidate()
          engine?.stop()
          q.rate = command.rate
          q.voice = command.voice
          configured = false
          speak()
        }
        "timer" -> {
          q.setTimer(command.sleep, SystemClock.elapsedRealtime())
          armTimer(q)
          update()
        }
        "sync" -> update()
      }
    } catch (_: Exception) {
      finishReading("error")
    }
  }

  private fun armTimer(q: SpeechQueue) {
    main.removeCallbacks(timeout)
    if (q.deadline > 0L) main.postDelayed(timeout, (q.deadline - SystemClock.elapsedRealtime()).coerceAtLeast(0))
  }

  @Suppress("DEPRECATION")
  private fun acquireFocus(q: SpeechQueue): Boolean {
    if (abandon != null) return true
    val listener = object : AudioManager.OnAudioFocusChangeListener {
      override fun onAudioFocusChange(change: Int) {
        main.post {
          if (queue !== q || focusOwner !== this) return@post
          when (change) {
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT, AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK ->
              handle(SpeechControl("pause", 1f, "", 0), transientLoss = true)
            AudioManager.AUDIOFOCUS_LOSS -> handle(SpeechControl("pause", 1f, "", 0))
            AudioManager.AUDIOFOCUS_GAIN -> if (q.resumeOnFocus) {
              q.resume()
              speak()
            }
          }
        }
      }
    }
    val release: () -> Unit
    val result = if (Build.VERSION.SDK_INT >= 26) {
      val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
        .setAudioAttributes(attributes).setWillPauseWhenDucked(true)
        .setOnAudioFocusChangeListener(listener, main).build()
      release = { audio.abandonAudioFocusRequest(request) }
      audio.requestAudioFocus(request)
    } else {
      release = { audio.abandonAudioFocus(listener) }
      audio.requestAudioFocus(listener, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN)
    }
    if (result != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return false
    focusOwner = listener
    abandon = release
    return true
  }

  private fun dropAudio(keepFocus: Boolean = false) {
    main.removeCallbacks(utteranceTimeout)
    if (!keepFocus) {
      focusOwner = null
      val release = abandon
      abandon = null
      runCatching { release?.invoke() }
    }
    wake?.let { if (it.isHeld) runCatching { it.release() } }
    wake = null
  }

  private fun speak() {
    val q = queue ?: return
    try {
      if (q.expired(SystemClock.elapsedRealtime())) return finishReading("done")
      if (!ready || q.paused) return update()
      val synthesizer = engine ?: return finishReading("error")
      if (!configured) {
        when (synthesizer.configure(q.voice, q.rate, attributes)) {
          AndroidTtsEngine.Configuration.READY -> configured = true
          AndroidTtsEngine.Configuration.NO_OFFLINE_VOICE -> return finishReading("unavailable")
          AndroidTtsEngine.Configuration.ERROR -> return finishReading("error")
        }
      }
      if (!acquireFocus(q)) return finishReading("error")
      val lock = wake ?: (getSystemService(POWER_SERVICE) as PowerManager)
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Reed:Speech").also {
          it.setReferenceCounted(false)
          wake = it
        }
      // At 0.5x a run of 1,800 digits exceeded 12 minutes in offline TTS.
      // Bound each utterance and handle a stalled engine before the lock expires.
      val limit = minOf(120, TextToSpeech.getMaxSpeechInputLength())
      val (token, text) = q.chunk(limit)
      main.removeCallbacks(utteranceTimeout)
      main.postDelayed(utteranceTimeout, 10 * 60_000L)
      lock.acquire(10 * 60_000L + 15_000L)
      synthesizer.speak(token, text, q.peekAfterChunk(limit))
      update()
    } catch (_: Exception) {
      finishReading("error")
    }
  }

  private fun finishReading(type: String) {
    releaseSession(type)
    stopIfIdle()
  }

  private fun releaseSession(type: String) {
    val q = queue ?: return
    queue = null
    q.invalidate()
    main.removeCallbacksAndMessages(null)
    runCatching { engine?.shutdown() }
    engine = null
    ready = false
    configured = false
    dropAudio()
    receiver?.let { runCatching { unregisterReceiver(it) } }
    receiver = null
    media?.let { session ->
      runCatching { session.setCallback(null) }
      runCatching {
        session.setPlaybackState(PlaybackState.Builder().setState(PlaybackState.STATE_STOPPED, 0L, 0f).build())
      }
      runCatching { session.isActive = false }
      runCatching { session.release() }
    }
    media = null
    emit(q, type)
  }

  private fun stopIfIdle() {
    if (live !== this || queue != null || starts.pending != null) return
    if (!stopSelfResult(lastStartId)) return
    live = null
    removeNotice()
  }

  private fun removeNotice() {
    if (!foreground) return
    foreground = false
    runCatching { stopForeground(STOP_FOREGROUND_REMOVE) }
    runCatching { notifications.cancel(NOTICE) }
  }

  override fun onTaskRemoved(rootIntent: Intent?) {
    if (live === this) stopAll()
    super.onTaskRemoved(rootIntent)
  }

  override fun onDestroy() {
    releaseSession("stopped")
    if (live === this) {
      live = null
      removeNotice()
    }
    super.onDestroy()
  }
}
