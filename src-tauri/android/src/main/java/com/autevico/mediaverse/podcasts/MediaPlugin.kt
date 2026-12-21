// AUTEVICO Mediaverse Podcasts - the Tauri plugin of the native Android part (registered in src-tauri/src/mobile.rs as 'MediaPlugin').
//
// Commands of the core:
// - listen { channel }: the channel through which button presses go to the UI
// - state { ... }: the player state (starts/updates the playback service and the widget)
// - library { queue, continue, latest }: the lists for Android Auto
// - multicast { on }: multicast reception for the Chromecast search (Wi-Fi drops multicast packets without the lock)
//
// It also keeps the WebView running while an episode plays and the program is in the background (see keepAlive).
package com.autevico.mediaverse.podcasts

import android.app.Activity
import android.app.Application
import android.content.Context
import android.content.Intent
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.webkit.WebView
import androidx.core.content.ContextCompat
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin

@InvokeArg
class ListenArgs {
  lateinit var channel: Channel
}

@TauriPlugin
class MediaPlugin(private val activity: Activity) : Plugin(activity) {
  private val main = Handler(Looper.getMainLooper())
  private var webView: WebView? = null
  private var multicastLock: WifiManager.MulticastLock? = null

  override fun load(webView: WebView) {
    this.webView = webView
    // The renderer of the WebView stays important while the program is in the background, so that Android does not end it to save memory
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      webView.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
    }
    keepAlive()
  }

  /**
   * The activity pauses its WebView when it goes into the background (screen off, other app in front) - that can stop the playback and
   * the timers of the player. While an episode plays, the WebView is resumed right afterwards (the playback service keeps the process
   * itself alive).
   */
  private fun keepAlive() {
    activity.application.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
      override fun onActivityPaused(a: Activity) {
        if (a === activity && MediaBridge.playing()) {
          main.post {
            webView?.onResume()
            webView?.resumeTimers()
          }
        }
      }
      override fun onActivityStopped(a: Activity) = onActivityPaused(a)
      override fun onActivityCreated(a: Activity, b: Bundle?) {}
      override fun onActivityStarted(a: Activity) {}
      override fun onActivityResumed(a: Activity) {}
      override fun onActivitySaveInstanceState(a: Activity, b: Bundle) {}
      override fun onActivityDestroyed(a: Activity) {
        if (a === activity) MediaBridge.channel = null
      }
    })
  }

  @Command
  fun listen(invoke: Invoke) {
    val args = invoke.parseArgs(ListenArgs::class.java)
    MediaBridge.channel = args.channel
    invoke.resolve()
  }

  @Command
  fun state(invoke: Invoke) {
    MediaBridge.state = invoke.getArgs()
    MediaBridge.stateAt = SystemClock.elapsedRealtime()
    val ctx = activity.applicationContext
    main.post { update(ctx) }
    invoke.resolve()
  }

  @Command
  fun library(invoke: Invoke) {
    MediaBridge.library = invoke.getArgs()
    main.post { MediaBridge.service?.libraryChanged() }
    invoke.resolve()
  }

  @Command
  fun multicast(invoke: Invoke) {
    val on = invoke.getArgs().optBoolean("on", false)
    main.post {
      try {
        if (on && multicastLock == null) {
          val wifi = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
          multicastLock = wifi.createMulticastLock("podcasts-cast").apply {
            setReferenceCounted(false)
            acquire()
          }
        } else if (!on) {
          multicastLock?.release()
          multicastLock = null
        }
      } catch (e: Exception) {
        // without the lock the search may find fewer devices - not an error of the playback
      }
    }
    invoke.resolve()
  }

  /** Starts the playback service when an episode starts playing, updates it otherwise, ends it when no episode is loaded any more */
  private fun update(ctx: Context) {
    val svc = MediaBridge.service
    if (svc != null) {
      if (MediaBridge.hasEpisode()) svc.refresh() else svc.stopSelf()
    } else if (MediaBridge.playing()) {
      try {
        ContextCompat.startForegroundService(ctx, Intent(ctx, PlaybackService::class.java))
      } catch (e: Exception) {
        // (Android 12+ refuses it while the program is in the background - it is started with the next play in the foreground)
      }
    }
    PlayerWidget.updateAll(ctx)
  }
}
