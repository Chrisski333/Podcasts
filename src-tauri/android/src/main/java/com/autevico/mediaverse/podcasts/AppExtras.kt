// AUTEVICO Mediaverse Podcasts - reminders and quick actions of the native Android part (since 3.5.5, see src-tauri/src/mobile.rs).
//
// - Reminders 'Listen later' (see src-tauri/src/reminders.rs): when one is due the UI calls the plugin command 'remind' - this posts a
//   notification of its own channel 'reminders' with a 'Play' button (a broadcast to PlayerWidget with the action 'playId' and the id of
//   the episode, which the UI plays) and opens the program on a tap.
// - Quick actions (long press on the app icon): the UI sends their labels in its language ('shortcuts'); they are set as dynamic
//   shortcuts. Each one starts the program with the extra 'podcastsShortcut' (continue, latest, queue); MediaPlugin reads it at the
//   start and on onNewIntent and sends the action 'shortcut' with that kind to the core, which keeps it until the UI has picked it up.
package com.autevico.mediaverse.podcasts

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import org.json.JSONObject

object AppExtras {
  const val EXTRA_SHORTCUT = "podcastsShortcut"
  private const val REMIND_CHANNEL = "reminders"
  private val KINDS = setOf("continue", "latest", "queue")

  /** Notification of a due reminder: args { id, title, body, play (label of the button), channel (name of the channel) } */
  fun remind(ctx: Context, args: JSONObject) {
    val id = args.optLong("id", 0)
    if (id <= 0) return
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      val nm = ctx.getSystemService(NotificationManager::class.java)
      nm.createNotificationChannel(NotificationChannel(REMIND_CHANNEL, args.optString("channel", "Reminders"), NotificationManager.IMPORTANCE_DEFAULT))
    }
    val b = NotificationCompat.Builder(ctx, REMIND_CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_podcast)
      .setContentTitle(args.optString("title", ""))
      .setContentText(args.optString("body", ""))
      .setAutoCancel(true)
      .addAction(R.drawable.ic_media_play, args.optString("play", "Play"), PlayerWidget.action(ctx, "playId", id))
    ctx.packageManager.getLaunchIntentForPackage(ctx.packageName)?.let {
      b.setContentIntent(PendingIntent.getActivity(ctx, 2, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
    }
    try {
      // (one notification per episode: its id is the number of the notification)
      NotificationManagerCompat.from(ctx).notify(("remind$id").hashCode(), b.build())
    } catch (e: SecurityException) {
      // (notifications not allowed - the bar in the program still shows the reminder)
    }
  }

  /** Dynamic shortcuts of the app icon: args { items: [{ kind, label }] } (kind = continue, latest or queue) */
  fun shortcuts(ctx: Context, args: JSONObject) {
    val items = args.optJSONArray("items") ?: return
    val launch = ctx.packageManager.getLaunchIntentForPackage(ctx.packageName) ?: return
    val list = mutableListOf<ShortcutInfoCompat>()
    for (i in 0 until items.length()) {
      val o = items.optJSONObject(i) ?: continue
      val kind = o.optString("kind", "")
      val label = o.optString("label", "")
      if (kind !in KINDS || label.isEmpty()) continue
      val intent = Intent(launch).setAction(Intent.ACTION_VIEW).putExtra(EXTRA_SHORTCUT, kind)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
      val icon = when (kind) {
        "continue" -> R.drawable.ic_media_play
        "queue" -> R.drawable.ic_media_next
        else -> R.drawable.ic_stat_podcast
      }
      list.add(ShortcutInfoCompat.Builder(ctx, kind).setShortLabel(label).setLongLabel(label)
        .setIcon(IconCompat.createWithResource(ctx, icon)).setIntent(intent).setRank(i).build())
    }
    try {
      ShortcutManagerCompat.setDynamicShortcuts(ctx, list)
    } catch (e: Exception) {
      // (launchers without shortcuts, or too many calls in a short time - Android limits them)
    }
  }

  /** The kind of quick action an intent of the program carries (null if none); it is removed so that it does not run twice */
  fun takeShortcut(intent: Intent?): String? {
    val k = intent?.getStringExtra(EXTRA_SHORTCUT) ?: return null
    intent.removeExtra(EXTRA_SHORTCUT)
    return k.takeIf { it in KINDS }
  }
}
