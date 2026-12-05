package dev.exact.widgets

import android.app.Activity
import android.appwidget.AppWidgetManager
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Typeface
import android.os.Build
import android.os.Bundle
import android.os.FileObserver
import android.os.Handler
import android.os.Looper
import android.text.Editable
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.TextWatcher
import android.text.style.ForegroundColorSpan
import android.text.style.RelativeSizeSpan
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.RadioButton
import android.widget.RadioGroup
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicLong

/**
 * A placement's configuration (LLP 1126.003 D7): presents both `enum` parameters and searchable `entity` parameters
 * backed by `@exact/search-index`'s published `exact-content-index.json`, in the device's Material theme.
 *
 * Choosing options edits an in-memory draft; tapping Save stores the canonical choices, triggers a fresh per-config
 * timeline refresh (`refresh = true`), and returns [RESULT_OK]. Cancel/Back leaves previous choices untouched.
 */
class Configure : Activity() {
    private var widgetId = AppWidgetManager.INVALID_APPWIDGET_ID
    private var widgetKind: String? = null
    private lateinit var draft: JSONObject
    private val queries = HashMap<String, String>()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val entityBinders = ArrayList<(Map<String, List<ContentEntities.Entry>>) -> Unit>()
    private val parentChangeListeners = HashMap<String, MutableList<() -> Unit>>()
    private val loadToken = AtomicLong(0L)
    private var filesObserver: FileObserver? = null
    private var stateObserver: FileObserver? = null
    private var pendingReload: Runnable? = null
    private var lastStoreGeneration: String? = null
    private var lastIndexModified = -1L
    private var lastIndexLength = -1L
    private var latestPublishedEntities: Map<String, List<ContentEntities.Entry>>? = null
    private var latestEntitiesStoreGen: String? = null
    private var destroyed = false

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        widgetId = intent.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, AppWidgetManager.INVALID_APPWIDGET_ID)
        setResult(RESULT_CANCELED, Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, widgetId))
        val info = AppWidgetManager.getInstance(this).getAppWidgetInfo(widgetId)
        if (info == null || info.provider.packageName != packageName) return finish()
        val kind = Provider.kindOf(this, info.provider.className)
        val row = kind?.let { Row.of(this, it) }
        if (kind == null || row == null || row.parameters.isEmpty()) return finish()
        widgetKind = kind
        title = row.title

        val currentStoreGen = Store.storeGeneration(this)
        val savedStoreGen = state?.getString(STATE_STORE_GEN)
        val canRestoreState = state != null &&
            savedStoreGen != null &&
            !Store.isStoreGenerationPending(currentStoreGen) &&
            savedStoreGen == currentStoreGen

        if (!Store.recoverPendingRestore(this)) {
            Toast.makeText(this, "Widget restore in progress; try again shortly", Toast.LENGTH_SHORT).show()
            finish()
            return
        }
        val initial = (if (canRestoreState) state.getString(STATE_DRAFT) else null)
            ?.let { runCatching { JSONObject(it) }.getOrNull() }
            ?: Store.configuration(this, widgetId)?.let { runCatching { JSONObject(it) }.getOrNull() }
        draft = JSONObject(row.canonicalize(initial) ?: "{}")
        if (canRestoreState) {
            state.getBundle(STATE_QUERIES)?.let { bundle ->
                for (k in bundle.keySet()) bundle.getString(k)?.let { queries[k] = it }
            }
        }

        val dp = resources.displayMetrics.density
        val pad = (16 * dp).toInt()
        val gap = (12 * dp).toInt()
        val secondaryColor = resolveSecondaryTextColor()

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT)
        }
        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
        }

        // Widget header: only show a body title when the activity theme has no action bar.
        if (actionBar == null) {
            content.addView(TextView(this).apply {
                text = row.title
                setTextAppearance(android.R.style.TextAppearance_DeviceDefault_Large)
                typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
                isAccessibilityHeading = true
            })
        }
        if (row.description.isNotEmpty() && row.description != row.title) {
            content.addView(TextView(this).apply {
                text = row.description
                setTextAppearance(android.R.style.TextAppearance_DeviceDefault_Small)
                setTextColor(secondaryColor)
                setPadding(0, if (actionBar == null) (4 * dp).toInt() else 0, 0, gap)
            })
        } else if (actionBar == null) {
            content.addView(View(this), LinearLayout.LayoutParams(MATCH_PARENT, gap))
        }

        for (parameter in row.parameters) {
            content.addView(TextView(this).apply {
                text = parameter.title
                setTextAppearance(android.R.style.TextAppearance_DeviceDefault_Medium)
                isAccessibilityHeading = true
                setPadding(0, gap, 0, (6 * dp).toInt())
            })
            when (parameter) {
                is Row.Parameter.Enum -> buildEnumSection(content, parameter, dp)
                is Row.Parameter.Entity -> buildEntitySection(content, row, parameter, dp, secondaryColor)
            }
        }

        val scroll = ScrollView(this).apply {
            isFillViewport = true
            addView(content, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        }
        root.addView(scroll, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))

        // Bottom action bar: Cancel + Save.
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.END or Gravity.CENTER_VERTICAL
            setPadding(pad, (8 * dp).toInt(), pad, (12 * dp).toInt())
        }
        val cancelButton = Button(this, null, android.R.attr.borderlessButtonStyle).apply {
            text = getString(android.R.string.cancel)
            setOnClickListener {
                setResult(RESULT_CANCELED, Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, widgetId))
                finish()
            }
        }
        val saveButton = Button(this).apply {
            text = getString(android.R.string.ok)
            setOnClickListener {
                val hasScopedEntity = row.parameters.any { it is Row.Parameter.Entity && it.within != null }
                if (hasScopedEntity) {
                    val currentGen = Store.storeGeneration(this@Configure)
                    if (latestPublishedEntities == null ||
                        Store.isStoreGenerationPending(currentGen) ||
                        latestEntitiesStoreGen != currentGen
                    ) {
                        Toast.makeText(this@Configure, "Loading widget options; try saving again", Toast.LENGTH_SHORT).show()
                        refreshEntitiesIfStale(clearIfInvalid = false)
                        return@setOnClickListener
                    }
                }
                if (!Store.recoverPendingRestore(this@Configure)) {
                    Toast.makeText(this@Configure, "Widget restore in progress; try saving again", Toast.LENGTH_SHORT).show()
                    return@setOnClickListener
                }
                val canonical = JSONObject(row.canonicalize(draft, latestPublishedEntities) ?: "{}")
                if (!Store.configure(this@Configure, widgetId, canonical)) {
                    Toast.makeText(this@Configure, "Couldn't save widget settings", Toast.LENGTH_SHORT).show()
                    return@setOnClickListener
                }
                // Invalidate this placement's published token so an expired refresh broadcast still evicts the old config.
                Store.savePublishedRevision(this@Configure, widgetId, null)
                setResult(RESULT_OK, Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, widgetId))
                if (Build.VERSION.SDK_INT >= 31) {
                    // Explicit broadcast grants Provider a goAsync() lease so App Freezer cannot stall refresh after finish().
                    sendBroadcast(
                        Intent(Provider.ACTION_FORCE_REFRESH)
                            .setComponent(info.provider)
                            .putExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS, intArrayOf(widgetId)),
                    )
                }
                finish()
            }
        }
        bar.addView(cancelButton)
        bar.addView(saveButton, LinearLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT).apply {
            marginStart = (8 * dp).toInt()
        })
        root.addView(bar, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))

        // Edge-to-edge inset handling (API 30+ / targetSdk 35+) including IME so search stays visible.
        if (Build.VERSION.SDK_INT >= 30) {
            root.setOnApplyWindowInsetsListener { v, insets ->
                val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.ime())
                v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
                insets
            }
        } else {
            root.fitsSystemWindows = true
        }
        setContentView(root)
        if (Build.VERSION.SDK_INT >= 30) {
            val dark = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
            val mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
            window.insetsController?.setSystemBarsAppearance(if (dark) 0 else mask, mask)
        }
        lastStoreGeneration = currentStoreGen
        val indexFile = File(filesDir, "exact-content-index.json")
        lastIndexModified = if (indexFile.isFile) indexFile.lastModified() else -1L
        lastIndexLength = if (indexFile.isFile) indexFile.length() else -1L
    }

    override fun onStart() {
        super.onStart()
        if (entityBinders.isNotEmpty()) {
            startEntityObservers()
            refreshEntitiesIfStale(clearIfInvalid = true)
        }
    }

    override fun onStop() {
        stopEntityObservers()
        super.onStop()
    }

    override fun onDestroy() {
        destroyed = true
        stopEntityObservers()
        mainHandler.removeCallbacksAndMessages(null)
        super.onDestroy()
    }

    private fun startEntityObservers() {
        if (Build.VERSION.SDK_INT < 29) return
        val mask = FileObserver.MOVED_TO or FileObserver.CLOSE_WRITE or FileObserver.DELETE or
            FileObserver.MOVED_FROM or FileObserver.DELETE_SELF or FileObserver.MOVE_SELF
        if (filesObserver == null) {
            val dir = filesDir
            val observer = object : FileObserver(dir, mask) {
                override fun onEvent(event: Int, path: String?) {
                    if ((event and (DELETE_SELF or MOVE_SELF or IN_IGNORED)) != 0) {
                        val self = this
                        mainHandler.post {
                            if (filesObserver === self) {
                                self.stopWatching()
                                filesObserver = null
                                if (!destroyed && !isFinishing) startEntityObservers()
                            }
                        }
                        return
                    }
                    if (path == null || path == "exact-content-index.json") {
                        scheduleEntityReload()
                    }
                }
            }
            observer.startWatching()
            filesObserver = observer
        }
        if (stateObserver == null) {
            val dir = Store.root(this)
            val observer = object : FileObserver(dir, mask) {
                override fun onEvent(event: Int, path: String?) {
                    if ((event and (DELETE_SELF or MOVE_SELF or IN_IGNORED)) != 0) {
                        val self = this
                        mainHandler.post {
                            if (stateObserver === self) {
                                self.stopWatching()
                                stateObserver = null
                                if (!destroyed && !isFinishing) startEntityObservers()
                            }
                        }
                        return
                    }
                    if (path == null || path == "app-revision" || path == "store-write-pending" ||
                        path == "store-drain-pending" || path == "search-index-write-pending"
                    ) {
                        scheduleEntityReload()
                    }
                }
            }
            observer.startWatching()
            stateObserver = observer
        }
    }

    private fun stopEntityObservers() {
        filesObserver?.stopWatching()
        filesObserver = null
        stateObserver?.stopWatching()
        stateObserver = null
        pendingReload?.let { mainHandler.removeCallbacks(it) }
        pendingReload = null
    }

    internal fun scheduleEntityReload() {
        mainHandler.post {
            if (destroyed || isFinishing || entityBinders.isEmpty()) return@post
            pendingReload?.let { mainHandler.removeCallbacks(it) }
            val task = Runnable {
                pendingReload = null
                refreshEntitiesIfStale(clearIfInvalid = true)
            }
            pendingReload = task
            mainHandler.post(task)
        }
    }

    private fun refreshEntitiesIfStale(clearIfInvalid: Boolean) {
        if (destroyed || isFinishing || entityBinders.isEmpty()) return
        val curStoreGen = Store.storeGeneration(this)
        val pendingDrain = Store.isStoreGenerationPending(curStoreGen)
        val indexFile = File(filesDir, "exact-content-index.json")
        val curMod = if (indexFile.isFile) indexFile.lastModified() else -1L
        val curLen = if (indexFile.isFile) indexFile.length() else -1L
        val storeChanged = pendingDrain || curStoreGen != lastStoreGeneration
        val indexChanged = !indexFile.isFile || curMod != lastIndexModified || curLen != lastIndexLength
        if (clearIfInvalid && (storeChanged || indexChanged)) {
            if (storeChanged) queries.clear()
            latestPublishedEntities = null
            latestEntitiesStoreGen = null
            for (bind in entityBinders) bind(emptyMap())
        }
        lastStoreGeneration = curStoreGen
        lastIndexModified = curMod
        lastIndexLength = curLen
        val token = loadToken.incrementAndGet()
        if (pendingDrain) return
        val app = applicationContext
        entityLoader.execute {
            val index = ContentEntities.readAll(app)
            mainHandler.post {
                if (destroyed || isFinishing || loadToken.get() != token) return@post
                val afterGen = Store.storeGeneration(this)
                if (index == null || Store.isStoreGenerationPending(afterGen) || afterGen != curStoreGen) {
                    if (Store.isStoreGenerationPending(afterGen) || afterGen != curStoreGen) queries.clear()
                    latestPublishedEntities = null
                    latestEntitiesStoreGen = null
                    for (bind in entityBinders) bind(emptyMap())
                    if (index != null && !Store.isStoreGenerationPending(afterGen)) scheduleEntityReload()
                    return@post
                }
                latestPublishedEntities = index
                latestEntitiesStoreGen = afterGen
                for (bind in entityBinders) bind(index)
            }
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        lastStoreGeneration?.let { outState.putString(STATE_STORE_GEN, it) }
        if (::draft.isInitialized) outState.putString(STATE_DRAFT, draft.toString())
        if (queries.isNotEmpty()) {
            val bundle = Bundle()
            for ((k, v) in queries) bundle.putString(k, v)
            outState.putBundle(STATE_QUERIES, bundle)
        }
    }

    private fun buildEnumSection(container: LinearLayout, parameter: Row.Parameter.Enum, dp: Float) {
        val group = RadioGroup(this)
        val current = draft.optString(parameter.name, parameter.default)
        val vPad = (8 * dp).toInt()
        for ((value, label) in parameter.values) {
            val button = RadioButton(this).apply {
                id = View.generateViewId()
                text = label
                setPadding((8 * dp).toInt(), vPad, 0, vPad)
            }
            group.addView(button, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
            if (current == value) group.check(button.id)
            button.setOnClickListener { draft.put(parameter.name, value) }
        }
        container.addView(group, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
    }

    private fun buildEntitySection(
        container: LinearLayout,
        row: Row,
        parameter: Row.Parameter.Entity,
        dp: Float,
        secondaryColor: Int,
    ) {
        val parentParam = parameter.within?.let { parentKind ->
            row.parameters.filterIsInstance<Row.Parameter.Entity>()
                .firstOrNull { it.entity == parentKind && it.name != parameter.name }
        }
        var published: List<ContentEntities.Entry> = emptyList()
        var loaded = false
        val group = RadioGroup(this)
        val emptyView = TextView(this).apply {
            setTextAppearance(android.R.style.TextAppearance_DeviceDefault_Small)
            setTextColor(secondaryColor)
            setPadding((4 * dp).toInt(), (4 * dp).toInt(), (4 * dp).toInt(), (8 * dp).toInt())
            text = "Loading ${parameter.entityTitle.lowercase()}..."
            visibility = View.VISIBLE
        }
        val initialQuery = queries[parameter.name].orEmpty()
        val search = EditText(this).apply {
            hint = "Search ${parameter.entityTitle}"
            isSingleLine = true
            isSaveEnabled = false
            tag = "search:${parameter.name}"
            if (initialQuery.isNotEmpty()) setText(initialQuery)
            visibility = View.GONE
        }
        val vPad = (8 * dp).toInt()
        var pendingFilter: Runnable? = null

        fun selectionOf(name: String): String? =
            draft.takeIf { it.has(name) && !it.isNull(name) }
                ?.optString(name)
                ?.takeIf { it.isNotEmpty() }

        fun notifyChildren() {
            parentChangeListeners[parameter.name]?.forEach { it() }
        }

        fun setSelection(value: String?) {
            if (value == null) draft.put(parameter.name, JSONObject.NULL) else draft.put(parameter.name, value)
            notifyChildren()
        }

        fun scopedEntries(): List<ContentEntities.Entry> {
            val parent = parentParam ?: return published
            val parentId = selectionOf(parent.name) ?: return published
            return published.filter { it.within == null || parentId in it.within }
        }

        fun populate(query: String) {
            group.clearCheck()
            group.removeAllViews()
            val selected = selectionOf(parameter.name)
            val scoped = scopedEntries()
            val filtered = ContentEntities.filter(scoped, query)
            val publishedById = selected?.let { id -> published.firstOrNull { it.id == id } }

            // Default / None option always available when not filtering (or when matching "none").
            if (query.isBlank() || "none".contains(query.trim(), ignoreCase = true)) {
                val noneButton = RadioButton(this).apply {
                    id = View.generateViewId()
                    text = "None"
                    tag = "entity:${parameter.name}:"
                    setPadding((8 * dp).toInt(), vPad, 0, vPad)
                }
                group.addView(noneButton, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
                if (selected == null) group.check(noneButton.id)
                noneButton.setOnClickListener { setSelection(null) }
            }

            // Preserve a saved entity ID that disappeared from the published content index (e.g. across sign-out),
            // but never resurrect one that is currently published under a different parent.
            if (selected != null && loaded && publishedById == null && scoped.none { it.id == selected } && query.isBlank()) {
                val preserved = RadioButton(this).apply {
                    id = View.generateViewId()
                    text = formatEntityLabel("Saved ${parameter.entityTitle}", "Currently unavailable", secondaryColor)
                    tag = "entity:${parameter.name}:$selected"
                    setPadding((8 * dp).toInt(), vPad, 0, vPad)
                }
                group.addView(preserved, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
                group.check(preserved.id)
                preserved.setOnClickListener { setSelection(selected) }
            }

            // Cap rendered RadioButton rows so 5,000-entry indexes never freeze the UI thread.
            val visible = if (filtered.size > MAX_VISIBLE_ENTITIES) {
                val head = filtered.take(MAX_VISIBLE_ENTITIES)
                val selectedEntry = selected?.let { id -> filtered.firstOrNull { it.id == id } }
                if (selectedEntry != null && head.none { it.id == selectedEntry.id }) listOf(selectedEntry) + head.dropLast(1)
                else head
            } else filtered

            for (entry in visible) {
                val button = RadioButton(this).apply {
                    id = View.generateViewId()
                    text = formatEntityLabel(entry.title, entry.description, secondaryColor)
                    tag = "entity:${parameter.name}:${entry.id}"
                    setPadding((8 * dp).toInt(), vPad, 0, vPad)
                }
                group.addView(button, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
                if (selected == entry.id) group.check(button.id)
                button.setOnClickListener { setSelection(entry.id) }
            }

            emptyView.text = when {
                !loaded -> "Loading ${parameter.entityTitle.lowercase()}..."
                published.isEmpty() -> "No ${parameter.entityTitle.lowercase()} items published yet. Open the app first."
                scoped.isEmpty() -> "No ${parameter.entityTitle.lowercase()} items in the selected ${parentParam!!.title.lowercase()}."
                filtered.isEmpty() -> "No matches for \"$query\"."
                filtered.size > visible.size -> "Showing ${visible.size} of ${filtered.size} matches. Type to narrow."
                else -> ""
            }
            emptyView.visibility = if (emptyView.text.isNotEmpty()) View.VISIBLE else View.GONE
        }

        fun refreshView(clearIncompatibleSelection: Boolean) {
            pendingFilter?.let { mainHandler.removeCallbacks(it) }
            pendingFilter = null
            val scoped = scopedEntries()
            val selected = selectionOf(parameter.name)
            if (selected != null && scoped.none { it.id == selected }) {
                val publishedUnderOtherParent = loaded && parentParam != null && published.any { it.id == selected }
                if (clearIncompatibleSelection || publishedUnderOtherParent) {
                    draft.put(parameter.name, JSONObject.NULL)
                    notifyChildren()
                }
            }
            search.visibility = if (scoped.isNotEmpty()) View.VISIBLE else View.GONE
            if (scoped.isEmpty()) queries.remove(parameter.name)
            if (queries[parameter.name].isNullOrEmpty() && search.text.isNotEmpty()) {
                search.setText("")
                pendingFilter?.let { mainHandler.removeCallbacks(it) }
                pendingFilter = null
            }
            populate(queries[parameter.name].orEmpty())
        }

        if (parentParam != null) {
            parentChangeListeners.getOrPut(parentParam.name) { ArrayList() }.add {
                refreshView(clearIncompatibleSelection = true)
            }
        }

        search.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                val q = s?.toString() ?: ""
                queries[parameter.name] = q
                pendingFilter?.let { mainHandler.removeCallbacks(it) }
                val task = Runnable { populate(q) }
                pendingFilter = task
                mainHandler.postDelayed(task, FILTER_DEBOUNCE_MS)
            }
        })
        container.addView(search, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        container.addView(emptyView, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        container.addView(group, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        entityBinders.add { all ->
            published = all[parameter.entity].orEmpty()
            loaded = true
            refreshView(clearIncompatibleSelection = false)
        }
    }

    private fun formatEntityLabel(title: String, description: String, secondaryColor: Int): CharSequence {
        if (description.isEmpty()) return title
        val sb = SpannableStringBuilder(title).append('\n')
        val start = sb.length
        sb.append(description)
        sb.setSpan(RelativeSizeSpan(0.85f), start, sb.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        sb.setSpan(ForegroundColorSpan(secondaryColor), start, sb.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        return sb
    }

    private fun resolveSecondaryTextColor(): Int {
        val tv = TypedValue()
        return if (theme.resolveAttribute(android.R.attr.textColorSecondary, tv, true)) {
            if (tv.resourceId != 0) getColor(tv.resourceId) else tv.data
        } else {
            0xFF666666.toInt()
        }
    }

    internal companion object {
        private const val STATE_DRAFT = "exact.widget.draft"
        private const val STATE_QUERIES = "exact.widget.queries"
        private const val STATE_STORE_GEN = "exact.widget.storeGen"
        private const val MAX_VISIBLE_ENTITIES = 100
        private const val FILTER_DEBOUNCE_MS = 150L
        private const val IN_IGNORED = 0x00008000
        private val defaultLoader: Executor = Executors.newSingleThreadExecutor { r ->
            Thread(r, "exact-widget-entities").apply { isDaemon = true }
        }
        internal var entityLoader: Executor = defaultLoader
    }
}
