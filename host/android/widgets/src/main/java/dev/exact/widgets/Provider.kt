package dev.exact.widgets

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle

/**
 * One widget kind's provider (LLP 1126.003 D5). The app's build makes a subclass per widget (`ExactWidget0`,
 * `ExactWidget1`, ... — preserving Android `ComponentName` bindings across APK upgrades) and records the kind in
 * `dev.exact.widget.kind` meta-data; the receivers run in the app's `:widgets` process. Every broadcast only enqueues
 * work on [Widgets]' worker.
 */
open class Provider : AppWidgetProvider() {
    private fun kind(context: Context): String? = kindOf(context, javaClass.name)

    internal open fun startAsync(): PendingResult? = goAsync()

    override fun onReceive(context: Context, intent: Intent) {
        if (Build.VERSION.SDK_INT < 31) return
        val kind = kind(context) ?: return
        when (intent.action) {
            ACTION_TICK -> {
                val forceRefresh = intent.getBooleanExtra(EXTRA_FORCE_REFRESH, false)
                Widgets.request(
                    context, kind, refresh = forceRefresh, ids = null, pending = startAsync(),
                    rearmOnExpiry = true, refreshOnExpiry = forceRefresh,
                )
            }
            ACTION_FORCE_REFRESH -> {
                val ids = intent.getIntArrayExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS)
                Widgets.request(context, kind, refresh = true, ids = ids, pending = startAsync())
            }
            ACTION_REFRESH_PREVIEWS -> Widgets.publishPreview(context, kind, pending = startAsync())
            ACTION_RESTORE_RETRY -> {
                val token = intent.getStringExtra(EXTRA_RESTORE_TOKEN)
                val forgetIds = intent.getIntArrayExtra(EXTRA_FORGET_IDS)
                val oldIds = intent.getIntArrayExtra(EXTRA_OLD_IDS)
                val newIds = intent.getIntArrayExtra(EXTRA_NEW_IDS)
                when {
                    forgetIds != null && forgetIds.isNotEmpty() ->
                        Widgets.deleted(context, kind, forgetIds, pending = startAsync(), token = token)
                    oldIds != null && newIds != null && oldIds.isNotEmpty() && oldIds.size == newIds.size ->
                        Widgets.restored(context, kind, oldIds, newIds, pending = startAsync(), token = token)
                    else ->
                        Widgets.drainPendingRestore(context, kind, pending = startAsync())
                }
            }
            ACTION_APPWIDGET_ENABLE_AND_UPDATE -> {
                val ids = intent.getIntArrayExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS)
                if (ids != null && ids.isNotEmpty()) {
                    Widgets.request(
                        context, kind, refresh = true, ids = ids,
                        pending = startAsync(), publishPreview = true,
                    )
                } else {
                    Widgets.publishPreview(context, kind, pending = startAsync())
                }
            }
            Intent.ACTION_LOCALE_CHANGED,
            Intent.ACTION_TIME_CHANGED,
            Intent.ACTION_TIMEZONE_CHANGED,
            Intent.ACTION_MY_PACKAGE_REPLACED,
            Intent.ACTION_BOOT_COMPLETED,
            -> {
                val refreshPreview = intent.action == Intent.ACTION_LOCALE_CHANGED ||
                    intent.action == Intent.ACTION_MY_PACKAGE_REPLACED ||
                    intent.action == Intent.ACTION_BOOT_COMPLETED
                Widgets.request(
                    context, kind, refresh = true, ids = null, pending = startAsync(),
                    publishPreview = refreshPreview,
                    rearmOnExpiry = true,
                    refreshOnExpiry = true,
                )
            }
            else -> super.onReceive(context, intent)
        }
    }

    override fun onEnabled(context: Context) {
        if (Build.VERSION.SDK_INT < 31) return
        kind(context)?.let { Widgets.publishPreview(context, it, pending = startAsync()) }
    }

    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        if (Build.VERSION.SDK_INT < 31) return
        kind(context)?.let { Widgets.request(context, it, refresh = true, ids = ids, pending = startAsync()) }
    }

    /** A resize or host-category change renders from the kept timeline, with no refresh (D4). */
    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: Bundle) {
        if (Build.VERSION.SDK_INT < 31) return
        kind(context)?.let { Widgets.request(context, it, refresh = false, ids = intArrayOf(id), pending = startAsync()) }
    }

    override fun onDeleted(context: Context, ids: IntArray) {
        Widgets.deleted(context, kind(context), ids, pending = startAsync())
    }

    override fun onDisabled(context: Context) {
        if (Build.VERSION.SDK_INT < 31) return
        kind(context)?.let { Widgets.disabled(context, it, pending = startAsync()) }
    }

    override fun onRestored(context: Context, old: IntArray, new: IntArray) {
        Widgets.restored(context, kind(context), old, new, pending = startAsync())
    }

    companion object {
        /** The provider's own alarm (D5): render, and refresh when due. */
        const val ACTION_TICK = "dev.exact.widgets.TICK"

        /** Extra on [ACTION_TICK] requesting a forced refresh after an expired locale/time/timezone/boot broadcast. */
        const val EXTRA_FORCE_REFRESH = "dev.exact.widgets.EXTRA_FORCE_REFRESH"

        /** Interactive in-widget refresh action: force refresh for the target placement(s). */
        const val ACTION_FORCE_REFRESH = "dev.exact.widgets.FORCE_REFRESH"

        /** Ask `:widgets` to publish or update Android 15+ generated picker previews. */
        const val ACTION_REFRESH_PREVIEWS = "dev.exact.widgets.REFRESH_PREVIEWS"

        /** Durable system-server AlarmManager retry when initial restore/delete journal write fails transiently. */
        const val ACTION_RESTORE_RETRY = "dev.exact.widgets.RESTORE_RETRY"
        const val EXTRA_OLD_IDS = "dev.exact.widgets.EXTRA_OLD_IDS"
        const val EXTRA_NEW_IDS = "dev.exact.widgets.EXTRA_NEW_IDS"
        const val EXTRA_FORGET_IDS = "dev.exact.widgets.EXTRA_FORGET_IDS"
        const val EXTRA_RESTORE_TOKEN = "dev.exact.widgets.EXTRA_RESTORE_TOKEN"

        /** Android 16 combined first-placement broadcast (`AppWidgetManager.ACTION_APPWIDGET_ENABLE_AND_UPDATE`). */
        const val ACTION_APPWIDGET_ENABLE_AND_UPDATE = "android.appwidget.action.APPWIDGET_ENABLE_AND_UPDATE"

        internal fun kindOf(context: Context, provider: String): String? = runCatching {
            context.packageManager.getReceiverInfo(ComponentName(context, provider), PackageManager.GET_META_DATA)
                .metaData?.getString("dev.exact.widget.kind")
        }.getOrNull()
    }
}
