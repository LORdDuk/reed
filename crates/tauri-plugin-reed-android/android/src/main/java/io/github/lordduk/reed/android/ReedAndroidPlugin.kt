package io.github.lordduk.reed.android

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.view.ActionMode
import android.view.KeyEvent
import android.view.View
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.ActivityResult
import androidx.appcompat.app.AppCompatActivity
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.view.ViewCompat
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
import app.tauri.plugin.PluginManager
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
class SelectionToolbarArgs {
  var visible: Boolean = false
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
class TtsCommandArgs {
  var sessionId = ""
  var action = ""
  var title = ""
  var blocks: List<String> = emptyList()
  var boundaries: List<Int> = emptyList()
  var index = 0
  var rate = 1f
  var voiceId = ""
  var sleep = 0
}

@InvokeArg
class DocumentNameArgs {
  var uri: String = ""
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
    private const val EVENT_FONT_READY = "reader-font-ready"
    private const val ALLOWED_MANIFEST_URL =
      "https://raw.githubusercontent.com/LORdDuk/reed/release-metadata/android-latest.json"
    private const val MAX_MANIFEST_BYTES = 256 * 1024
    private const val MAX_REDIRECTS = 5
    private val ALLOWED_MANIFEST_HOSTS = setOf(
      "raw.githubusercontent.com",
      "github.com",
      "objects.githubusercontent.com",
    )

    private val binding = ReaderPluginBinding<ReedAndroidPlugin>(
      owner = { it.activity },
      registration = { it.handle?.let { handle -> handle.name to handle.config } },
      dispose = { it.disposeInstance() },
    )

    fun onReaderWebViewCreated(owner: Activity, webView: WebView) {
      if (owner.isDestroyed || owner.isFinishing) return
      val (name, config) = binding.registrationFor(owner) ?: return
      PluginManager.load(webView, name, ReedAndroidPlugin(owner), config)
    }

    fun onSelectionModeStarted(owner: Activity, mode: ActionMode) {
      val plugin = binding.current ?: return
      if (plugin.activity !== owner) return
      plugin.selectionMode.started(mode, plugin.readerWebView?.get()?.hasFocus() == true)
    }

    fun onSelectionModeFinished(owner: Activity, mode: ActionMode) {
      val plugin = binding.current ?: return
      if (plugin.activity === owner) plugin.selectionMode.finished(mode)
    }

    fun handleKeyEvent(owner: Activity, event: KeyEvent): Boolean {
      val plugin = binding.current ?: return false
      return plugin.activity === owner && plugin.onDispatchKeyEvent(event)
    }

    // Called directly by the receiving Activity, even before Tauri has a
    // plugin. PluginManager.onNewIntent does not identify its originating UI.
    fun receiveIntent(owner: Activity, intent: Intent?) {
      val request = extractReaderIntent(intent) ?: return
      val plugin = binding.current
      if (plugin != null && plugin.activity === owner && plugin.startupConsumed &&
        plugin.hasListener(EVENT_INTENT_RECEIVED)) {
        plugin.trigger(EVENT_INTENT_RECEIVED, plugin.buildIntentPayload(request.action, request.uris))
      } else {
        (owner as ReaderIntentHost).readerRequests.add(request)
      }
    }
  }

  private var startupConsumed = false

  @Volatile
  private var volumeKeyPagingEnabled = false
  private var cancelVoiceProbe: (() -> Unit)? = null
  private val selectionMode = ReaderSelectionMode(activity) { readerWebView?.get() }
  private var readerWebView: WeakReference<WebView>? = null
  private var backgrounded = false
  private var latestSpeech: SpeechEvent? = null
  private val bgExecutor: ExecutorService = Executors.newFixedThreadPool(2)

  private class PendingWork(private val invoke: Invoke, private val block: () -> Unit) : Runnable {
    override fun run() = block()
    fun cancel() { invoke.reject("Reader activity closed") }
  }

  private fun runBackground(invoke: Invoke, block: () -> Unit) {
    if (bgExecutor.isShutdown) {
      invoke.reject("Plugin is shutting down")
      return
    }
    try {
      bgExecutor.execute(PendingWork(invoke, block))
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
    binding.attach(this)
    val appCompat = activity as? AppCompatActivity
    appCompat?.runOnUiThread {
      if (binding.current === this) appCompat.onBackPressedDispatcher.addCallback(appCompat, backCallback)
    }
  }

  override fun onPause(activity: AppCompatActivity) {
    if (!binding.owns(this, activity)) return super.onPause(activity)
    backgrounded = true
    selectionMode.update(false)
    super.onPause(activity)
  }

  override fun onResume(activity: AppCompatActivity) {
    super.onResume(activity)
    if (!binding.owns(this, activity)) return
    backgrounded = false
    latestSpeech?.let { event ->
      latestSpeech = null
      runCatching { emitSpeech(event) }
    }
  }

  private fun emitSpeech(event: SpeechEvent) {
    // A suspended WebView must not accumulate one callback per paragraph.
    if (backgrounded) {
      latestSpeech = event
      return
    }
    trigger(EVENT_TTS, JSObject().apply {
      put("sessionId", event.sessionId)
      put("type", event.type)
      put("index", event.index)
      put("sleep", event.sleep)
      event.attachment?.let { snapshot ->
        put("attachId", snapshot.requestId)
        put("totalBlocks", snapshot.total)
        put("rate", snapshot.rate)
        put("voiceId", snapshot.voice)
        put("title", snapshot.title)
      }
    })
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
      backCallback.isEnabled = binding.current === this && hasListener(EVENT_BACK_PRESSED)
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

  // Older WebViews expose zero CSS safe-area values even when the activity is
  // edge-to-edge. Fit the content frame once and pass only the remaining insets
  // to the WebView, so newer versions don't add a second safe area.
  private fun fitReaderWindow() {
    val content = activity.findViewById<View>(android.R.id.content) ?: return
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val types = WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
      val safe = insets.getInsets(types)
      val bottom = maxOf(safe.bottom, insets.getInsets(WindowInsetsCompat.Type.ime()).bottom)
      view.setPadding(safe.left, safe.top, safe.right, bottom)
      insets.inset(safe.left, safe.top, safe.right, bottom)
    }
    ViewCompat.requestApplyInsets(content)
  }

  override fun load(webView: WebView) {
    if (activity.isDestroyed || binding.current !== this) return
    readerWebView = WeakReference(webView)
    activity.runOnUiThread {
      if (binding.current === this) {
        fitReaderWindow()
        // Rebind after Activity recreation without retaining the previous WebView.
        ReadingService.publish = { event -> binding.current?.emitSpeech(event) }
      }
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
      // Exclusion rects give gestures to the app. Keep BOTH edges available for Back.
      webView.setSystemGestureExclusionRects(emptyList())
    }
    updateBackCallbackState()
  }

  private fun disposeInstance() {
    backCallback.remove()
    volumeKeyPagingEnabled = false
    latestSpeech = null
    readerWebView = null
    selectionMode.dispose()
    (activity as? ReaderFontHost)?.readerFontPicker?.dispose()
    cancelVoiceProbe?.invoke()
    // shutdownNow returns queued tasks without running them. Always finish
    // their Invokes so a waiting Rust worker releases its permit.
    bgExecutor.shutdownNow().filterIsInstance<PendingWork>().forEach { it.cancel() }
  }

  override fun onDestroy(activity: AppCompatActivity) {
    if (binding.detach(this, activity)) {
      if (activity.isFinishing && !activity.isChangingConfigurations) ReadingService.stopAll()
      ReadingService.publish = null
    }
    super.onDestroy(activity)
  }

  @Command
  override fun registerListener(invoke: Invoke) {
    super.registerListener(invoke)
    updateBackCallbackState()
    updateFontListener()
  }

  @Command
  override fun removeListener(invoke: Invoke) {
    super.removeListener(invoke)
    updateBackCallbackState()
    updateFontListener()
  }

  private fun updateFontListener() {
    activity.runOnUiThread {
      if (activity.isDestroyed || binding.current !== this) return@runOnUiThread
      val picker = (activity as? ReaderFontHost)?.readerFontPicker ?: return@runOnUiThread
      if (hasListener(EVENT_FONT_READY)) {
        picker.listen { trigger(EVENT_FONT_READY, JSObject()) }
      } else {
        picker.listen(null)
      }
    }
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
  fun setSelectionToolbar(invoke: Invoke) {
    val args = invoke.parseArgs(SelectionToolbarArgs::class.java)
    activity.runOnUiThread {
      try {
        if (args.visible) {
          check(binding.current === this && !backgrounded && readerWebView?.get()?.hasFocus() == true)
        }
        val hidden = selectionMode.update(args.visible)
        invoke.resolve(JSObject().apply { put("hidden", hidden) })
      } catch (ex: Exception) {
        selectionMode.update(false)
        invoke.reject(ex.message ?: "Unable to coordinate selection toolbar")
      }
    }
  }

  @Command
  fun readerMetrics(invoke: Invoke) {
    activity.runOnUiThread {
      try {
        val view = readerWebView?.get() ?: activity.window.decorView
        val insets = ViewCompat.getRootWindowInsets(view)
          ?.getInsets(WindowInsetsCompat.Type.systemGestures())
        val battery = runCatching {
          activity.getSystemService(android.os.BatteryManager::class.java)
            ?.getIntProperty(android.os.BatteryManager.BATTERY_PROPERTY_CAPACITY)
        }.getOrNull()
        invoke.resolve(JSObject().apply {
          // All dimensions are physical pixels. JS converts them using the viewport width.
          put("width", view.width)
          put("backLeft", insets?.left ?: 0)
          put("backRight", insets?.right ?: 0)
          if (battery != null && battery in 0..100) put("battery", battery)
        })
      } catch (ex: Exception) {
        invoke.reject(ex.message ?: "Failed to read Android reader metrics")
      }
    }
  }

  @Command
  fun setSystemBars(invoke: Invoke) {
    val args = invoke.parseArgs(SystemBarsArgs::class.java)
    activity.runOnUiThread {
      try {
        val window = activity.window
        WindowCompat.setDecorFitsSystemWindows(window, false)
        activity.findViewById<View>(android.R.id.content)?.setBackgroundColor(parseBarColor(args.statusBarColor))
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
    activity.runOnUiThread {
      if (binding.current !== this) return@runOnUiThread invoke.reject("Reader activity closed")
      cancelVoiceProbe?.invoke()
      val handler = android.os.Handler(android.os.Looper.getMainLooper())
      var probe: AndroidTtsEngine? = null
      fun finish(success: Boolean) {
        cancelVoiceProbe = null
        handler.removeCallbacksAndMessages(null)
        try {
          val arr = JSArray()
          val defaultName = if (success) probe?.defaultName() else null
          if (success) probe?.voices()?.forEach { voice ->
            arr.put(JSObject().apply {
              put("voiceURI", voice.name)
              put("name", "${voice.locale.getDisplayName(Locale.getDefault())} (${voice.name})")
              put("lang", voice.locale.toLanguageTag())
              put("default", voice.name == defaultName)
            })
          }
          invoke.resolve(JSObject().apply { put("voices", arr) })
        } catch (ex: Exception) {
          invoke.reject(ex.message ?: "Failed to list TTS voices")
        } finally {
          probe?.shutdown()
        }
      }
      try {
        probe = AndroidTtsEngine(activity.applicationContext, ::finish) { _, _ -> }
        cancelVoiceProbe = { finish(false) }
        handler.postDelayed({ finish(false) }, 15_000L)
      } catch (ex: Exception) {
        invoke.reject(ex.message ?: "Failed to initialize TTS")
      }
    }
  }

  @Command
  fun ttsCommand(invoke: Invoke) {
    val args = invoke.parseArgs(TtsCommandArgs::class.java)
    activity.runOnUiThread {
      try {
        check(binding.current === this)
        if (args.action == "start") {
          ReadingService.start(activity.applicationContext, SpeechQueue(
            args.sessionId, args.title.take(160).ifBlank { "留白听书" }, args.blocks,
            args.index, args.boundaries, args.rate, args.voiceId,
          ))
        } else {
          ReadingService.control(args.sessionId, SpeechControl(args.action, args.rate, args.voiceId, args.sleep))
        }
        invoke.resolve()
      } catch (ex: Exception) {
        if (args.action == "start" && ex is IllegalStateException) {
          invoke.reject("系统限制后台启动，请返回留白后重新开始听书。")
        } else {
          invoke.reject(ex.message ?: "Failed to control TTS")
        }
      }
    }
  }

  @Command
  fun pickReaderFont(invoke: Invoke) {
    activity.runOnUiThread {
      try {
        check(binding.current === this)
        (activity as ReaderFontHost).readerFontPicker.launch { readerFontResult(invoke, it) }
      } catch (ex: Exception) {
        invoke.reject("无法打开字体选择器")
      }
    }
  }

  @Command
  fun recoverReaderFont(invoke: Invoke) {
    activity.runOnUiThread {
      if (binding.current !== this) return@runOnUiThread invoke.reject("Reader activity closed")
      readerFontResult(invoke, (activity as? ReaderFontHost)?.readerFontPicker?.takeRecovered())
    }
  }

  private fun readerFontResult(invoke: Invoke, uri: Uri?) {
    if (uri == null) {
      invoke.resolve()
      return
    }
    if (!uri.scheme.equals("content", ignoreCase = true)) {
      invoke.reject("请从系统文件选择器选择字体")
      return
    }
    runBackground(invoke) {
      try {
        val name = runCatching { displayName(uri) }.getOrNull()
          ?: SafTreeBridge.literalName(uri.lastPathSegment?.substringAfterLast('/'))
          ?: throw IllegalArgumentException("缺少可用的字体文件名")
        invoke.resolve(JSObject().apply {
          put("uri", uri.toString())
          put("name", name)
        })
      } catch (ex: Exception) {
        invoke.reject("无法读取字体文件名")
      }
    }
  }

  private fun displayName(uri: Uri): String? {
    val column = android.provider.OpenableColumns.DISPLAY_NAME
    return activity.contentResolver.query(uri, arrayOf(column), null, null, null)?.use { cursor ->
      val index = cursor.getColumnIndex(column)
      if (index >= 0 && cursor.moveToFirst()) SafTreeBridge.literalName(cursor.getString(index)) else null
    }
  }

  // Only the host calls this, after successfully opening a document selected by the user.
  @Command
  fun documentDisplayName(invoke: Invoke) {
    val uri = Uri.parse(invoke.parseArgs(DocumentNameArgs::class.java).uri).normalizeScheme()
    if (!uri.scheme.equals("content", ignoreCase = true)) {
      invoke.resolve()
      return
    }
    runBackground(invoke) {
      val name = try {
        displayName(uri)
      } catch (_: Exception) {
        null // Some providers expose only a stream. Keep the original URI fallback.
      }
      invoke.resolve(JSObject().apply { put("name", name.orEmpty()) })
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
    val treeUri = result.data?.data?.normalizeScheme()
    if (treeUri == null || !treeUri.scheme.equals("content", ignoreCase = true)) {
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
      Uri.parse(args.treeUri.trim()).normalizeScheme()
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
    activity.runOnUiThread {
      if (binding.current !== this) return@runOnUiThread invoke.reject("Reader activity closed")
      val (items, overflow) = (activity as ReaderIntentHost).readerRequests.drain()
      startupConsumed = true
      val array = JSArray()
      items.forEach { array.put(buildIntentPayload(it.action, it.uris)) }
      invoke.resolve(JSObject().apply {
        put("items", array)
        put("overflow", overflow)
      })
    }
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
      if (binding.current === this) {
        ReadingService.stopAll()
        activity.moveTaskToBack(true)
      }
    }
  }
}
