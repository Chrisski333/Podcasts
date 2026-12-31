// AUTEVICO Mediaverse Podcasts - home screen widget of the Android version: cover, title and podcast of the current episode with the
// buttons back / play-pause / forward. A tap on the cover or the text opens the program.
//
// The receiver also handles the buttons of the notification (see PlaybackService.buildNotification): every button sends its action to
// the UI (MediaBridge.send); if the program is not running, it is opened instead (the WebView plays, so nothing can play without it).
package com.autevico.mediaverse.podcasts

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.view.View
import android.widget.RemoteViews
import androidx.core.app.NotificationManagerCompat

class PlayerWidget : AppWidgetProvider() {
  companion object {
    private const val ACTION = "com.autevico.mediaverse.podcasts.MEDIA_ACTION"
    private const val EXTRA = "action"
    private const val EXTRA_ID = "id"

    /**
     * PendingIntent of a button (action = play, pause, back, forward, next, toggle; since 3.5.5 also playId with the id of an episode, for
     * the 'Play' button of a reminder - see AppExtras)
     */
    fun action(context: Context, action: String, id: Long = 0): PendingIntent {
      val i = Intent(context, PlayerWidget::class.java).setAction(ACTION).putExtra(EXTRA, action).putExtra(EXTRA_ID, id)
      return PendingIntent.getBroadcast(context, (action + id).hashCode(), i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    /** Draws all widgets of the program anew with the current state */
    fun updateAll(context: Context) {
      val mgr = AppWidgetManager.getInstance(context)
      val ids = mgr.getAppWidgetIds(ComponentName(context, PlayerWidget::class.java))
      if (ids.isEmpty()) return
      val views = build(context)
      for (id in ids) mgr.updateAppWidget(id, views)
    }

    private fun build(context: Context): RemoteViews {
      val s = MediaBridge.state
      val v = RemoteViews(context.packageName, R.layout.widget_player)
      val has = MediaBridge.hasEpisode()
      v.setTextViewText(R.id.w_title, if (has) s.optString("title", "") else MediaBridge.label("nothing", "Podcasts"))
      v.setTextViewText(R.id.w_show, if (has) s.optString("show", "") else "")
      val art = PlaybackService.art
      if (has && art != null) v.setImageViewBitmap(R.id.w_art, art) else v.setImageViewResource(R.id.w_art, R.mipmap.ic_launcher_round)
      v.setImageViewResource(R.id.w_play, if (MediaBridge.playing()) R.drawable.ic_media_pause else R.drawable.ic_media_play)
      v.setContentDescription(R.id.w_play, if (MediaBridge.playing()) MediaBridge.label("pause", "Pause") else MediaBridge.label("play", "Play"))
      v.setContentDescription(R.id.w_back, MediaBridge.label("back", "Back"))
      v.setContentDescription(R.id.w_fwd, MediaBridge.label("forward", "Forward"))
      val buttons = if (has) View.VISIBLE else View.GONE
      v.setViewVisibility(R.id.w_back, buttons)
      v.setViewVisibility(R.id.w_fwd, buttons)
      v.setOnClickPendingIntent(R.id.w_back, action(context, "back"))
      v.setOnClickPendingIntent(R.id.w_play, action(context, "toggle"))
      v.setOnClickPendingIntent(R.id.w_fwd, action(context, "forward"))
      val open = context.packageManager.getLaunchIntentForPackage(context.packageName)
      if (open != null) {
        val pi = PendingIntent.getActivity(context, 1, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        v.setOnClickPendingIntent(R.id.w_art, pi)
        v.setOnClickPendingIntent(R.id.w_text, pi)
      }
      return v
    }
  }

  override fun onUpdate(context: Context, mgr: AppWidgetManager, ids: IntArray) {
    val views = build(context)
    for (id in ids) mgr.updateAppWidget(id, views)
  }

  override fun onReceive(context: Context, intent: Intent) {
    if (intent.action == ACTION) {
      val a = intent.getStringExtra(EXTRA) ?: return
      val id = intent.getLongExtra(EXTRA_ID, 0)
      if (id > 0) NotificationManagerCompat.from(context).cancel(("remind$id").hashCode()) // (the reminder is done)
      if (!MediaBridge.send(a, id) && a != "pause") MediaBridge.openApp(context)
      return
    }
    super.onReceive(context, intent)
  }
}
