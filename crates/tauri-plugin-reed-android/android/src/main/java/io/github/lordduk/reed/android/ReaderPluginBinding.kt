package io.github.lordduk.reed.android

import java.lang.ref.WeakReference

/**
 * The process-level PluginManager only dispatches destruction to the currently
 * registered handle. On an overlapping launch we must retire the outgoing
 * instance ourselves. All lifecycle transitions run on the main thread.
 */
internal class ReaderPluginBinding<T : Any>(
  private val owner: (T) -> Any,
  private val registration: (T) -> Pair<String, String>?,
  private val dispose: (T) -> Unit,
) {
  @Volatile private var active: WeakReference<T>? = null
  private var detached: Pair<String, String>? = null
  val current: T? get() = active?.get()

  fun registrationFor(activity: Any): Pair<String, String>? {
    val old = current ?: return detached
    return if (owner(old) === activity) null else registration(old)
  }

  fun attach(plugin: T) {
    val old = current
    if (old === plugin) return
    active = WeakReference(plugin)
    detached = null
    if (old != null) dispose(old)
  }

  fun owns(plugin: T, activity: Any) = current === plugin && owner(plugin) === activity

  // Only the owner of the active registration may change service-wide state.
  fun detach(plugin: T, activity: Any): Boolean {
    if (!owns(plugin, activity)) return false
    detached = registration(plugin)
    active = null
    dispose(plugin)
    return true
  }
}
