package io.github.lordduk.reed.android

// Accessed on the owning Activity's main thread. A restored result can arrive
// before its listener or while the old Rust request still holds its permit.
internal class PickerResult<T : Any> {
  private var complete: ((T?) -> Unit)? = null
  private var recovered: T? = null
  private var ready: (() -> Unit)? = null
  private var disposed = false

  fun receive(value: T?) {
    if (disposed) return
    val callback = complete
    complete = null
    if (callback != null) {
      callback(value)
    } else if (value != null) {
      recovered = value
      ready?.invoke()
    }
  }

  fun listen(callback: (() -> Unit)?) {
    if (disposed) return
    val attached = ready == null && callback != null
    ready = callback
    if (attached && recovered != null) callback?.invoke()
  }

  fun takeRecovered(): T? = recovered.also { recovered = null }

  fun launch(callback: (T?) -> Unit, open: () -> Unit) {
    check(!disposed && complete == null)
    // An earlier automatic recovery may have timed out. Let an explicit retry
    // consume that grant once, without overwriting it with a second picker.
    takeRecovered()?.let { callback(it); return }
    complete = callback
    try {
      open()
    } catch (ex: Exception) {
      complete = null
      throw ex
    }
  }

  fun dispose() {
    disposed = true
    ready = null
    recovered = null
    val callback = complete
    complete = null
    callback?.invoke(null)
  }
}
