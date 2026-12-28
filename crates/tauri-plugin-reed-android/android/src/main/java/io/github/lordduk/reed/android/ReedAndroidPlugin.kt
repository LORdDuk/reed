package io.github.lordduk.reed.android

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.view.KeyEvent
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.ActivityResult
import androidx.appcompat.app.AppCompatActivity
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.ByteArrayOutputStream
import java.lang.ref.WeakReference
import java.net.URL
import java.util.Locale
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import javax.net.ssl.HttpsURLConnection

@InvokeArg
class SystemBarsArgs {
  var immersive: Boolean = false
  var darkIcons: Boolean = true
  var statusBarColor: String = "transparent"
  var navBarColor: String = "transparent"
}

@InvokeArg
class KeepScreenOnArgs {
  var enabled: Boolean = false
}

@InvokeArg
class OpenUrlArgs {
  var url: String = ""
}

@InvokeArg
class BrightnessArgs {
  var brightness: Float? = null
}

@InvokeArg
class VolumeKeyArgs {
  var enabled: Boolean = false
}

@InvokeArg
class TtsSpeakArgs {
  var text: String = ""
  var rate: Float = 1.0f
  var voiceId: String? = null
  var utteranceId: String = ""
}

@InvokeArg
class SafListArgs {
  var treeUri: String = ""
}

@InvokeArg
class FetchManifestArgs {
  var url: String = ""
}

@TauriPlugin
class ReedAndroidPlugin(private val activity: Activity) : Plugin(activity) {
  companion object {
    private const val EVENT_BACK_PRESSED = "back-pressed"
    private const val EVENT_INTENT_RECEIVED = "intent-received"
    private const val EVENT_VOLUME_KEY = "volume-key"
    private const val EVENT_TTS = "tts-event"
    // Keep the overflow entry so Rust rejects the entire oversized selection.
    private const val MAX_INTENT_URIS = 101
    private const val ALLOWED_MANIFEST_URL =
      "https://raw.githubusercontent.com/LORdDuk/reed/release-metadata/android-latest.json"
    private const val MAX_MANIFEST_BYTES = 256 * 1024
    private const val MAX_REDIRECTS = 5
    private val ALLOWED_MANIFEST_HOSTS = setOf(
      "raw.githubusercontent.com",
      "github.com",
      "objects.githubusercontent.com",
    )

    @Volatile
    private var activeInstance: WeakReference<ReedAndroidPlugin>? = null

    fun handleKeyEvent(event: KeyEvent): Boolean {
      return activeInstance?.get()?.onDispatchKeyEvent(event) ?: false
    }
  }

  private val pendingLock = Any()
  private val pendingUris = mutableListOf<String>()
  private var pendingAction: String? = null
  private var coldStartCaptured = false

  @Volatile
  private var volumeKeyPagingEnabled = false
  private val ttsLock = Any()
  @Volatile
  private var ttsEngine: AndroidTtsEngine? = null
  private val bgExecutor: ExecutorService = Executors.newFixedThreadPool(2)

  private fun runBackground(invoke: Invoke, block: () -> Unit) {
    if (bgExecutor.isShutdown) {
      invoke.reject("Plugin is shutting down")
      return
    }
    try {
      bgExecutor.execute { block() }
    } catch (_: RejectedExecutionException) {
      invoke.reject("Plugin background worker unavailable")
    }
  }

  private val backCallback = object : OnBackPressedCallback(false) {
    override fun handleOnBackPressed() {
      if (hasListener(EVENT_BACK_PRESSED)) {
        trigger(EVENT_BACK_PRESSED, JSObject())
      } else {
        isEnabled = false
        (activity as? AppCompatActivity)?.onBackPressedDispatcher?.onBackPressed()
        updateBackCallbackState()
      }
    }
  }

  init {
    activeInstance = WeakReference(this)
    val appCompat = activity as? AppCompatActivity
    appCompat?.runOnUiThread {
      appCompat.onBackPressedDispatcher.addCallback(appCompat, backCallback)
    }
  }

  private fun ensureTts(): AndroidTtsEngine {
    ttsEngine?.let { return it }
    synchronized(ttsLock) {
      ttsEngine?.let { return it }
      return AndroidTtsEngine(activity) { type, utteranceId ->
        val payload = JSObject().apply {
          put("type", type)
          put("utteranceId", utteranceId)
        }
        trigger(EVENT_TTS, payload)
      }.also { ttsEngine = it }
    }
  }

  private fun onDispatchKeyEvent(event: KeyEvent): Boolean {
    if (!volumeKeyPagingEnabled || !hasListener(EVENT_VOLUME_KEY)) {
      return false
    }
    val code = event.keyCode
    if (code != KeyEvent.KEYCODE_VOLUME_UP && code != KeyEvent.KEYCODE_VOLUME_DOWN) {
      return false
    }
    if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) {
      val payload = JSObject().apply {
        put("direction", if (code == KeyEvent.KEYCODE_VOLUME_UP) "up" else "down")
      }
      trigger(EVENT_VOLUME_KEY, payload)
    }
    return true
  }

  private fun updateBackCallbackState() {
    activity.runOnUiThread {
      backCallback.isEnabled = hasListener(EVENT_BACK_PRESSED)
    }
  }

  private fun extractContentUris(intent: Intent?): Pair<String, List<String>>? {
    if (intent == null) return null
    val action = intent.action ?: return null
    val collected = linkedSetOf<String>()

    fun addIfContent(uri: Uri?) {
      if (uri == null || collected.size >= MAX_INTENT_URIS) return
      if (uri.scheme.equals("content", ignoreCase = true)) {
        collected.add(uri.toString())
      }
    }

    val normalizedAction = when (action) {
      Intent.ACTION_VIEW -> {
        addIfContent(intent.data)
        "view"
      }
      Intent.ACTION_SEND -> {
        val streamUri: Uri? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
          intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
          @Suppress("DEPRECATION")
          intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)
        }
        addIfContent(streamUri)
        intent.clipData?.let { clip ->
          for (i in 0 until clip.itemCount) {
            addIfContent(clip.getItemAt(i)?.uri)
          }
        }
        "send"
      }
      Intent.ACTION_SEND_MULTIPLE -> {
        val streamUris: List<Uri>? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
          intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
          @Suppress("DEPRECATION")
          intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM)
        }
        streamUris?.forEach { addIfContent(it) }
        intent.clipData?.let { clip ->
          for (i in 0 until clip.itemCount) {
            addIfContent(clip.getItemAt(i)?.uri)
          }
        }
        "send_multiple"
      }
      else -> return null
    }

    if (collected.isEmpty()) return null
    return normalizedAction to collected.toList()
  }

  private fun enqueuePending(action: String, uris: List<String>) {
    synchronized(pendingLock) {
      if (pendingAction == null) {
        pendingAction = action
      }
      val existing = pendingUris.toSet()
      for (u in uris) {
        if (pendingUris.size >= MAX_INTENT_URIS) break
        if (!existing.contains(u) && !pendingUris.contains(u)) {
          pendingUris.add(u)
        }
      }
    }
  }

  private fun buildIntentPayload(action: String, uris: List<String>): JSObject {
    val arr = JSArray()
    uris.forEach { arr.put(it) }
    return JSObject().apply {
      put("uris", arr)
      put("action", action)
    }
  }

  override fun load(webView: WebView) {
    if (!coldStartCaptured) {
      coldStartCaptured = true
      extractContentUris(activity.intent)?.let { (action, uris) ->
        enqueuePending(action, uris)
      }
    }
    updateBackCallbackState()
  }

  override fun onNewIntent(intent: Intent) {
    activity.intent = intent
    val extracted = extractContentUris(intent) ?: return
    val (action, uris) = extracted
    if (hasListener(EVENT_INTENT_RECEIVED)) {
      trigger(EVENT_INTENT_RECEIVED, buildIntentPayload(action, uris))
    } else {
      enqueuePending(action, uris)
    }
  }

  override fun onDestroy(activity: AppCompatActivity) {
    bgExecutor.shutdownNow()
    val engineToShutdown = synchronized(ttsLock) {
      val e = ttsEngine
      ttsEngine = null
      e
    }
    engineToShutdown?.shutdown()
    if (activeInstance?.get() === this) {
      activeInstance = null
    }
    super.onDestroy(activity)
  }

  @Command
  override fun registerListener(invoke: Invoke) {
    super.registerListener(invoke)
    updateBackCallbackState()
  }

  @Command
  override fun removeListener(invoke: Invoke) {
    super.removeListener(invoke)
    updateBackCallbackState()
  }

  private fun parseBarColor(raw: String?): Int {
    val trimmed = raw?.trim().orEmpty()
    if (trimmed.isEmpty() || trimmed.equals("transparent", ignoreCase = true)) {
      return Color.TRANSPARENT
    }
    return try {
      Color.parseColor(trimmed)
    } catch (_: IllegalArgumentException) {
      Color.TRANSPARENT
    }
  }

  @Command
  fun setSystemBars(invoke: Invoke) {
    val args = invoke.parseArgs(SystemBarsArgs::class.java)
    activity.runOnUiThread {
      try {
        val window = activity.window
        WindowCompat.setDecorFitsSystemWindows(window, false)
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        controller.isAppearanceLightStatusBars = args.darkIcons
        controller.isAppearanceLightNavigationBars = args.darkIcons
        controller.systemBarsBehavior =
          WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (args.immersive) {
          controller.hide(WindowInsetsCompat.Type.systemBars())
        } else {
          controller.show(WindowInsetsCompat.Type.systemBars())
        }
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM) {
          @Suppress("DEPRECATION")
          window.statusBarColor = parseBarColor(args.statusBarColor)
          @Suppress("DEPRECATION")
          window.navigationBarColor = parseBarColor(args.navBarColor)
        }
        invoke.resolve()
      } catch (ex: Exception) {
        invoke.reject(ex.message ?: "Failed to update system bars")
      }
    }
  }

  @Command
  fun setKeepScreenOn(invoke: Invoke) {
    val args = invoke.parseArgs(KeepScreenOnArgs::class.java)
    activity.runOnUiThread {
      try {
        val window = activity.window
        if (args.enabled) {
          window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
          window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
        invoke.resolve()
      } catch (ex: Exception) {
        invoke.reject(ex.message ?: "Failed to update keep-screen-on flag")
      }
    }
  }

  @Command
  fun setScreenBrightness(invoke: Invoke) {
    val args = invoke.parseArgs(BrightnessArgs::class.java)
    activity.runOnUiThread {
      try {
        val window = activity.window
        val lp = window.attributes
        val raw = args.brightness
        lp.screenBrightness = if (raw == null || !raw.isFinite() || raw < 0f) {
          WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE
        } else {
          raw.coerceIn(0.02f, 1.0f)
        }
        window.attributes = lp
        invoke.resolve()
      } catch (ex: Exception) {
        invoke.reject(ex.message ?: "Failed to update screen brightness")
      }
    }
  }

  @Command
  fun setVolumeKeyPaging(invoke: Invoke) {
    val args = invoke.parseArgs(VolumeKeyArgs::class.java)
    volumeKeyPagingEnabled = args.enabled
    invoke.resolve()
  }

  @Command
  fun ttsGetVoices(invoke: Invoke) {
    try {
      val arr = JSArray()
      ensureTts().getVoices().forEach { arr.put(it) }
      invoke.resolve(JSObject().apply { put("voices", arr) })
    } catch (ex: Exception) {
      invoke.reject(ex.message ?: "Failed to list TTS voices")
    }
  }

  @Command
  fun ttsSpeak(invoke: Invoke) {
    val args = invoke.parseArgs(TtsSpeakArgs::class.java)
    if (args.utteranceId.isBlank()) {
      invoke.reject("Missing utteranceId")
      return
    }
    try {
      ensureTts().speak(args.text, args.rate, args.voiceId, args.utteranceId)
      invoke.resolve()
    } catch (ex: Exception) {
      invoke.reject(ex.message ?: "Failed to speak text")
    }
  }

  @Command
  fun ttsStop(invoke: Invoke) {
    try {
      ttsEngine?.stop()
      invoke.resolve()
    } catch (ex: Exception) {
      invoke.reject(ex.message ?: "Failed to stop TTS")
    }
  }

  @Command
  fun pickSafDirectory(invoke: Invoke) {
    try {
      startActivityForResult(invoke, SafTreeBridge.buildPickDirectoryIntent(), "safDirectoryResult")
    } catch (ex: Exception) {
      invoke.reject(ex.message ?: "Failed to open folder picker")
    }
  }

  @ActivityCallback
  fun safDirectoryResult(invoke: Invoke, result: ActivityResult) {
    if (result.resultCode != Activity.RESULT_OK) {
      invoke.resolve()
      return
    }
    val treeUri = result.data?.data
    if (treeUri == null) {
      invoke.resolve()
      return
    }
    runBackground(invoke) {
      try {
        SafTreeBridge.takeReadPermission(activity, treeUri)
        val listing = SafTreeBridge.enumerateTree(activity, treeUri)
        invoke.resolve(listing)
      } catch (ex: Exception) {
        invoke.reject(ex.message ?: "Failed to read selected folder")
      }
    }
  }

  @Command
  fun listSafDirectory(invoke: Invoke) {
    val args = invoke.parseArgs(SafListArgs::class.java)
    val uri = try {
      Uri.parse(args.treeUri.trim())
    } catch (_: Exception) {
      invoke.reject("Malformed SAF URI")
      return
    }
    if (!uri.scheme.equals("content", ignoreCase = true)) {
      invoke.reject("Only content:// SAF tree URIs are supported")
      return
    }
    runBackground(invoke) {
      try {
        val listing = SafTreeBridge.enumerateTree(activity, uri)
        invoke.resolve(listing)
      } catch (ex: Exception) {
        invoke.reject(ex.message ?: "Failed to enumerate SAF directory")
      }
    }
  }

  @Command
  fun fetchUpdateManifest(invoke: Invoke) {
    val args = invoke.parseArgs(FetchManifestArgs::class.java)
    val targetUrl = args.url.trim()
    if (targetUrl != ALLOWED_MANIFEST_URL) {
      invoke.reject("Disallowed update manifest URL")
      return
    }
    runBackground(invoke) {
      try {
        val body = downloadManifestHttps(targetUrl)
        invoke.resolve(JSObject().apply { put("body", body) })
      } catch (ex: Exception) {
        invoke.reject(ex.message ?: "检查更新失败，请检查网络连接。")
      }
    }
  }

  private fun downloadManifestHttps(initialUrl: String): String {
    var current = URL(initialUrl)
    for (hop in 0..MAX_REDIRECTS) {
      if (!current.protocol.equals("https", ignoreCase = true)) {
        throw SecurityException("Only HTTPS update redirects are permitted")
      }
      if (current.userInfo != null) {
        throw SecurityException("Update URL must not contain userinfo")
      }
      if (current.port != -1 && current.port != 443) {
        throw SecurityException("Update URL must use standard HTTPS port 443")
      }
      val host = current.host.lowercase(Locale.ROOT)
      if (!ALLOWED_MANIFEST_HOSTS.contains(host)) {
        throw SecurityException("Disallowed update redirect host: $host")
      }
      val conn = (current.openConnection() as HttpsURLConnection).apply {
        instanceFollowRedirects = false
        connectTimeout = 8000
        readTimeout = 8000
        requestMethod = "GET"
        setRequestProperty("Accept", "application/json")
      }
      try {
        val code = conn.responseCode
        if (code in 300..399) {
          val location = conn.getHeaderField("Location")
            ?: throw IllegalStateException("Redirect missing Location header")
          if (hop == MAX_REDIRECTS) {
            throw IllegalStateException("Too many update redirects")
          }
          current = URL(current, location)
          continue
        }
        if (code !in 200..299) {
          throw IllegalStateException("HTTP $code")
        }
        conn.inputStream.use { stream ->
          val out = ByteArrayOutputStream()
          val buf = ByteArray(8192)
          var total = 0
          while (true) {
            val n = stream.read(buf)
            if (n <= 0) break
            total += n
            if (total > MAX_MANIFEST_BYTES) {
              throw IllegalStateException("Update manifest exceeds size cap")
            }
            out.write(buf, 0, n)
          }
          return out.toString(Charsets.UTF_8.name())
        }
      } finally {
        conn.disconnect()
      }
    }
    throw IllegalStateException("Too many update redirects")
  }

  @Command
  fun consumePendingIntents(invoke: Invoke) {
    val (action, uris) = synchronized(pendingLock) {
      val a = pendingAction
      val u = pendingUris.toList()
      pendingAction = null
      pendingUris.clear()
      a to u
    }
    val arr = JSArray()
    uris.forEach { arr.put(it) }
    val result = JSObject().apply {
      put("uris", arr)
      if (action != null) {
        put("action", action)
      }
    }
    invoke.resolve(result)
  }

  @Command
  fun openExternalUrl(invoke: Invoke) {
    val args = invoke.parseArgs(OpenUrlArgs::class.java)
    val raw = args.url.trim()
    val uri = try {
      Uri.parse(raw)
    } catch (ex: Exception) {
      invoke.reject("Malformed URL")
      return
    }
    val scheme = uri.scheme?.lowercase(Locale.ROOT)
    if (scheme != "http" && scheme != "https" && scheme != "mailto") {
      invoke.reject("Unsupported URL scheme")
      return
    }
    activity.runOnUiThread {
      try {
        if (scheme == "http" || scheme == "https") {
          try {
            val customTabsIntent = CustomTabsIntent.Builder().build()
            customTabsIntent.launchUrl(activity, uri)
            invoke.resolve()
            return@runOnUiThread
          } catch (_: Exception) {
            // Fall through to standard ACTION_VIEW browser launch.
          }
        }
        val intentAction = if (scheme == "mailto") Intent.ACTION_SENDTO else Intent.ACTION_VIEW
        val viewIntent = Intent(intentAction, uri).apply {
          addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        activity.startActivity(viewIntent)
        invoke.resolve()
      } catch (ex: Exception) {
        invoke.reject(ex.message ?: "Failed to launch external URL")
      }
    }
  }

  @Command
  fun exitApp(invoke: Invoke) {
    invoke.resolve()
    activity.runOnUiThread {
      activity.moveTaskToBack(true)
    }
  }
}
