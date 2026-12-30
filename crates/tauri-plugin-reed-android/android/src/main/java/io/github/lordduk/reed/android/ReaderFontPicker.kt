package io.github.lordduk.reed.android

import android.app.Activity
import android.content.Intent
import android.net.Uri
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity

interface ReaderFontHost {
  val readerFontPicker: ReaderFontPicker
}

// Register before onCreate, so Android can redeliver a result even after a
// process restart. A temporary grant never travels through the WebView.
class ReaderFontPicker(activity: AppCompatActivity) {
  private val pending = PickerResult<Uri>()
  private val launcher = activity.registerForActivityResult(
    ActivityResultContracts.StartActivityForResult()
  ) { result ->
    pending.receive(if (result.resultCode == Activity.RESULT_OK) result.data?.data?.normalizeScheme() else null)
  }

  fun listen(callback: (() -> Unit)?) = pending.listen(callback)
  fun takeRecovered(): Uri? = pending.takeRecovered()
  fun dispose() = pending.dispose()

  fun launch(callback: (Uri?) -> Unit) = pending.launch(callback) {
    // Some document providers classify fonts as application/octet-stream.
    launcher.launch(Intent(Intent.ACTION_OPEN_DOCUMENT)
      .addCategory(Intent.CATEGORY_OPENABLE).setType("*/*"))
  }
}
