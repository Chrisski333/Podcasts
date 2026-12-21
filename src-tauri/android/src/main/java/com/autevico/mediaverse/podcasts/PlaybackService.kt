// AUTEVICO Mediaverse Podcasts - playback service of the Android version (see src-tauri/src/mobile.rs for the overview).
//
// - Foreground service of the type 'mediaPlayback' while an episode plays: Android does not stop the program when the screen is off or
//   another app is in front. A partial wake lock and a Wi-Fi lock keep the processor and the network awake while it plays (streaming).
//   When paused, the notification stays (it can be swiped away) but the service is no foreground service any more.
// - Media session: controls on the lock screen and in the quick settings, Bluetooth and headset buttons, Android Auto.
// - Media browser (MediaBrowserServiceCompat): the lists of Android Auto - Up next, Continue listening, newest episodes.
//
// The service does not play anything itself: every button is passed to the UI (MediaBridge.send), whose player reports the new state
// back (MediaPlugin.state → refresh()).
package com.autevico.mediaverse.podcasts

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.support.v4.media.MediaBrowserCompat
import android.support.v4.media.MediaDescriptionCompat
import android.support.v4.media.MediaMetadataCompat
import android.support.v4.media.session.MediaSessionCompat
import android.support.v4.media.session.PlaybackStateCompat
import androidx.core.app.NotificationCompat
import androidx.media.MediaBrowserServiceCompat
import java.net.HttpURLConnection
import java.net.URL
import kotlin.concurrent.thread

class PlaybackService : MediaBrowserServiceCompat() {
  companion object {
    const val CHANNEL_ID = "playback"
    const val NOTIFICATION_ID = 4711
    // Ids of the browse tree of Android Auto
    private const val ROOT = "root"
    private val LISTS = listOf("queue", "continue", "latest")

    /** Cover of the current episode (also used by the widget); loaded once per address */
    @Volatile var art: Bitmap? = null
    @Volatile private var artUrl: String = ""
  }

  private lateinit var session: MediaSessionCompat
  private val main = Handler(Looper.getMainLooper())
  private var foreground = false
  private var wakeLock: PowerManager.WakeLock? = null
  private var wifiLock: WifiManager.WifiLock? = null

  override fun onCreate() {
    super.onCreate()
    MediaBridge.service = this
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      val nm = getSystemService(NotificationManager::class.java)
      val ch = NotificationChannel(CHANNEL_ID, MediaBridge.label("app", "Podcasts"), NotificationManager.IMPORTANCE_LOW)
      ch.setShowBadge(false)
      nm.createNotificationChannel(ch)
    }
    session = MediaSessionCompat(this, "MediaversePodcasts")
    session.setCallback(object : MediaSessionCompat.Callback() {
      override fun onPlay() = act("play")
      override fun onPause() = act("pause")
      override fun onStop() = act("pause")
      override fun onSkipToNext() = act("next")
      override fun onSkipToPrevious() = act("back")
      override fun onFastForward() = act("forward")
      override fun onRewind() = act("back")
      override fun onSeekTo(pos: Long) {
        MediaBridge.send("seek", pos = pos / 1000.0)
      }
      override fun onCustomAction(action: String?, extras: Bundle?) {
        if (action != null) act(action)
      }
      override fun onPlayFromMediaId(mediaId: String?, extras: Bundle?) {
        val id = mediaId?.toLongOrNull() ?: return
        if (!MediaBridge.send("playId", id = id)) MediaBridge.openApp(this@PlaybackService)
      }
    })
    session.setSessionActivity(openIntent())
    session.isActive = true
    sessionToken = session.sessionToken
    // A service started with startForegroundService must become a foreground service at once
    goForeground(buildNotification())
    refresh()
  }

  private fun act(action: String) {
    if (!MediaBridge.send(action)) MediaBridge.openApp(this)
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    refresh()
    return START_NOT_STICKY
  }

  /** The program was swiped away from the recent apps: without playback the service ends too */
  override fun onTaskRemoved(rootIntent: Intent?) {
    if (!MediaBridge.playing()) stopSelf()
  }

  override fun onDestroy() {
    MediaBridge.service = null
    releaseLocks()
    session.isActive = false
    session.release()
    stopForegroundCompat(true)
    super.onDestroy()
  }

  /* ---------- State ---------- */

  /** Shows the current state (from MediaBridge.state) in the media session and the notification */
  fun refresh() {
    val s = MediaBridge.state
    val playing = MediaBridge.playing()
    loadArt(s.optString("art", ""))
    val durMs = (s.optDouble("duration", 0.0) * 1000).toLong()
    val meta = MediaMetadataCompat.Builder()
      .putString(MediaMetadataCompat.METADATA_KEY_MEDIA_ID, s.optLong("id", 0).toString())
      .putString(MediaMetadataCompat.METADATA_KEY_TITLE, s.optString("title", ""))
      .putString(MediaMetadataCompat.METADATA_KEY_ARTIST, s.optString("show", ""))
      .putString(MediaMetadataCompat.METADATA_KEY_ALBUM, s.optString("show", ""))
      .putLong(MediaMetadataCompat.METADATA_KEY_DURATION, if (durMs > 0) durMs else -1)
    art?.let { meta.putBitmap(MediaMetadataCompat.METADATA_KEY_ALBUM_ART, it) }
    session.setMetadata(meta.build())
    var actions = PlaybackStateCompat.ACTION_PLAY or PlaybackStateCompat.ACTION_PAUSE or PlaybackStateCompat.ACTION_PLAY_PAUSE or
      PlaybackStateCompat.ACTION_SEEK_TO or PlaybackStateCompat.ACTION_FAST_FORWARD or PlaybackStateCompat.ACTION_REWIND or
      PlaybackStateCompat.ACTION_PLAY_FROM_MEDIA_ID or PlaybackStateCompat.ACTION_STOP
    if (s.optBoolean("hasNext", false)) actions = actions or PlaybackStateCompat.ACTION_SKIP_TO_NEXT
    val rate = s.optDouble("rate", 1.0).toFloat()
    session.setPlaybackState(
      PlaybackStateCompat.Builder()
        .setActions(actions)
        .setState(
          if (playing) PlaybackStateCompat.STATE_PLAYING else PlaybackStateCompat.STATE_PAUSED,
          (s.optDouble("position", 0.0) * 1000).toLong(),
          if (playing) rate else 0f,
          MediaBridge.stateAt
        )
        // (Android Auto shows these as buttons next to play/pause)
        .addCustomAction(PlaybackStateCompat.CustomAction.Builder("back", MediaBridge.label("back", "Back"), R.drawable.ic_media_back).build())
        .addCustomAction(PlaybackStateCompat.CustomAction.Builder("forward", MediaBridge.label("forward", "Forward"), R.drawable.ic_media_forward).build())
        .build()
    )
    val n = buildNotification()
    if (playing) {
      goForeground(n)
      acquireLocks()
    } else {
      releaseLocks()
      if (foreground) stopForegroundCompat(false)
      notifySafe(n)
    }
  }

  /** Android Auto: the lists have changed */
  fun libraryChanged() {
    LISTS.forEach { notifyChildrenChanged(it) }
  }

  /* ---------- Notification ---------- */

  private fun openIntent(): PendingIntent {
    val i = packageManager.getLaunchIntentForPackage(packageName) ?: Intent()
    i.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
    return PendingIntent.getActivity(this, 0, i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  }

  private fun buildNotification(): Notification {
    val s = MediaBridge.state
    val playing = MediaBridge.playing()
    val b = NotificationCompat.Builder(this, CHANNEL_ID)
      .setSmallIcon(R.drawable.ic_stat_podcast)
      .setContentTitle(s.optString("title", "").ifEmpty { MediaBridge.label("app", "Podcasts") })
      .setContentText(s.optString("show", ""))
      .setLargeIcon(art)
      .setContentIntent(openIntent())
      .setDeleteIntent(PlayerWidget.action(this, "pause"))
      .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
      .setOnlyAlertOnce(true)
      .setShowWhen(false)
      .setOngoing(playing)
      .addAction(R.drawable.ic_media_back, MediaBridge.label("back", "Back"), PlayerWidget.action(this, "back"))
      .addAction(
        if (playing) R.drawable.ic_media_pause else R.drawable.ic_media_play,
        if (playing) MediaBridge.label("pause", "Pause") else MediaBridge.label("play", "Play"),
        PlayerWidget.action(this, if (playing) "pause" else "play")
      )
      .addAction(R.drawable.ic_media_forward, MediaBridge.label("forward", "Forward"), PlayerWidget.action(this, "forward"))
      .setStyle(androidx.media.app.NotificationCompat.MediaStyle().setMediaSession(session.sessionToken).setShowActionsInCompactView(0, 1, 2))
    if (s.optBoolean("hasNext", false)) {
      b.addAction(R.drawable.ic_media_next, MediaBridge.label("next", "Next"), PlayerWidget.action(this, "next"))
    }
    return b.build()
  }

  private fun goForeground(n: Notification) {
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        startForeground(NOTIFICATION_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
      } else {
        startForeground(NOTIFICATION_ID, n)
      }
      foreground = true
    } catch (e: Exception) {
      // (Android 12+ may refuse it in the background; the notification is shown all the same)
      notifySafe(n)
    }
  }

  @Suppress("DEPRECATION")
  private fun stopForegroundCompat(remove: Boolean) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
      stopForeground(if (remove) STOP_FOREGROUND_REMOVE else STOP_FOREGROUND_DETACH)
    } else {
      stopForeground(remove)
    }
    foreground = false
  }

  @SuppressLint("MissingPermission")
  private fun notifySafe(n: Notification) {
    try {
      getSystemService(NotificationManager::class.java)?.notify(NOTIFICATION_ID, n)
    } catch (e: Exception) {
      // notifications not allowed
    }
  }

  /* ---------- Locks while playing ---------- */

  @Suppress("DEPRECATION")
  private fun acquireLocks() {
    try {
      if (wakeLock == null) {
        val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "podcasts:playback").apply { setReferenceCounted(false) }
      }
      // (renewed with every state report; at most 15 minutes without one, as a safety net)
      wakeLock?.acquire(15 * 60 * 1000L)
      if (wifiLock == null) {
        val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        wifiLock = wm.createWifiLock(
          if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) WifiManager.WIFI_MODE_FULL_LOW_LATENCY else WifiManager.WIFI_MODE_FULL_HIGH_PERF,
          "podcasts:playback"
        ).apply { setReferenceCounted(false) }
      }
      if (wifiLock?.isHeld == false) wifiLock?.acquire()
    } catch (e: Exception) {
      // without the locks the playback may stall when the screen is off on some devices - not fatal
    }
  }

  private fun releaseLocks() {
    try {
      if (wakeLock?.isHeld == true) wakeLock?.release()
      if (wifiLock?.isHeld == true) wifiLock?.release()
    } catch (e: Exception) {
    }
  }

  /* ---------- Cover ---------- */

  /** Loads the cover of the episode (in the background, once per address) and shows it when it has arrived */
  private fun loadArt(url: String) {
    if (url == artUrl) return
    artUrl = url
    art = null
    if (!url.startsWith("http")) return
    thread(isDaemon = true) {
      val bmp = fetchBitmap(url)
      main.post {
        if (artUrl == url && bmp != null) {
          art = bmp
          refresh()
          PlayerWidget.updateAll(this)
        }
      }
    }
  }

  private fun open(u: URL): HttpURLConnection {
    val c = u.openConnection() as HttpURLConnection
    c.connectTimeout = 10000
    c.readTimeout = 15000
    c.instanceFollowRedirects = false
    return c
  }

  private fun fetchBitmap(url: String): Bitmap? = try {
    var u = URL(url)
    var conn = open(u)
    var hops = 0
    // (follows redirects, also from http to https, which HttpURLConnection does not do by itself)
    while (conn.responseCode in 300..399 && hops < 5) {
      val loc = conn.getHeaderField("Location") ?: break
      conn.disconnect()
      u = URL(u, loc)
      conn = open(u)
      hops++
    }
    val bytes = conn.inputStream.use { it.readBytes() }
    conn.disconnect()
    val opts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts)
    var sample = 1
    while (opts.outWidth / (sample * 2) >= 512 && opts.outHeight / (sample * 2) >= 512) sample *= 2
    val b = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    if (b != null && (b.width > 512 || b.height > 512)) {
      val f = 512f / maxOf(b.width, b.height)
      Bitmap.createScaledBitmap(b, (b.width * f).toInt().coerceAtLeast(1), (b.height * f).toInt().coerceAtLeast(1), true)
    } else b
  } catch (e: Exception) {
    null
  }

  /* ---------- Android Auto ---------- */

  override fun onGetRoot(clientPackageName: String, clientUid: Int, rootHints: Bundle?): MediaBrowserServiceCompat.BrowserRoot =
    MediaBrowserServiceCompat.BrowserRoot(ROOT, null)

  override fun onLoadChildren(parentId: String, result: MediaBrowserServiceCompat.Result<List<MediaBrowserCompat.MediaItem>>) {
    val items = mutableListOf<MediaBrowserCompat.MediaItem>()
    if (parentId == ROOT) {
      val names = mapOf("queue" to MediaBridge.label("upNext", "Up next"), "continue" to MediaBridge.label("continue", "Continue"), "latest" to MediaBridge.label("latest", "Latest"))
      for (id in LISTS) {
        val d = MediaDescriptionCompat.Builder().setMediaId(id).setTitle(names[id]).build()
        items.add(MediaBrowserCompat.MediaItem(d, MediaBrowserCompat.MediaItem.FLAG_BROWSABLE))
      }
    } else {
      val arr = MediaBridge.library.optJSONArray(parentId)
      if (arr != null) {
        for (i in 0 until arr.length()) {
          val e = arr.optJSONObject(i) ?: continue
          val b = MediaDescriptionCompat.Builder()
            .setMediaId(e.optLong("id", 0).toString())
            .setTitle(e.optString("title", ""))
            .setSubtitle(e.optString("show", ""))
          val a = e.optString("art", "")
          if (a.startsWith("http")) b.setIconUri(Uri.parse(a))
          items.add(MediaBrowserCompat.MediaItem(b.build(), MediaBrowserCompat.MediaItem.FLAG_PLAYABLE))
        }
      }
    }
    result.sendResult(items)
  }
}
