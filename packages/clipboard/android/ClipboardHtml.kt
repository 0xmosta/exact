package exact.clipboard

// text/html written on Android (LLP 1133.006 D1, expo/exact#1588): a strict tokenizer, since the platform has no HTML
// parser a package can call. The output is built only from the names Apple and the web keep and from escaped text,
// never from input substrings, so markup the tokenizer misreads cannot pass the allowlist.
//
// - Kept: Apple's and the web's `formatting` elements, with an anchor's absolute http(s) or mailto `href` (checked after
//   its character references are decoded); the `containers`' children. Dropped with their contents: a `hidden`
//   element, comments, `script`, `style` and the other raw-text elements, and every other element.
// - It reads the tree a browser builds only where the two agree: explicit end tags nested correctly, with the trivial
//   implied closes of `p`, `li`, `dd` and `dt`. What would need the browser's tree repair (a misnested end tag, foster
//   parenting in a table, an element a browser reopens) and what it does not model (CDATA, processing instructions,
//   `svg` and `math`, `noscript`, a character reference it has no table entry for) refuses NotAllowedError, as the
//   Clipboard API rejects a sanitization that fails.
// - The plain text is derived in the same walk, for an item that gives none: blocks on lines of their own, cells
//   separated by tabs, runs of white space as one space outside `pre`.

internal class HtmlRefusal(message: String) : Exception(message)

/** The sanitized markup and the plain text read from it. */
internal class Sanitized(val html: String, val text: String)

private val FORMATTING = ("a b blockquote br caption code dd del div dl dt em h1 h2 h3 h4 h5 h6 hr i ins kbd li mark ol p pre s " +
    "small span strong sub sup table tbody td th thead tfoot tr u ul").split(" ").toSet()
private val CONTAINERS = setOf("html", "body", "main", "section", "article", "header", "footer")
/** Elements a browser parses with no contents. */
private val VOID = setOf("area", "base", "br", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr", "param")
/** Elements whose contents are text up to their end tag, which no host keeps. */
private val RAW = setOf("script", "style", "title", "textarea", "xmp", "iframe", "noembed", "noframes")
/** What may stand in `head`. */
private val HEAD = setOf("meta", "link", "base", "title", "style", "script")
/** What the tokenizer does not model: `noscript` (parsed as markup or as text, as scripting is off or on), text with no
 * end, foreign content, and elements whose parsing reopens, moves or merges others. */
private val REFUSED = setOf("noscript", "plaintext", "listing",
    "svg", "math", "template", "select", "option", "optgroup", "datalist", "button", "form", "frameset", "frame", "image",
    "isindex", "applet", "object", "marquee", "keygen", "col", "colgroup", "nobr", "menuitem", "rb", "rp", "rt", "rtc")
/** Start tags that close an open `p` (HTML's "in body" rules, `table` as in no-quirks mode). */
private val CLOSES_P = ("address article aside blockquote center details dialog dir div dl fieldset figcaption figure footer " +
    "header hgroup main menu nav ol p search section summary ul h1 h2 h3 h4 h5 h6 pre li dd dt hr table").split(" ").toSet()
/** End tags HTML closes after generating implied end tags; any other end tag must close the current element itself. */
private val BLOCK_END = (CLOSES_P - setOf("hr", "table", "p", "li", "dd", "dt")) + setOf("p", "li", "dd", "dt", "body", "html", "td", "th")
private val IMPLIED = setOf("p", "li", "dd", "dt")
private val HEADINGS = setOf("h1", "h2", "h3", "h4", "h5", "h6")
/** HTML's special elements that stop the search for an open `li`, `dd` or `dt` (the others are `address`, `div`, `p`). */
private val SPECIAL = ("applet area article aside base basefont bgsound blockquote body br button caption center col colgroup dd " +
    "details dir dl dt embed fieldset figcaption figure footer form frame frameset h1 h2 h3 h4 h5 h6 head header hgroup hr html " +
    "iframe img input keygen li link listing main marquee menu meta nav noembed noframes noscript object ol param plaintext pre " +
    "script search section select source style summary table tbody td template textarea tfoot th thead title tr track ul wbr xmp")
    .split(" ").toSet()
private val TABLE_SCOPE = setOf("html", "table", "td", "th", "caption")
/** Where each table part may start, by the element it must be opened in. */
private val TABLE_PARENT = mapOf("caption" to setOf("table"), "tbody" to setOf("table"), "thead" to setOf("table"),
    "tfoot" to setOf("table"), "tr" to setOf("table", "tbody", "thead", "tfoot"), "td" to setOf("tr"), "th" to setOf("tr"))
private val TABLE_ROWS = setOf("table", "tbody", "thead", "tfoot", "tr")
/** Lines of their own in the derived text. */
private val LINES = setOf("blockquote", "caption", "dd", "div", "dl", "dt", "h1", "h2", "h3", "h4", "h5", "h6", "hr", "li", "ol",
    "p", "pre", "table", "tr", "ul") + CONTAINERS
private const val MOST_DEPTH = 256

/** Character references with no `;` that HTML still decodes (its legacy names), and their characters. */
private val LEGACY: Map<String, Int> = run {
    val latin = ("nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute " +
        "micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave Aacute Acirc Atilde Auml Aring AElig " +
        "Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash " +
        "Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc " +
        "euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml " +
        "yacute thorn yuml").split(" ")
    latin.withIndex().associate { (i, name) -> name to 0xA0 + i } +
        mapOf("amp" to '&'.code, "AMP" to '&'.code, "lt" to '<'.code, "LT" to '<'.code, "gt" to '>'.code, "GT" to '>'.code,
            "quot" to '"'.code, "QUOT" to '"'.code, "COPY" to 0xA9, "REG" to 0xAE)
}

/** Named references decoded only with their `;`: the legacy names, `apos` and HTML 4's common punctuation. Any other
 * named reference refuses, since HTML's table may name it. */
private val NAMED: Map<String, Int> = LEGACY + mapOf("apos" to 0x27, "ensp" to 0x2002, "emsp" to 0x2003, "thinsp" to 0x2009,
    "zwnj" to 0x200C, "zwj" to 0x200D, "lrm" to 0x200E, "rlm" to 0x200F, "ndash" to 0x2013, "mdash" to 0x2014,
    "lsquo" to 0x2018, "rsquo" to 0x2019, "sbquo" to 0x201A, "ldquo" to 0x201C, "rdquo" to 0x201D, "bdquo" to 0x201E,
    "dagger" to 0x2020, "Dagger" to 0x2021, "bull" to 0x2022, "hellip" to 0x2026, "permil" to 0x2030, "prime" to 0x2032,
    "Prime" to 0x2033, "lsaquo" to 0x2039, "rsaquo" to 0x203A, "oline" to 0x203E, "frasl" to 0x2044, "euro" to 0x20AC,
    "trade" to 0x2122, "OElig" to 0x152, "oelig" to 0x153, "Scaron" to 0x160, "scaron" to 0x161, "Yuml" to 0x178,
    "fnof" to 0x192, "circ" to 0x2C6, "tilde" to 0x2DC)
private val LONGEST_LEGACY = LEGACY.keys.maxOf { it.length }

/** [input] sanitized (module comment), or [HtmlRefusal] where it cannot be read as a browser would. */
internal fun sanitizeHtml(input: String): Sanitized = HtmlReader(input.replace("\r\n", "\n").replace('\r', '\n')).read()

private class Open(val name: String, val emitted: Boolean, val dropping: Boolean) { var cells = 0 }

private class HtmlReader(private val s: String) {
    private var at = 0
    private val stack = ArrayList<Open>()
    private val html = StringBuilder()
    private val text = StringBuilder()
    private var space = false
    /** Where the document is: 0 before anything, 1 in an explicit `head`, 2 after it, 3 in the body, 4 after the body. */
    private var phase = 0
    private var skipNewline = false

    private fun refuse(why: String): Nothing = throw HtmlRefusal(why)
    private val dropping get() = stack.lastOrNull()?.dropping == true
    private val current get() = stack.lastOrNull()?.name

    fun read(): Sanitized {
        if ('\u0000' in s) refuse("NUL")
        while (at < s.length) {
            val lt = s.indexOf('<', at).let { if (it < 0) s.length else it }
            if (lt > at) characters(decode(s.substring(at, lt), attribute = false))
            at = lt
            if (at < s.length) markup()
        }
        while (stack.isNotEmpty()) pop()
        return Sanitized(html.toString(), text.toString().trim(' ', '\n', '\t'))
    }

    private fun markup() {
        // Only a line feed straight after <pre> is dropped.
        skipNewline = false
        val next = s.getOrNull(at + 1)
        when {
            s.startsWith("<!--", at) -> comment()
            next == '!' && s.regionMatches(at + 2, "doctype", 0, 7, ignoreCase = true) -> {
                if (phase != 0) refuse("a doctype after the document starts")
                // A doctype ends at its first `>`, even inside a quoted identifier.
                at = s.indexOf('>', at).takeIf { it >= 0 }?.plus(1) ?: refuse("an unterminated doctype")
            }
            next == '!' || next == '?' -> refuse("CDATA, a processing instruction or a bogus comment")
            next == '/' -> endTag()
            next != null && next.isAsciiLetter() -> startTag()
            else -> { characters("<"); at++ }
        }
    }

    private fun comment() {
        val body = at + 4
        if (s.startsWith(">", body) || s.startsWith("->", body)) refuse("an abruptly closed comment")
        val end = s.indexOf("-->", body).takeIf { it >= 0 } ?: refuse("an unterminated comment")
        if (s.indexOf("--!>", body).let { it in 0 until end }) refuse("a comment closed by --!>")
        at = end + 3
    }

    private class Tag(val name: String, val attributes: Map<String, String>)

    private fun tag(end: Boolean): Tag {
        var i = at + (if (end) 2 else 1)
        val start = i
        while (i < s.length && s[i] !in " \t\n\u000c/>") i++
        val name = s.substring(start, i).lowercase(java.util.Locale.ROOT)
        val attributes = LinkedHashMap<String, String>()
        while (true) {
            while (i < s.length && s[i] in " \t\n\u000c/") i++
            if (i >= s.length) refuse("an unterminated tag")
            if (s[i] == '>') { at = i + 1; return Tag(name, attributes) }
            val a = i
            i++
            while (i < s.length && s[i] !in " \t\n\u000c/>=") i++
            val key = s.substring(a, i).lowercase(java.util.Locale.ROOT)
            while (i < s.length && s[i] in " \t\n\u000c") i++
            var value = ""
            if (i < s.length && s[i] == '=') {
                i++
                while (i < s.length && s[i] in " \t\n\u000c") i++
                if (i >= s.length) refuse("an unterminated tag")
                val quote = s[i]
                if (quote == '"' || quote == '\'') {
                    val close = s.indexOf(quote, i + 1).takeIf { it >= 0 } ?: refuse("an unterminated attribute")
                    value = s.substring(i + 1, close)
                    i = close + 1
                } else {
                    val v = i
                    while (i < s.length && s[i] !in " \t\n\u000c>") i++
                    value = s.substring(v, i)
                }
            }
            // A browser keeps an attribute's first value.
            if (key !in attributes) attributes[key] = value
        }
    }

    private fun startTag() {
        val tag = tag(end = false)
        val name = tag.name
        if (name in REFUSED) refuse("<$name>")
        when (name) {
            "html" -> { if (phase != 0) refuse("<html> after the document starts"); open(tag); return }
            "head" -> { if (phase != 0 || stack.any { it.name != "html" }) refuse("<head> after the document starts"); phase = 1; open(tag); return }
            "body" -> {
                if (phase > 2 || stack.any { it.name != "html" }) refuse("<body> after the body starts")
                phase = 3; open(tag); return
            }
        }
        val raw = name in RAW
        if (phase == 1) {
            if (name !in HEAD) refuse("<$name> in <head>")
        } else if (name !in HEAD) body()
        if (phase == 4) refuse("<$name> after the body")
        tableContext(name)
        // Without a doctype a browser parses in quirks mode, where a table opens inside the paragraph.
        if (name == "table" && pInScope() >= 0) refuse("<table> inside <p>")
        if (name in CLOSES_P) closeP()
        when (name) {
            "li" -> closeItem(setOf("li"))
            "dd", "dt" -> closeItem(setOf("dd", "dt"))
            in HEADINGS -> if (current in HEADINGS) refuse("a heading inside a heading")
            "a" -> if (stack.any { it.name == "a" }) refuse("a link inside a link")
        }
        if (raw) return rawText(tag)
        open(tag)
        if (name in VOID) pop()
        if (name == "pre") skipNewline = true
    }

    /** Text or an element that starts the body, which a browser opens for it where none was written. */
    private fun body() {
        if (phase == 1) refuse("body content inside <head>")
        if (phase == 0 || phase == 2) phase = 3
    }

    /** Table parts open only in the part that holds them, and nothing else opens directly in a table or a row. */
    private fun tableContext(name: String) {
        val parents = TABLE_PARENT[name]
        if (parents != null) { if (current !in parents) refuse("<$name> outside its table part"); return }
        if (current in TABLE_ROWS && name != "script" && name != "style") refuse("<$name> directly in <$current>")
    }

    /** Where the `p` in button scope is on the stack, or -1. */
    private fun pInScope(): Int {
        for (i in stack.indices.reversed()) {
            if (stack[i].name == "p") return i
            if (stack[i].name in TABLE_SCOPE) return -1
        }
        return -1
    }

    private fun closeP() {
        val p = pInScope()
        if (p < 0) return
        if (p == stack.lastIndex) pop() else refuse("a block inside an element inside <p>")
    }

    /** An `li` closes an open `li`, a `dd` or `dt` either of them, as HTML does, where only a `p` lies between. */
    private fun closeItem(items: Set<String>) {
        for (i in stack.indices.reversed()) {
            val name = stack[i].name
            if (name in items) {
                if ((i + 1..stack.lastIndex).any { stack[it].name != "p" }) refuse("a list item reopened across other elements")
                while (stack.size > i) pop()
                return
            }
            if (name in SPECIAL && name !in setOf("address", "div", "p")) return
        }
    }

    private fun open(tag: Tag) {
        val name = tag.name
        if (stack.size >= MOST_DEPTH) refuse("more than $MOST_DEPTH elements deep")
        val dropped = dropping || "hidden" in tag.attributes || (name !in FORMATTING && name !in CONTAINERS)
        val emitted = !dropped && name in FORMATTING
        if (!dropped) {
            if (name in LINES) line()
            if ((name == "td" || name == "th") && stack.last().cells++ > 0) { text.append('\t'); space = false }
            if (name == "br") { text.append('\n'); space = false }
        }
        if (emitted) {
            html.append('<').append(name)
            if (name == "a") tag.attributes["href"]?.let { decode(it, attribute = true) }?.takeIf(::linkable)
                ?.let { html.append(" href=\"").append(escape(it, attribute = true)).append('"') }
            html.append('>')
        }
        stack.add(Open(name, emitted, dropped))
    }

    private fun pop() {
        val open = stack.removeAt(stack.lastIndex)
        if (open.emitted && open.name !in VOID) html.append("</").append(open.name).append('>')
        if (!open.dropping && open.name in LINES) line()
    }

    private fun endTag() {
        val tag = tag(end = true)
        val name = tag.name
        when {
            name == "head" -> { if (phase != 1 || current != "head") refuse("</head> outside <head>"); pop(); phase = 2 }
            name == "body" || name == "html" -> {
                // After the body only white space may follow; what is still open closes as at the end.
                if (phase == 1) refuse("</$name> inside <head>")
                while (stack.isNotEmpty() && (name == "html" || stack.any { it.name == "body" })) pop()
                phase = 4
            }
            name in VOID || name == "br" -> refuse("</$name>")
            else -> {
                if (name in BLOCK_END) while (current in IMPLIED && current != name) pop()
                if (current != name) refuse("</$name> does not close the current element")
                pop()
            }
        }
    }

    private fun rawText(tag: Tag) {
        val name = tag.name
        var i = at
        while (true) {
            val close = s.indexOf("</", i).takeIf { it >= 0 } ?: refuse("an unterminated <$name>")
            if (s.regionMatches(close + 2, name, 0, name.length, ignoreCase = true) &&
                s.getOrNull(close + 2 + name.length)?.let { it in " \t\n\u000c/>" } == true) {
                if (name == "script" && s.indexOf("<!--", at).let { it in at until close }) refuse("<!-- inside <script>")
                at = close
                tag(end = true)
                return
            }
            i = close + 2
        }
    }

    private fun characters(value: String) {
        var chars = value
        if (skipNewline) { skipNewline = false; if (chars.startsWith("\n")) chars = chars.substring(1) }
        if (chars.isEmpty()) return
        val blank = chars.all { it in " \t\n\u000c" }
        if (!blank) {
            if (phase == 4) refuse("text after the body")
            body()
            if (current in TABLE_ROWS) refuse("text directly in <$current>")
        } else if (phase != 3 || dropping) return
        if (dropping) return
        val pre = stack.any { it.name == "pre" }
        val clean = chars.replaceLoneSurrogates()
        // `innerHTML` writes the newline after <pre> twice when the text starts with one, so a reader keeps it.
        if (current == "pre" && html.endsWith("<pre>") && clean.startsWith("\n")) html.append('\n')
        html.append(escape(clean, attribute = false))
        for (c in clean) {
            if (!pre && c in " \t\n\u000c") { space = true; continue }
            if (space && text.isNotEmpty() && text.last() !in "\n\t") text.append(' ')
            space = false
            text.append(c)
        }
    }

    /** A line break in the derived text, unless one is already there. */
    private fun line() {
        if (text.isNotEmpty() && text.last() != '\n') text.append('\n')
        space = false
    }

    /** [value] with its character references decoded as HTML decodes them, or [HtmlRefusal] for a name the tables
     * here may not decode as HTML's would. */
    private fun decode(value: String, attribute: Boolean): String {
        if ('&' !in value) return value
        val out = StringBuilder(value.length)
        var i = 0
        while (i < value.length) {
            val c = value[i]
            if (c != '&') { out.append(c); i++; continue }
            if (value.getOrNull(i + 1) == '#') { i = numeric(value, i, out); continue }
            var j = i + 1
            while (j < value.length && value[j].isAsciiLetterOrDigit()) j++
            val name = value.substring(i + 1, j)
            if (name.isEmpty()) { out.append('&'); i++; continue }
            if (value.getOrNull(j) == ';') {
                val code = NAMED[name] ?: refuse("the character reference &$name;")
                out.appendCodePoint(code)
                i = j + 1
                continue
            }
            val legacy = (minOf(name.length, LONGEST_LEGACY) downTo 1).map { name.substring(0, it) }.firstOrNull { it in LEGACY }
            val after = value.getOrNull(i + 1 + (legacy?.length ?: 0))
            if (legacy == null || (attribute && (after == '=' || after?.isAsciiLetterOrDigit() == true))) {
                out.append(value, i, j)
            } else {
                out.appendCodePoint(LEGACY.getValue(legacy))
                out.append(name, legacy.length, name.length)
            }
            i = j
        }
        return out.toString()
    }

    private fun numeric(value: String, start: Int, out: StringBuilder): Int {
        val hex = value.getOrNull(start + 2)?.let { it == 'x' || it == 'X' } == true
        var j = start + if (hex) 3 else 2
        val digits = j
        var code = 0L
        while (j < value.length && (if (hex) value[j].isHexDigit() else value[j].isAsciiDigit())) {
            code = minOf(code * (if (hex) 16 else 10) + Character.digit(value[j], 16), 0x110000L)
            j++
        }
        if (j == digits) { out.append(value, start, j); return j }
        if (value.getOrNull(j) == ';') j++
        if (code in 0x80..0x9F) refuse("a numeric reference to a C1 control")
        out.appendCodePoint(if (code == 0L || code > 0x10FFFF || code in 0xD800..0xDFFF) 0xFFFD else code.toInt())
        return j
    }
}

/** Whether an anchor keeps [href]: an absolute http(s) URL with a host, or mailto, with no white space or control
 * character (Apple's `URLComponents` rejects those; the web's check is no wider). */
private fun linkable(href: String): Boolean {
    if (href.any { it <= ' ' || it == '\u007f' }) return false
    val uri = try { java.net.URI(href) } catch (_: java.net.URISyntaxException) { return false }
    return when (uri.scheme?.lowercase(java.util.Locale.ROOT)) {
        "mailto" -> true
        "http", "https" -> href.substring(uri.scheme.length).startsWith("://") && !uri.host.isNullOrEmpty()
        else -> false
    }
}

private fun escape(value: String, attribute: Boolean): String {
    val out = StringBuilder(value.length + 16)
    for (c in value) when (c) {
        '&' -> out.append("&amp;")
        '<' -> out.append("&lt;")
        '>' -> out.append("&gt;")
        '\u00a0' -> out.append("&nbsp;")
        '"' -> if (attribute) out.append("&quot;") else out.append(c)
        else -> out.append(c)
    }
    return out.toString()
}

private fun String.replaceLoneSurrogates(): String {
    if (none { it.isSurrogate() }) return this
    val out = StringBuilder(length)
    var i = 0
    while (i < length) {
        val c = this[i]
        if (c.isHighSurrogate() && getOrNull(i + 1)?.isLowSurrogate() == true) { out.append(c).append(this[i + 1]); i += 2; continue }
        out.append(if (c.isSurrogate()) '\uFFFD' else c)
        i++
    }
    return out.toString()
}

private fun Char.isAsciiLetter() = this in 'a'..'z' || this in 'A'..'Z'
private fun Char.isAsciiDigit() = this in '0'..'9'
private fun Char.isAsciiLetterOrDigit() = isAsciiLetter() || isAsciiDigit()
private fun Char.isHexDigit() = isAsciiDigit() || this in 'a'..'f' || this in 'A'..'F'
