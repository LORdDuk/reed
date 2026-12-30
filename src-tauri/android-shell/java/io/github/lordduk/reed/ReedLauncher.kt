package io.github.lordduk.reed

import android.app.Activity
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.widget.RemoteViews
import androidx.activity.viewModels
import androidx.lifecycle.ViewModel
import io.github.lordduk.reed.android.ReedAndroidPlugin
import io.github.lordduk.reed.android.ReaderIntentHost
import io.github.lordduk.reed.android.ReaderRequests
import io.github.lordduk.reed.android.ReaderFontHost
import io.github.lordduk.reed.android.ReaderFontPicker
import io.github.lordduk.reed.android.ReaderLaunch

class ReaderLaunchState : ViewModel() {
  val requests = ReaderRequests()
}

// singleTask can recreate a killed process with the task's original VIEW/SEND,
// then deliver the actual request before Tauri has loaded its plugins.
abstract class ReedIntentActivity : TauriActivity(), ReaderFontHost, ReaderIntentHost {
  private val launchState by viewModels<ReaderLaunchState>()
  final override val readerRequests get() = launchState.requests
  final override val readerFontPicker = ReaderFontPicker(this)

  override fun onCreate(savedInstanceState: Bundle?) {
    if (savedInstanceState != null) {
      val action = intent?.action
      if (action == Intent.ACTION_VIEW || action == Intent.ACTION_SEND ||
        action == Intent.ACTION_SEND_MULTIPLE || ReaderLaunch.destination(action) != null) {
        setIntent(Intent(this, MainActivity::class.java).setAction(Intent.ACTION_MAIN))
      }
    }
    super.onCreate(savedInstanceState)
    ReedAndroidPlugin.receiveIntent(this, intent)
  }

  override fun onNewIntent(intent: Intent) {
    setIntent(intent)
    ReedAndroidPlugin.receiveIntent(this, intent)
    super.onNewIntent(intent)
  }
}

private fun readerIntent(context: Context, action: String) =
  Intent(context, MainActivity::class.java).apply {
    this.action = action
    flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
  }

// Static shortcuts clear the target task. Keep that task separate from the live reader.
class ReedShortcutActivity : Activity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    try {
      val action = intent.action ?: return
      if (ReaderLaunch.destination(action) != null && action != ReaderLaunch.CONTINUE) {
        startActivity(readerIntent(this, action))
      }
    } finally {
      finish()
    }
  }
}

class ReedContinueWidget : AppWidgetProvider() {
  override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
    val resume = PendingIntent.getActivity(
      context, 42, readerIntent(context, ReaderLaunch.CONTINUE),
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    )
    val views = RemoteViews(context.packageName, R.layout.reed_continue_widget)
    views.setOnClickPendingIntent(R.id.reed_continue, resume)
    manager.updateAppWidget(ids, views)
  }
}
