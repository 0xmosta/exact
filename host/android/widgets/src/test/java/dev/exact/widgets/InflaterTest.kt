package dev.exact.widgets

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.text.Spanned
import android.text.style.StrikethroughSpan
import android.text.style.UnderlineSpan
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.Chronometer
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.ProgressBar
import android.widget.TextView
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File
import java.nio.file.Files

/** Snapshot trees, in the shape `host/painted/src/snapshot/tree.rs` writes, inflated and applied as a launcher does. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class InflaterTest {
    private val context: Context = RuntimeEnvironment.getApplication()
    private val now = 1_000_000.0
    private val elapsed = 50_000L

    /** The links asked for, by URL. */
    private val asked = mutableListOf<String>()
    private val links = object : Links {
        private fun intent(code: Int, data: String?) = PendingIntent.getActivity(context, code,
            Intent(Intent.ACTION_VIEW).also { if (data != null) it.data = android.net.Uri.parse(data) }, PendingIntent.FLAG_IMMUTABLE)
        override fun open() = intent(0, null)
        override fun link(href: String, index: Int) = intent(1 + index, href).also { asked.add(href) }
    }

    private fun line(text: String, baseline: Float = 14f, color: String = """{"m":4,"a":100}""", extra: String = "") =
        """{"text":"$text","x":0,"top":0,"height":18,"baseline":$baseline,"width":${text.length * 8},"rtl":false,
            "runs":[{"start":0,"end":${text.length},"x":0,"width":${text.length * 8},"size":16,"weight":400,"color":$color$extra}]}"""

    private fun box(y: Float, more: String) = """{"x":0,"y":$y,"w":126,"h":18,$more}"""

    private fun root(children: String, more: String = "") =
        Node.parse(JSONObject("""{"x":0,"y":0,"w":126,"h":126,"background":{"m":3,"a":100}$more,"children":[$children]}"""))

    private fun apply(node: Node, appId: String? = null, keyguard: Boolean = false): View =
        Inflater(context, links, now, elapsed, appId = appId, keyguard = keyguard)
            .widget(node, Widgets.INSET).apply(context, FrameLayout(context))

    private fun all(view: View): List<View> =
        listOf(view) + if (view is ViewGroup) (0 until view.childCount).flatMap { all(view.getChildAt(it)) } else emptyList()

    private fun texts(view: View) = all(view).filterIsInstance<TextView>().filter { it !is Chronometer }.map { it.text.toString() }

    @Test
    fun each_line_is_a_text_view_placed_at_its_box_inside_the_content_margin() {
        val view = apply(root(box(0f, """"heading":2,"lines":[${line("On your shelf")}]""") + "," +
            box(30f, """"lines":[${line("3", extra = ""","tabular":true""")}]""")))
        assertEquals(listOf("On your shelf", "3"), texts(view))
        val three = all(view).filterIsInstance<TextView>().single { it.text.toString() == "3" }
        val density = context.resources.displayMetrics.density
        val margins = three.layoutParams as ViewGroup.MarginLayoutParams
        assertEquals(Math.round(Widgets.INSET * density), margins.leftMargin)
        val heading = all(view).filterIsInstance<TextView>().single { it.text.toString() == "On your shelf" }
        val above = heading.layoutParams as ViewGroup.MarginLayoutParams
        assertEquals("the kernel's 30 dp between the lines", Math.round(30 * density).toFloat(), (margins.topMargin - above.topMargin).toFloat(), 1f)
        assertTrue(heading.isAccessibilityHeading)
    }

    @Test
    fun a_widget_without_a_link_opens_the_app_and_a_root_link_takes_the_whole_tap() {
        val plain = apply(root(box(0f, """"lines":[${line("7")}]""")))
        assertTrue(plain.findViewById<View>(android.R.id.background).hasOnClickListeners())
        assertTrue(asked.isEmpty())
        apply(root(box(0f, """"lines":[${line("7")}]"""), more = ""","href":"/stats""""))
        assertEquals(listOf("/stats"), asked)
    }

    @Test
    fun a_link_inside_is_its_own_tap_target() {
        val view = apply(root(box(40f, """"href":"/book/1","children":[${box(0f, """"lines":[${line("Kindred")}]""")}]""")))
        assertEquals(listOf("/book/1"), asked)
        val clickable = all(view).filter { it.hasOnClickListeners() && it.id != android.R.id.background }
        assertEquals(1, clickable.size)
        assertEquals("Kindred", texts(clickable.single()).single())
    }

    @Test
    fun an_update_reapplied_to_the_views_the_launcher_has_replaces_the_content() {
        val inflater = Inflater(context, links, now, elapsed)
        val views = inflater.widget(root(box(0f, """"lines":[${line("4")}]""")), Widgets.INSET)
        val view = views.apply(context, FrameLayout(context))
        Inflater(context, links, now, elapsed).widget(root(box(0f, """"lines":[${line("5")}]""")), Widgets.INSET).reapply(context, view)
        assertEquals(listOf("5"), texts(view))
    }

    @Test
    fun a_countdown_ticks_while_its_instant_is_ahead_and_shows_the_kernels_text_after() {
        val ahead = apply(root(box(0f, """"time":{"datetime":${now + 300_000},"format":"countdown","align":"center"},"lines":[${line("5:00", extra = ""","weight":700,"letterSpacing":1.6""")}]""")))
        val clock = all(ahead).filterIsInstance<Chronometer>().single()
        assertTrue(clock.isCountDown)
        assertEquals(elapsed + 300_000, clock.base)
        assertEquals(Gravity.CENTER_HORIZONTAL or Gravity.TOP, clock.gravity)
        assertEquals(0.1f, clock.letterSpacing, 0.01f)
        val passed = apply(root(box(0f, """"time":{"datetime":${now - 1_000},"format":"countdown"},"lines":[${line("0:00")}]""")))
        assertTrue(all(passed).none { it is Chronometer })
        assertEquals(listOf("0:00"), texts(passed))
        // A timer is a duration: it counts up once its instant has passed.
        val timer = apply(root(box(0f, """"time":{"datetime":${now - 60_000},"format":"timer"},"lines":[${line("1:00")}]""")))
        assertFalse(all(timer).filterIsInstance<Chronometer>().single().isCountDown)
    }

    @Test
    fun a_role_is_the_modules_colour_resource_and_a_fixed_colour_its_light_value_by_day() {
        val view = apply(root(box(0f, """"lines":[${line("role")}]""") + "," +
            box(30f, """"lines":[${line("fixed", color = """{"l":-65536,"d":-16711936}""")}]""")))
        val role = all(view).filterIsInstance<TextView>().single { it.text.toString() == "role" }
        val expected = context.getColorStateList(R.color.exact_widget_role_4).defaultColor
        assertEquals(expected, role.currentTextColor)
        val fixed = all(view).filterIsInstance<TextView>().single { it.text.toString() == "fixed" }
        assertEquals(0xffff0000.toInt(), fixed.currentTextColor)
    }

    /** On Android 12 and 13 each role is a colour state list over the device's tonal palettes (`color-v31`), which
     * aapt does not check against the framework as it checks Android 14's aliases (`values-v34`). */
    @Test
    @Config(sdk = [31, 33])
    fun every_role_resolves_on_android_12_and_13_by_day_and_by_night() {
        for (night in listOf(false, true)) {
            val configuration = android.content.res.Configuration(context.resources.configuration)
            configuration.uiMode = (configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK.inv()) or
                if (night) android.content.res.Configuration.UI_MODE_NIGHT_YES else android.content.res.Configuration.UI_MODE_NIGHT_NO
            val themed = context.createConfigurationContext(configuration)
            for (i in 0 until 36) {
                val id = themed.resources.getIdentifier("exact_widget_role_$i", "color", context.packageName)
                assertTrue("role $i", id != 0)
                assertTrue("role $i opaque", (themed.getColorStateList(id).defaultColor ushr 24) == 0xff)
            }
        }
    }

    @Test
    fun gradients_render_on_boxes_and_widget_root() {
        val linear = """{"kind":"linear","x0":0,"y0":0,"x1":126,"y1":18,"stops":[
            {"at":0,"color":{"m":0,"a":100}},{"at":1,"color":{"m":12,"a":100}}]}"""
        val linearSrgbLinear = """{"kind":"linear","x0":0,"y0":0,"x1":126,"y1":18,"srgbLinear":true,"stops":[
            {"at":0,"color":{"m":0,"a":100}},{"at":1,"color":{"l":-16776961,"d":-16776961}}]}"""
        val radial = """{"kind":"radial","cx":63,"cy":9,"rx":60,"ry":20,"stops":[
            {"at":0,"color":{"l":-65536,"d":-65536}},{"at":1,"color":{"l":0,"d":0}}]}"""
        val view = apply(root(
            box(0f, """"radius":8,"gradients":[$linear,$radial]""") + "," +
                box(24f, """"radii":[[12,6],[4,4],[12,6],[4,4]],"gradients":[$linearSrgbLinear]"""),
            more = ""","gradients":[$linear]""",
        ))
        assertEquals(View.GONE, view.findViewById<View>(R.id.exact_widget_fill).visibility)
        val rootPic = view.findViewById<ImageView>(R.id.exact_widget_fill_picture)
        assertEquals(View.VISIBLE, rootPic.visibility)
        assertNotNull(rootPic.drawable)
        val contentImages = all(view.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>()
        assertEquals(2, contentImages.size)
        assertTrue(contentImages.all { it.drawable != null })
    }

    @Test
    fun rounded_dashed_dotted_and_elliptical_borders_render_cleanly() {
        val rounded = box(0f, """"radius":8,"border":{"width":2,"color":{"m":0,"a":100}}""")
        val dashed = box(24f, """"radius":6,"border":{"width":2,"color":{"m":4,"a":100},"style":"dashed"}""")
        val dotted = box(48f, """"radii":[[12,6],[4,4],[12,6],[4,4]],"border":{"width":2,"color":{"l":-65536,"d":-65536},"style":"dotted"}""")
        val view = apply(root("$rounded,$dashed,$dotted"))
        val images = all(view.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>()
        assertEquals(3, images.size)
        // Single-colour uniform borders keep live Material tinting via imageTintList.
        assertNotNull(images[0].imageTintList)
        assertNotNull(images[1].imageTintList)
        assertNotNull(images[2].imageTintList)
    }

    @Test
    fun symbols_and_confined_raster_images_render_and_unsafe_paths_are_refused() {
        val appId = "dev.exact.testwidget"
        val dataRoot = File(context.filesDir, "data/exact/$appId/data").apply { mkdirs() }
        val photo = File(dataRoot, "cover.png")
        Bitmap.createBitmap(16, 16, Bitmap.Config.ARGB_8888).apply {
            eraseColor(0xFF336699.toInt())
            photo.outputStream().use { compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
        val outside = File(context.filesDir, "secret.png").apply {
            Bitmap.createBitmap(8, 8, Bitmap.Config.ARGB_8888).apply {
                eraseColor(0xFFFF0000.toInt())
                outputStream().use { compress(Bitmap.CompressFormat.PNG, 100, it) }
            }
        }
        val escapeLink = File(dataRoot, "escape.png")
        escapeLink.delete()
        Files.createSymbolicLink(escapeLink.toPath(), outside.toPath())

        try {
            val symBox = """{"x":0,"y":0,"w":24,"h":24,"label":"Star","image":{
                "src":"symbol:star","fit":"contain","color":{"m":0,"a":100},
                "contentBox":[0,0,24,24],"position":[0.5,0,0.5,0],
                "symbol":{"paths":[[["M",12,2],["L",15,9],["L",22,9],["L",16,14],["L",18,21],["L",12,17],["L",6,21],["L",8,14],["L",2,9],["L",9,9],["Z"]]],
                    "viewBox":[0,0,24,24],"filled":true,"evenOdd":false,"mirror":false,"weight":400,"rect":[0,0,24,24]}}}"""
            val rasterBox = """{"x":32,"y":0,"w":40,"h":40,"label":"Cover","image":{
                "src":"app:/data/cover.png","fit":"cover","contentBox":[0,0,40,40],"position":[0.5,0,0.5,0],
                "contentRadii":[[8,8],[8,8],[8,8],[8,8]]}}"""
            val traversalBox = """{"x":80,"y":0,"w":20,"h":20,"image":{
                "src":"app:/data/../../../secret.png","fit":"cover","contentBox":[0,0,20,20]}}"""
            val symlinkBox = """{"x":104,"y":0,"w":20,"h":20,"image":{
                "src":"app:/data/escape.png","fit":"cover","contentBox":[0,0,20,20]}}"""

            val view = apply(root("$symBox,$rasterBox,$traversalBox,$symlinkBox"), appId = appId)
            val contentImages = all(view.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>()
            // Only the symbol and the confined cover.png render; traversal and symlink escape produce no view.
            assertEquals(2, contentImages.size)
            assertEquals("Star", contentImages[0].contentDescription)
            assertNotNull("symbol keeps live role tint", contentImages[0].imageTintList)
            assertEquals("Cover", contentImages[1].contentDescription)
        } finally {
            escapeLink.delete()
            photo.delete()
            outside.delete()
        }
    }

    @Test
    fun progress_renders_indeterminate_circular_and_interval_modes() {
        val det = box(0f, """"label":"Sync","progress":{"value":0.4,"max":1.0,"color":{"m":0,"a":100}}""")
        val indet = box(24f, """"label":"Loading","progress":{"value":0,"max":1,"indeterminate":true,"color":{"m":0,"a":100}}""")
        val ring = """{"x":0,"y":50,"w":40,"h":40,"label":"Goal","progress":{"value":0.75,"max":1.0,"circular":true,"color":{"m":0,"a":100}}}"""
        val interval = box(96f, """"label":"Countdown","progress":{"value":0,"max":1,"start":${now - 25_000},"end":${now + 75_000},"format":"countdown","color":{"m":0,"a":100}}""")
        val view = apply(root("$det,$indet,$ring,$interval"))
        val bars = all(view.findViewById(R.id.exact_widget_content)).filterIsInstance<ProgressBar>()
        assertEquals(3, bars.size)
        assertFalse(bars[0].isIndeterminate)
        assertEquals(400, bars[0].progress)
        assertTrue(bars[1].isIndeterminate)
        // Interval countdown 25% elapsed => 75% remaining => 750/1000.
        assertEquals(750, bars[2].progress)
        val ringImg = all(view.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>().single()
        assertEquals("Goal", ringImg.contentDescription)
        assertNotNull(ringImg.imageTintList)
    }

    @Test
    fun text_supports_letter_spacing_decorations_families_and_midword_or_rtl_colors() {
        val nativeStyled = box(0f, """"lines":[${line("Tracked", extra = ""","letterSpacing":1.6,"underline":true,"strike":true,"family":"monospace"""")}]""")
        val midWord = box(24f, """"lines":[{"text":"redblue","x":0,"top":0,"height":18,"baseline":14,"width":56,"rtl":false,"runs":[
            {"start":0,"end":3,"x":0,"width":24,"size":16,"color":{"m":4,"a":100}},
            {"start":3,"end":7,"x":24,"width":32,"size":16,"color":{"m":5,"a":100}}]}]""")
        val rtlSplit = box(48f, """"lines":[{"text":"مرحبا بك","x":0,"top":0,"height":18,"baseline":14,"width":64,"rtl":true,"runs":[
            {"start":0,"end":5,"x":0,"width":32,"size":16,"color":{"m":4,"a":100}},
            {"start":5,"end":8,"x":32,"width":32,"size":16,"color":{"m":5,"a":100}}]}]""")
        val rtlNative = box(72f, """"lines":[{"text":"مرحبا بك","x":0,"top":0,"height":18,"baseline":14,"width":80,"rtl":true,"runs":[
            {"start":0,"end":5,"x":40,"width":40,"size":16,"weight":700,"color":{"m":4,"a":100}},
            {"start":5,"end":8,"x":0,"width":40,"size":16,"weight":400,"color":{"m":4,"a":100}}]}]""")
        val view = apply(root("$nativeStyled,$midWord,$rtlSplit,$rtlNative"))
        val tv = all(view).filterIsInstance<TextView>().single { it.text.toString() == "Tracked" }
        assertEquals(0.1f, tv.letterSpacing, 0.01f)
        // Multi-run single-color RTL line anchors at visual left edge (x = 0, not logical run[0].x = 40) with full width.
        val rtlTv = all(view).filterIsInstance<TextView>().single { it.text.toString() == "مرحبا بك" }
        assertEquals("مرحبا بك", rtlTv.contentDescription)
        val rtlParams = rtlTv.layoutParams as ViewGroup.MarginLayoutParams
        val tvParams = tv.layoutParams as ViewGroup.MarginLayoutParams
        assertEquals(tvParams.leftMargin, rtlParams.leftMargin)
        assertTrue("RTL multi-run TextView width >= 80dp", rtlParams.width >= 80)
        val spanned = tv.text as Spanned
        assertEquals(1, spanned.getSpans(0, spanned.length, UnderlineSpan::class.java).size)
        assertEquals(1, spanned.getSpans(0, spanned.length, StrikethroughSpan::class.java).size)
        val bitmapLines = all(view.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>()
        assertEquals(2, bitmapLines.size)
        assertEquals("redblue", bitmapLines[0].contentDescription)
        assertEquals("مرحبا بك", bitmapLines[1].contentDescription)
    }

    @Test
    fun overlapping_opacity_and_clip_path_composite_while_preserving_nested_links() {
        val card = """{"x":0,"y":0,"w":120,"h":60,"opacity":0.5,"background":{"m":7,"a":100},"radius":12,"children":[
            {"x":8,"y":8,"w":100,"h":20,"href":"/inside","lines":[${line("Dimmed card")}]}]}"""
        val clipped = """{"x":0,"y":70,"w":40,"h":40,"background":{"m":0,"a":100},
            "clipPath":{"evenOdd":false,"ops":[["M",20,0],["L",40,40],["L",0,40],["Z"]]},
            "children":[${box(10f, """"lines":[${line("Hi")}]""")}]}"""
        val emptyClip = """{"x":50,"y":70,"w":40,"h":40,"background":{"m":0,"a":100},"clipPath":{"empty":true}}"""
        val view = apply(root("$card,$clipped,$emptyClip"))
        assertEquals(listOf("/inside"), asked)
        val content = view.findViewById<ViewGroup>(R.id.exact_widget_content)
        val images = all(content).filterIsInstance<ImageView>()
        assertEquals("two composited subtrees, empty clip omitted", 2, images.size)
        // Nested link text is announced once on the clickable overlay, not duplicated on the parent composite image.
        assertNull(images[0].contentDescription)
        val nestedClickable = all(content).filter { it.hasOnClickListeners() }
        assertEquals(1, nestedClickable.size)
        assertEquals("Dimmed card", nestedClickable[0].contentDescription)
    }

    @Test
    fun talkback_honors_hidden_and_avoids_duplicating_multiline_text() {
        val twoLines = """{"x":0,"y":0,"w":120,"h":40,"lines":[${line("First line", baseline = 14f)},${line("Second line", baseline = 34f)}]}"""
        val hiddenNode = """{"x":0,"y":50,"w":120,"h":20,"hidden":true,"lines":[${line("Decorative")}]}"""
        val view = apply(root("$twoLines,$hiddenNode"))
        val tvs = all(view).filterIsInstance<TextView>()
        val first = tvs.single { it.text.toString() == "First line" }
        val second = tvs.single { it.text.toString() == "Second line" }
        val decorative = tvs.single { it.text.toString() == "Decorative" }
        assertEquals("First line Second line", first.contentDescription)
        assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_NO, second.importantForAccessibility)
        assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_NO, decorative.importantForAccessibility)

        // Wrapped lines from the kernel often keep a trailing space; TalkBack must receive single spaces.
        val wrapped = """"lines":[${line("On ", baseline = 14f)},${line("your ", baseline = 32f)},${line("shelf", baseline = 50f)}]"""
        val wrappedViews = all(apply(root(box(0f, wrapped)))).filterIsInstance<TextView>()
        assertEquals("On your shelf", wrappedViews.first().contentDescription)
    }

    @Test
    fun spaced_multicolor_runs_split_natively_while_inline_privacy_hidden_and_bitmap_headings_are_honored() {
        val spaced = """{"text":"red blue","x":0,"top":0,"height":18,"baseline":14,"width":64,"rtl":false,"runs":[
            {"start":0,"end":4,"x":0,"width":32,"size":16,"color":{"m":4,"a":100}},
            {"start":4,"end":8,"x":32,"width":32,"size":16,"color":{"m":5,"a":100}}]}"""
        assertEquals(listOf("red ", "blue"), texts(apply(root(box(0f, """"lines":[$spaced]""")))))

        // Public paragraph with an inline private balance run redacts the balance on keyguard & strips it from TalkBack.
        val mixedLine = """{"text":"Bal: $900","x":0,"top":0,"height":18,"baseline":14,"width":80,"rtl":false,"runs":[
            {"start":0,"end":5,"x":0,"width":40,"size":16,"color":{"m":4,"a":100}},
            {"start":5,"end":9,"x":40,"width":40,"size":16,"color":{"m":4,"a":100},"privacy":"private"}]}"""
        val publicPara = root(
            """{"x":0,"y":0,"w":90,"h":20,"privacy":"public","lines":[$mixedLine]}""",
            more = ""","privacy":"public"""",
        )
        val lockedPara = apply(publicPara, keyguard = true)
        assertEquals(listOf("Bal: "), texts(lockedPara))
        assertEquals("Unlock to view", lockedPara.findViewById<View>(android.R.id.background).contentDescription)
        val spoken = all(lockedPara).filterIsInstance<TextView>().single()
        assertEquals("Bal:", spoken.contentDescription)

        // Inline aria-hidden run stays visually drawn but omitted from TalkBack description.
        val hiddenRunLine = """{"text":"Open ->","x":0,"top":0,"height":18,"baseline":14,"width":70,"rtl":false,"runs":[
            {"start":0,"end":5,"x":0,"width":45,"size":16,"color":{"m":4,"a":100}},
            {"start":5,"end":7,"x":45,"width":25,"size":16,"color":{"m":4,"a":100},"hidden":true}]}"""
        val hiddenRunView = apply(root(box(0f, """"lines":[$hiddenRunLine]""")))
        assertEquals("Open", all(hiddenRunView).filterIsInstance<TextView>().first().contentDescription)

        // Heading rendered via bitmap text (mid-word color split) still carries accessibilityHeading = true.
        val midWordHeading = """{"text":"Hot","x":0,"top":0,"height":18,"baseline":14,"width":40,"rtl":false,"runs":[
            {"start":0,"end":1,"x":0,"width":14,"size":16,"color":{"m":4,"a":100}},
            {"start":1,"end":3,"x":14,"width":26,"size":16,"color":{"m":5,"a":100}}]}"""
        val headingView = apply(root("""{"x":0,"y":0,"w":60,"h":22,"heading":2,"lines":[$midWordHeading]}"""))
        val headingImg = all(headingView.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>().single()
        assertTrue("bitmap heading preserves accessibilityHeading", headingImg.isAccessibilityHeading)
        assertEquals("Hot", headingImg.contentDescription)
    }

    @Test
    fun keyguard_redacts_private_backgrounds_borders_text_and_links_in_native_and_composited_paths() {
        val red = 0xFFFF0000.toInt()
        val green = 0xFF00FF00.toInt()
        // Native-view path: private red box with green border + private text + public sibling.
        val nativeNode = root(
            """{"x":0,"y":0,"w":80,"h":24,"privacy":"private","href":"/secret","background":{"l":$red,"d":$red},
                "border":{"width":2,"color":{"l":$green,"d":$green}},"lines":[${line("Secret $900")}]},
               {"x":0,"y":30,"w":80,"h":20,"privacy":"public","lines":[${line("Public label")}]}""",
            more = ""","privacy":"public"""",
        )
        val unlocked = apply(nativeNode, keyguard = false)
        assertEquals(listOf("Secret $900", "Public label"), texts(unlocked))
        assertEquals(listOf("/secret"), asked)
        asked.clear()

        val locked = apply(nativeNode, keyguard = true)
        assertEquals(listOf("Public label"), texts(locked))
        assertTrue("private link suppressed on keyguard", asked.isEmpty())
        assertEquals("Unlock to view", locked.findViewById<View>(android.R.id.background).contentDescription)
        // No view under exact_widget_content may carry the private red fill or green border tint.
        val tints = all(locked.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>()
            .mapNotNull { it.imageTintList?.defaultColor }
        assertFalse("private red background must not survive keyguard", red in tints)
        assertFalse("private green border must not survive keyguard", green in tints)

        // Composited-subtree path: pixel-level assertion matching Apple's ActivityRegionTests.
        val compNode = Node.parse(JSONObject("""{"x":0,"y":0,"w":80,"h":40,"opacity":0.8,"privacy":"private",
            "background":{"l":$red,"d":$red},"border":{"width":4,"color":{"l":$green,"d":$green}},
            "children":[{"x":4,"y":4,"w":72,"h":20,"lines":[${line("Balance")}]}]}"""))
        val painter = Painter(context, Inflater.ROLES, 1f)
        fun countRed(bmp: Bitmap): Int {
            var n = 0
            for (py in 0 until bmp.height) for (px in 0 until bmp.width) {
                val c = bmp.getPixel(px, py)
                if ((c ushr 24) > 20 && ((c ushr 16) and 0xFF) > ((c and 0xFF) + 100)) n++
            }
            return n
        }
        fun countGreen(bmp: Bitmap): Int {
            var n = 0
            for (py in 0 until bmp.height) for (px in 0 until bmp.width) {
                val c = bmp.getPixel(px, py)
                if ((c ushr 24) > 20 && ((c ushr 8) and 0xFF) > (((c ushr 16) and 0xFF) + 100)) n++
            }
            return n
        }
        val clearBmp = painter.renderSubtree(compNode, 1f, now, keyguard = false, inheritedPublic = false)!!.bitmaps.light
        val redCount = countRed(clearBmp)
        val greenCount = countGreen(clearBmp)
        assertTrue("unlocked composite paints red fill (red=$redCount)", redCount > 100)
        assertTrue("unlocked composite paints green border (green=$greenCount, red=$redCount, p0_0=${Integer.toHexString(clearBmp.getPixel(0, 0))}, p1_1=${Integer.toHexString(clearBmp.getPixel(1, 1))}, p20_20=${Integer.toHexString(clearBmp.getPixel(20, 20))}, p2_20=${Integer.toHexString(clearBmp.getPixel(2, 20))})", greenCount > 50)
        val lockedSub = painter.renderSubtree(compNode, 1f, now, keyguard = true, inheritedPublic = false)!!
        assertTrue(lockedSub.redactedAny)
        assertEquals("locked composite drops all private red pixels", 0, countRed(lockedSub.bitmaps.light))
        assertEquals("locked composite drops all private green border pixels", 0, countGreen(lockedSub.bitmaps.light))
    }

    @Test
    fun text_only_root_keeps_accessible_text_and_not_silent() {
        val textRoot = Node.parse(JSONObject("""{"x":0,"y":0,"w":126,"h":40,"background":{"m":3,"a":100},
            "lines":[${line("Next train in 4 minutes")}]}"""))
        val view = apply(textRoot)
        val tv = all(view).filterIsInstance<TextView>().single { it.text.toString() == "Next train in 4 minutes" }
        assertTrue(tv.importantForAccessibility != View.IMPORTANT_FOR_ACCESSIBILITY_NO)
        assertEquals("Next train in 4 minutes", tv.contentDescription)
    }

    @Test
    fun clipped_links_outside_clip_path_are_dropped_and_compositing_handles_overflow_root_opacity_and_indeterminate() {
        // Triangle clipPath: (20,0) -> (40,40) -> (0,40). Link at (0,0,8,8) is completely clipped away; (16,24,8,8) is inside.
        val tri = """{"x":0,"y":0,"w":40,"h":40,"background":{"m":0,"a":100},
            "clipPath":{"evenOdd":false,"ops":[["M",20,0],["L",40,40],["L",0,40],["Z"]]},
            "children":[
                {"x":0,"y":0,"w":8,"h":8,"href":"/clipped-away","label":"Ghost"},
                {"x":16,"y":24,"w":8,"h":8,"href":"/visible","label":"Inside"}]}"""
        val triView = apply(root(tri))
        assertEquals(listOf("/visible"), asked)
        val clickables = all(triView.findViewById(R.id.exact_widget_content)).filter { it.hasOnClickListeners() }
        assertEquals(1, clickables.size)
        assertEquals("Inside", clickables[0].contentDescription)
        asked.clear()

        // Overflow-visible translucent group expands backing bitmap to include overflowing child at x=30..50.
        val overflowNode = Node.parse(JSONObject("""{"x":0,"y":0,"w":40,"h":20,"opacity":0.5,"background":{"l":-16776961,"d":-16776961},
            "children":[{"x":30,"y":0,"w":20,"h":20,"background":{"l":-65536,"d":-65536}}]}"""))
        val painter = Painter(context, Inflater.ROLES, 1f)
        val sub = painter.renderSubtree(overflowNode, 1f, now)!!
        assertEquals(50f, sub.width, 0.5f)
        val px45 = sub.bitmaps.light.getPixel(45, 10)
        assertTrue("overflowing child pixels rendered past parent width (px=${Integer.toHexString(px45)}, px10=${Integer.toHexString(sub.bitmaps.light.getPixel(10, 10))}, w=${sub.bitmaps.light.width})", (px45 ushr 24) > 0)

        // Indeterminate progress inside translucent overlapping group stays live and applies group opacity ONCE on parent.
        val indetGroup = """{"x":0,"y":0,"w":100,"h":30,"opacity":0.5,"background":{"l":-65536,"d":-65536},
            "children":[{"x":10,"y":8,"w":80,"h":12,"label":"Syncing","progress":{"value":0,"max":1,"indeterminate":true,"color":{"m":0,"a":100}}}]}"""
        val indetView = apply(root(indetGroup))
        val bar = all(indetView.findViewById(R.id.exact_widget_content)).filterIsInstance<ProgressBar>().single()
        assertTrue("indeterminate progress stays indeterminate inside composited group", bar.isIndeterminate)
        val groupParent = bar.parent as ViewGroup
        assertEquals("group opacity must be applied once on shared parent", 0.5f, groupParent.alpha, 0.01f)
        assertEquals("indeterminate bar itself must not reapply group opacity", 1.0f, bar.alpha, 0.01f)
        val bgImage = all(groupParent).filterIsInstance<ImageView>().single()
        assertEquals("backdrop ImageView itself must not reapply group opacity", 1.0f, bgImage.alpha, 0.01f)
        val bgBitmap = (bgImage.drawable as android.graphics.drawable.BitmapDrawable).bitmap
        assertEquals("backdrop bitmap must be rendered opaque inside translucent parent group", 255, bgBitmap.getPixel(5, 5) ushr 24)

        // Root opacity with overlapping children composites into one bitmap (avoiding 0.75 overlap alpha).
        val opaqueRoot = Node.parse(JSONObject("""{"x":0,"y":0,"w":80,"h":40,"opacity":0.5,"background":{"m":3,"a":100},
            "children":[
                {"x":0,"y":0,"w":40,"h":20,"background":{"l":-65536,"d":-65536}},
                {"x":20,"y":0,"w":40,"h":20,"background":{"l":-16776961,"d":-16776961}}]}"""))
        val rootComp = apply(opaqueRoot)
        val contentImages = all(rootComp.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>()
        assertEquals(1, contentImages.size)

        // Triangle-clipped container with a live countdown still composites the clipped backdrop.
        val timerClip = """{"x":0,"y":0,"w":80,"h":60,"background":{"l":-65536,"d":-65536},
            "clipPath":{"evenOdd":false,"ops":[["M",40,0],["L",80,60],["L",0,60],["Z"]]},
            "children":[{"x":28,"y":36,"w":24,"h":16,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]}]}"""
        val timerView = apply(root(timerClip))
        val timerImages = all(timerView.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>()
        assertEquals("clipped container still composites despite countdown child", 1, timerImages.size)
    }

    @Test
    fun stale_extracted_app_assets_and_symlinked_roots_are_ignored_and_math_object_position_and_rtl_tracking_work() {
        val appDir = File(context.filesDir, "app").apply { mkdirs() }
        val staleImg = File(appDir, "assets/stale.png").apply {
            parentFile!!.mkdirs()
            writeBytes(byteArrayOf(1, 2, 3, 4))
        }
        val done = File(appDir, ".done").apply { writeText("stale-cohort-123") }
        val outside = File(context.filesDir, "outside-root").apply { mkdirs() }
        File(outside, "leak.png").writeBytes(byteArrayOf(5, 6, 7, 8))
        val linkedBase = File(context.filesDir, "data/exact/dev.exact.linked").apply { mkdirs() }
        val linkedData = File(linkedBase, "data")
        linkedData.deleteRecursively()
        Files.createSymbolicLink(linkedData.toPath(), outside.toPath())
        try {
            val p = Painter(context, Inflater.ROLES, 1f, appId = "dev.exact.linked")
            assertNull("stale filesDir/app asset must be ignored when .done mismatches", p.loadConfinedBytes("assets/stale.png"))
            assertNull("symlinked app:/data root must be refused", p.loadConfinedBytes("app:/data/leak.png"))
        } finally {
            linkedData.delete()
            linkedBase.deleteRecursively()
            outside.deleteRecursively()
            done.delete()
            staleImg.delete()
        }

        // Nonlinear object-position math evaluation.
        assertEquals(10f, WidgetAssets.evalLengthExpr("min(100%, 10px)", 50f)!!, 0.01f)
        assertEquals(12f, WidgetAssets.evalLengthExpr("clamp(4px, 50%, 12px)", 100f)!!, 0.01f)
        assertEquals(25f, WidgetAssets.evalLengthExpr("calc(50% - 5px)", 60f)!!, 0.01f)

        // srgb-linear gradient produces brighter gamma-decoded midpoint than plain srgb.
        val painter = Painter(context, Inflater.ROLES, 1f)
        val srgbGrad = GradientLayer.parse(JSONObject("""{"kind":"linear","x0":0,"y0":0,"x1":100,"y1":0,"stops":[
            {"at":0,"color":{"l":-65536,"d":-65536}},{"at":1,"color":{"l":-16776961,"d":-16776961}}]}"""))
        val linGrad = GradientLayer.parse(JSONObject("""{"kind":"linear","x0":0,"y0":0,"x1":100,"y1":0,"srgbLinear":true,"stops":[
            {"at":0,"color":{"l":-65536,"d":-65536}},{"at":1,"color":{"l":-16776961,"d":-16776961}}]}"""))
        val midSrgb = painter.renderBackground(100f, 10f, null, listOf(srgbGrad), List(4) { Radius(0f, 0f) }, null, 1f)!!.light.getPixel(50, 5)
        val midLin = painter.renderBackground(100f, 10f, null, listOf(linGrad), List(4) { Radius(0f, 0f) }, null, 1f)!!.light.getPixel(50, 5)
        assertTrue("srgb-linear midpoint red channel exceeds srgb (${(midLin ushr 16) and 0xFF} > ${(midSrgb ushr 16) and 0xFF})",
            ((midLin ushr 16) and 0xFF) > ((midSrgb ushr 16) and 0xFF) + 30)
        val rtlZero = Line.parse(JSONObject("""{"text":"مرحبا بك","x":0,"top":0,"height":18,"baseline":14,"width":10,"rtl":true,"runs":[
            {"start":0,"end":5,"x":5,"width":5,"size":16,"letterSpacing":0,"color":{"m":4,"a":100}},
            {"start":5,"end":8,"x":0,"width":5,"size":16,"letterSpacing":0,"color":{"m":4,"a":100}}]}"""))
        val rtlMixed = Line.parse(JSONObject("""{"text":"مرحبا بك","x":0,"top":0,"height":18,"baseline":14,"width":10,"rtl":true,"runs":[
            {"start":0,"end":5,"x":5,"width":5,"size":16,"letterSpacing":0,"color":{"m":4,"a":100}},
            {"start":5,"end":8,"x":0,"width":5,"size":16,"letterSpacing":8,"color":{"m":4,"a":100}}]}"""))
        val r0 = painter.renderTextLine(rtlZero, 1f)!!
        val r1 = painter.renderTextLine(rtlMixed, 1f)!!
        assertTrue("mixed RTL letter spacing widens rendered bitmap (${r1.width} > ${r0.width})", r1.width > r0.width)
    }

    @Test
    fun elliptical_root_hides_fill_lifted_overlays_skip_talkback_duplication_and_rounded_clip_drops_corner_links() {
        // Elliptical-clipped root hides exact_widget_fill (alpha == 0f) so root background is not double-painted.
        val ellipticalRoot = Node.parse(JSONObject("""{"x":0,"y":0,"w":100,"h":60,"clip":true,
            "background":{"l":-65536,"d":-65536},"radii":[[24,12],[24,12],[24,12],[24,12]],
            "children":[{"x":10,"y":10,"w":80,"h":20,"lines":[${line("Hello")}]}]}"""))
        val ellipticalView = apply(ellipticalRoot)
        val fill = ellipticalView.findViewById<ImageView>(R.id.exact_widget_fill)
        assertEquals("elliptical composited root hides exact_widget_fill", 0f, fill.alpha, 1e-3f)
        assertEquals(1, all(ellipticalView.findViewById(R.id.exact_widget_content)).filterIsInstance<ImageView>().size)

        // Translucent composited group without a painted backdrop behind the timer lifts live Chronometer
        // (and indeterminate ProgressBar) and omits them from backdrop TalkBack.
        val liveGroup = """{"x":0,"y":0,"w":120,"h":50,"opacity":0.8,"clip":true,"radii":[[8,8],[4,4],[8,8],[4,4]],
            "children":[
                {"x":4,"y":4,"w":50,"h":16,"label":"ETA","time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]},
                {"x":60,"y":4,"w":50,"h":16,"label":"Syncing","progress":{"value":0,"max":1,"indeterminate":true,"color":{"m":0,"a":100}}},
                {"x":4,"y":26,"w":110,"h":16,"background":{"m":7,"a":100},"lines":[${line("Station")}]}]}"""
        val liveView = apply(root(liveGroup))
        val liveContent = liveView.findViewById<ViewGroup>(R.id.exact_widget_content)
        val chrono = all(liveContent).filterIsInstance<android.widget.Chronometer>().single()
        assertTrue("translucent group preserves live countdown Chronometer", chrono.isCountDown)
        assertEquals(0.8f, chrono.alpha, 1e-2f)
        val prog = all(liveContent).filterIsInstance<ProgressBar>().single()
        assertEquals("Syncing", prog.contentDescription)
        val backdrop = all(liveContent).filterIsInstance<ImageView>().single()
        assertEquals("backdrop announces only non-overlay text", "Station", backdrop.contentDescription)

        // Rounded clip container drops corner links outside the elliptical corner arc and keeps interior links.
        asked.clear()
        val roundedClip = """{"x":0,"y":0,"w":60,"h":60,"clip":true,"background":{"m":0,"a":100},
            "radii":[[30,30],[30,30],[30,30],[30,30]],
            "children":[
                {"x":0,"y":0,"w":6,"h":6,"href":"/corner-clipped","label":"Corner"},
                {"x":24,"y":24,"w":12,"h":12,"href":"/center-visible","label":"Center"}]}"""
        val roundedView = apply(root(roundedClip))
        assertEquals(listOf("/center-visible"), asked)
        val roundedClickables = all(roundedView.findViewById(R.id.exact_widget_content)).filter { it.hasOnClickListeners() }
        assertEquals(1, roundedClickables.size)
        assertEquals("Center", roundedClickables[0].contentDescription)

        // Root overflow:hidden with uniform corners wraps content in a clipping box inside the inset.
        val clippedRoot = Node.parse(JSONObject("""{"x":0,"y":0,"w":100,"h":60,"clip":true,"radius":12,
            "background":{"m":3,"a":100},"children":[{"x":0,"y":0,"w":140,"h":20,"lines":[${line("Wide")}]}]}"""))
        val clippedRootView = apply(clippedRoot)
        val rootContent = clippedRootView.findViewById<ViewGroup>(R.id.exact_widget_content)
        val clipBox = rootContent.getChildAt(0)
        assertTrue("uniform-corner clipped root creates a clipToOutline container", clipBox.clipToOutline)

        // Later overlapping sibling keeps an earlier countdown in bitmap z-order instead of lifting above it.
        val occludedTimer = """{"x":0,"y":0,"w":100,"h":40,"opacity":0.8,"background":{"m":7,"a":100},
            "children":[
                {"x":4,"y":4,"w":60,"h":16,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]},
                {"x":4,"y":4,"w":60,"h":16,"background":{"l":-65536,"d":-65536}}]}"""
        val occludedView = apply(root(occludedTimer))
        assertTrue(
            "occluded countdown must not lift above later covering sibling",
            all(occludedView.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().isEmpty(),
        )

        // Partly clipped triangle link uses an inscribed rect so the cut-away top-left corner is outside the hit box.
        asked.clear()
        val partialTri = """{"x":0,"y":0,"w":40,"h":40,"background":{"m":0,"a":100},
            "clipPath":{"evenOdd":false,"ops":[["M",20,0],["L",40,40],["L",0,40],["Z"]]},
            "children":[{"x":0,"y":20,"w":20,"h":20,"href":"/partial","label":"Corner"}]}"""
        val partialView = apply(root(partialTri))
        val hit = all(partialView.findViewById(R.id.exact_widget_content)).single { it.hasOnClickListeners() }
        val lp = hit.layoutParams as ViewGroup.MarginLayoutParams
        val hitLeftDp = lp.leftMargin / context.resources.displayMetrics.density - Widgets.INSET
        val hitTopDp = lp.topMargin / context.resources.displayMetrics.density - Widgets.INSET
        // At (0, 20) the triangle edge is at x = 10; inscribed rect must start past x > 0 or y > 20 so (0, 20) is excluded.
        assertTrue("inscribed hit box excludes cut-away corner (left=$hitLeftDp, top=$hitTopDp)", hitLeftDp > 1f || hitTopDp > 21f)

        // Hollow border-only sibling and clipped-away sibling must NOT falsely occlude a live Chronometer.
        val hollowBorderTimer = """{"x":0,"y":0,"w":100,"h":40,"clip":true,"radii":[[8,8],[4,4],[8,8],[4,4]],"background":{"m":7,"a":100},
            "children":[
                {"x":10,"y":10,"w":60,"h":16,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]},
                {"x":0,"y":0,"w":100,"h":40,"border":{"width":2,"color":{"l":-16777216,"d":-1},"style":"solid"}}]}"""
        val hollowBorderView = apply(root(hollowBorderTimer))
        assertEquals(
            "hollow border sibling must not occlude interior countdown Chronometer",
            1,
            all(hollowBorderView.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
        )
        val clippedAwaySibling = """{"x":0,"y":0,"w":100,"h":40,"clip":true,"radii":[[8,8],[4,4],[8,8],[4,4]],"background":{"m":7,"a":100},
            "children":[
                {"x":50,"y":10,"w":40,"h":16,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]},
                {"x":0,"y":0,"w":100,"h":40,"background":{"l":-65536,"d":-65536},
                    "clipPath":{"evenOdd":false,"ops":[["M",0,0],["L",30,0],["L",30,40],["L",0,40],["Z"]]}}]}"""
        val clippedAwayView = apply(root(clippedAwaySibling))
        assertEquals(
            "clipped-away sibling must not occlude countdown outside its clip region",
            1,
            all(clippedAwayView.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
        )

        // Translucent group with painted background behind a Chronometer keeps it in the composited
        // saveLayerAlpha bitmap (avoiding 0.75 overlap alpha), whereas a transparent translucent group lifts it.
        val translucentOverBg = """{"x":0,"y":0,"w":100,"h":40,"opacity":0.5,"background":{"m":7,"a":100},
            "children":[{"x":10,"y":10,"w":60,"h":16,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]}]}"""
        assertEquals(
            "chronometer over translucent group background stays composited to preserve 0.5 group opacity",
            0,
            all(apply(root(translucentOverBg)).findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
        )
        val translucentNoBg = """{"x":0,"y":0,"w":100,"h":40,"opacity":0.5,
            "children":[{"x":10,"y":10,"w":60,"h":16,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]}]}"""
        assertEquals(
            "chronometer inside translucent group without painted backdrop behind it lifts cleanly",
            1,
            all(apply(root(translucentNoBg)).findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
        )

        // clamp(none, 100%, 10px) evaluates to 10dp at 50dp, shared path policy blocks .EXACT-STAGING/wildcards/devices, and 16384x1 respects tight budget.
        assertEquals(10f, WidgetAssets.evalLengthExpr("clamp(none, 100%, 10px)", 50f)!!, 0.01f)
        assertEquals(12f, WidgetAssets.evalLengthExpr("clamp(12px, 10%, none)", 50f)!!, 0.01f)
        assertNull(".exact-staging must be refused in relative/APK asset paths", WidgetAssets.sanitizeRelativeAsset("assets/.exact-staging/a.png"))
        assertNull("uppercase .EXACT-STAGING must be refused", WidgetAssets.sanitizeRelativeAsset("assets/.EXACT-STAGING/a.png"))
        assertNull("wildcard component photo?.png must be refused", WidgetAssets.sanitizeRelativeAsset("assets/photo?.png"))
        assertNull("reserved Windows device name CON.png must be refused", WidgetAssets.sanitizeRelativeAsset("assets/CON.png"))
        assertNull("reserved Windows device name CONIN$.png must be refused", WidgetAssets.sanitizeRelativeAsset("assets/CONIN$.png"))
        val tinyPainter = Painter(context, Inflater.ROLES, 1f, appId = "dev.exact.stage", budget = Painter.Budget(16 * 1024L))
        assertNull(".exact-staging must be refused in app:/ reads", tinyPainter.loadConfinedBytes("app:/data/.exact-staging/a.png"))
        assertNull("uppercase .EXACT-STAGING must be refused in app:/ reads", tinyPainter.loadConfinedBytes("app:/data/.EXACT-STAGING/a.png"))
        assertTrue("ASCII-only case folding must accept non-ASCII .exact-ſtaging", WidgetAssets.isValidComponent(".exact-\u017Ftaging"))
        val over4kPath = "app:/data/" + "a/".repeat(2050) + "x.png"
        assertTrue(over4kPath.toByteArray(Charsets.UTF_8).size > WidgetAssets.MAX_APP_PATH_BYTES)
        assertNull("app:/ URI over 4096 bytes must be refused", tinyPainter.loadConfinedBytes(over4kPath))
        assertNull("photo?.png must be refused in app:/ reads", tinyPainter.loadConfinedBytes("app:/data/photo?.png"))
        val sample = tinyPainter.computeSampleSize(16_384, 1, 100f, 1f, "contain")
        assertTrue("16384x1 under 16 KiB must downsample (sample=$sample)", sample >= 16)
        assertTrue("sampled bytes fit within 16 KiB", (16_384 / sample).toLong() * 1L * 4L <= 16 * 1024L)
        val (decW, decH) = tinyPainter.computeDecoderTargetSize(16_384, 1, 16_384f, 1f, "none", 1024L)
        assertTrue("ImageDecoder target size must fit within 1024-byte remaining budget even at 8 Bpp RGBA_F16 (${decW}x${decH})", decW.toLong() * decH.toLong() * 8L <= 1024L)

        // Transparent text and missing-image siblings must not occlude a live Chronometer, nor cut-away corners of a rounded hollow border.
        // For radius=20 centered at (20,20), (5,5) has distance^2 = 15^2+15^2 = 450 > 20^2 = 400, strictly outside the curved border.
        val transparentOverlay = """{"x":0,"y":0,"w":100,"h":40,"clip":true,"radii":[[0,0],[4,4],[8,8],[0,0]],
            "children":[
                {"x":0,"y":0,"w":5,"h":5,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]},
                {"x":0,"y":0,"w":100,"h":40,"radius":20,"border":{"width":2,"color":{"l":-16777216,"d":-1},"style":"solid"}},
                {"x":0,"y":0,"w":100,"h":40,"image":{"src":"assets/does-not-exist.png","fit":"contain"}},
                {"x":0,"y":0,"w":100,"h":40,"lines":[{"text":"Ghost","x":0,"top":0,"height":16,"baseline":12,"width":40,"rtl":false,
                    "runs":[{"start":0,"end":5,"x":0,"width":40,"size":12,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,
                        "color":{"l":0,"d":0}}]}]}]}"""
        val transparentView = apply(root(transparentOverlay))
        assertEquals(
            "cut-away corner of rounded border, missing image, and alpha-0 text must not occlude Chronometer",
            1,
            all(transparentView.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
        )

        // Uniform rounded clipped root attaches root.href strictly inside an inscribed link view, not on unclipped background.
        asked.clear()
        val roundedHrefRoot = Node.parse(JSONObject("""{"x":0,"y":0,"w":100,"h":60,"clip":true,"radius":24,"href":"/rounded-root",
            "background":{"m":3,"a":100},"children":[{"x":12,"y":12,"w":60,"h":20,"lines":[${line("Card")}]}]}"""))
        val roundedHrefView = apply(roundedHrefRoot)
        assertEquals(listOf("/rounded-root"), asked)
        val rootHits = all(roundedHrefView.findViewById(R.id.exact_widget_content)).filter { it.hasOnClickListeners() }
        assertEquals("uniform rounded root must emit inscribed link inside clip box", 1, rootHits.size)

        // Rounded clipped descendant link inside a composited card also uses an inscribed hit rect excluding cut-away corners.
        asked.clear()
        val roundedChildCard = """{"x":0,"y":0,"w":100,"h":60,"opacity":0.8,"background":{"m":7,"a":100},
            "children":[
                {"x":0,"y":0,"w":40,"h":40,"clip":true,"radius":20,"href":"/pill","label":"Pill"},
                {"x":45,"y":10,"w":50,"h":20,"heading":2,"lines":[${line("Updates")}]},
                {"x":45,"y":34,"w":50,"h":16,"lines":[${line("Body text")}]}]}"""
        val roundedChildView = apply(root(roundedChildCard))
        val childHit = all(roundedChildView.findViewById(R.id.exact_widget_content)).single { it.hasOnClickListeners() }
        val childLp = childHit.layoutParams as ViewGroup.MarginLayoutParams
        val childLeftDp = childLp.leftMargin / context.resources.displayMetrics.density - Widgets.INSET
        val childTopDp = childLp.topMargin / context.resources.displayMetrics.density - Widgets.INSET
        assertTrue(
            "rounded descendant link inscribed rect must exclude cut-away (0,0) corner (left=$childLeftDp, top=$childTopDp)",
            childLeftDp > 1f || childTopDp > 1f,
        )
        // Descendant heading inside composited card keeps accessibilityHeading=true and is not duplicated in plain card description.
        val headingViews = all(roundedChildView.findViewById(R.id.exact_widget_content)).filter { it.isAccessibilityHeading }
        assertEquals("composited card preserves descendant heading overlay", 1, headingViews.size)
        assertEquals("Updates", headingViews[0].contentDescription)
        val nonHeadingDescs = all(roundedChildView.findViewById(R.id.exact_widget_content))
            .filter { !it.isAccessibilityHeading && !it.hasOnClickListeners() && it.contentDescription != null }
            .map { it.contentDescription.toString() }
        assertTrue("body text stays on card description ($nonHeadingDescs)", nonHeadingDescs.any { it.contains("Body text") })
        assertTrue("heading text is not duplicated in plain card description ($nonHeadingDescs)", nonHeadingDescs.none { it.contains("Updates") })

        // Malformed, fully-transparent, or edge-badge rasters whose opaque pixels miss the countdown must NOT occlude
        // a live Chronometer, while overlapping opaque pixels and visually painted aria-hidden text MUST occlude it.
        fun encodePng(w: Int, h: Int, paint: (android.graphics.Bitmap) -> Unit): ByteArray {
            val bmp = android.graphics.Bitmap.createBitmap(w, h, android.graphics.Bitmap.Config.ARGB_8888)
            paint(bmp)
            return java.io.ByteArrayOutputStream().use { out ->
                bmp.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, out)
                bmp.recycle()
                out.toByteArray()
            }
        }
        val rasterDir = java.io.File(context.cacheDir, "exact-raster-probe-${System.nanoTime()}").apply { mkdirs() }
        try {
            java.io.File(rasterDir, "clear.png").writeBytes(encodePng(4, 4) { it.eraseColor(0x00000000) })
            java.io.File(rasterDir, "bad.png").writeBytes("not-a-valid-image".toByteArray())
            java.io.File(rasterDir, "solid.png").writeBytes(encodePng(4, 4) { it.eraseColor(0xFF224466.toInt()) })
            java.io.File(rasterDir, "edge-badge.png").writeBytes(encodePng(100, 40) { bmp ->
                bmp.eraseColor(0x00000000)
                for (y in 30 until 40) for (x in 90 until 100) bmp.setPixel(x, y, 0xFFFF0000.toInt())
            })
            fun inflateWithRaster(childJson: String): android.view.View {
                val tree = root("""{"x":0,"y":0,"w":100,"h":40,"clip":true,"radii":[[0,0],[4,4],[8,8],[0,0]],
                    "children":[
                        {"x":0,"y":0,"w":40,"h":20,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]},
                        $childJson]}""")
                val rv = Inflater(
                    context, links, now, 10_000L, bitmapScale = 1f, assetRoots = listOf(rasterDir),
                    otaAssetReader = { root, rel ->
                        WidgetAssets.readConfinedJvm(root, rel.split('/'))?.let(Painter.OtaAssetResult::Bytes)
                            ?: Painter.OtaAssetResult.Tombstone
                    },
                ).widget(tree, 0f)
                return rv.apply(context, FrameLayout(context))
            }
            val clearView = inflateWithRaster("""{"x":0,"y":0,"w":100,"h":40,"image":{"src":"clear.png","fit":"contain"}},
                {"x":0,"y":0,"w":100,"h":40,"image":{"src":"bad.png","fit":"contain"}}""")
            assertEquals(
                "fully transparent and corrupt rasters must not occlude Chronometer",
                1,
                all(clearView.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
            )
            val edgeBadgeView = inflateWithRaster("""{"x":0,"y":0,"w":100,"h":40,"image":{"src":"edge-badge.png","fit":"fill"}}""")
            assertEquals(
                "mostly transparent PNG with opaque badge at opposite edge must not occlude left-edge Chronometer",
                1,
                all(edgeBadgeView.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
            )
            val solidView = inflateWithRaster("""{"x":0,"y":0,"w":100,"h":40,"image":{"src":"solid.png","fit":"fill"}}""")
            assertEquals(
                "opaque raster overlapping countdown must occlude Chronometer",
                0,
                all(solidView.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
            )
            val ariaHiddenView = inflateWithRaster("""{"x":0,"y":0,"w":100,"h":40,"lines":[{"text":"Badge","x":0,"top":0,"height":16,"baseline":12,"width":40,"rtl":false,
                "runs":[{"start":0,"end":5,"x":0,"width":40,"size":12,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,
                    "hidden":true,"color":{"l":-16777216,"d":-1}}]}]}""")
            assertEquals(
                "visually painted aria-hidden text must still occlude Chronometer",
                0,
                all(ariaHiddenView.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
            )

            // Standalone renderRaster shares remaining budget between decoded input and output bitmap.
            java.io.File(rasterDir, "big.png").writeBytes(encodePng(64, 64) { it.eraseColor(0xFF112233.toInt()) })
            val tightBudget = Painter.Budget(64L * 64L * 4L) // exactly one 64x64 ARGB bitmap (16 KiB)
            val budgetPainter = Painter(
                context, Inflater.ROLES, 1f,
                assetRoots = listOf(rasterDir), budget = tightBudget,
                otaAssetReader = { root, rel ->
                    WidgetAssets.readConfinedJvm(root, rel.split('/'))?.let(Painter.OtaAssetResult::Bytes)
                        ?: Painter.OtaAssetResult.Tombstone
                },
            )
            val rasterNode = Node.parse(JSONObject("""{"x":0,"y":0,"w":64,"h":64,"image":{"src":"big.png","fit":"fill"}}"""))
            val outBmp = budgetPainter.renderRaster(rasterNode, rasterNode.image!!)
            assertNotNull("floor-clamped output bitmap must fit alongside decoded bitmap without spurious 1px overflow", outBmp)
            assertTrue(
                "output bitmap must shrink so decoded+output never exceed remaining budget (out=${outBmp!!.width}x${outBmp.height})",
                outBmp.width.toLong() * outBmp.height.toLong() * 4L < 64L * 64L * 4L,
            )
            tightBudget.recycleAll()

            // Composited card preserves headings nested inside descendant links AND lifted live timer headings.
            val nestedHeadingCard = apply(root("""{"x":0,"y":0,"w":120,"h":80,"clip":true,"radii":[[0,0],[4,4],[8,8],[0,0]],
                "children":[
                    {"x":0,"y":0,"w":60,"h":40,"href":"/article","children":[
                        {"x":0,"y":0,"w":60,"h":20,"heading":2,"lines":[${line("Headline")}]},
                        {"x":0,"y":20,"w":60,"h":20,"lines":[${line("Summary")}]}
                    ]},
                    {"x":60,"y":10,"w":50,"h":24,"heading":2,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]}
                ]}"""))
            val nestedViews = all(nestedHeadingCard.findViewById(R.id.exact_widget_content))
            val linkHeadings = nestedViews.filter { it.isAccessibilityHeading && it.contentDescription == "Headline" }
            assertEquals("heading nested inside descendant link preserves accessibilityHeading", 1, linkHeadings.size)
            assertTrue("heading overlay inside descendant link keeps link click action", linkHeadings[0].hasOnClickListeners())
            val linkBody = nestedViews.filter { !it.isAccessibilityHeading && it.hasOnClickListeners() && it.contentDescription == "Summary" }
            assertEquals("enclosing link announces non-heading body without duplicating heading", 1, linkBody.size)
            val liftedHeadingTimers = nestedViews.filterIsInstance<android.widget.Chronometer>().filter { it.isAccessibilityHeading }
            assertEquals("lifted live Chronometer heading preserves accessibilityHeading", 1, liftedHeadingTimers.size)
        } finally {
            rasterDir.deleteRecursively()
        }
    }

    @Test
    fun layered_background_opacity_overflow_link_bounds_hidden_link_and_spoken_ligature() {
        // 1. Layered background (solid + opaque gradient) at opacity 0.5 composites once (~128 alpha, not ~191).
        val painter = Painter(context, Inflater.ROLES, 1f)
        val layered = Node.parse(JSONObject("""{"x":0,"y":0,"w":40,"h":40,"opacity":0.5,
            "background":{"l":-16777216,"d":-16777216},
            "gradients":[{"kind":"linear","angle":90,"stops":[
                {"color":{"l":-65536,"d":-65536},"at":0},{"color":{"l":-65536,"d":-65536},"at":1}
            ]}]}"""))
        val bmp = painter.renderBackground(
            layered.width, layered.height, layered.background, layered.gradients, layered.radii.orEmpty(), layered.clipPath, 0.5f,
        )!!.light
        val alpha = android.graphics.Color.alpha(bmp.getPixel(20, 20))
        assertTrue("layered background at opacity 0.5 must have alpha ~128, got $alpha", alpha in 120..136)

        // 2. Overflow-visible child overlapping and expanding a composited link's bitmap keeps click target on link's own box.
        val expandedLink = apply(root("""{"x":10,"y":10,"w":30,"h":20,"opacity":0.8,"href":"/item",
            "background":{"l":-16777216,"d":-16777216},
            "children":[{"x":20,"y":0,"w":20,"h":20,"background":{"l":-65536,"d":-65536}}]}"""))
        val expandedContent = all(expandedLink.findViewById(R.id.exact_widget_content))
        val expandedBitmaps = expandedContent.filterIsInstance<android.widget.ImageView>().filter { it.drawable != null }
        assertEquals("composited expanded bitmap must span full 40dp overflow bounds", 40, expandedBitmaps.single().layoutParams.width)
        val clickable = expandedContent.filter { it.hasOnClickListeners() }
        assertEquals("overflow-expanded composited link should attach one click overlay", 1, clickable.size)
        assertEquals("link click target width stays on the link's own 30dp box, not expanded 40dp bitmap", 30, clickable[0].layoutParams.width)

        // 2b. aria-hidden rounded root link (actual root, not a child) uses importantForAccessibility=NO on both box and click overlay.
        val hiddenRootNode = Node.parse(JSONObject("""{"x":0,"y":0,"w":80,"h":40,"clip":true,"radius":8,"hidden":true,"href":"/root",
            "background":{"l":-16777216,"d":-16777216}}"""))
        val hiddenRootLink = apply(hiddenRootNode)
        val hiddenRootContent = hiddenRootLink.findViewById<ViewGroup>(R.id.exact_widget_content)
        val hiddenRootAll = all(hiddenRootContent)
        val rootClicks = hiddenRootAll.filter { it.hasOnClickListeners() }
        assertEquals(1, rootClicks.size)
        assertEquals(
            "aria-hidden rounded root click overlay must not be important for accessibility",
            View.IMPORTANT_FOR_ACCESSIBILITY_NO,
            rootClicks[0].importantForAccessibility,
        )
        val rootBox = hiddenRootContent.getChildAt(0)
        assertEquals(
            "aria-hidden rounded root box must not be important for accessibility",
            View.IMPORTANT_FOR_ACCESSIBILITY_NO,
            rootBox.importantForAccessibility,
        )

        // 3. aria-hidden composited link uses importantForAccessibility=NO so TalkBack sees no unlabeled action.
        val hiddenLink = apply(root("""{"x":0,"y":0,"w":60,"h":30,"opacity":0.8,"hidden":true,"href":"/hidden",
            "background":{"l":-16777216,"d":-16777216},"children":[{"x":0,"y":0,"w":60,"h":30,"lines":[${line("Secret")}]}]}"""))
        val hiddenClicks = all(hiddenLink.findViewById(R.id.exact_widget_content)).filter { it.hasOnClickListeners() }
        assertEquals(1, hiddenClicks.size)
        assertEquals(
            "aria-hidden composited link must not be important for accessibility",
            View.IMPORTANT_FOR_ACCESSIBILITY_NO,
            hiddenClicks[0].importantForAccessibility,
        )

        // 4. Cross-run ligature with `spoken` speaks only visible characters, omitting aria-hidden characters.
        val spokenLigature = apply(root("""{"x":0,"y":0,"w":120,"h":40,"lines":[
            {"text":"fi","x":0,"top":0,"height":16,"baseline":12,"width":20,"rtl":false,
             "runs":[{"start":0,"end":2,"x":0,"width":20,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,
                      "spoken":"f","color":{"l":-16777216,"d":-1}}]}
        ]}"""))
        val spokenViews = all(spokenLigature.findViewById(R.id.exact_widget_content)).filter { it.contentDescription != null }
        assertEquals("only visible ligature portion should be spoken", listOf("f"), spokenViews.map { it.contentDescription.toString() })

        // 5. Private heading with inline public span does not emit accessibilityHeading on lockscreen.
        val lockHeading = apply(
            root("""{"x":0,"y":0,"w":120,"h":40,"heading":2,"privacy":"private","lines":[
                {"text":"Secret 42","x":0,"top":0,"height":16,"baseline":12,"width":80,"rtl":false,
                 "runs":[
                     {"start":0,"end":7,"x":0,"width":50,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-16777216,"d":-1}},
                     {"start":7,"end":9,"x":50,"width":30,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"privacy":"public","color":{"l":-16777216,"d":-1}}
                 ]}
            ]}"""),
            keyguard = true,
        )
        assertEquals(
            "redacted heading with inline public span must not mark accessibilityHeading on keyguard",
            0,
            all(lockHeading.findViewById(R.id.exact_widget_content)).count { it.isAccessibilityHeading },
        )
    }

    @Test
    fun unavailable_sizing_occluded_group_alpha_implicit_root_bg_rtl_gravity_and_inline_image_runs() {
        // 1. Inflater.unavailable() renders title and "Open <app>" in separate single-line rows so a long title
        //    on a narrow widget never clips the "Open <app>" action.
        val unavail = Inflater.unavailable(
            context,
            links.open(),
            "Very Long Widget Title That Would Wrap Past Two Lines On Narrow Widgets",
        ).apply(context, FrameLayout(context))
        val unavailTitle = unavail.findViewById<TextView>(R.id.exact_widget_unavailable_title)
        val unavailAction = unavail.findViewById<TextView>(R.id.exact_widget_unavailable_action)
        val spec = View.MeasureSpec.makeMeasureSpec(120, View.MeasureSpec.AT_MOST)
        unavail.measure(spec, spec)
        unavail.layout(0, 0, 120, 120)
        assertEquals(View.VISIBLE, unavailTitle.visibility)
        assertEquals(1, unavailTitle.maxLines)
        assertEquals(View.VISIBLE, unavailAction.visibility)
        assertEquals(1, unavailAction.maxLines)
        assertTrue("unavailable action must keep Open <app>", unavailAction.text.toString().startsWith("Open "))
        assertTrue("unavailable action width must be > 0, got ${unavailAction.measuredWidth}", unavailAction.measuredWidth > 0)
        assertTrue("unavailable action height must be > 0, got ${unavailAction.measuredHeight}", unavailAction.measuredHeight > 0)
        val untitledUnavail = Inflater.unavailable(context, links.open(), null).apply(context, FrameLayout(context))
        assertEquals(View.GONE, untitledUnavail.findViewById<TextView>(R.id.exact_widget_unavailable_title).visibility)
        assertEquals(View.VISIBLE, untitledUnavail.findViewById<TextView>(R.id.exact_widget_unavailable_action).visibility)

        // 2. Occluded translucent indeterminate bar must NOT trigger exact_widget_group wrapper (`useGroupAlpha`).
        val occludedGroup = apply(root("""{"x":0,"y":0,"w":80,"h":40,"opacity":0.5,
            "background":{"l":-16777216,"d":-16777216},
            "children":[
                {"x":10,"y":10,"w":24,"h":24,"progress":{"value":0,"max":1,"indeterminate":true,"color":{"l":-65536,"d":-65536}}},
                {"x":0,"y":0,"w":80,"h":40,"background":{"l":-16711936,"d":-16711936}}
            ]}"""))
        val occludedContent = occludedGroup.findViewById<ViewGroup>(R.id.exact_widget_content)
        val occludedAll = all(occludedContent)
        assertEquals("occluded indeterminate bar must fold into bitmap", 0, occludedAll.filterIsInstance<android.widget.ProgressBar>().size)
        assertEquals(
            "occluded bar must not create an extra FrameLayout group wrapper",
            0,
            occludedAll.filterIsInstance<FrameLayout>().count { it !== occludedContent },
        )

        // 3. Translucent root with implicit default surface fill (background == null) composites child live chronometer
        //    into one bitmap (no double-blending) and wraps child indeterminate bar in a single alpha group.
        val implicitRootTimer = apply(Node.parse(JSONObject("""{"x":0,"y":0,"w":120,"h":60,"opacity":0.5,
            "children":[
                {"x":10,"y":10,"w":80,"h":20,"time":{"datetime":${now + 60_000},"format":"countdown"},"lines":[${line("1:00")}]}
            ]}""")))
        assertEquals(
            "translucent root with implicit default surface fill must fold chronometer into bitmap to avoid double-blending",
            0,
            all(implicitRootTimer.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.Chronometer>().size,
        )

        // 4. Positioned child views inside FrameLayout declare physical Gravity.LEFT|Gravity.TOP so RTL launchers
        //    anchor MARGIN_LEFT at the left edge instead of Gravity.START (right edge).
        val rtlHost = FrameLayout(context).apply { layoutDirection = View.LAYOUT_DIRECTION_RTL }
        val rtlTree = Inflater(context, links, now, elapsed, bitmapScale = 1f).widget(
            root("""{"x":0,"y":0,"w":120,"h":60,"children":[
                {"x":10,"y":8,"w":24,"h":24,"progress":{"value":0,"max":1,"indeterminate":true,"color":{"l":-65536,"d":-65536}}},
                {"x":40,"y":8,"w":60,"h":20,"lines":[${line("Hi")}]}
            ]}"""),
            inset = 0f,
        ).apply(context, rtlHost)
        val rtlAll = all(rtlTree.findViewById(R.id.exact_widget_content))
        val rtlBar = rtlAll.filterIsInstance<android.widget.ProgressBar>().single()
        val rtlText = rtlAll.filterIsInstance<TextView>().single()
        val barGravity = (rtlBar.layoutParams as FrameLayout.LayoutParams).gravity
        val textGravity = (rtlText.layoutParams as FrameLayout.LayoutParams).gravity
        assertEquals("ProgressBar must use physical LEFT|TOP layout_gravity", android.view.Gravity.LEFT or android.view.Gravity.TOP, barGravity)
        assertEquals("TextView must use physical LEFT|TOP layout_gravity", android.view.Gravity.LEFT or android.view.Gravity.TOP, textGravity)

        // 5. Native paragraph with inline image splits runs across the geometric 24dp x-gap, interleaves the inline
        //    label in logical sentence order, and silences the inline ImageView to avoid out-of-order duplication.
        val inlineImgNode = root("""{"x":0,"y":0,"w":140,"h":40,"lines":[
            {"text":"abcd","x":0,"top":0,"height":24,"baseline":18,"width":60,"rtl":false,
             "runs":[
                 {"run":0,"start":0,"end":2,"x":0,"width":18,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-16777216,"d":-16777216}},
                 {"run":2,"start":2,"end":4,"x":42,"width":18,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-16777216,"d":-16777216}}
             ]}
        ],"children":[
            {"inlineRun":1,"x":18,"y":2,"w":24,"h":20,"label":"Star","image":{"src":"symbol:star","contentBox":[0,0,24,20],
             "symbol":{"paths":[[["M",0,0],["L",10,10],["Z"]]],"viewBox":[0,0,24,24],"filled":true,"evenOdd":false,"mirror":false,"weight":400,"rect":[0,0,24,20]}}}
        ]}""")
        val inlineView = apply(inlineImgNode)
        val inlineTexts = all(inlineView.findViewById(R.id.exact_widget_content)).filterIsInstance<TextView>()
        assertEquals(listOf("ab", "cd"), inlineTexts.map { it.text.toString() })
        val cdMarginLeft = (inlineTexts[1].layoutParams as ViewGroup.MarginLayoutParams).leftMargin
        assertTrue("trailing text run must be placed past the inline image (got marginLeft=$cdMarginLeft)", cdMarginLeft >= 40)
        assertEquals("ab Star cd", inlineTexts.first().contentDescription.toString())
        val inlineImgs = all(inlineView.findViewById(R.id.exact_widget_content)).filterIsInstance<android.widget.ImageView>()
        assertEquals(1, inlineImgs.size)
        assertNull("consumed inline image must not emit a duplicate out-of-order label", inlineImgs.single().contentDescription)
        assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_NO, inlineImgs.single().importantForAccessibility)

        // 6. Both composited and native mixed-direction RTL+LTR paragraphs preserve logical source order via run/inlineRun
        //    even when an embedded LTR inline icon sits visually to the right of its preceding word.
        val mixedBidiParagraphJson = """{"x":0,"y":0,"w":220,"h":30,"lines":[
            {"text":"مرحبا Gate B","x":0,"top":0,"height":24,"baseline":18,"width":200,"rtl":true,
             "runs":[
                 {"run":0,"start":0,"end":6,"x":150,"width":50,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-1,"d":-1}},
                 {"run":1,"start":6,"end":11,"x":50,"width":36,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-1,"d":-1}},
                 {"run":3,"start":11,"end":12,"x":114,"width":14,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-1,"d":-1}}
             ]}
        ],"children":[
            {"inlineRun":2,"x":88,"y":2,"w":24,"h":20,"label":"left","image":{"src":"symbol:star","contentBox":[0,0,24,20],
             "symbol":{"paths":[[["M",0,0],["L",10,10],["Z"]]],"viewBox":[0,0,24,24],"filled":true,"evenOdd":false,"mirror":false,"weight":400,"rect":[0,0,24,20]}}}
        ]}"""
        val compositedInline = apply(root("""{"x":0,"y":0,"w":220,"h":40,"opacity":0.8,"background":{"l":-16777216,"d":-16777216},
            "children":[$mixedBidiParagraphJson]}"""))
        val compositedDescs = all(compositedInline.findViewById(R.id.exact_widget_content))
            .mapNotNull { it.contentDescription?.toString() }
        assertEquals(listOf("مرحبا Gate left B"), compositedDescs)
        val nativeBidi = apply(root(mixedBidiParagraphJson))
        val nativeBidiDescs = all(nativeBidi.findViewById(R.id.exact_widget_content))
            .filter { it.importantForAccessibility != View.IMPORTANT_FOR_ACCESSIBILITY_NO }
            .mapNotNull { it.contentDescription?.toString() }
        assertEquals(listOf("مرحبا Gate left B"), nativeBidiDescs)

        // 7. Full-bleed rounded translucent root records square full-bleed fill bounds so a corner indeterminate bar
        //    overlaps the root fill and uses group opacity (no double-blending).
        val cornerBarRoot = Inflater(context, links, now, elapsed, bitmapScale = 1f).widget(
            Node.parse(JSONObject("""{"x":0,"y":0,"w":100,"h":100,"opacity":0.5,"radius":40,"background":{"l":-16777216,"d":-16777216},
                "children":[
                    {"x":0,"y":0,"w":12,"h":12,"progress":{"value":0,"max":1,"indeterminate":true,"color":{"l":-65536,"d":-65536}}}
                ]}""")),
            inset = 16f,
        ).apply(context, FrameLayout(context))
        val cornerContent = cornerBarRoot.findViewById<ViewGroup>(R.id.exact_widget_content)
        val cornerAll = all(cornerContent)
        val cornerGroup = cornerAll.filterIsInstance<FrameLayout>().single { it !== cornerContent }
        assertEquals(0.5f, cornerGroup.alpha, 0.01f)
        val cornerBar = cornerAll.filterIsInstance<android.widget.ProgressBar>().single()
        assertEquals("corner indeterminate bar inside group wrapper keeps alpha=1.0", 1.0f, cornerBar.alpha, 0.01f)

        // 8. Child confined to the 16dp full-bleed margin overlaps the translucent root fill across the full launcher
        //    variant size (232dp wide even when root is 100dp wide) so the composited bitmap never cuts off the root fill.
        val marginChildRoot = Inflater(context, links, now, elapsed, bitmapScale = 1f).widget(
            Node.parse(JSONObject("""{"x":0,"y":0,"w":100,"h":100,"opacity":0.5,"background":{"l":-65536,"d":-65536},
                "children":[
                    {"x":-12,"y":4,"w":8,"h":8,"background":{"l":-16776961,"d":-16776961}}
                ]}""")),
            inset = 16f,
            fullSize = android.util.SizeF(232f, 132f),
        ).apply(context, FrameLayout(context))
        val fillView = marginChildRoot.findViewById<android.widget.ImageView>(R.id.exact_widget_fill)
        assertEquals(
            "full-bleed margin child must composite with translucent root instead of leaving root fill separate",
            0f,
            fillView.alpha,
            0.01f,
        )
        val compositedMarginImg = all(marginChildRoot.findViewById(R.id.exact_widget_content))
            .filterIsInstance<android.widget.ImageView>().single()
        assertNull("composited bitmap view must not use a flat tint fill", compositedMarginImg.imageTintList)
        assertEquals(
            "composited bitmap spans full 232dp launcher variant width without cutting off root background",
            (232f * context.resources.displayMetrics.density).toInt(),
            compositedMarginImg.layoutParams.width,
        )

        // 9. Touching wrapped image-only lines (leading, middle, trailing) do not misattach to adjacent text lines.
        val wrappedImgOnly = apply(root("""{"x":0,"y":0,"w":140,"h":120,"opacity":0.8,"background":{"l":-16777216,"d":-16777216},
            "children":[{"x":0,"y":0,"w":140,"h":110,"lines":[
                {"text":"Top","x":0,"top":20,"height":20,"baseline":35,"width":40,"rtl":false,
                 "runs":[{"start":0,"end":3,"x":0,"width":40,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-1,"d":-1}}]},
                {"text":"Bottom","x":0,"top":64,"height":20,"baseline":79,"width":80,"rtl":false,
                 "runs":[{"start":0,"end":6,"x":0,"width":80,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-1,"d":-1}}]}
            ],"children":[
                {"x":0,"y":0,"w":120,"h":20,"label":"Banner","image":{"src":"symbol:star","contentBox":[0,0,120,20],
                 "symbol":{"paths":[[["M",0,0],["L",10,10],["Z"]]],"viewBox":[0,0,24,24],"filled":true,"evenOdd":false,"mirror":false,"weight":400,"rect":[0,0,120,20]}}},
                {"x":0,"y":40,"w":24,"h":24,"label":"Chart","image":{"src":"symbol:star","contentBox":[0,0,24,24],
                 "symbol":{"paths":[[["M",0,0],["L",10,10],["Z"]]],"viewBox":[0,0,24,24],"filled":true,"evenOdd":false,"mirror":false,"weight":400,"rect":[0,0,24,24]}}},
                {"x":0,"y":84,"w":24,"h":24,"label":"Right arrow","image":{"src":"symbol:star","contentBox":[0,0,24,24],
                 "symbol":{"paths":[[["M",0,0],["L",10,10],["Z"]]],"viewBox":[0,0,24,24],"filled":true,"evenOdd":false,"mirror":false,"weight":400,"rect":[0,0,24,24]}}}
            ]}]}"""))
        val wrappedDescs = all(wrappedImgOnly.findViewById(R.id.exact_widget_content))
            .mapNotNull { it.contentDescription?.toString() }
        assertEquals(listOf("Banner Top Chart Bottom Right arrow"), wrappedDescs)

        // 10. Vertically offset (negative top margin) inline image bracketed by runs on the same line stays between them.
        val negMarginInline = apply(root("""{"x":0,"y":0,"w":200,"h":50,"lines":[
            {"text":"Gate B","x":0,"top":20,"height":24,"baseline":38,"width":100,"rtl":false,
             "runs":[
                 {"run":0,"start":0,"end":4,"x":0,"width":36,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-16777216,"d":-16777216}},
                 {"run":2,"start":5,"end":6,"x":64,"width":14,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-16777216,"d":-16777216}}
             ]}
        ],"children":[
            {"inlineRun":1,"x":38,"y":0,"w":24,"h":16,"label":"left","image":{"src":"symbol:star","contentBox":[0,0,24,16],
             "symbol":{"paths":[[["M",0,0],["L",10,10],["Z"]]],"viewBox":[0,0,24,24],"filled":true,"evenOdd":false,"mirror":false,"weight":400,"rect":[0,0,24,16]}}}
        ]}"""))
        val negMarginDescs = all(negMarginInline.findViewById(R.id.exact_widget_content))
            .filter { it.importantForAccessibility != View.IMPORTANT_FOR_ACCESSIBILITY_NO }
            .mapNotNull { it.contentDescription?.toString() }
        assertEquals(listOf("Gate left B"), negMarginDescs)

        // 11. Two consecutive inline images across a wrap with reversed vertical offsets still stay in logical run order (0, 1, 2, 3).
        val reversedWrapInline = apply(root("""{"x":0,"y":0,"w":200,"h":60,"lines":[
            {"text":"Start","x":0,"top":0,"height":24,"baseline":18,"width":50,"rtl":false,
             "runs":[{"run":0,"start":0,"end":5,"x":0,"width":50,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-16777216,"d":-16777216}}]},
            {"text":"End","x":0,"top":30,"height":24,"baseline":48,"width":40,"rtl":false,
             "runs":[{"run":3,"start":0,"end":3,"x":0,"width":40,"size":14,"weight":400,"italic":false,"tabular":false,"letterSpacing":0,"color":{"l":-16777216,"d":-16777216}}]}
        ],"children":[
            {"inlineRun":1,"x":60,"y":32,"w":20,"h":20,"label":"First","image":{"src":"symbol:star","contentBox":[0,0,20,20],
             "symbol":{"paths":[[["M",0,0],["L",10,10],["Z"]]],"viewBox":[0,0,24,24],"filled":true,"evenOdd":false,"mirror":false,"weight":400,"rect":[0,0,20,20]}}},
            {"inlineRun":2,"x":60,"y":2,"w":20,"h":20,"label":"Second","image":{"src":"symbol:star","contentBox":[0,0,20,20],
             "symbol":{"paths":[[["M",0,0],["L",10,10],["Z"]]],"viewBox":[0,0,24,24],"filled":true,"evenOdd":false,"mirror":false,"weight":400,"rect":[0,0,20,20]}}}
        ]}"""))
        val reversedWrapDescs = all(reversedWrapInline.findViewById(R.id.exact_widget_content))
            .filter { it.importantForAccessibility != View.IMPORTANT_FOR_ACCESSIBILITY_NO }
            .mapNotNull { it.contentDescription?.toString() }
        assertEquals(listOf("Start First Second End"), reversedWrapDescs)

        // 12. Zero-height translucent full-bleed root still records its full-bleed background fill so an absolutely
        //     positioned indeterminate bar uses group alpha instead of blending twice.
        val zeroHeightRoot = Inflater(context, links, now, elapsed, bitmapScale = 1f).widget(
            Node.parse(JSONObject("""{"x":0,"y":0,"w":100,"h":0,"opacity":0.5,"background":{"l":-16777216,"d":-16777216},
                "children":[
                    {"x":10,"y":4,"w":20,"h":20,"progress":{"value":0,"max":1,"indeterminate":true,"color":{"l":-65536,"d":-65536}}}
                ]}""")),
            inset = 16f,
            fullSize = android.util.SizeF(132f, 132f),
        ).apply(context, FrameLayout(context))
        val zeroContent = zeroHeightRoot.findViewById<ViewGroup>(R.id.exact_widget_content)
        val zeroAll = all(zeroContent)
        val zeroGroup = zeroAll.filterIsInstance<FrameLayout>().single { it !== zeroContent }
        assertEquals(0.5f, zeroGroup.alpha, 0.01f)
        val zeroBar = zeroAll.filterIsInstance<android.widget.ProgressBar>().single()
        assertEquals("indeterminate bar over zero-height full-bleed root keeps alpha=1.0 inside group", 1.0f, zeroBar.alpha, 0.01f)

        // 13. Oversized 200dp gradient root inside a 132dp launcher variant renders its gradient at the exact 132dp variant size.
        val oversizedGrad = Inflater(context, links, now, elapsed, bitmapScale = 1f).widget(
            Node.parse(JSONObject("""{"x":0,"y":0,"w":200,"h":100,"gradients":[
                {"kind":"linear","x0":0,"y0":0,"x1":1,"y1":0,"stops":[{"at":0,"color":{"l":-65536,"d":-65536}},{"at":1,"color":{"l":-16776961,"d":-16776961}}]}
            ]}""")),
            inset = 16f,
            fullSize = android.util.SizeF(132f, 132f),
        ).apply(context, FrameLayout(context))
        val gradFillPic = oversizedGrad.findViewById<android.widget.ImageView>(R.id.exact_widget_fill_picture)
        assertEquals(View.VISIBLE, gradFillPic.visibility)
        assertEquals(
            "non-composited root gradient bitmap must use launcher variant width (132dp), not oversized root width",
            132,
            gradFillPic.drawable.intrinsicWidth,
        )
    }

    @Test
    fun ota_asset_loader_honours_signed_roster_tombstones_and_digests_without_apk_fallback() {
        fun sha256(bytes: ByteArray): String =
            java.security.MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

        val entryDir = File(context.noBackupFilesDir, "updates/ota-roster-test").apply {
            deleteRecursively()
            mkdirs()
        }
        val genDir = File(entryDir, "assets").apply { mkdirs() }
        val appDir = File(context.filesDir, "app").apply { mkdirs() }
        val info = context.packageManager.getPackageInfo(context.packageName, 0)
        val cohort = "${info.longVersionCode}-${info.lastUpdateTime}"
        try {
            val goodBytes = byteArrayOf(10, 20, 30, 40)
            val tamperedOrig = byteArrayOf(50, 60, 70, 80)
            val strayBytes = byteArrayOf(90, 91, 92, 93)
            File(genDir, "assets/good.png").apply { parentFile!!.mkdirs(); writeBytes(goodBytes) }
            File(genDir, "assets/tampered.png").apply { parentFile!!.mkdirs(); writeBytes(byteArrayOf(99, 99, 99, 99)) }
            File(genDir, "assets/unlisted.png").apply { parentFile!!.mkdirs(); writeBytes(strayBytes) }
            // Also materialize unlisted.png in fresh filesDir/app to prove OTA refuses fallthrough to APK files.
            File(appDir, ".done").writeText(cohort)
            File(appDir, "assets/unlisted.png").apply { parentFile!!.mkdirs(); writeBytes(strayBytes) }

            val assetsJson = JSONObject().put(
                "assets",
                org.json.JSONArray()
                    .put(JSONObject().put("name", "assets/good.png").put("sha256", sha256(goodBytes)).put("bytes", goodBytes.size))
                    .put(JSONObject().put("name", "assets/tampered.png").put("sha256", sha256(tamperedOrig)).put("bytes", tamperedOrig.size)),
            ).toString().toByteArray()
            File(entryDir, "assets.json").writeBytes(assetsJson)
            val envJson = JSONObject().put(
                "assets",
                JSONObject()
                    .put("url", "./assets.json")
                    .put("sha256", sha256(assetsJson))
                    .put("bytes", assetsJson.size)
                    .put("count", 2),
            ).toString().toByteArray()
            File(entryDir, "exact.json").writeBytes(envJson)

            val defaultBudget = Painter.Budget()
            val defaultPainter = Painter(context, Inflater.ROLES, 1f, assetRoots = listOf(genDir), budget = defaultBudget)
            assertNull("default otaAssetReader must fail closed without an explicit verifier", defaultPainter.loadConfinedBytes("assets/good.png"))
            assertTrue("default otaAssetReader flags cohort integrity failure", defaultBudget.otaIntegrityFailed)

            val tombstoneBudget = Painter.Budget()
            val painter = Painter(
                context, Inflater.ROLES, 1f,
                assetRoots = listOf(genDir),
                budget = tombstoneBudget,
                otaAssetReader = WidgetAssets::readVerifiedOtaAssetJvm,
            )
            assertEquals(goodBytes.toList(), painter.loadConfinedBytes("assets/good.png")?.toList())
            assertFalse("verified asset does not flag integrity failure", tombstoneBudget.otaIntegrityFailed)
            assertNull("unlisted/tombstoned asset must not load from OTA dir or fall back to filesDir/app", painter.loadConfinedBytes("assets/unlisted.png"))
            assertFalse("intentional tombstone does not flag integrity failure", tombstoneBudget.otaIntegrityFailed)
            assertNull("tampered OTA asset must be refused", painter.loadConfinedBytes("assets/tampered.png"))
            assertTrue("tampered OTA asset flags cohort integrity failure for embedded fallback", tombstoneBudget.otaIntegrityFailed)
        } finally {
            entryDir.deleteRecursively()
            File(appDir, "assets/unlisted.png").delete()
            File(appDir, ".done").delete()
        }
    }
}
