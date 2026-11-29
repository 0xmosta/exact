package dev.exact.canvas

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.Network

/** Retires idle HTTP keep-alive pools when Android replaces the default network,
 * whenever the app holds `ACCESS_NETWORK_STATE`, independent of any `@exact/device` reader. */
internal object HttpNetworkWatch {
    private var started = false
    private var active: Network? = null
    private var known = false
    private var callback: ConnectivityManager.NetworkCallback? = null
    private var connectivity: ConnectivityManager? = null

    @Synchronized
    fun start(context: Context) {
        if (started) return
        val app = context.applicationContext ?: context
        if (app.checkSelfPermission(Manifest.permission.ACCESS_NETWORK_STATE) != PackageManager.PERMISSION_GRANTED) return
        val cm = app.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
        val watch = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) = note(network)
            override fun onLost(network: Network) = lost(network)
        }
        try {
            active = cm.activeNetwork
            known = true
            cm.registerDefaultNetworkCallback(watch)
            connectivity = cm
            callback = watch
            started = true
        } catch (_: RuntimeException) {
            // Covers missing ACCESS_NETWORK_STATE (SecurityException) and callback quota exhaustion.
            active = null
            known = false
        }
    }

    @Synchronized
    private fun note(network: Network) {
        if (known && network != active) {
            try { Native.resetHttpPool() } catch (_: UnsatisfiedLinkError) {}
        }
        active = network
        known = true
    }

    @Synchronized
    private fun lost(network: Network) {
        if (known && active == network) {
            try { Native.resetHttpPool() } catch (_: UnsatisfiedLinkError) {}
            active = null
        }
    }

    @Synchronized
    internal fun resetForTests() {
        val cm = connectivity
        val cb = callback
        if (cm != null && cb != null) {
            try { cm.unregisterNetworkCallback(cb) } catch (_: Exception) {}
        }
        connectivity = null
        callback = null
        active = null
        known = false
        started = false
    }
}
