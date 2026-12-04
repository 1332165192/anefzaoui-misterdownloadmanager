package com.misterdownloadmanager.android

import android.content.Context
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.RectF
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.LinearLayout
import android.widget.TextView

/**
 * The browser's look: MDM's phone colours and sizes, the app's design tokens (`@color/mdm_*`,
 * tools/android/phone-tokens.py), light or dark as the phone is.
 */
class Tokens(val context: Context) {
    val dark = (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
        Configuration.UI_MODE_NIGHT_YES

    private fun c(id: Int) = context.getColor(id)

    // The design tokens (res/values/mdm_tokens.xml and colors.xml, values-night for dark),
    // written by tools/android/phone-tokens.py from phonekit.rs and palette.rs.
    val window = c(R.color.mdm_page)
    val surface = c(R.color.mdm_surface)
    val sheet = c(R.color.mdm_container)
    val line = c(R.color.mdm_outline_variant)
    val grid = c(R.color.mdm_container_high)
    val text = c(R.color.mdm_on_surface)
    val muted = c(R.color.mdm_on_surface_variant)
    val accent = c(R.color.mdm_primary)
    val accentText = c(R.color.mdm_primary_text)
    val onAccent = c(R.color.mdm_on_primary)
    val field = c(R.color.mdm_container)
    val secondary = c(R.color.mdm_secondary_container)
    val go = c(R.color.mdm_go)
    val onGo = c(R.color.mdm_on_go)
    val warn = c(R.color.mdm_error)
    val handle = c(R.color.mdm_outline)

    fun dp(v: Float): Int = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, context.resources.displayMetrics).toInt()
    fun dp(v: Int): Int = dp(v.toFloat())

    /** A pressed state (M3's 10 % layer) over `shape`'s area. */
    fun ripple(content: Drawable?, mask: Drawable? = null): RippleDrawable =
        RippleDrawable(ColorStateList.valueOf((text and 0x00FFFFFF) or 0x1A000000), content, mask ?: GradientDrawable().apply { setColor(-1) })

    fun round(fill: Int, radiusDp: Float, stroke: Int? = null): GradientDrawable = GradientDrawable().apply {
        setColor(fill)
        cornerRadius = dp(radiusDp).toFloat()
        if (stroke != null) setStroke(dp(1), stroke)
    }

    fun label(textValue: String, sp: Float = 16f, color: Int = text, bold: Boolean = false): TextView =
        TextView(context).apply {
            text = textValue
            setTextColor(color)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, sp)
            if (bold) setTypeface(typeface, android.graphics.Typeface.BOLD)
            // Aligned as the interface reads (right in Arabic), whatever the text's own script.
            textAlignment = View.TEXT_ALIGNMENT_VIEW_START
        }

    /** A 48 dp icon button, labelled for TalkBack. */
    fun iconButton(glyph: Glyph.Kind, description: String, tint: Int = text, onClick: () -> Unit): ImageButton =
        ImageButton(context).apply {
            setImageDrawable(Glyph(glyph, tint, dp(24)))
            contentDescription = description
            background = ripple(null, GradientDrawable().apply { shape = GradientDrawable.OVAL; setColor(-1) })
            minimumWidth = dp(48)
            minimumHeight = dp(48)
            setPadding(dp(12), dp(12), dp(12), dp(12))
            setOnClickListener { onClick() }
            tooltipText = description
        }

    /** A sheet's or a page's row: an icon, a label, an optional summary and an end view; 56 dp at least. */
    fun row(glyph: Glyph.Kind?, title: String, summary: String? = null, end: View? = null, onClick: (() -> Unit)?): LinearLayout =
        LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(if (summary == null) 56 else 72)
            setPaddingRelative(dp(16), dp(8), dp(16), dp(8))
            if (onClick != null) {
                background = ripple(null)
                setOnClickListener { onClick() }
            }
            if (glyph != null) {
                addView(android.widget.ImageView(context).apply {
                    setImageDrawable(Glyph(glyph, muted, dp(24)))
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                }, LinearLayout.LayoutParams(dp(24), dp(24)).apply { marginEnd = dp(16) })
            }
            val texts = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
            texts.addView(label(title, 16f))
            if (summary != null) texts.addView(label(summary, 14f, muted))
            addView(texts, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            if (end != null) addView(end)
        }

    /**
     * The app's switch (phonekit's `switch`, drawn the same): a 52 × 32 dp track, off in the
     * high container with the outline and a small grey thumb, on in the accent with a large
     * thumb carrying a check. Not tappable itself: its row is.
     */
    fun switchView(on: Boolean, enabled: Boolean = true): View = object : View(context) {
        private val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
        init {
            isClickable = false
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            alpha = if (enabled) 1f else 0.38f
        }
        override fun onMeasure(w: Int, h: Int) = setMeasuredDimension(dp(52) + dp(8), dp(32))
        override fun onDraw(c: android.graphics.Canvas) {
            val d = resources.displayMetrics.density
            val l = 0f; val t = 0f; val r = 52 * d; val b = 32 * d
            val rad = 16 * d
            paint.style = android.graphics.Paint.Style.FILL
            paint.color = if (on) accent else grid
            c.drawRoundRect(l, t, r, b, rad, rad, paint)
            if (!on) {
                paint.style = android.graphics.Paint.Style.STROKE
                paint.strokeWidth = 2 * d
                paint.color = handle
                c.drawRoundRect(l + d, t + d, r - d, b - d, rad - d, rad - d, paint)
            }
            val rtl = layoutDirection == View.LAYOUT_DIRECTION_RTL
            val atEnd = on != rtl
            val cx = if (atEnd) r - rad else l + rad
            val cy = b / 2
            paint.style = android.graphics.Paint.Style.FILL
            paint.color = if (on) onAccent else handle
            c.drawCircle(cx, cy, (if (on) 12 else 8) * d, paint)
            if (on) {
                paint.style = android.graphics.Paint.Style.STROKE
                paint.strokeWidth = 2 * d
                paint.strokeCap = android.graphics.Paint.Cap.ROUND
                paint.color = accent
                c.drawLine(cx - 4 * d, cy, cx - d, cy + 3 * d, paint)
                c.drawLine(cx - d, cy + 3 * d, cx + 4.5f * d, cy - 3.5f * d, paint)
            }
        }
    }

    fun matchWrap() = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
    fun frameMatch() = FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
}

/**
 * The browser's icons, MDM's own: drawn with strokes on a 24-unit grid (as the egui side's
 * icons are drawn in code), in one colour, mirrored for right-to-left where they point.
 */
class Glyph(private val kind: Kind, color: Int, private val size: Int) : Drawable() {
    enum class Kind {
        BACK, FORWARD, RELOAD, STOP, HOME, TABS, MENU, LOCK, UNLOCKED, SHIELD, SHIELD_OFF, CLOSE,
        ADD, SHARE, FIND, DESKTOP, EXTERNAL, DOWNLOAD, HISTORY, SETTINGS, VIDEO, PRIVATE, GRID,
        LIST, COPY, UP, DOWN, MDM, SEARCH, WARN, GLOBE, QUEUES, SLIDERS,
    }

    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        this.color = color
        style = Paint.Style.STROKE
        strokeWidth = 2f
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        this.color = color
        style = Paint.Style.FILL
    }

    override fun getIntrinsicWidth() = size
    override fun getIntrinsicHeight() = size
    override fun isAutoMirrored() = kind == Kind.BACK || kind == Kind.FORWARD

    override fun draw(canvas: Canvas) {
        val b = bounds
        canvas.save()
        canvas.translate(b.left.toFloat(), b.top.toFloat())
        val s = minOf(b.width(), b.height()) / 24f
        canvas.scale(s, s)
        if (isAutoMirrored && layoutDirection == View.LAYOUT_DIRECTION_RTL) {
            canvas.scale(-1f, 1f, 12f, 12f)
        }
        val p = Path()
        when (kind) {
            Kind.BACK -> { p.moveTo(19f, 12f); p.lineTo(5f, 12f); p.moveTo(11f, 6f); p.lineTo(5f, 12f); p.lineTo(11f, 18f) }
            Kind.FORWARD -> { p.moveTo(5f, 12f); p.lineTo(19f, 12f); p.moveTo(13f, 6f); p.lineTo(19f, 12f); p.lineTo(13f, 18f) }
            Kind.RELOAD -> {
                p.addArc(RectF(5f, 5f, 19f, 19f), -60f, 300f)
                p.moveTo(15.5f, 3.5f); p.lineTo(15.6f, 6.9f); p.lineTo(19f, 6.6f)
            }
            Kind.STOP, Kind.CLOSE -> { p.moveTo(6f, 6f); p.lineTo(18f, 18f); p.moveTo(18f, 6f); p.lineTo(6f, 18f) }
            Kind.HOME -> { p.moveTo(4f, 11f); p.lineTo(12f, 4f); p.lineTo(20f, 11f); p.moveTo(6.5f, 9.5f); p.lineTo(6.5f, 20f); p.lineTo(17.5f, 20f); p.lineTo(17.5f, 9.5f) }
            Kind.TABS -> p.addRoundRect(RectF(5f, 5f, 19f, 19f), 3f, 3f, Path.Direction.CW)
            Kind.MENU -> { for (y in listOf(6f, 12f, 18f)) canvas.drawCircle(12f, y, 1.6f, fill) }
            Kind.LOCK -> { p.addRoundRect(RectF(6f, 11f, 18f, 20f), 2f, 2f, Path.Direction.CW); p.moveTo(8.5f, 11f); p.lineTo(8.5f, 8f); p.arcTo(RectF(8.5f, 4.5f, 15.5f, 11.5f), 180f, 180f); p.lineTo(15.5f, 11f) }
            Kind.UNLOCKED -> { p.addRoundRect(RectF(6f, 11f, 18f, 20f), 2f, 2f, Path.Direction.CW); p.moveTo(8.5f, 11f); p.lineTo(8.5f, 8f); p.arcTo(RectF(8.5f, 4.5f, 15.5f, 11.5f), 180f, 150f) }
            Kind.WARN -> { p.moveTo(12f, 4f); p.lineTo(21f, 19.5f); p.lineTo(3f, 19.5f); p.close(); p.moveTo(12f, 10f); p.lineTo(12f, 14f); canvas.drawCircle(12f, 17f, 1.1f, fill) }
            Kind.SHIELD, Kind.SHIELD_OFF -> {
                p.moveTo(12f, 3.5f); p.lineTo(19f, 6f); p.lineTo(19f, 11.5f); p.cubicTo(19f, 16f, 16f, 19f, 12f, 20.5f)
                p.cubicTo(8f, 19f, 5f, 16f, 5f, 11.5f); p.lineTo(5f, 6f); p.close()
                if (kind == Kind.SHIELD) { p.moveTo(9f, 12f); p.lineTo(11.2f, 14.2f); p.lineTo(15.5f, 9.8f) } else { p.moveTo(4f, 4f); p.lineTo(20f, 20f) }
            }
            Kind.ADD -> { p.moveTo(12f, 5f); p.lineTo(12f, 19f); p.moveTo(5f, 12f); p.lineTo(19f, 12f) }
            Kind.SHARE -> {
                canvas.drawCircle(17f, 6f, 2.5f, paint); canvas.drawCircle(7f, 12f, 2.5f, paint); canvas.drawCircle(17f, 18f, 2.5f, paint)
                p.moveTo(9.2f, 10.8f); p.lineTo(14.8f, 7.2f); p.moveTo(9.2f, 13.2f); p.lineTo(14.8f, 16.8f)
            }
            Kind.FIND, Kind.SEARCH -> { canvas.drawCircle(10.5f, 10.5f, 5.5f, paint); p.moveTo(14.5f, 14.5f); p.lineTo(19.5f, 19.5f) }
            Kind.DESKTOP -> { p.addRoundRect(RectF(3.5f, 5f, 20.5f, 16f), 1.5f, 1.5f, Path.Direction.CW); p.moveTo(9f, 19.5f); p.lineTo(15f, 19.5f); p.moveTo(12f, 16f); p.lineTo(12f, 19.5f) }
            Kind.EXTERNAL -> { p.moveTo(13f, 5f); p.lineTo(19f, 5f); p.lineTo(19f, 11f); p.moveTo(19f, 5f); p.lineTo(11f, 13f); p.moveTo(17f, 14f); p.lineTo(17f, 19f); p.lineTo(5f, 19f); p.lineTo(5f, 7f); p.lineTo(10f, 7f) }
            Kind.DOWNLOAD, Kind.MDM -> { p.moveTo(12f, 4f); p.lineTo(12f, 15f); p.moveTo(7f, 10.5f); p.lineTo(12f, 15.5f); p.lineTo(17f, 10.5f); p.moveTo(5f, 19.5f); p.lineTo(19f, 19.5f) }
            Kind.HISTORY -> { canvas.drawCircle(12f, 12f, 8f, paint); p.moveTo(12f, 7.5f); p.lineTo(12f, 12f); p.lineTo(15f, 14f) }
            Kind.SETTINGS -> {
                canvas.drawCircle(12f, 12f, 3f, paint)
                for (i in 0 until 8) {
                    val a = Math.toRadians(i * 45.0)
                    p.moveTo(12f + 6f * Math.cos(a).toFloat(), 12f + 6f * Math.sin(a).toFloat())
                    p.lineTo(12f + 8.5f * Math.cos(a).toFloat(), 12f + 8.5f * Math.sin(a).toFloat())
                }
                canvas.drawCircle(12f, 12f, 6f, paint)
            }
            Kind.VIDEO -> { p.addRoundRect(RectF(3.5f, 6f, 20.5f, 18f), 2.5f, 2.5f, Path.Direction.CW); val t = Path(); t.moveTo(10f, 9f); t.lineTo(15f, 12f); t.lineTo(10f, 15f); t.close(); canvas.drawPath(t, fill) }
            Kind.PRIVATE -> {
                canvas.drawCircle(7.5f, 15f, 3f, paint); canvas.drawCircle(16.5f, 15f, 3f, paint)
                p.moveTo(10.5f, 15f); p.quadTo(12f, 13.8f, 13.5f, 15f)
                p.moveTo(3f, 11f); p.lineTo(21f, 11f); p.moveTo(6f, 11f); p.lineTo(8f, 5f); p.lineTo(16f, 5f); p.lineTo(18f, 11f)
            }
            Kind.GRID -> { for (x in listOf(4.5f, 13.5f)) for (y in listOf(4.5f, 13.5f)) p.addRoundRect(RectF(x, y, x + 6f, y + 6f), 1.2f, 1.2f, Path.Direction.CW) }
            Kind.LIST -> { for (y in listOf(6f, 12f, 18f)) { p.moveTo(4f, y); p.lineTo(20f, y) } }
            Kind.COPY -> { p.addRoundRect(RectF(8.5f, 8.5f, 19.5f, 19.5f), 2f, 2f, Path.Direction.CW); p.moveTo(15.5f, 5f); p.lineTo(6.5f, 5f); p.quadTo(4.5f, 5f, 4.5f, 7f); p.lineTo(4.5f, 15.5f) }
            Kind.UP -> { p.moveTo(6f, 15f); p.lineTo(12f, 9f); p.lineTo(18f, 15f) }
            Kind.DOWN -> { p.moveTo(6f, 9f); p.lineTo(12f, 15f); p.lineTo(18f, 9f) }
            // MDM's bottom bar's (phone.rs Ico::Globe, Queues, Sliders), drawn the same.
            Kind.GLOBE -> {
                canvas.drawCircle(12f, 12f, 9f, paint); p.moveTo(3f, 12f); p.lineTo(21f, 12f)
                p.addOval(RectF(9.4f, 3f, 14.6f, 21f), Path.Direction.CW)
            }
            Kind.QUEUES -> { p.moveTo(4f, 6f); p.lineTo(20f, 6f); p.moveTo(4f, 12f); p.lineTo(20f, 12f); p.moveTo(4f, 18f); p.lineTo(14f, 18f) }
            Kind.SLIDERS -> {
                p.moveTo(4f, 7f); p.lineTo(14f, 7f); p.moveTo(18f, 7f); p.lineTo(20f, 7f); canvas.drawCircle(16f, 7f, 2f, paint)
                p.moveTo(4f, 17f); p.lineTo(8f, 17f); p.moveTo(12f, 17f); p.lineTo(20f, 17f); canvas.drawCircle(10f, 17f, 2f, paint)
            }
        }
        canvas.drawPath(p, paint)
        canvas.restore()
    }

    override fun setAlpha(alpha: Int) {
        paint.alpha = alpha
        fill.alpha = alpha
        invalidateSelf()
    }

    override fun setColorFilter(colorFilter: ColorFilter?) {
        paint.colorFilter = colorFilter
        fill.colorFilter = colorFilter
        invalidateSelf()
    }

    @Deprecated("Drawable's own", ReplaceWith("PixelFormat.TRANSLUCENT"))
    override fun getOpacity() = PixelFormat.TRANSLUCENT
}

/**
 * The loader rule (rd/android/ui-research/GUIDE.md): a wait shows its loader only after 300 ms,
 * so a quick page shows none, and once shown keeps it 500 ms at least, so it never flashes.
 */
class LoaderGate(private val view: View) {
    private var shownAt = 0L
    private var wanted = false
    private val show = Runnable {
        if (wanted) {
            view.visibility = View.VISIBLE
            shownAt = System.currentTimeMillis()
        }
    }
    private val hide = Runnable { if (!wanted) view.visibility = View.GONE }

    fun set(on: Boolean) {
        if (on == wanted) return
        wanted = on
        view.removeCallbacks(show)
        view.removeCallbacks(hide)
        if (on) {
            if (view.visibility != View.VISIBLE) view.postDelayed(show, 300)
        } else if (view.visibility == View.VISIBLE) {
            val left = 500 - (System.currentTimeMillis() - shownAt)
            if (left > 0) view.postDelayed(hide, left) else view.visibility = View.GONE
        }
    }
}

/**
 * How the app's screen and the browser's pass to each other (crates/app/src/phonebrowser.rs's
 * `Entry`), the app's own pages' motion (phonekit.rs's `push_motion`) in Android's activity
 * animations (res/anim): forward pushes in from the trailing side (the right; the left right to
 * left), Back reverses that push, and another of the app's sections (the bottom bar) fades in
 * with no push at all.
 */
enum class Motion {
    /** One of the app's sections: a cross-fade, and Back from it the same. */
    SECTION,
    /** Forward: pushed in from the trailing side; its Back reverses the push. */
    PUSH,
    /** Back to the screen a push left: the push reversed. */
    RETURN;

    /** Its enter and exit animations for an activity coming to the front this way. */
    fun anims(rtl: Boolean): Pair<Int, Int> = when (this) {
        SECTION -> R.anim.section_in to R.anim.section_hold
        PUSH -> if (rtl) R.anim.push_in_rtl to R.anim.push_under_rtl else R.anim.push_in to R.anim.push_under
        RETURN -> if (rtl) R.anim.back_under_rtl to R.anim.back_out_rtl else R.anim.back_under to R.anim.back_out
    }

    /** The options for starting an activity this way. */
    fun options(context: android.content.Context, rtl: Boolean): android.os.Bundle {
        val (enter, exit) = anims(rtl)
        return android.app.ActivityOptions.makeCustomAnimation(context, enter, exit).toBundle()
    }

    /** `activity` finished going back this way: a section fades out, a push is reversed. */
    fun finish(activity: android.app.Activity, rtl: Boolean) {
        val (enter, exit) = when (this) {
            SECTION -> R.anim.section_hold to R.anim.section_out
            PUSH, RETURN -> RETURN.anims(rtl)
        }
        close(activity, enter, exit)
    }

    /**
     * `activity` finished to show the screen under it as if that screen came this way: the
     * browser leaving for MDM's screen, which is under it (another section: a fade; Download
     * video, Add link: a push). Starting MDM's screen again instead (it is the task's root,
     * singleTask) ended the browser with no motion at all.
     */
    fun reveal(activity: android.app.Activity, rtl: Boolean) {
        val (enter, exit) = when (this) {
            SECTION -> R.anim.section_hold to R.anim.section_out
            PUSH -> anims(rtl)
            RETURN -> RETURN.anims(rtl)
        }
        close(activity, enter, exit)
    }

    private fun close(activity: android.app.Activity, enter: Int, exit: Int) {
        if (android.os.Build.VERSION.SDK_INT >= 34) {
            // Set before it finishes (Android 14's own way).
            activity.overrideActivityTransition(android.app.Activity.OVERRIDE_TRANSITION_CLOSE, enter, exit)
            activity.finish()
        } else {
            activity.finish()
            @Suppress("DEPRECATION")
            activity.overridePendingTransition(enter, exit)
        }
    }

    companion object {
        const val EXTRA = "com.misterdownloadmanager.android.BROWSER_MOTION"

        /** `name` as the app says it (`section`, `push`, `return`); a push when unknown. */
        fun of(name: String?): Motion = when (name) {
            "section" -> SECTION
            "return" -> RETURN
            else -> PUSH
        }
    }
}
