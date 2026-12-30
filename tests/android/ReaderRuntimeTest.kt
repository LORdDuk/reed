package io.github.lordduk.reed.android

import java.util.Locale

// JVM-only tests for overlapping Android activities, delayed grants, queued
// intents and engine selection. No Android framework objects are required.
private class Session(val activity: Any) {
  val picker = PickerResult<String>()
  var cleanups = 0
  fun close() {
    cleanups++
    picker.dispose()
  }
}

private fun bindings(destroyFirst: Boolean) {
  val registration = "reed-android" to "{}"
  val binding = ReaderPluginBinding<Session>({ it.activity }, { registration }, { it.close() })
  val a = Session(Any())
  val b = Session(Any())
  var cancelled = 0
  var stopped = 0
  fun destroy(session: Session, owner: Any, finishing: Boolean) {
    if (binding.detach(session, owner) && finishing) stopped++
  }
  check(binding.registrationFor(a.activity) == null)
  binding.attach(a)
  a.picker.launch({ check(it == null); cancelled++ }) {}
  if (destroyFirst) destroy(a, a.activity, false)
  check(binding.registrationFor(b.activity) == registration)
  binding.attach(b)
  binding.attach(b)
  check(binding.registrationFor(b.activity) == null)
  check(!binding.owns(b, a.activity))
  // Tauri may dispatch A's destruction only to B once the handle was replaced.
  destroy(b, a.activity, true)
  destroy(a, a.activity, true)
  a.picker.receive("late")
  check(binding.owns(b, b.activity) && stopped == 0)
  check(cancelled == 1 && a.cleanups == 1 && b.cleanups == 0)
  var grant = ""
  b.picker.launch({ grant = it!! }) { b.picker.receive("new") }
  check(grant == "new")
  destroy(b, b.activity, true)
  destroy(b, b.activity, true)
  check(stopped == 1 && b.cleanups == 1 && binding.current == null)
}

private fun restoredPicker() {
  val picker = PickerResult<String>()
  var ready = 0
  picker.receive("font-1")
  picker.listen { ready++ }
  picker.listen { ready++ }
  check(ready == 1)
  // The Rust recovery timed out without consuming the grant.
  var grants = listOf<String?>()
  picker.launch({ grants = grants + it }) { error("must not replace the grant") }
  check(grants == listOf("font-1") && picker.takeRecovered() == null)
  picker.receive("font-2")
  check(ready == 2 && picker.takeRecovered() == "font-2" && picker.takeRecovered() == null)
  check(runCatching { picker.launch({}) { error("no picker") } }.isFailure)
  picker.launch({ grants = grants + it }) {}
  check(runCatching { picker.launch({}) {} }.isFailure)
  picker.receive(null)
  picker.dispose()
  check(grants == listOf("font-1", null))
}

private fun externalRequests() {
  val inbox = ReaderRequests()
  val view = ReaderRequest("view", listOf("content://docs/A"))
  val other = ReaderRequest("view", listOf("content://docs/B"))
  val share = ReaderRequest("send", view.uris)
  val many = ReaderRequest("send_multiple", view.uris + other.uris)
  val recent = ReaderRequest("recent", emptyList())
  for (items in listOf(listOf(view, other), listOf(view, share), listOf(share, view),
    listOf(view, recent, many, other))) {
    items.forEach(inbox::add)
    check(inbox.drain() == (items to false))
    check(inbox.drain().first.isEmpty())
  }
  val max = ReaderRequest("send_multiple", List(101) { "content://docs/$it" })
  repeat(3) { inbox.add(max) }
  check(inbox.drain() == (listOf(max, max) to true))
  check(inbox.drain() == (emptyList<ReaderRequest>() to false))
}

private fun offlineVoices() {
  val choices = listOf("en" to Locale.US, "tw" to Locale.TAIWAN, "sys" to Locale.JAPAN,
    "cn" to Locale.SIMPLIFIED_CHINESE, "pref" to Locale.FRANCE, "sys" to Locale.JAPAN)
  val calls = mutableListOf<String>()
  fun choose(preferred: String, successful: String) = selectOfflineVoice(
    choices, preferred, "sys", { it.first }, { it.second },
    select = {
      calls.add(it.first)
      if (it.first == "pref") error("engine rejected a listed voice")
      it.first == successful
    },
    embedded = { calls.add("embedded"); successful == "embedded" },
  )
  check(choose("pref", "cn") && calls == listOf("pref", "sys", "cn"))
  calls.clear()
  check(choose("gone", "embedded") && calls == listOf("sys", "cn", "tw", "en", "pref", "embedded"))
  calls.clear()
  check(!choose("sys", "missing") && calls.count { it == "sys" } == 1)
}

fun main() {
  bindings(true)
  bindings(false)
  restoredPicker()
  externalRequests()
  offlineVoices()
  println("Reader runtime checks passed")
}
