// AUTEVICO Mediaverse Podcasts - the Tauri plugin of the native Android part (registered in src-tauri/src/mobile.rs as 'MediaPlugin').
//
// Commands of the core:
// - listen { channel }: the channel through which button presses go to the UI
// - state { ... }: the player state (starts/updates the playback service and the widget)
// - library { queue, continue, latest }: the lists for Android Auto
// - multicast { on }: multicast reception for the Chromecast search (Wi-Fi drops multicast packets without the lock)
// - shake { on }: watch the acceleration sensor while the sleep timer runs (setting 'sleepShake'); shaking the phone sends the action
//   'shake' to the UI, which extends the sleep timer
// - remind { id, title, body, play, channel }: notification of a due reminder with a 'Play' button (since 3.5.5, see AppExtras)
// - shortcuts { items }: the quick actions of the app icon (since 3.5.5, see AppExtras); a chosen one arrives as the action 'shortcut'
// - pip { w, h }: picture in picture for video podcasts (since 3.5.5)
//
// It also keeps the WebView running while an episode plays and the program is in the background (see keepAlive).
package com.autevico.mediaverse.podcasts

import android.app.Activity
import android.app.Application
import android.app.PictureInPictureParams
import android.content.Context
import android.content.Intent
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Rational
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

/** Source and target of copyFile: each a file path or a content:// address */
@InvokeArg
class CopyArgs {
  var from: String = ""
  var to: String = ""
}

@TauriPlugin
class MediaPlugin(private val activity: Activity) : Plugin(activity) {
  private val main = Handler(Looper.getMainLooper())
  private var webView: WebView? = null
  private var multicastLock: WifiManager.MulticastLock? = null
  private var shakeListener: SensorEventListener? = null

  override fun load(webView: WebView) {
    this.webView = webView
    // The renderer of the WebView stays important while the program is in the background, so that Android does not end it to save memory
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      webView.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
    }
    keepAlive()
    // (a quick action of the app icon that started the program - sent as soon as the core listens)
    AppExtras.takeShortcut(activity.intent)?.let { MediaBridge.pendingShortcut = it }
  }

  /** The program was already running and a quick action of the app icon brought it to the front */
  override fun onNewIntent(intent: Intent) {
    val k = AppExtras.takeShortcut(intent) ?: return
    if (!MediaBridge.send("shortcut", kind = k)) MediaBridge.pendingShortcut = k
  }

  @Command
  fun remind(invoke: Invoke) {
    val args = invoke.getArgs()
    val ctx = activity.applicationContext
    main.post { AppExtras.remind(ctx, args) }
    invoke.resolve()
  }

  /**
   * Picture in picture (since 3.5.5): the activity becomes a small window in front of other apps (Android 8+; the manifest declares
   * supportsPictureInPicture, see tools/android-extras.mjs). args { w, h }: aspect ratio of the video, kept within the limits of Android
   * (1:2.39 to 2.39:1). The UI shows only the video while the window is that small.
   */
  @Command
  fun pip(invoke: Invoke) {
    val args = invoke.getArgs()
    main.post {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
        var w = args.optInt("w", 16).coerceAtLeast(1)
        var h = args.optInt("h", 9).coerceAtLeast(1)
        if (w > h * 2.39) w = (h * 2.39).toInt()
        if (h > w * 2.39) h = (w * 2.39).toInt()
        try {
          activity.enterPictureInPictureMode(PictureInPictureParams.Builder().setAspectRatio(Rational(w, h)).build())
        } catch (e: Exception) {
          // (switched off for the app in the system settings, or not supported by the device)
        }
      }
    }
    invoke.resolve()
  }

  @Command
  fun shortcuts(invoke: Invoke) {
    val args = invoke.getArgs()
    val ctx = activity.applicationContext
    main.post { AppExtras.shortcuts(ctx, args) }
    invoke.resolve()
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
    MediaBridge.pendingShortcut?.let { if (MediaBridge.send("shortcut", kind = it)) MediaBridge.pendingShortcut = null }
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

  /**
   * Copies a file (see copy_file in mobile.rs). The file dialogs of Android give content:// addresses, which only the ContentResolver can
   * open - Rust cannot. The copy runs on its own thread (files can be large); "wt" truncates a file that is overwritten.
   */
  @Command
  fun copyFile(invoke: Invoke) {
    val args = invoke.parseArgs(CopyArgs::class.java)
    val resolver = activity.applicationContext.contentResolver
    Thread {
      try {
        val input = if (args.from.startsWith("content:")) resolver.openInputStream(Uri.parse(args.from)) else java.io.FileInputStream(args.from)
        val output = if (args.to.startsWith("content:")) resolver.openOutputStream(Uri.parse(args.to), "wt") else java.io.FileOutputStream(args.to)
        if (input == null || output == null) throw java.io.IOException("cannot open the file")
        input.use { i -> output.use { o -> i.copyTo(o) } }
        invoke.resolve()
      } catch (e: Exception) {
        invoke.reject(e.message ?: "copy failed")
      }
    }.start()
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

  /**
   * Shake detection for the sleep timer: the acceleration without gravity (linear acceleration, otherwise the raw acceleration minus
   * 9.81) above 14 m/s² counts as a jolt; two jolts within 1.2 seconds are a shake. After a shake there is a pause of 3 seconds, so that one
   * shake does not extend the timer several times. The sensor is only on while the UI asks for it (sleep timer running, setting on).
   */
  @Command
  fun shake(invoke: Invoke) {
    val on = invoke.getArgs().optBoolean("on", false)
    main.post {
      val sm = activity.applicationContext.getSystemService(Context.SENSOR_SERVICE) as? SensorManager
      if (!on || sm == null) {
        shakeListener?.let { sm?.unregisterListener(it) }
        shakeListener = null
        return@post
      }
      if (shakeListener != null) return@post
      val linear = sm.getDefaultSensor(Sensor.TYPE_LINEAR_ACCELERATION)
      val sensor = linear ?: sm.getDefaultSensor(Sensor.TYPE_ACCELEROMETER) ?: return@post
      val l = object : SensorEventListener {
        var lastJolt = 0L
        var quietUntil = 0L
        override fun onSensorChanged(e: SensorEvent) {
          val (x, y, z) = Triple(e.values[0], e.values[1], e.values[2])
          var a = Math.sqrt((x * x + y * y + z * z).toDouble())
          if (linear == null) a = Math.abs(a - SensorManager.GRAVITY_EARTH)
          val now = SystemClock.elapsedRealtime()
          if (a < 14 || now < quietUntil) return
          if (now - lastJolt < 1200) {
            lastJolt = 0
            quietUntil = now + 3000
            MediaBridge.send("shake")
          } else {
            lastJolt = now
          }
        }
        override fun onAccuracyChanged(s: Sensor?, acc: Int) {}
      }
      sm.registerListener(l, sensor, SensorManager.SENSOR_DELAY_UI)
      shakeListener = l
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
