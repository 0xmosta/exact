package dev.exact.canvas

import android.Manifest
import android.app.Application
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Handler
import android.os.Looper
import androidx.test.core.app.ApplicationProvider
import exact.device.DeviceModule
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowNetwork
import org.robolectric.shadows.ShadowNetworkCapabilities
import java.util.concurrent.CopyOnWriteArrayList

@RunWith(RobolectricTestRunner::class)
@Config(
    sdk = [34],
    manifest = Config.NONE,
    shadows = [DeviceNetworkTest.Engine::class, DeviceNetworkTest.Connectivity::class],
    instrumentedPackages = ["dev.exact.canvas.Native"],
)
class DeviceNetworkTest {
    @Implements(Native::class)
    class Engine {
        companion object {
            var resets = 0
            val topics = CopyOnWriteArrayList<String>()

            fun reset() {
                resets = 0
                topics.clear()
            }

            @Implementation @JvmStatic fun __staticInitializer__() {}
            @Implementation @JvmStatic fun underAgent(name: String) = false
            @Implementation @JvmStatic fun resetHttpPool() { resets++ }
            @Implementation @JvmStatic fun changed(topic: String) { topics.add(topic) }
        }
    }

    @Implements(ConnectivityManager::class)
    class Connectivity {
        companion object {
            var active: Network? = null
            var caps = HashMap<Network, NetworkCapabilities>()
            var restrictStatus = ConnectivityManager.RESTRICT_BACKGROUND_STATUS_DISABLED
            val callbacks = mutableListOf<ConnectivityManager.NetworkCallback>()
            var registerError: RuntimeException? = null
            /** Optional one-shot hook run during `getNetworkCapabilities` to simulate a mid-handoff switch. */
            var onLookup: ((Network) -> Unit)? = null

            fun reset() {
                active = null
                caps.clear()
                restrictStatus = ConnectivityManager.RESTRICT_BACKGROUND_STATUS_DISABLED
                callbacks.clear()
                registerError = null
                onLookup = null
            }
        }

        @Implementation fun getActiveNetwork(): Network? = active

        @Implementation fun getNetworkCapabilities(network: Network?): NetworkCapabilities? {
            if (network != null) onLookup?.invoke(network)
            return network?.let { caps[it] }
        }

        @Implementation fun getRestrictBackgroundStatus(): Int = restrictStatus

        @Implementation fun registerDefaultNetworkCallback(callback: ConnectivityManager.NetworkCallback) {
            registerError?.let { throw it }
            callbacks.add(callback)
        }

        @Implementation fun registerDefaultNetworkCallback(callback: ConnectivityManager.NetworkCallback, handler: Handler) {
            registerError?.let { throw it }
            callbacks.add(callback)
        }

        @Implementation fun unregisterNetworkCallback(callback: ConnectivityManager.NetworkCallback) {
            callbacks.remove(callback)
        }
    }

    private lateinit var app: Application

    @Before fun setUp() {
        Engine.reset()
        Connectivity.reset()
        HttpNetworkWatch.resetForTests()
        app = ApplicationProvider.getApplicationContext()
        shadowOf(app).grantPermissions(Manifest.permission.ACCESS_NETWORK_STATE)
    }

    @After fun tearDown() {
        HttpNetworkWatch.resetForTests()
        Connectivity.reset()
        Engine.reset()
    }

    private fun caps(transport: Int, metered: Boolean): NetworkCapabilities {
        val c = ShadowNetworkCapabilities.newInstance()
        shadowOf(c).addTransportType(transport)
        if (!metered) shadowOf(c).addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
        shadowOf(c).addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_ROAMING)
        return c
    }

    private fun drainMain() = shadowOf(Looper.getMainLooper()).idle()

    private fun queryConnection(module: DeviceModule): JSONObject {
        var answer: JSONObject? = null
        module.later("connection", JSONObject()) { answer = it }
        drainMain()
        return requireNotNull(answer)
    }

    @Test fun staleCallbacksDoNotClobberActiveNetworkAndTrueLossReportsNone() {
        val wifi = ShadowNetwork.newInstance(101)
        val cellular = ShadowNetwork.newInstance(102)
        val wifiCaps = caps(NetworkCapabilities.TRANSPORT_WIFI, metered = false)
        val cellCaps = caps(NetworkCapabilities.TRANSPORT_CELLULAR, metered = true)
        Connectivity.active = wifi
        Connectivity.caps[wifi] = wifiCaps
        Connectivity.caps[cellular] = cellCaps

        val module = DeviceModule(ExtensionContext(app, "device", JSONObject()))
        assertEquals("wifi", queryConnection(module).getString("type"))

        val callback = Connectivity.callbacks.single()
        // Android switches default to cellular, then delivers stale onLost and delayed onAvailable for wifi
        // while wifi still has capabilities.
        Connectivity.active = cellular
        callback.onAvailable(cellular)
        callback.onCapabilitiesChanged(cellular, cellCaps)
        callback.onLost(wifi)
        callback.onAvailable(wifi)
        drainMain()

        assertEquals(listOf("device.connection"), Engine.topics)
        val after = queryConnection(module)
        assertEquals("cellular", after.getString("type"))
        assertTrue(after.getJSONObject("android").getBoolean("metered"))

        // A delayed onLost(cellular) when cellular is still (or again) the activeNetwork must not report offline.
        callback.onLost(cellular)
        drainMain()
        assertEquals("cellular", queryConnection(module).getString("type"))

        // True loss with no replacement reports offline.
        Connectivity.active = null
        callback.onLost(cellular)
        drainMain()
        assertEquals("none", queryConnection(module).getString("type"))
        module.release("connection")
        drainMain()
        assertTrue(Connectivity.callbacks.isEmpty())
    }

    @Test fun dataSaverBlockingPreservesMeteredCapabilitiesBeforeAndAfterCallback() {
        val cellular = ShadowNetwork.newInstance(201)
        val cellCaps = caps(NetworkCapabilities.TRANSPORT_CELLULAR, metered = true)
        Connectivity.active = cellular
        Connectivity.caps[cellular] = cellCaps

        val module = DeviceModule(ExtensionContext(app, "device", JSONObject()))
        val initial = queryConnection(module)
        assertEquals("cellular", initial.getString("type"))
        assertFalse(initial.getBoolean("saveData"))

        val callback = Connectivity.callbacks.single()
        // Under Data Saver, ConnectivityManager.getActiveNetwork() returns null even before onBlockedStatusChanged runs.
        Connectivity.restrictStatus = ConnectivityManager.RESTRICT_BACKGROUND_STATUS_ENABLED
        Connectivity.active = null
        module.foreground(true)
        drainMain()

        val beforeCallback = queryConnection(module)
        assertEquals("cellular", beforeCallback.getString("type"))
        assertTrue(beforeCallback.getBoolean("saveData"))
        assertTrue(beforeCallback.getJSONObject("android").getBoolean("metered"))
        assertEquals(0, Engine.resets)

        // When the blocked callback delivers, capabilities remain intact.
        callback.onBlockedStatusChanged(cellular, true)
        drainMain()
        val afterCallback = queryConnection(module)
        assertEquals("cellular", afterCallback.getString("type"))
        assertTrue(afterCallback.getBoolean("saveData"))

        // If cellular actually disconnects while Data Saver is enabled, capabilities disappear and offline is reported.
        Connectivity.caps.remove(cellular)
        module.foreground(true)
        drainMain()
        assertEquals("none", queryConnection(module).getString("type"))
        module.release("connection")
        drainMain()
    }

    @Test fun handoffDuringCapabilitiesLookupRechecksForBothNullAndNonNullLookups() {
        val wifi = ShadowNetwork.newInstance(301)
        val cellular = ShadowNetwork.newInstance(302)
        val wifiCaps = caps(NetworkCapabilities.TRANSPORT_WIFI, metered = false)
        val cellCaps = caps(NetworkCapabilities.TRANSPORT_CELLULAR, metered = true)

        // Case 1: lookup of old network returns null after switch.
        Connectivity.active = wifi
        Connectivity.caps[cellular] = cellCaps
        Connectivity.onLookup = { queried ->
            if (queried == wifi) {
                Connectivity.active = cellular
                Connectivity.onLookup = null
            }
        }
        val module = DeviceModule(ExtensionContext(app, "device", JSONObject()))
        assertEquals("cellular", queryConnection(module).getString("type"))
        module.release("connection")
        drainMain()

        // Case 2: lookup of old network returns non-null capabilities, but default switched mid-lookup.
        Connectivity.active = wifi
        Connectivity.caps[wifi] = wifiCaps
        Connectivity.caps[cellular] = cellCaps
        Connectivity.onLookup = { queried ->
            if (queried == wifi) {
                Connectivity.active = cellular
                Connectivity.onLookup = null
            }
        }
        assertEquals("cellular", queryConnection(module).getString("type"))
        module.release("connection")
        drainMain()
    }

    @Test fun foregroundResamplesNetworkAndReleasedCallbackRunnableIsIgnored() {
        val wifi = ShadowNetwork.newInstance(401)
        val cellular = ShadowNetwork.newInstance(402)
        val wifiCaps = caps(NetworkCapabilities.TRANSPORT_WIFI, metered = false)
        val cellCaps = caps(NetworkCapabilities.TRANSPORT_CELLULAR, metered = true)
        Connectivity.active = wifi
        Connectivity.caps[wifi] = wifiCaps
        Connectivity.caps[cellular] = cellCaps

        val module = DeviceModule(ExtensionContext(app, "device", JSONObject()))
        assertEquals("wifi", queryConnection(module).getString("type"))
        val oldCallback = Connectivity.callbacks.single()

        // Network changes while backgrounded with no delivered callback; foreground resamples it.
        Connectivity.active = cellular
        module.foreground(true)
        drainMain()
        assertEquals(listOf("device.connection"), Engine.topics)
        assertEquals("cellular", queryConnection(module).getString("type"))

        // Release removes the old registration; a stale callback invoked after release cannot clobber a fresh subscription.
        module.release("connection")
        drainMain()
        assertTrue(Connectivity.callbacks.isEmpty())

        Connectivity.active = wifi
        assertEquals("wifi", queryConnection(module).getString("type"))
        assertEquals(1, Connectivity.callbacks.size)
        Engine.topics.clear()

        // Simulate a late callback from the released registration while activeNetwork is null.
        Connectivity.active = null
        oldCallback.onLost(wifi)
        drainMain()
        assertTrue("stale released callback must not announce a change", Engine.topics.isEmpty())
        module.release("connection")
        drainMain()
    }

    @Test fun hostNetworkWatchRetiresPoolOncePerSwitchRespectsPermissionAndSurvivesQuotaError() {
        val wifi = ShadowNetwork.newInstance(501)
        val cellular = ShadowNetwork.newInstance(502)
        Connectivity.active = wifi

        shadowOf(app).denyPermissions(Manifest.permission.ACCESS_NETWORK_STATE)
        HttpNetworkWatch.start(app)
        assertTrue(Connectivity.callbacks.isEmpty())

        // Quota exhaustion (RuntimeException) must not crash startup, and allows a later retry.
        shadowOf(app).grantPermissions(Manifest.permission.ACCESS_NETWORK_STATE)
        Connectivity.registerError = RuntimeException("TooManyRequestsException")
        HttpNetworkWatch.start(app)
        assertTrue(Connectivity.callbacks.isEmpty())

        Connectivity.registerError = null
        HttpNetworkWatch.start(app)
        val watch = Connectivity.callbacks.single()
        // Initial onAvailable for the already-active network does not reset.
        watch.onAvailable(wifi)
        assertEquals(0, Engine.resets)

        // Switching to cellular resets once; a stale onLost for wifi does not double-reset.
        watch.onAvailable(cellular)
        watch.onLost(wifi)
        assertEquals(1, Engine.resets)

        // Losing the active network resets once.
        watch.onLost(cellular)
        assertEquals(2, Engine.resets)
    }
}
