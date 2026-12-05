package dev.exact.widgets

import android.app.PendingIntent
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Matrix
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Region
import android.graphics.drawable.Icon
import android.text.SpannableString
import android.text.Spanned
import android.text.style.AbsoluteSizeSpan
import android.text.style.StrikethroughSpan
import android.text.style.TextAppearanceSpan
import android.text.style.UnderlineSpan
import android.util.SizeF
import android.util.TypedValue.COMPLEX_UNIT_DIP
import android.view.Gravity
import android.view.View
import android.widget.RemoteViews
import java.io.File
import java.util.Collections
import java.util.IdentityHashMap
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.roundToInt

/** Where a widget's taps go (LLP 1126.003 D6): a link's URL, else the app. */
internal interface Links {
    fun open(): PendingIntent
    fun link(href: String, index: Int): PendingIntent
}

/**
 * A snapshot tree as `RemoteViews` (LLP 1126.003 D2, D3): every view placed flat in the widget's content by margin and
 * size, nesting only for a box that clips or a link's box; one single-line `TextView` per kernel line and colour, at
 * the kernel's baseline; colour roles as the module's colour resources, which the launcher resolves. Geometry that
 * `RemoteViews` cannot express directly (linear/radial gradients, rounded/dashed/dotted borders, elliptical corners,
 * `clip-path`, symbols, rasters, circular rings, mid-word/RTL colour changes, and composited opacity groups) renders
 * through [Painter] as live-tinted alpha masks or dual light/dark `Icon`s.
 */
@android.annotation.TargetApi(31)
internal class Inflater(
    private val context: Context,
    private val links: Links,
    private val nowMs: Double,
    private val elapsedMs: Long,
    bitmapScale: Float = context.resources.displayMetrics.density.coerceAtMost(3f),
    appId: String? = null,
    assetRoots: List<File> = emptyList(),
    bitmapBudget: Painter.Budget = Painter.Budget(),
    private val keyguard: Boolean = false,
    allowAppStorage: Boolean = true,
    confinedReader: (File, List<String>) -> ByteArray? = WidgetAssets::readConfinedJvm,
    otaAssetReader: (File, String) -> Painter.OtaAssetResult = { _, _ -> Painter.OtaAssetResult.IntegrityError },
) {
    private val pkg = context.packageName
    private val density = context.resources.displayMetrics.density
    private val painter = Painter(context, ROLES, bitmapScale, appId, assetRoots, bitmapBudget, allowAppStorage, confinedReader, otaAssetReader)
    private var linkIndex = 0
    private var redactedAny = false

    /** The widget: [root] laid out at the launcher's size less [inset] a side, the system's content margin. */
    fun widget(root: Node, inset: Float, fullSize: SizeF? = null): RemoteViews {
        val views = RemoteViews(pkg, R.layout.exact_widget_root)
        val rootPublic = root.privacy == "public"
        val rootRedact = keyguard && !rootPublic
        val fullW = if (fullSize != null && fullSize.width > 0f) fullSize.width else root.width + 2f * inset
        val fullH = if (fullSize != null && fullSize.height > 0f) fullSize.height else root.height + 2f * inset
        val rootFullBleedRect = if ((inset > 0f || fullSize != null) && fullW > 0f && fullH > 0f) {
            RectF(-inset, -inset, fullW - inset, fullH - inset)
        } else null
        val rootComposites = shouldCompositeSubtree(root, depth = 1, isRoot = true, rootFullBleed = rootFullBleedRect)
        val rootFullBleedComposite = rootComposites && root.clipPath == null &&
            !(root.clip && !root.hasUniformRoundCorners()) && root.opacity < 1f &&
            overlaps(root, isRoot = true, rootFullBleed = rootFullBleedRect)

        if (rootComposites) {
            // Root background paints inside the single composited bitmap so clip-path, elliptical clip, or group opacity is atomic.
            views.setViewVisibility(R.id.exact_widget_fill, View.VISIBLE)
            views.setViewVisibility(R.id.exact_widget_fill_picture, View.GONE)
            color(views, R.id.exact_widget_fill, "setImageTintList", Color(3, 100, 0, 0), 0f, forceAlpha = true)
        } else if (rootRedact) {
            if (root.background != null || root.gradients.isNotEmpty()) redactedAny = true
            views.setViewVisibility(R.id.exact_widget_fill, View.VISIBLE)
            views.setViewVisibility(R.id.exact_widget_fill_picture, View.GONE)
            color(views, R.id.exact_widget_fill, "setImageTintList", Color(3, 100, 0, 0), root.opacity, forceAlpha = true)
        } else {
            // The entry's root background (solid or gradient) fills the widget edge-to-edge under its system clip.
            val rootGradient = if (root.gradients.isNotEmpty()) {
                painter.renderBackground(
                    fullW, fullH, root.background, root.gradients,
                    List(4) { Radius(0f, 0f) }, null, root.opacity, offsetX = inset, offsetY = inset,
                )
            } else null
            if (rootGradient != null) {
                views.setViewVisibility(R.id.exact_widget_fill, View.GONE)
                views.setViewVisibility(R.id.exact_widget_fill_picture, View.VISIBLE)
                setDualBitmap(views, R.id.exact_widget_fill_picture, rootGradient)
            } else {
                views.setViewVisibility(R.id.exact_widget_fill, View.VISIBLE)
                views.setViewVisibility(R.id.exact_widget_fill_picture, View.GONE)
                // Always reset tint and alpha on exact_widget_fill so reapply() never leaks a previous render's fill/alpha.
                val bg = root.background ?: Color(3, 100, 0, 0)
                color(views, R.id.exact_widget_fill, "setImageTintList", bg, root.opacity, forceAlpha = true)
            }
        }
        // On a locked keyguard, never attach a private root href; if the root itself is clipped (by clipPath or
        // rounded corners), place the inscribed href inside the clip while outer taps open the app.
        val rootClippedHref = root.href != null && (root.clipPath != null || (root.clip && root.isRounded()))
        val rootIntent = if (!rootClippedHref && (!keyguard || rootPublic)) root.href?.let { links.link(it, linkIndex++) } ?: links.open()
        else links.open()
        views.setOnClickPendingIntent(android.R.id.background, rootIntent)
        // The launcher reapplies an update to the views it has, where `addView` appends: the content starts empty.
        views.removeAllViews(R.id.exact_widget_content)
        if (rootComposites) {
            if (root.clipPath?.empty != true) {
                compositeSubtree(
                    views, R.id.exact_widget_content, root, inset, inset,
                    alpha = root.opacity, hidden = root.hidden, isPublic = rootPublic,
                    fullBleedRect = if (rootFullBleedComposite) rootFullBleedRect else null,
                    depth = 1,
                )
            }
        } else if (root.clip) {
            val box = RemoteViews(pkg, if (root.hidden) R.layout.exact_widget_box_silent else R.layout.exact_widget_box)
            place(box, R.id.exact_widget_view, inset, inset, root.width, root.height)
            box.setViewOutlinePreferredRadius(R.id.exact_widget_view, root.radius, COMPLEX_UNIT_DIP)
            if (rootClippedHref && (!keyguard || rootPublic)) {
                val ownPaths = appendRoundedClip(emptyList(), root, redact = keyguard && !rootPublic, 0f, 0f)
                clipHitRect(0f, 0f, root.width, root.height, null, ownPaths)?.let { hitRect ->
                    val hit = RemoteViews(pkg, if (root.hidden) R.layout.exact_widget_link_silent else R.layout.exact_widget_link)
                    place(hit, R.id.exact_widget_view, hitRect[0], hitRect[1], hitRect[2] - hitRect[0], hitRect[3] - hitRect[1])
                    hit.setOnClickPendingIntent(R.id.exact_widget_view, links.link(root.href, linkIndex++))
                    box.addView(R.id.exact_widget_view, hit)
                }
            }
            contents(box, R.id.exact_widget_view, root, 0f, 0f, 2, 1f, hidden = root.hidden, isPublic = rootPublic, isRoot = true)
            views.addView(R.id.exact_widget_content, box)
        } else {
            contents(views, R.id.exact_widget_content, root, inset, inset, 1, 1f, hidden = root.hidden, isPublic = rootPublic, isRoot = true)
        }
        views.setContentDescription(android.R.id.background, if (redactedAny) "Unlock to view" else null)
        return views
    }

    private fun contents(
        parent: RemoteViews,
        parentId: Int,
        node: Node,
        ox: Float,
        oy: Float,
        depth: Int,
        opacity: Float,
        hidden: Boolean,
        isPublic: Boolean,
        isRoot: Boolean = false,
    ) {
        if (node.clipPath?.empty == true) return
        val x = ox + node.x
        val y = oy + node.y
        val isHidden = hidden || node.hidden
        val alpha = opacity * node.opacity
        val publicNode = when (node.privacy) {
            "public" -> true
            "private", "sensitive" -> false
            else -> isPublic
        }
        val redact = keyguard && !publicNode

        if (!isRoot && shouldCompositeSubtree(node, depth, isRoot = false)) {
            compositeSubtree(parent, parentId, node, x, y, alpha, isHidden, publicNode, depth = depth)
            return
        }

        val activeHref = if (!keyguard || publicNode) node.href else null
        if (!isRoot && (node.clip || activeHref != null) && depth < MAX_DEPTH) {
            val boxLayout = when {
                node.clip && isHidden -> R.layout.exact_widget_box_silent
                node.clip -> R.layout.exact_widget_box
                isHidden -> R.layout.exact_widget_link_silent
                else -> R.layout.exact_widget_link
            }
            val box = RemoteViews(pkg, boxLayout)
            place(box, R.id.exact_widget_view, x, y, node.width, node.height)
            if (node.clip) box.setViewOutlinePreferredRadius(R.id.exact_widget_view, node.radius, COMPLEX_UNIT_DIP)
            activeHref?.let { box.setOnClickPendingIntent(R.id.exact_widget_view, links.link(it, linkIndex++)) }
            val containerLabeled = !isHidden && !redact && node.label != null && node.image == null && node.lines.isEmpty() && node.progress == null
            if (containerLabeled) box.setContentDescription(R.id.exact_widget_view, node.label)
            own(box, R.id.exact_widget_view, node, 0f, 0f, depth + 1, alpha, describe = !isHidden && !containerLabeled, hidden = isHidden, isPublic = publicNode)
            parent.addView(parentId, box)
            return
        }
        own(parent, parentId, node, x, y, depth, alpha, describe = !isHidden, hidden = isHidden, isPublic = publicNode, isRoot = isRoot)
    }

    /** Whether [node] must render offscreen into one composited layer rather than separate child views. */
    private fun shouldCompositeSubtree(node: Node, depth: Int, isRoot: Boolean, rootFullBleed: RectF? = null): Boolean {
        if (node.opacity < 1f && overlaps(node, isRoot, rootFullBleed)) return true
        val hasContent = node.children.isNotEmpty() || node.lines.isNotEmpty() || node.progress != null || node.image != null
        if (node.clipPath != null && (hasContent || isRoot)) return true
        if (node.clip && !node.hasUniformRoundCorners() && hasContent) return true
        if (!isRoot && depth >= MAX_DEPTH && (node.clip || node.href != null)) return true
        return false
    }

    private fun isLiveTime(time: Time): Boolean =
        (time.format == "timer" || time.format == "countdown") && (time.format == "timer" || time.datetime > nowMs)

    private class NativeOverlay(
        val node: Node,
        val x: Float,
        val y: Float,
        val alpha: Float,
        val hidden: Boolean,
        val heading: Boolean,
        val kind: String, // "chronometer" or "indeterminate"
        val order: Int,
    )

    private class PaintedArea(
        val order: Int,
        val rect: FloatArray,
        val clipPaths: List<Path>,
    )

    private class HeadingOverlay(
        val rect: FloatArray,
        val text: String,
    )

    private fun compositeSubtree(
        parent: RemoteViews,
        parentId: Int,
        node: Node,
        x: Float,
        y: Float,
        alpha: Float,
        hidden: Boolean,
        isPublic: Boolean,
        fullBleedRect: RectF? = null,
        depth: Int = 1,
    ) {
        val overlays = ArrayList<NativeOverlay>()
        val skipNodes = Collections.newSetFromMap(IdentityHashMap<Node, Boolean>())
        val painted = ArrayList<PaintedArea>()
        var order = 0
        collectNativeOverlays(
            node, x, y, alpha, hidden, isPublic,
            clipRect = null, clipPaths = emptyList(), isRoot = true,
            out = overlays, skipNodes = skipNodes, painted = painted, nextOrder = { order++ },
            fullBleedRect = fullBleedRect,
        )
        // Drop any lifted overlay occluded by a later-painted sibling/node. For translucent groups with
        // overlapping painted backgrounds, keep chronometers in the saveLayerAlpha bitmap, and either apply
        // group opacity once on a wrapper container for live indeterminate bars (when within RemoteViews depth)
        // or fold nested translucent indeterminate bars into the bitmap to prevent 0.75 alpha double-blending.
        val keptOverlays = ArrayList<NativeOverlay>(overlays.size)
        var useGroupAlpha = false
        val canWrapGroup = alpha < 1f && depth < MAX_DEPTH
        for (ov in overlays) {
            val l = ov.x
            val t = ov.y
            val r = ov.x + ov.node.width
            val b = ov.y + ov.node.height
            val occluded = painted.any { area ->
                area.order > ov.order && areaIntersectsBox(area, l, t, r, b)
            }
            if (occluded) {
                skipNodes.remove(ov.node)
                continue
            }
            val overlapsBehind = ov.alpha < 1f && (
                ov.node.background?.isVisible() == true ||
                    ov.node.gradients.any { it.isVisible() } ||
                    painted.any { area -> area.order < ov.order && areaIntersectsBox(area, l, t, r, b) }
                )
            val relAlpha = if (alpha > 1e-6f) (ov.alpha / alpha).coerceIn(0f, 1f) else 0f
            val doubleBlended = when {
                !overlapsBehind -> false
                ov.kind == "chronometer" -> true
                ov.kind == "indeterminate" && canWrapGroup && relAlpha >= 0.999f -> {
                    useGroupAlpha = true
                    false
                }
                else -> true
            }
            if (doubleBlended) {
                skipNodes.remove(ov.node)
            } else {
                keptOverlays.add(ov)
            }
        }
        val parentAlpha = alpha / node.opacity.coerceAtLeast(1e-6f)
        val rendered = painter.renderSubtree(
            node, parentAlpha, nowMs,
            keyguard = keyguard, inheritedPublic = isPublic,
            skipOverlayNodes = skipNodes, fullBleedRect = fullBleedRect,
            skipRootAlpha = useGroupAlpha,
        ) ?: return
        if (rendered.redactedAny) redactedAny = true
        val headingOverlays = ArrayList<HeadingOverlay>()
        val headingNodes = Collections.newSetFromMap(IdentityHashMap<Node, Boolean>())
        if (!hidden) {
            collectHeadingOverlays(
                node, x, y, isRoot = true, hidden = false, isPublic = isPublic,
                clipRect = null, clipPaths = emptyList(), skipNodes = skipNodes,
                out = headingOverlays, headingNodes = headingNodes,
            )
        }
        val descSkip = if (headingNodes.isEmpty()) {
            skipNodes
        } else {
            Collections.newSetFromMap(IdentityHashMap<Node, Boolean>()).apply {
                addAll(skipNodes)
                addAll(headingNodes)
            }
        }
        // Exclude descendant links, lifted native overlays, descendant heading overlays, and redacted content so TalkBack announces each once.
        val desc = if (hidden) null else subtreeDescription(node, skipChildLinks = true, inheritedPublic = isPublic, skipNodes = descSkip)
        val activeHref = if (!keyguard || isPublic) node.href else null
        val expandedBounds = rendered.offsetX != 0f || rendered.offsetY != 0f ||
            rendered.width != node.width || rendered.height != node.height
        val separateOwnHref = activeHref != null && (node.clipPath != null || (node.clip && node.isRounded()) || expandedBounds)
        val attachHrefToView = activeHref != null && !separateOwnHref
        val attachDescToView = desc != null && !separateOwnHref
        val layout = when {
            (attachDescToView || attachHrefToView) && !hidden && !(keyguard && !isPublic) && node.heading != null -> R.layout.exact_widget_heading_image
            attachDescToView || (attachHrefToView && !hidden) -> R.layout.exact_widget_image
            else -> R.layout.exact_widget_image_silent
        }
        val groupX = x + rendered.offsetX
        val groupY = y + rendered.offsetY
        val targetParent: RemoteViews
        val targetParentId: Int
        val localOffsetX: Float
        val localOffsetY: Float
        if (useGroupAlpha) {
            val group = RemoteViews(pkg, R.layout.exact_widget_group)
            place(group, R.id.exact_widget_view, groupX, groupY, rendered.width, rendered.height)
            group.setFloat(R.id.exact_widget_view, "setAlpha", alpha)
            targetParent = group
            targetParentId = R.id.exact_widget_view
            localOffsetX = groupX
            localOffsetY = groupY
        } else {
            targetParent = parent
            targetParentId = parentId
            localOffsetX = 0f
            localOffsetY = 0f
        }
        val view = RemoteViews(pkg, layout)
        place(view, R.id.exact_widget_view, groupX - localOffsetX, groupY - localOffsetY, rendered.width, rendered.height)
        setDualBitmap(view, R.id.exact_widget_view, rendered.bitmaps)
        if (attachDescToView) view.setContentDescription(R.id.exact_widget_view, desc)
        if (attachHrefToView) view.setOnClickPendingIntent(R.id.exact_widget_view, links.link(activeHref, linkIndex++))
        targetParent.addView(targetParentId, view)

        // Overlay unclipped, unoccluded live chronometers & indeterminate progress bars above the composited bitmap.
        for (ov in keptOverlays) {
            val ovAlpha = if (useGroupAlpha) {
                if (alpha > 1e-6f) (ov.alpha / alpha).coerceIn(0f, 1f) else 0f
            } else {
                ov.alpha
            }
            if (ov.kind == "chronometer") {
                val time = ov.node.time ?: continue
                val line = ov.node.lines.firstOrNull() ?: continue
                targetParent.addView(targetParentId, chronometer(line, time, ov.x - localOffsetX, ov.y - localOffsetY, ovAlpha, ov.hidden, ov.node.label, ov.heading))
            } else if (ov.kind == "indeterminate") {
                val prog = ov.node.progress ?: continue
                renderProgress(targetParent, targetParentId, ov.node, prog, ov.x - localOffsetX, ov.y - localOffsetY, ovAlpha, ov.hidden, ov.node.label)
            }
        }
        if (useGroupAlpha) parent.addView(parentId, targetParent)
        // Clipped or overflow-expanded composited link's own href sits strictly inside its own (inscribed) box (below child links).
        if (separateOwnHref) {
            val ownPaths = appendRoundedClip(
                appendClipPath(emptyList(), node.clipPath, x, y),
                node, redact = keyguard && !isPublic, x, y,
            )
            clipHitRect(x, y, x + node.width, y + node.height, null, ownPaths)?.let { hitRect ->
                val hitLayout = when {
                    !hidden && !(keyguard && !isPublic) && node.heading != null -> R.layout.exact_widget_heading_image
                    hidden -> R.layout.exact_widget_link_silent
                    else -> R.layout.exact_widget_link
                }
                val hit = RemoteViews(pkg, hitLayout)
                place(hit, R.id.exact_widget_view, hitRect[0], hitRect[1], hitRect[2] - hitRect[0], hitRect[3] - hitRect[1])
                hit.setOnClickPendingIntent(R.id.exact_widget_view, links.link(activeHref, linkIndex++))
                if (desc != null) hit.setContentDescription(R.id.exact_widget_view, desc)
                parent.addView(parentId, hit)
            }
        }
        // Preserve descendant heading role for TalkBack above the composited bitmap.
        for (ho in headingOverlays) {
            val hv = RemoteViews(pkg, R.layout.exact_widget_heading_image)
            place(hv, R.id.exact_widget_view, ho.rect[0], ho.rect[1], ho.rect[2] - ho.rect[0], ho.rect[3] - ho.rect[1])
            hv.setContentDescription(R.id.exact_widget_view, ho.text)
            parent.addView(parentId, hv)
        }
        // Preserve descendant tap targets over the composited bitmap, clipped to ancestor overflow and clip-path bounds.
        addLinkOverlays(parent, parentId, node, x, y, isRoot = true, hidden = hidden, isPublic = isPublic, clipRect = null, clipPaths = emptyList(), skipNodes = skipNodes)
    }

    /** Collect unclipped live chronometers and indeterminate progress bars that can overlay a composited subtree natively. */
    private fun collectNativeOverlays(
        node: Node,
        ox: Float,
        oy: Float,
        accumAlpha: Float,
        hidden: Boolean,
        inheritedPublic: Boolean,
        clipRect: FloatArray?,
        clipPaths: List<Path>,
        isRoot: Boolean,
        out: MutableList<NativeOverlay>,
        skipNodes: MutableSet<Node>,
        painted: MutableList<PaintedArea>,
        nextOrder: () -> Int,
        inHeading: Boolean = false,
        fullBleedRect: RectF? = null,
    ) {
        if (node.clipPath?.empty == true) return
        val x = if (isRoot) ox else ox + node.x
        val y = if (isRoot) oy else oy + node.y
        val alpha = if (isRoot) accumAlpha else accumAlpha * node.opacity
        val isHidden = hidden || node.hidden
        val publicNode = when (node.privacy) {
            "public" -> true
            "private", "sensitive" -> false
            else -> inheritedPublic
        }
        val redact = keyguard && !publicNode
        val nextPaths = appendClipPath(clipPaths, node.clipPath, x, y)
        val bw = if (node.clip && !redact && node.border?.visible() == true) node.border.width else 0f
        val contentClip = intersectRect(
            clipRect,
            if (node.clip) floatArrayOf(x + bw, y + bw, x + node.width - bw, y + node.height - bw) else null,
        )
        val contentPaths = appendRoundedClip(nextPaths, node, redact, x, y)
        val myOrder = nextOrder()
        val isFullBleedRoot = isRoot && fullBleedRect != null
        val hasNodeBox = node.width > 0f && node.height > 0f
        val hasFullBleedBox = isFullBleedRoot && fullBleedRect.width() > 0f && fullBleedRect.height() > 0f
        if (alpha > 0f && (hasNodeBox || hasFullBleedBox)) {
            val paintsDefaultRootBg = isFullBleedRoot && node.background == null && node.gradients.isEmpty()
            val paintsBg = paintsDefaultRootBg || if (redact) {
                node.background != null || node.gradients.isNotEmpty()
            } else {
                node.background?.isVisible() == true || node.gradients.any { it.isVisible() }
            }
            val paintsText = hasNodeBox && node.lines.any { line ->
                if (line.runs.isEmpty()) redact
                else line.runs.any { run ->
                    run.isRedacted(keyguard, publicNode) ||
                        (line.text.isNotBlank() && (run.color == null || run.color.isVisible()) &&
                            run.start < run.end && run.start < line.text.length)
                }
            }
            val paintsProgress = hasNodeBox && node.progress != null && (redact || node.progress.color.isVisible())
            val paintsRedactedImage = hasNodeBox && node.image != null && redact
            val paintsFill = paintsBg || paintsRedactedImage || paintsProgress || paintsText
            if (paintsFill) {
                val isFullBleedFill = isFullBleedRoot && paintsBg
                val rawRect = if (isFullBleedFill) {
                    val fb = fullBleedRect
                    floatArrayOf(x + fb.left, y + fb.top, x + fb.right, y + fb.bottom)
                } else {
                    floatArrayOf(x, y, x + node.width, y + node.height)
                }
                val rect = intersectRect(clipRect, rawRect)
                if (rect != null && rect[2] > rect[0] && rect[3] > rect[1]) {
                    val fillPaths = if (isFullBleedFill) {
                        clipPaths
                    } else if (node.isRounded()) {
                        val p = painter.outerBoxPath(node)
                        val m = Matrix()
                        m.setTranslate(x, y)
                        p.transform(m)
                        nextPaths + p
                    } else {
                        nextPaths
                    }
                    painted.add(PaintedArea(myOrder, rect, fillPaths))
                }
            } else {
                if (!redact && node.image != null) {
                    val imgRect = painter.paintableImageRect(node, node.image, x, y)?.let { intersectRect(clipRect, it) }
                    if (imgRect != null && imgRect[2] > imgRect[0] && imgRect[3] > imgRect[1]) {
                        val imgPaths = if (node.image.contentRadii != null && node.image.contentRadii.any { it.rx > 0f && it.ry > 0f }) {
                            val cb = node.image.contentBox ?: floatArrayOf(0f, 0f, node.width, node.height)
                            val p = painter.roundedRectPath(cb[0], cb[1], cb[2], cb[3], node.image.contentRadii)
                            val m = Matrix()
                            m.setTranslate(x, y)
                            p.transform(m)
                            nextPaths + p
                        } else if (node.isRounded()) {
                            val p = painter.outerBoxPath(node)
                            val m = Matrix()
                            m.setTranslate(x, y)
                            p.transform(m)
                            nextPaths + p
                        } else {
                            nextPaths
                        }
                        painted.add(PaintedArea(myOrder, imgRect, imgPaths))
                    }
                }
                if (!redact && node.hasBorder() && node.border!!.color.isVisible()) {
                    // Hollow border-only sibling: record only its actual border ring (curved EVEN_ODD ring when rounded,
                    // or 4 rectangular edge strips when square) so both hollow interiors and cut-away corners stay unoccluded.
                    if (node.isRounded()) {
                        val clippedBox = intersectRect(clipRect, floatArrayOf(x, y, x + node.width, y + node.height))
                        if (clippedBox != null && clippedBox[2] > clippedBox[0] && clippedBox[3] > clippedBox[1]) {
                            val ring = Path().apply {
                                fillType = Path.FillType.EVEN_ODD
                                addPath(painter.outerBoxPath(node))
                                addPath(painter.innerClipPath(node, redact = false))
                                val m = Matrix()
                                m.setTranslate(x, y)
                                transform(m)
                            }
                            painted.add(PaintedArea(myOrder, clippedBox, nextPaths + ring))
                        }
                    } else {
                        val borderW = node.border.width.coerceAtLeast(0f)
                        val edges = arrayOf(
                            floatArrayOf(x, y, x + node.width, min(y + borderW, y + node.height)),
                            floatArrayOf(x, maxOf(y, y + node.height - borderW), x + node.width, y + node.height),
                            floatArrayOf(x, y + borderW, min(x + borderW, x + node.width), maxOf(y + borderW, y + node.height - borderW)),
                            floatArrayOf(maxOf(x, x + node.width - borderW), y + borderW, x + node.width, maxOf(y + borderW, y + node.height - borderW)),
                        )
                        for (edge in edges) {
                            val clippedEdge = intersectRect(clipRect, edge)
                            if (clippedEdge != null && clippedEdge[2] > clippedEdge[0] && clippedEdge[3] > clippedEdge[1]) {
                                painted.add(PaintedArea(myOrder, clippedEdge, nextPaths))
                            }
                        }
                    }
                }
            }
        }

        val nodeHeading = inHeading || (!redact && node.heading != null)
        if (!redact) {
            val countdown = node.time?.takeIf(::isLiveTime)
            val hasRedactedInline = node.lines.any { l -> l.runs.any { it.isRedacted(keyguard, publicNode) } }
            if (countdown != null && !hasRedactedInline && node.lines.firstOrNull()?.runs?.isNotEmpty() == true &&
                boxInsideClips(x, y, x + node.width, y + node.height, contentClip, contentPaths)
            ) {
                skipNodes.add(node)
                out.add(NativeOverlay(node, x, y, alpha, isHidden, !isHidden && nodeHeading, "chronometer", myOrder))
            }
            if (node.progress?.indeterminate == true &&
                boxInsideClips(x, y, x + node.width, y + node.height, contentClip, contentPaths)
            ) {
                skipNodes.add(node)
                out.add(NativeOverlay(node, x, y, alpha, isHidden, false, "indeterminate", myOrder))
            }
        }

        for (child in node.children) {
            collectNativeOverlays(
                child, x, y, alpha, isHidden, publicNode, contentClip, contentPaths,
                isRoot = false, out = out, skipNodes = skipNodes, painted = painted, nextOrder = nextOrder,
                inHeading = nodeHeading,
            )
        }
    }

    private fun addLinkOverlays(
        parent: RemoteViews,
        parentId: Int,
        node: Node,
        ox: Float,
        oy: Float,
        isRoot: Boolean,
        hidden: Boolean,
        isPublic: Boolean,
        clipRect: FloatArray?,
        clipPaths: List<Path>,
        skipNodes: Set<Node>,
    ) {
        if (node.clipPath?.empty == true) return
        val x = if (isRoot) ox else ox + node.x
        val y = if (isRoot) oy else oy + node.y
        val isHidden = hidden || node.hidden
        val publicNode = when (node.privacy) {
            "public" -> true
            "private", "sensitive" -> false
            else -> isPublic
        }
        val redact = keyguard && !publicNode
        val nextPaths = appendClipPath(clipPaths, node.clipPath, x, y)
        val childPaths = appendRoundedClip(nextPaths, node, redact, x, y)
        val allowHref = !keyguard || publicNode
        val bw = if (node.clip && !redact && node.border?.visible() == true) node.border.width else 0f
        val childClip = intersectRect(
            clipRect,
            if (node.clip) floatArrayOf(x + bw, y + bw, x + node.width - bw, y + node.height - bw) else null,
        )

        if (!isRoot && allowHref && node.href != null) {
            val clipped = clipHitRect(x, y, x + node.width, y + node.height, clipRect, childPaths)
            if (clipped != null) {
                val linkIntent = links.link(node.href, linkIndex++)
                val linkHeadings = ArrayList<HeadingOverlay>()
                val linkHeadingNodes = Collections.newSetFromMap(IdentityHashMap<Node, Boolean>())
                if (!isHidden && node.heading == null) {
                    collectHeadingOverlays(
                        node, x, y, isRoot = true, hidden = false, isPublic = publicNode,
                        clipRect = childClip, clipPaths = childPaths, skipNodes = skipNodes,
                        out = linkHeadings, headingNodes = linkHeadingNodes,
                    )
                }
                val mergedSkip = if (linkHeadingNodes.isEmpty()) skipNodes else {
                    Collections.newSetFromMap(IdentityHashMap<Node, Boolean>()).apply {
                        addAll(skipNodes)
                        addAll(linkHeadingNodes)
                    }
                }
                val remainingDesc = if (isHidden) null else subtreeDescription(node, skipChildLinks = true, inheritedPublic = publicNode, skipNodes = mergedSkip)
                val fullDesc = if (isHidden) null else subtreeDescription(node, skipChildLinks = true, inheritedPublic = publicNode, skipNodes = skipNodes)
                val linkIsHeading = !isHidden && (node.heading != null || (linkHeadings.size == 1 && remainingDesc == null))
                val hitLayout = when {
                    linkIsHeading -> R.layout.exact_widget_heading_image
                    isHidden -> R.layout.exact_widget_link_silent
                    else -> R.layout.exact_widget_link
                }
                val hit = RemoteViews(pkg, hitLayout)
                place(hit, R.id.exact_widget_view, clipped[0], clipped[1], clipped[2] - clipped[0], clipped[3] - clipped[1])
                hit.setOnClickPendingIntent(R.id.exact_widget_view, linkIntent)
                val linkDesc = if (linkIsHeading) fullDesc else remainingDesc
                if (linkDesc != null) hit.setContentDescription(R.id.exact_widget_view, linkDesc)
                parent.addView(parentId, hit)
                if (!linkIsHeading) {
                    for (ho in linkHeadings) {
                        val hv = RemoteViews(pkg, R.layout.exact_widget_heading_image)
                        place(hv, R.id.exact_widget_view, ho.rect[0], ho.rect[1], ho.rect[2] - ho.rect[0], ho.rect[3] - ho.rect[1])
                        hv.setOnClickPendingIntent(R.id.exact_widget_view, linkIntent)
                        hv.setContentDescription(R.id.exact_widget_view, ho.text)
                        parent.addView(parentId, hv)
                    }
                }
            }
        }
        for (child in node.children) {
            addLinkOverlays(parent, parentId, child, x, y, isRoot = false, hidden = isHidden, isPublic = publicNode, clipRect = childClip, clipPaths = childPaths, skipNodes = skipNodes)
        }
    }

    private fun collectHeadingOverlays(
        node: Node,
        ox: Float,
        oy: Float,
        isRoot: Boolean,
        hidden: Boolean,
        isPublic: Boolean,
        clipRect: FloatArray?,
        clipPaths: List<Path>,
        skipNodes: Set<Node>,
        out: MutableList<HeadingOverlay>,
        headingNodes: MutableSet<Node>,
    ) {
        if (node.clipPath?.empty == true || node in skipNodes) return
        val x = if (isRoot) ox else ox + node.x
        val y = if (isRoot) oy else oy + node.y
        val isHidden = hidden || node.hidden
        if (isHidden) return
        val publicNode = when (node.privacy) {
            "public" -> true
            "private", "sensitive" -> false
            else -> isPublic
        }
        val redact = keyguard && !publicNode
        if (!isRoot && !redact && node.href != null) return
        val nextPaths = appendClipPath(clipPaths, node.clipPath, x, y)
        val childPaths = appendRoundedClip(nextPaths, node, redact, x, y)
        if (!isRoot && !redact && node.heading != null) {
            val rect = clipHitRect(x, y, x + node.width, y + node.height, clipRect, childPaths)
            val text = subtreeDescription(node, skipChildLinks = true, inheritedPublic = publicNode, skipNodes = skipNodes)
            if (rect != null && text != null) {
                out.add(HeadingOverlay(rect, text))
                headingNodes.add(node)
            }
            return
        }
        val bw = if (node.clip && !redact && node.border?.visible() == true) node.border.width else 0f
        val childClip = intersectRect(
            clipRect,
            if (node.clip) floatArrayOf(x + bw, y + bw, x + node.width - bw, y + node.height - bw) else null,
        )
        for (child in node.children) {
            collectHeadingOverlays(
                child, x, y, isRoot = false, hidden = false, isPublic = publicNode,
                clipRect = childClip, clipPaths = childPaths, skipNodes = skipNodes,
                out = out, headingNodes = headingNodes,
            )
        }
    }

    private fun appendRoundedClip(existing: List<Path>, node: Node, redact: Boolean, x: Float, y: Float): List<Path> {
        if (!node.clip || !node.isRounded()) return existing
        val p = painter.innerClipPath(node, redact)
        val m = Matrix()
        m.setTranslate(x, y)
        p.transform(m)
        return existing + p
    }

    private fun appendClipPath(existing: List<Path>, clip: ClipPath?, x: Float, y: Float): List<Path> {
        if (clip == null || clip.empty || clip.ops.isEmpty()) return existing
        val p = painter.buildPath(clip.ops)
        p.fillType = if (clip.evenOdd) Path.FillType.EVEN_ODD else Path.FillType.WINDING
        val m = Matrix()
        m.setTranslate(x, y)
        p.transform(m)
        return existing + p
    }

    private fun intersectRect(a: FloatArray?, b: FloatArray?): FloatArray? {
        if (a == null) return b
        if (b == null) return a
        return floatArrayOf(maxOf(a[0], b[0]), maxOf(a[1], b[1]), minOf(a[2], b[2]), minOf(a[3], b[3]))
    }

    /** Whether [area]'s actual painted pixels (rect intersected with its active clip paths) overlap box `[l, t, r, b]`. */
    private fun areaIntersectsBox(area: PaintedArea, l: Float, t: Float, r: Float, b: Float): Boolean {
        val box = area.rect
        if (l >= box[2] || box[0] >= r || t >= box[3] || box[1] >= b) return false
        if (area.clipPaths.isEmpty()) return true
        val il = maxOf(l, box[0]); val it = maxOf(t, box[1])
        val ir = minOf(r, box[2]); val ib = minOf(b, box[3])
        var region = Region(
            (il * HIT_SCALE).roundToInt(), (it * HIT_SCALE).roundToInt(),
            (ir * HIT_SCALE).roundToInt(), (ib * HIT_SCALE).roundToInt(),
        )
        if (region.isEmpty) return false
        val scaleMatrix = Matrix().apply { setScale(HIT_SCALE, HIT_SCALE) }
        for (cp in area.clipPaths) {
            val scaled = Path(cp)
            scaled.transform(scaleMatrix)
            val next = Region()
            next.setPath(scaled, region)
            region = next
            if (region.isEmpty) return false
        }
        return !region.isEmpty
    }

    /** Intersect a link rect with rectangular overflow clip and every active `clipPath` via `Region`. */
    private fun clipHitRect(l: Float, t: Float, r: Float, b: Float, clipRect: FloatArray?, clipPaths: List<Path>): FloatArray? {
        var left = l; var top = t; var right = r; var bottom = b
        if (clipRect != null) {
            left = maxOf(left, clipRect[0]); top = maxOf(top, clipRect[1])
            right = minOf(right, clipRect[2]); bottom = minOf(bottom, clipRect[3])
        }
        if (right <= left || bottom <= top) return null
        if (clipPaths.isEmpty()) return floatArrayOf(left, top, right, bottom)
        var region = Region(
            (left * HIT_SCALE).roundToInt(), (top * HIT_SCALE).roundToInt(),
            (right * HIT_SCALE).roundToInt(), (bottom * HIT_SCALE).roundToInt(),
        )
        if (region.isEmpty) return null
        val scaleMatrix = Matrix().apply { setScale(HIT_SCALE, HIT_SCALE) }
        for (cp in clipPaths) {
            val scaled = Path(cp)
            scaled.transform(scaleMatrix)
            val next = Region()
            next.setPath(scaled, region)
            region = next
            if (region.isEmpty) return null
        }
        val bounds = WidgetAssets.largestInscribedRect(region) ?: return null
        val rl = bounds.left / HIT_SCALE
        val rt = bounds.top / HIT_SCALE
        val rr = bounds.right / HIT_SCALE
        val rb = bounds.bottom / HIT_SCALE
        return if (rr > rl && rb > rt) floatArrayOf(rl, rt, rr, rb) else null
    }

    /** Whether a box `[l, t, r, b]` lies completely inside every active overflow clip and `clipPath`. */
    private fun boxInsideClips(l: Float, t: Float, r: Float, b: Float, clipRect: FloatArray?, clipPaths: List<Path>): Boolean {
        if (r <= l || b <= t) return false
        if (clipRect != null) {
            if (clipRect[2] <= clipRect[0] || clipRect[3] <= clipRect[1]) return false
            if (l < clipRect[0] - 0.5f || t < clipRect[1] - 0.5f || r > clipRect[2] + 0.5f || b > clipRect[3] + 0.5f) {
                return false
            }
        }
        if (clipPaths.isEmpty()) return true
        val box = Region(
            (l * HIT_SCALE).roundToInt(), (t * HIT_SCALE).roundToInt(),
            (r * HIT_SCALE).roundToInt(), (b * HIT_SCALE).roundToInt(),
        )
        if (box.isEmpty) return false
        val scaleMatrix = Matrix().apply { setScale(HIT_SCALE, HIT_SCALE) }
        for (cp in clipPaths) {
            val scaled = Path(cp)
            scaled.transform(scaleMatrix)
            val inside = Region()
            inside.setPath(scaled, box)
            // If subtracting `inside` from `box` leaves any area, part of the box lies outside the clip path.
            val outside = Region(box)
            outside.op(inside, Region.Op.DIFFERENCE)
            if (!outside.isEmpty) return false
        }
        return true
    }

    private fun accessibleLinesText(lines: List<Line>, nodePublic: Boolean): String? =
        WidgetAssets.accessibleLinesText(lines, keyguard, nodePublic)

    private fun subtreeDescription(
        node: Node,
        skipChildLinks: Boolean = false,
        isRoot: Boolean = true,
        inheritedPublic: Boolean = true,
        skipNodes: Set<Node> = emptySet(),
    ): String? {
        if (node.hidden || node.clipPath?.empty == true || node in skipNodes) return null
        val publicNode = when (node.privacy) {
            "public" -> true
            "private", "sensitive" -> false
            else -> inheritedPublic
        }
        val redact = keyguard && !publicNode
        if (skipChildLinks && !isRoot && !redact && node.href != null) return null
        if (!redact) {
            node.label?.let { return it }
        }
        val parts = mutableListOf<String>()
        val consumed = Collections.newSetFromMap(IdentityHashMap<Node, Boolean>())
        if (node.lines.isNotEmpty()) {
            val inlineChildren = node.children.mapNotNull { child ->
                val desc = subtreeDescription(child, skipChildLinks, isRoot = false, inheritedPublic = publicNode, skipNodes = skipNodes)
                    ?: return@mapNotNull null
                child to desc
            }
            WidgetAssets.accessibleLinesText(node.lines, keyguard, publicNode, inlineChildren, consumed)?.let { parts.add(it) }
        }
        for (child in node.children) {
            if (child in consumed) continue
            subtreeDescription(child, skipChildLinks, isRoot = false, inheritedPublic = publicNode, skipNodes = skipNodes)?.let { parts.add(it) }
        }
        return parts.joinToString(" ").ifEmpty { null }
    }

    /** The node's own paint and content at (x, y) in `parentId`'s box, then its children. */
    private fun own(
        parent: RemoteViews,
        parentId: Int,
        node: Node,
        x: Float,
        y: Float,
        depth: Int,
        alpha: Float,
        describe: Boolean,
        hidden: Boolean,
        isPublic: Boolean,
        isRoot: Boolean = false,
    ) {
        val redact = keyguard && !isPublic

        if (!isRoot && (node.background != null || node.gradients.isNotEmpty())) {
            if (redact) {
                redactedAny = true
                val neutral = Color(4, 15, 0, 0)
                if (node.hasUniformRoundCorners() && node.clipPath == null) {
                    val fill = RemoteViews(pkg, R.layout.exact_widget_paint)
                    place(fill, R.id.exact_widget_view, x, y, node.width, node.height)
                    fill.setViewOutlinePreferredRadius(R.id.exact_widget_view, node.radius, COMPLEX_UNIT_DIP)
                    paint(fill, R.id.exact_widget_view, neutral, alpha)
                    parent.addView(parentId, fill)
                } else {
                    painter.renderSolidMask(node)?.let { mask ->
                        val fill = RemoteViews(pkg, R.layout.exact_widget_image_silent)
                        place(fill, R.id.exact_widget_view, x, y, node.width, node.height)
                        setBitmapIcon(fill, R.id.exact_widget_view, mask)
                        paint(fill, R.id.exact_widget_view, neutral, alpha)
                        parent.addView(parentId, fill)
                    }
                }
            } else if (node.gradients.isNotEmpty()) {
                painter.renderBackground(
                    node.width, node.height, node.background, node.gradients,
                    node.cornerRadii(), node.clipPath, alpha,
                )?.let { bg ->
                    val fill = RemoteViews(pkg, R.layout.exact_widget_image_silent)
                    place(fill, R.id.exact_widget_view, x, y, node.width, node.height)
                    setDualBitmap(fill, R.id.exact_widget_view, bg)
                    parent.addView(parentId, fill)
                }
            } else node.background?.let { background ->
                if (node.hasUniformRoundCorners() && node.clipPath == null) {
                    val fill = RemoteViews(pkg, R.layout.exact_widget_paint)
                    place(fill, R.id.exact_widget_view, x, y, node.width, node.height)
                    fill.setViewOutlinePreferredRadius(R.id.exact_widget_view, node.radius, COMPLEX_UNIT_DIP)
                    paint(fill, R.id.exact_widget_view, background, alpha)
                    parent.addView(parentId, fill)
                } else {
                    painter.renderSolidMask(node)?.let { mask ->
                        val fill = RemoteViews(pkg, R.layout.exact_widget_image_silent)
                        place(fill, R.id.exact_widget_view, x, y, node.width, node.height)
                        setBitmapIcon(fill, R.id.exact_widget_view, mask)
                        paint(fill, R.id.exact_widget_view, background, alpha)
                        parent.addView(parentId, fill)
                    }
                }
            }
        }
        if (node.hasBorder()) {
            if (redact) {
                redactedAny = true
            } else {
                renderBorder(parent, parentId, node, node.border!!, x, y, alpha)
            }
        }

        val inlineConsumed = Collections.newSetFromMap(IdentityHashMap<Node, Boolean>())
        val description = if (hidden) null else (if (!redact) node.label else null) ?: run {
            if (node.lines.isNotEmpty() && node.children.isNotEmpty()) {
                val inlineChildren = node.children.mapNotNull { child ->
                    val desc = subtreeDescription(child, skipChildLinks = true, isRoot = false, inheritedPublic = isPublic)
                        ?: return@mapNotNull null
                    child to desc
                }
                WidgetAssets.accessibleLinesText(node.lines, keyguard, isPublic, inlineChildren, inlineConsumed)
            } else {
                accessibleLinesText(node.lines, isPublic)
            }
        }
        var described = !describe || hidden || description == null
        var usedParagraphDesc = false

        node.image?.let { img ->
            if (redact) {
                redactedAny = true
                val cb = img.contentBox ?: floatArrayOf(0f, 0f, node.width, node.height)
                val pill = RemoteViews(pkg, R.layout.exact_widget_paint)
                place(pill, R.id.exact_widget_view, x + cb[0], y + cb[1], cb[2], cb[3])
                pill.setViewOutlinePreferredRadius(R.id.exact_widget_view, min(cb[2], cb[3]) * 0.2f, COMPLEX_UNIT_DIP)
                paint(pill, R.id.exact_widget_view, Color(4, 15, 0, 0), alpha)
                parent.addView(parentId, pill)
            } else {
                renderImage(parent, parentId, node, img, x, y, alpha, hidden, if (!described) node.label else null)
                if (node.label != null) described = true
            }
        }

        // Contract's countdown stops at zero and its timer is an absolute duration; a `Chronometer` does neither, so it
        // draws a countdown only while its instant is ahead and the kernel's text after (LLP 1126.003 D6).
        val countdown = node.time?.takeIf(::isLiveTime)
        for ((i, line) in node.lines.withIndex()) {
            val anyRedacted = if (line.runs.isEmpty()) redact else line.runs.any { it.isRedacted(keyguard, isPublic) }
            val allRedacted = if (line.runs.isEmpty()) redact else line.runs.all { it.isRedacted(keyguard, isPublic) }
            if (anyRedacted) redactedAny = true
            if (allRedacted) {
                val pillH = (line.height * 0.65f).coerceAtLeast(6f)
                val pillY = line.top + (line.height - pillH) / 2f
                val pillW = maxOf(line.width, 16f)
                val pill = RemoteViews(pkg, R.layout.exact_widget_paint)
                place(pill, R.id.exact_widget_view, x + line.x, y + pillY, pillW, pillH)
                pill.setViewOutlinePreferredRadius(R.id.exact_widget_view, pillH / 2f, COMPLEX_UNIT_DIP)
                paint(pill, R.id.exact_widget_view, Color(4, 18, 0, 0), alpha)
                parent.addView(parentId, pill)
                continue
            }
            if (!redact && !anyRedacted && countdown != null && i == 0 && line.runs.isNotEmpty()) {
                parent.addView(parentId, chronometer(line, countdown, x, y, alpha, hidden, if (!described) node.label else null, heading = !hidden && node.heading != null))
                described = true
                continue
            }
            if (canRenderNatively(line, isPublic)) {
                val pillH = (line.height * 0.65f).coerceAtLeast(6f)
                val pillY = line.top + (line.height - pillH) / 2f
                for (group in groups(line, isPublic)) {
                    val left = group.minOf { it.x }
                    val width = group.maxOf { it.x + it.width } - left
                    if (group.first().isRedacted(keyguard, isPublic)) {
                        val pill = RemoteViews(pkg, R.layout.exact_widget_paint)
                        place(pill, R.id.exact_widget_view, x + left, y + pillY, maxOf(width, 16f), pillH)
                        pill.setViewOutlinePreferredRadius(R.id.exact_widget_view, pillH / 2f, COMPLEX_UNIT_DIP)
                        paint(pill, R.id.exact_widget_view, Color(4, 18, 0, 0), alpha)
                        parent.addView(parentId, pill)
                        continue
                    }
                    val shown = spanned(line, group)
                    val first = group.first()
                    val letterSpacingEm = if (first.size > 0f) first.letterSpacing / first.size else 0f
                    val speak = !hidden && !described && description != null
                    val textView = text(shown, group, line.rtl, !redact && node.heading != null && speak, silent = !speak, alpha = alpha, letterSpacingEm = letterSpacingEm)
                    if (speak) {
                        textView.setContentDescription(R.id.exact_widget_view, description)
                        described = true
                        usedParagraphDesc = true
                    }
                    val drawn = measure(shown, first.size, line.rtl, letterSpacingEm)
                    place(textView, R.id.exact_widget_view, x + left, y + line.baseline - drawn.baseline,
                        maxOf(width, drawn.width) + SLACK, drawn.height)
                    parent.addView(parentId, textView)
                }
            } else {
                painter.renderTextLine(line, alpha, keyguard = keyguard, nodePublic = isPublic)?.let { rendered ->
                    val speak = !hidden && !described && description != null
                    val layout = when {
                        speak && !redact && node.heading != null -> R.layout.exact_widget_heading_image
                        speak -> R.layout.exact_widget_image
                        else -> R.layout.exact_widget_image_silent
                    }
                    val view = RemoteViews(pkg, layout)
                    place(view, R.id.exact_widget_view, x + rendered.x, y + rendered.y, rendered.width, rendered.height)
                    if (rendered.maskColor != null) {
                        setBitmapIcon(view, R.id.exact_widget_view, rendered.bitmaps.light)
                        paint(view, R.id.exact_widget_view, rendered.maskColor, alpha)
                    } else {
                        setDualBitmap(view, R.id.exact_widget_view, rendered.bitmaps)
                    }
                    if (speak) {
                        view.setContentDescription(R.id.exact_widget_view, description)
                        described = true
                        usedParagraphDesc = true
                    }
                    parent.addView(parentId, view)
                }
            }
        }

        node.progress?.let { progress ->
            if (redact) {
                redactedAny = true
                if (progress.circular) {
                    painter.renderCircularProgressMask(node.width, node.height, 0f)?.let { mask ->
                        val view = RemoteViews(pkg, R.layout.exact_widget_image_silent)
                        place(view, R.id.exact_widget_view, x, y, node.width, node.height)
                        setBitmapIcon(view, R.id.exact_widget_view, mask)
                        paint(view, R.id.exact_widget_view, Color(4, 18, 0, 0), alpha)
                        parent.addView(parentId, view)
                    }
                } else {
                    val h = node.height.coerceAtLeast(2f)
                    val track = RemoteViews(pkg, R.layout.exact_widget_paint)
                    place(track, R.id.exact_widget_view, x, y, node.width, h)
                    track.setViewOutlinePreferredRadius(R.id.exact_widget_view, h / 2f, COMPLEX_UNIT_DIP)
                    paint(track, R.id.exact_widget_view, Color(4, 18, 0, 0), alpha)
                    parent.addView(parentId, track)
                }
            } else {
                renderProgress(parent, parentId, node, progress, x, y, alpha, hidden, if (!described) node.label else null)
            }
        }
        val inlineSpokenInText = usedParagraphDesc && inlineConsumed.isNotEmpty()
        for (child in node.children) {
            contents(parent, parentId, child, x, y, depth, alpha, hidden || (inlineSpokenInText && child in inlineConsumed), isPublic = isPublic)
        }
    }

    private fun renderBorder(parent: RemoteViews, parentId: Int, node: Node, b: Border, x: Float, y: Float, alpha: Float) {
        if (!b.visible()) return
        if (!node.isRounded() && node.clipPath == null && b.style == "solid") {
            val w = b.width
            for ((ex, ey, ew, eh) in listOf(
                floatArrayOf(x, y, node.width, w), floatArrayOf(x, y + node.height - w, node.width, w),
                floatArrayOf(x, y, w, node.height), floatArrayOf(x + node.width - w, y, w, node.height),
            )) {
                val edge = RemoteViews(pkg, R.layout.exact_widget_paint)
                place(edge, R.id.exact_widget_view, ex, ey, ew, eh)
                paint(edge, R.id.exact_widget_view, b.color, alpha)
                parent.addView(parentId, edge)
            }
            return
        }
        painter.renderBorderMask(node, b)?.let { mask ->
            val view = RemoteViews(pkg, R.layout.exact_widget_image_silent)
            place(view, R.id.exact_widget_view, x, y, node.width, node.height)
            setBitmapIcon(view, R.id.exact_widget_view, mask)
            paint(view, R.id.exact_widget_view, b.color, alpha)
            parent.addView(parentId, view)
        }
    }

    private fun renderImage(
        parent: RemoteViews,
        parentId: Int,
        node: Node,
        img: Image,
        x: Float,
        y: Float,
        alpha: Float,
        hidden: Boolean,
        label: String?,
    ) {
        val speak = !hidden && label != null
        val layout = if (speak) R.layout.exact_widget_image else R.layout.exact_widget_image_silent
        if (img.symbol != null) {
            val mask = painter.renderSymbolMask(node, img, img.symbol) ?: return
            val view = RemoteViews(pkg, layout)
            place(view, R.id.exact_widget_view, x, y, node.width, node.height)
            setBitmapIcon(view, R.id.exact_widget_view, mask)
            val tint = img.color ?: Color(4, 100, 0, 0)
            paint(view, R.id.exact_widget_view, tint, alpha)
            if (speak) view.setContentDescription(R.id.exact_widget_view, label)
            parent.addView(parentId, view)
            return
        }
        if (img.src.startsWith("symbol:")) return
        val bmp = painter.renderRaster(node, img) ?: return
        val view = RemoteViews(pkg, layout)
        place(view, R.id.exact_widget_view, x, y, node.width, node.height)
        setBitmapIcon(view, R.id.exact_widget_view, bmp)
        if (alpha < 1f) view.setFloat(R.id.exact_widget_view, "setAlpha", alpha)
        if (speak) view.setContentDescription(R.id.exact_widget_view, label)
        parent.addView(parentId, view)
    }

    private fun renderProgress(
        parent: RemoteViews,
        parentId: Int,
        node: Node,
        progress: Progress,
        x: Float,
        y: Float,
        alpha: Float,
        hidden: Boolean,
        label: String?,
    ) {
        if (progress.indeterminate) {
            val layout = if (hidden) R.layout.exact_widget_progress_indeterminate_silent else R.layout.exact_widget_progress_indeterminate
            val bar = RemoteViews(pkg, layout)
            place(bar, R.id.exact_widget_view, x, y, node.width, node.height)
            color(bar, R.id.exact_widget_view, "setIndeterminateTintList", progress.color, alpha)
            if (!hidden && label != null) bar.setContentDescription(R.id.exact_widget_view, label)
            parent.addView(parentId, bar)
            return
        }
        val fraction = progress.fraction(nowMs)
        if (progress.circular) {
            val mask = painter.renderCircularProgressMask(node.width, node.height, fraction) ?: return
            val speak = !hidden && label != null
            val view = RemoteViews(pkg, if (speak) R.layout.exact_widget_image else R.layout.exact_widget_image_silent)
            place(view, R.id.exact_widget_view, x, y, node.width, node.height)
            setBitmapIcon(view, R.id.exact_widget_view, mask)
            paint(view, R.id.exact_widget_view, progress.color, alpha)
            if (speak) view.setContentDescription(R.id.exact_widget_view, label)
            parent.addView(parentId, view)
            return
        }
        val layout = if (hidden) R.layout.exact_widget_progress_silent else R.layout.exact_widget_progress
        val bar = RemoteViews(pkg, layout)
        place(bar, R.id.exact_widget_view, x, y, node.width, node.height)
        val maxSteps = if (progress.start != null && progress.end != null) SCALE.toInt()
        else (progress.max * SCALE).toInt().coerceAtLeast(1)
        val valueSteps = if (progress.start != null && progress.end != null) (fraction * maxSteps).roundToInt().coerceIn(0, maxSteps)
        else (progress.value * SCALE).toInt().coerceIn(0, maxSteps)
        bar.setProgressBar(R.id.exact_widget_view, maxSteps, valueSteps, false)
        color(bar, R.id.exact_widget_view, "setProgressTintList", progress.color, alpha)
        if (!hidden && label != null) bar.setContentDescription(R.id.exact_widget_view, label)
        parent.addView(parentId, bar)
    }

    /** Whether any two of the boxes [node] paints overlap: its own background and each descendant's paint or text. */
    private fun overlaps(node: Node, isRoot: Boolean = false, rootFullBleed: RectF? = null): Boolean {
        val boxes = mutableListOf<FloatArray>()
        fun collect(n: Node, ox: Float, oy: Float, rootNode: Boolean): Boolean {
            val x = ox + n.x
            val y = oy + n.y
            var layers = 0
            if (n.background != null || (rootNode && n.gradients.isEmpty())) layers++
            layers += n.gradients.size
            if (n.hasBorder()) layers++
            if (n.lines.isNotEmpty()) layers++
            if (n.progress != null) layers++
            if (n.image != null) layers++
            if (layers >= 2) return true
            if (layers == 1) {
                val fb = if (rootNode && rootFullBleed != null && n.clipPath == null &&
                    !(n.clip && !n.hasUniformRoundCorners())
                ) rootFullBleed else null
                if (fb != null) {
                    boxes.add(floatArrayOf(x + fb.left, y + fb.top, x + fb.right, y + fb.bottom))
                } else {
                    boxes.add(floatArrayOf(x, y, x + n.width, y + n.height))
                }
            }
            for (c in n.children) if (collect(c, x, y, false)) return true
            return false
        }
        if (collect(node, -node.x, -node.y, isRoot)) return true
        for (i in boxes.indices) for (j in i + 1 until boxes.size) {
            val a = boxes[i]
            val b = boxes[j]
            if (a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]) return true
        }
        return false
    }

    private fun canRenderNatively(line: Line, nodePublic: Boolean): Boolean {
        if (line.runs.isEmpty()) return true
        val split = groups(line, nodePublic)
        if (split.size > 1) {
            if (line.rtl) return false
            for (i in 1 until split.size) {
                val prev = split[i - 1].last()
                val cur = split[i].first()
                if (cur.start > prev.end || WidgetAssets.hasInlineGap(prev, cur)) continue
                val at = cur.start
                if (at <= 0 || at >= line.text.length) return false
                if (!(line.text[at - 1].isWhitespace() || line.text[at].isWhitespace())) return false
            }
        }
        // `TextView.setLetterSpacing` is per-view, so differing tracking within one group renders via Painter.
        for (group in split) {
            val base = if (group[0].size > 0f) group[0].letterSpacing / group[0].size else 0f
            if (group.any { r -> abs((if (r.size > 0f) r.letterSpacing / r.size else 0f) - base) > 1e-4f }) return false
        }
        return true
    }

    /** A line's runs, split where colour, keyguard redaction, or inline-box continuity changes so private text and
     * inline image gaps never merge into a single `TextView`. */
    private fun groups(line: Line, nodePublic: Boolean): List<List<Run>> {
        val out = mutableListOf<MutableList<Run>>()
        for (run in line.runs) {
            val last = out.lastOrNull()
            if (last != null &&
                last.last().end == run.start &&
                !WidgetAssets.hasInlineGap(last.last(), run) &&
                last.last().color == run.color &&
                last.last().isRedacted(keyguard, nodePublic) == run.isRedacted(keyguard, nodePublic)
            ) {
                last.add(run)
            } else {
                out.add(mutableListOf(run))
            }
        }
        return out
    }

    /** A colour's run of a line, each run's family, weight, style, digits, size and decoration a span (D2). */
    private fun spanned(line: Line, group: List<Run>): SpannableString {
        val start = group.first().start
        val shown = SpannableString(line.text.substring(start, group.last().end))
        for (run in group) {
            val (a, b) = run.start - start to run.end - start
            shown.setSpan(TextAppearanceSpan(context, styleOf(run)), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            shown.setSpan(AbsoluteSizeSpan(run.size.toPx(), false), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (run.underline) shown.setSpan(UnderlineSpan(), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (run.strike) shown.setSpan(StrikethroughSpan(), a, b, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        return shown
    }

    private fun text(
        shown: CharSequence,
        group: List<Run>,
        rtl: Boolean,
        heading: Boolean,
        silent: Boolean,
        alpha: Float,
        letterSpacingEm: Float,
    ): RemoteViews {
        val layout = when {
            silent && rtl -> R.layout.exact_widget_text_rtl_silent
            silent -> R.layout.exact_widget_text_silent
            heading && rtl -> R.layout.exact_widget_heading_rtl
            heading -> R.layout.exact_widget_heading
            rtl -> R.layout.exact_widget_text_rtl
            else -> R.layout.exact_widget_text
        }
        val views = RemoteViews(pkg, layout)
        views.setTextViewTextSize(R.id.exact_widget_view, COMPLEX_UNIT_DIP, group.first().size)
        if (letterSpacingEm != 0f) views.setFloat(R.id.exact_widget_view, "setLetterSpacing", letterSpacingEm)
        views.setTextViewText(R.id.exact_widget_view, shown)
        val c = group.first().color
        if (c != null) color(views, R.id.exact_widget_view, "setTextColor", c, alpha)
        else if (alpha < 1f) views.setFloat(R.id.exact_widget_view, "setAlpha", alpha)
        return views
    }

    /** What the launcher's `TextView` draws, in dp: its baseline below its top, its line's width and its height. */
    private class Drawn(val baseline: Float, val width: Float, val height: Float)

    /** The text layout measured here, with the device's own fonts and framework, as the launcher will lay it out: a
     * fallback font's taller line (CJK, Arabic) then moves the view, not the baseline the kernel chose. */
    private val measurer by lazy {
        (android.view.LayoutInflater.from(context).inflate(R.layout.exact_widget_text, null) as android.widget.TextView).apply {
            // A laid-out view relays its text out on the next `setText`, which reads its layout parameters.
            layoutParams = android.view.ViewGroup.LayoutParams(
                android.view.ViewGroup.LayoutParams.WRAP_CONTENT,
                android.view.ViewGroup.LayoutParams.WRAP_CONTENT,
            )
        }
    }

    private fun measure(shown: CharSequence, size: Float, rtl: Boolean, letterSpacingEm: Float = 0f): Drawn {
        val view = measurer
        view.setTextSize(COMPLEX_UNIT_DIP, size)
        view.letterSpacing = letterSpacingEm
        view.textDirection = if (rtl) View.TEXT_DIRECTION_RTL else View.TEXT_DIRECTION_ANY_RTL
        view.text = shown
        val unbounded = View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED)
        view.measure(unbounded, unbounded)
        view.layout(0, 0, view.measuredWidth, view.measuredHeight)
        return Drawn(view.baseline / density, view.layout.getLineWidth(0) / density, view.measuredHeight / density)
    }

    private fun chronometer(line: Line, time: Time, x: Float, y: Float, alpha: Float, hidden: Boolean, label: String?, heading: Boolean = false): RemoteViews {
        val run = line.runs.first()
        val layout = when {
            hidden -> R.layout.exact_widget_chronometer_silent
            heading && run.family == "monospace" -> R.layout.exact_widget_chronometer_heading_mono
            heading && run.family == "serif" -> R.layout.exact_widget_chronometer_heading_serif
            heading && run.weight >= 650 -> R.layout.exact_widget_chronometer_heading_bold
            heading && run.weight >= 475 -> R.layout.exact_widget_chronometer_heading_medium
            heading -> R.layout.exact_widget_chronometer_heading
            run.family == "monospace" -> R.layout.exact_widget_chronometer_mono
            run.family == "serif" -> R.layout.exact_widget_chronometer_serif
            run.weight >= 650 -> R.layout.exact_widget_chronometer_bold
            run.weight >= 475 -> R.layout.exact_widget_chronometer_medium
            else -> R.layout.exact_widget_chronometer
        }
        val views = RemoteViews(pkg, layout)
        // The launcher's clock is `elapsedRealtime`: the instant is that far from now on it.
        views.setChronometer(R.id.exact_widget_view, elapsedMs + (time.datetime - nowMs).toLong(), null, true)
        views.setChronometerCountDown(R.id.exact_widget_view, time.datetime > nowMs)
        views.setTextViewTextSize(R.id.exact_widget_view, COMPLEX_UNIT_DIP, run.size)
        val letterSpacingEm = if (run.size > 0f) run.letterSpacing / run.size else 0f
        if (letterSpacingEm != 0f) views.setFloat(R.id.exact_widget_view, "setLetterSpacing", letterSpacingEm)
        when (time.align) {
            "center" -> views.setInt(R.id.exact_widget_view, "setGravity", Gravity.CENTER_HORIZONTAL or Gravity.TOP)
            "right" -> views.setInt(R.id.exact_widget_view, "setGravity", Gravity.RIGHT or Gravity.TOP)
            "end" -> views.setInt(R.id.exact_widget_view, "setGravity", Gravity.END or Gravity.TOP)
        }
        val c = run.color
        if (c != null) color(views, R.id.exact_widget_view, "setTextColor", c, alpha)
        else if (alpha < 1f) views.setFloat(R.id.exact_widget_view, "setAlpha", alpha)
        if (!hidden && label != null) views.setContentDescription(R.id.exact_widget_view, label)
        // The kernel reserved the format's widest value (LLP 1126 D6): the view takes that box, and room for the minus
        // sign a countdown shows past its instant until the next render, anchored by its text-align.
        val drawn = measure(android.text.TextUtils.concat("\u2212", spanned(line, line.runs)), run.size, false, letterSpacingEm)
        val boxW = maxOf(line.width, drawn.width) + SLACK
        val px = when (time.align) {
            "center" -> x + line.x + (line.width - boxW) / 2f
            "right", "end" -> x + line.x + line.width - boxW
            else -> x + line.x
        }
        place(views, R.id.exact_widget_view, px, y + line.baseline - drawn.baseline, boxW, drawn.height)
        return views
    }

    private fun setBitmapIcon(views: RemoteViews, id: Int, bitmap: android.graphics.Bitmap) {
        // Icon.createWithBitmap uses ashmem (`asShared()` on API 33+; Parcel::writeBlob ashmem for >16 KB bitmaps on API 31–32).
        views.setImageViewIcon(id, Icon.createWithBitmap(bitmap))
    }

    private fun setDualBitmap(views: RemoteViews, id: Int, dual: Painter.DualBitmap) {
        if (dual.dark != null) {
            views.setIcon(id, "setImageIcon", Icon.createWithBitmap(dual.light), Icon.createWithBitmap(dual.dark))
        } else {
            setBitmapIcon(views, id, dual.light)
        }
    }

    private fun paint(views: RemoteViews, id: Int, c: Color, alpha: Float) = color(views, id, "setImageTintList", c, alpha)

    private fun color(views: RemoteViews, id: Int, method: String, c: Color, alpha: Float = 1f, forceAlpha: Boolean = false) {
        val role = c.role
        if (role != null && role in ROLES.indices) views.setColorStateList(id, method, ROLES[role])
        else views.setColorStateList(id, method, ColorStateList.valueOf(c.light), ColorStateList.valueOf(c.dark))
        val shown = alpha * (if (role != null) c.alpha / 100f else 1f)
        if (forceAlpha || shown < 1f) views.setFloat(id, "setAlpha", shown)
    }

    private fun place(views: RemoteViews, id: Int, x: Float, y: Float, width: Float, height: Float) {
        views.setViewLayoutMargin(id, RemoteViews.MARGIN_LEFT, x, COMPLEX_UNIT_DIP)
        views.setViewLayoutMargin(id, RemoteViews.MARGIN_TOP, y, COMPLEX_UNIT_DIP)
        views.setViewLayoutWidth(id, width.coerceAtLeast(0f), COMPLEX_UNIT_DIP)
        views.setViewLayoutHeight(id, height.coerceAtLeast(0f), COMPLEX_UNIT_DIP)
    }

    private fun Float.toPx(): Int = Math.round(this * density)

    companion object {
        /** `RemoteViews` refuses a hierarchy deeper than ten; the root and its content are two. */
        const val MAX_DEPTH = 8

        /** Room past a line's advance, so a launcher whose measure rounds up does not ellipsize it. */
        const val SLACK = 2f

        /** A progress bar's integer steps per unit of its value. */
        private const val SCALE = 1000f

        /** Fixed-point resolution (quarter-dp) for `Region` clip-path hit-testing. */
        private const val HIT_SCALE = 4f

        /** Account-free fallback view published when a refreshed/invalidated widget fails to render or returns empty. */
        fun unavailable(context: Context, open: PendingIntent, title: String? = null): RemoteViews {
            val pkg = context.packageName
            val appName = runCatching { context.applicationInfo.loadLabel(context.packageManager).toString() }
                .getOrNull()?.takeIf { it.isNotBlank() } ?: "app"
            val cleanTitle = title?.takeIf { it.isNotBlank() }
            val action = "Open $appName"
            val views = RemoteViews(pkg, R.layout.exact_widget_root)
            views.setViewVisibility(R.id.exact_widget_fill, View.VISIBLE)
            views.setViewVisibility(R.id.exact_widget_fill_picture, View.GONE)
            views.setColorStateList(R.id.exact_widget_fill, "setImageTintList", ROLES[3])
            views.setFloat(R.id.exact_widget_fill, "setAlpha", 1f)
            views.setOnClickPendingIntent(android.R.id.background, open)
            views.removeAllViews(R.id.exact_widget_content)
            val label = RemoteViews(pkg, R.layout.exact_widget_unavailable_text)
            if (cleanTitle != null) {
                label.setViewVisibility(R.id.exact_widget_unavailable_title, View.VISIBLE)
                label.setTextViewTextSize(R.id.exact_widget_unavailable_title, COMPLEX_UNIT_DIP, 14f)
                label.setTextViewText(R.id.exact_widget_unavailable_title, cleanTitle)
                label.setColorStateList(R.id.exact_widget_unavailable_title, "setTextColor", ROLES[4])
            } else {
                label.setViewVisibility(R.id.exact_widget_unavailable_title, View.GONE)
            }
            label.setTextViewTextSize(R.id.exact_widget_unavailable_action, COMPLEX_UNIT_DIP, 14f)
            label.setTextViewText(R.id.exact_widget_unavailable_action, action)
            label.setColorStateList(R.id.exact_widget_unavailable_action, "setTextColor", ROLES[4])
            label.setViewLayoutMargin(R.id.exact_widget_view, RemoteViews.MARGIN_START, Widgets.INSET, COMPLEX_UNIT_DIP)
            label.setViewLayoutMargin(R.id.exact_widget_view, RemoteViews.MARGIN_END, Widgets.INSET, COMPLEX_UNIT_DIP)
            label.setViewLayoutMargin(R.id.exact_widget_view, RemoteViews.MARGIN_TOP, Widgets.INSET, COMPLEX_UNIT_DIP)
            views.addView(R.id.exact_widget_content, label)
            views.setContentDescription(android.R.id.background, null)
            return views
        }

        internal fun styleOf(run: Run): Int {
            val weight = ((run.weight + 50) / 100).coerceIn(1, 9)
            val offset = ((weight - 1) * 2 + (if (run.italic) 1 else 0)) * 2 + (if (run.tabular) 1 else 0)
            return when (run.family) {
                "serif" -> SERIF_STYLES[offset]
                "monospace" -> MONO_STYLES[offset]
                else -> SANS_STYLES[offset]
            }
        }

        internal val ROLES = intArrayOf(
            R.color.exact_widget_role_0, R.color.exact_widget_role_1, R.color.exact_widget_role_2,
            R.color.exact_widget_role_3, R.color.exact_widget_role_4, R.color.exact_widget_role_5,
            R.color.exact_widget_role_6, R.color.exact_widget_role_7, R.color.exact_widget_role_8,
            R.color.exact_widget_role_9, R.color.exact_widget_role_10, R.color.exact_widget_role_11,
            R.color.exact_widget_role_12, R.color.exact_widget_role_13, R.color.exact_widget_role_14,
            R.color.exact_widget_role_15, R.color.exact_widget_role_16, R.color.exact_widget_role_17,
            R.color.exact_widget_role_18, R.color.exact_widget_role_19, R.color.exact_widget_role_20,
            R.color.exact_widget_role_21, R.color.exact_widget_role_22, R.color.exact_widget_role_23,
            R.color.exact_widget_role_24, R.color.exact_widget_role_25, R.color.exact_widget_role_26,
            R.color.exact_widget_role_27, R.color.exact_widget_role_28, R.color.exact_widget_role_29,
            R.color.exact_widget_role_30, R.color.exact_widget_role_31, R.color.exact_widget_role_32,
            R.color.exact_widget_role_33, R.color.exact_widget_role_34, R.color.exact_widget_role_35,
        )

        /** `ExactWidgetText.W<weight>[.Italic][.Tabular]`, by weight, then italic, then tabular. */
        private val SANS_STYLES = intArrayOf(
            R.style.ExactWidgetText_W100, R.style.ExactWidgetText_W100_Tabular, R.style.ExactWidgetText_W100_Italic, R.style.ExactWidgetText_W100_Italic_Tabular,
            R.style.ExactWidgetText_W200, R.style.ExactWidgetText_W200_Tabular, R.style.ExactWidgetText_W200_Italic, R.style.ExactWidgetText_W200_Italic_Tabular,
            R.style.ExactWidgetText_W300, R.style.ExactWidgetText_W300_Tabular, R.style.ExactWidgetText_W300_Italic, R.style.ExactWidgetText_W300_Italic_Tabular,
            R.style.ExactWidgetText_W400, R.style.ExactWidgetText_W400_Tabular, R.style.ExactWidgetText_W400_Italic, R.style.ExactWidgetText_W400_Italic_Tabular,
            R.style.ExactWidgetText_W500, R.style.ExactWidgetText_W500_Tabular, R.style.ExactWidgetText_W500_Italic, R.style.ExactWidgetText_W500_Italic_Tabular,
            R.style.ExactWidgetText_W600, R.style.ExactWidgetText_W600_Tabular, R.style.ExactWidgetText_W600_Italic, R.style.ExactWidgetText_W600_Italic_Tabular,
            R.style.ExactWidgetText_W700, R.style.ExactWidgetText_W700_Tabular, R.style.ExactWidgetText_W700_Italic, R.style.ExactWidgetText_W700_Italic_Tabular,
            R.style.ExactWidgetText_W800, R.style.ExactWidgetText_W800_Tabular, R.style.ExactWidgetText_W800_Italic, R.style.ExactWidgetText_W800_Italic_Tabular,
            R.style.ExactWidgetText_W900, R.style.ExactWidgetText_W900_Tabular, R.style.ExactWidgetText_W900_Italic, R.style.ExactWidgetText_W900_Italic_Tabular,
        )

        private val SERIF_STYLES = intArrayOf(
            R.style.ExactWidgetText_Serif_W100, R.style.ExactWidgetText_Serif_W100_Tabular, R.style.ExactWidgetText_Serif_W100_Italic, R.style.ExactWidgetText_Serif_W100_Italic_Tabular,
            R.style.ExactWidgetText_Serif_W200, R.style.ExactWidgetText_Serif_W200_Tabular, R.style.ExactWidgetText_Serif_W200_Italic, R.style.ExactWidgetText_Serif_W200_Italic_Tabular,
            R.style.ExactWidgetText_Serif_W300, R.style.ExactWidgetText_Serif_W300_Tabular, R.style.ExactWidgetText_Serif_W300_Italic, R.style.ExactWidgetText_Serif_W300_Italic_Tabular,
            R.style.ExactWidgetText_Serif_W400, R.style.ExactWidgetText_Serif_W400_Tabular, R.style.ExactWidgetText_Serif_W400_Italic, R.style.ExactWidgetText_Serif_W400_Italic_Tabular,
            R.style.ExactWidgetText_Serif_W500, R.style.ExactWidgetText_Serif_W500_Tabular, R.style.ExactWidgetText_Serif_W500_Italic, R.style.ExactWidgetText_Serif_W500_Italic_Tabular,
            R.style.ExactWidgetText_Serif_W600, R.style.ExactWidgetText_Serif_W600_Tabular, R.style.ExactWidgetText_Serif_W600_Italic, R.style.ExactWidgetText_Serif_W600_Italic_Tabular,
            R.style.ExactWidgetText_Serif_W700, R.style.ExactWidgetText_Serif_W700_Tabular, R.style.ExactWidgetText_Serif_W700_Italic, R.style.ExactWidgetText_Serif_W700_Italic_Tabular,
            R.style.ExactWidgetText_Serif_W800, R.style.ExactWidgetText_Serif_W800_Tabular, R.style.ExactWidgetText_Serif_W800_Italic, R.style.ExactWidgetText_Serif_W800_Italic_Tabular,
            R.style.ExactWidgetText_Serif_W900, R.style.ExactWidgetText_Serif_W900_Tabular, R.style.ExactWidgetText_Serif_W900_Italic, R.style.ExactWidgetText_Serif_W900_Italic_Tabular,
        )

        private val MONO_STYLES = intArrayOf(
            R.style.ExactWidgetText_Mono_W100, R.style.ExactWidgetText_Mono_W100_Tabular, R.style.ExactWidgetText_Mono_W100_Italic, R.style.ExactWidgetText_Mono_W100_Italic_Tabular,
            R.style.ExactWidgetText_Mono_W200, R.style.ExactWidgetText_Mono_W200_Tabular, R.style.ExactWidgetText_Mono_W200_Italic, R.style.ExactWidgetText_Mono_W200_Italic_Tabular,
            R.style.ExactWidgetText_Mono_W300, R.style.ExactWidgetText_Mono_W300_Tabular, R.style.ExactWidgetText_Mono_W300_Italic, R.style.ExactWidgetText_Mono_W300_Italic_Tabular,
            R.style.ExactWidgetText_Mono_W400, R.style.ExactWidgetText_Mono_W400_Tabular, R.style.ExactWidgetText_Mono_W400_Italic, R.style.ExactWidgetText_Mono_W400_Italic_Tabular,
            R.style.ExactWidgetText_Mono_W500, R.style.ExactWidgetText_Mono_W500_Tabular, R.style.ExactWidgetText_Mono_W500_Italic, R.style.ExactWidgetText_Mono_W500_Italic_Tabular,
            R.style.ExactWidgetText_Mono_W600, R.style.ExactWidgetText_Mono_W600_Tabular, R.style.ExactWidgetText_Mono_W600_Italic, R.style.ExactWidgetText_Mono_W600_Italic_Tabular,
            R.style.ExactWidgetText_Mono_W700, R.style.ExactWidgetText_Mono_W700_Tabular, R.style.ExactWidgetText_Mono_W700_Italic, R.style.ExactWidgetText_Mono_W700_Italic_Tabular,
            R.style.ExactWidgetText_Mono_W800, R.style.ExactWidgetText_Mono_W800_Tabular, R.style.ExactWidgetText_Mono_W800_Italic, R.style.ExactWidgetText_Mono_W800_Italic_Tabular,
            R.style.ExactWidgetText_Mono_W900, R.style.ExactWidgetText_Mono_W900_Tabular, R.style.ExactWidgetText_Mono_W900_Italic, R.style.ExactWidgetText_Mono_W900_Italic_Tabular,
        )
    }
}
