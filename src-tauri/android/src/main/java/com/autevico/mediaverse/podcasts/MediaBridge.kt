// AUTEVICO Mediaverse Podcasts - shared state of the native Android part (see src-tauri/src/mobile.rs for the overview).
//
// The WebView plays the episodes; the native part only shows and controls that playback. This object connects its pieces:
// - MediaPlugin (the Tauri plugin) receives the player state and the library lists from the core and stores them here,
// - PlaybackService (foreground service, media session, notification, Android Auto) and PlayerWidget (home screen widget) read them,
// - their buttons send actions back to the UI through the channel that the core registered (event 'media:remote' in the UI).
package com.autevico.mediaverse.podcasts

import android.content.Context
import android.content.Intent
import app.tauri.plugin.Channel
import app.tauri.plugin.JSObject
import org.json.JSONObject

object MediaBridge {
  /** Channel to the core (null until the core has started, or when the program is not running) */
  @Volatile var channel: Channel? = null

  /** Player state from the UI: { playing, id, title, show, art, position, duration, rate, hasNext, skipBack, skipFwd, labels{...} } */
  @Volatile var state: JSONObject = JSONObject()

  /** Lists for Android Auto: { queue: [...], continue: [...], latest: [...] }, each item { id, title, show, art, duration, position } */
  @Volatile var library: JSONObject = JSONObject()

  /** The running playback service (null if it is not running) */
  @Volatile var service: PlaybackService? = null

  /** A quick action of the app icon that arrived before the core registered its channel (sent by MediaPlugin.listen) */
  @Volatile var pendingShortcut: String? = null

  /** Time (elapsedRealtime) at which 'state' was received: the position runs on from there while playing */
  @Volatile var stateAt: Long = 0

  fun playing(): Boolean = state.optBoolean("playing", false)
  fun hasEpisode(): Boolean = state.optLong("id", 0) > 0

  /** A text of the UI in its language (the native part has no translations of its own) */
  fun label(key: String, fallback: String): String {
    val l = state.optJSONObject("labels") ?: return fallback
    val v = l.optString(key, "")
    return if (v.isEmpty()) fallback else v
  }

  /**
   * Sends a button press to the UI: action = play, pause, toggle, back, forward, next, seek (pos in seconds), playId (id of an episode),
   * shortcut (since 3.5.5: kind = the quick action of the app icon, see AppExtras). Returns false if the program does not run (no
   * channel) - the caller then opens the program instead.
   */
  fun send(action: String, id: Long = 0, pos: Double = -1.0, kind: String = ""): Boolean {
    val c = channel ?: return false
    val o = JSObject()
    o.put("action", action)
    if (kind.isNotEmpty()) o.put("kind", kind)
    if (id > 0) o.put("id", id)
    if (pos >= 0) o.put("pos", pos)
    return try {
      c.send(o)
      true
    } catch (e: Exception) {
      false
    }
  }

  /** Opens the program (used when a button is pressed while it is not running) */
  fun openApp(context: Context) {
    val i = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return
    i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
    context.startActivity(i)
  }
}
