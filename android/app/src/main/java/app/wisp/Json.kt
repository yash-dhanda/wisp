package app.wisp

/** Just enough JSON for shared profiles and cookie files. Plain Kotlin (org.json is a stub in unit tests). */
object Json {
    /** Maps, lists, strings; anything else is written as its text in quotes. */
    fun write(v: Any?, out: StringBuilder = StringBuilder()): StringBuilder = when (v) {
        is Map<*, *> -> { out.append('{'); v.entries.forEachIndexed { i, (k, x) -> if (i > 0) out.append(','); quote(k.toString(), out).append(':'); write(x, out) }; out.append('}') }
        is List<*> -> { out.append('['); v.forEachIndexed { i, x -> if (i > 0) out.append(','); write(x, out) }; out.append(']') }
        else -> quote(v?.toString().orEmpty(), out)
    }

    /** Also safe inside a script: no line separators that older engines refuse in a string, and no `</`. */
    fun quote(s: String, out: StringBuilder = StringBuilder()): StringBuilder {
        out.append('"')
        for (c in s) when {
            c == '"' || c == '\\' -> out.append('\\').append(c)
            c == '\n' -> out.append("\\n")
            c < ' ' || c == '\u2028' || c == '\u2029' || c == '<' || c.isSurrogate() -> out.append("\\u").append("%04x".format(c.code))
            else -> out.append(c)
        }
        return out.append('"')
    }

    /** Maps, lists, strings, doubles, booleans or null. Throws IllegalArgumentException for text that is not JSON. */
    fun read(text: String): Any? {
        val r = Reader(text)
        val v = r.value(0)
        r.space()
        require(r.i == text.length) { "text after the JSON" }
        return v
    }

    private class Reader(val s: String) {
        var i = 0
        fun space() { while (i < s.length && s[i] in " \t\r\n") i++ }
        private fun eat(c: Char): Boolean { space(); return (i < s.length && s[i] == c).also { if (it) i++ } }
        private fun need(c: Char) = require(eat(c)) { "expected $c at $i" }

        fun value(depth: Int): Any? {
            require(depth < 32) { "nested too deep" }
            space()
            require(i < s.length) { "cut short" }
            return when (s[i]) {
                '{' -> { i++; val m = LinkedHashMap<String, Any?>(); if (!eat('}')) while (true) { space(); val k = string(); need(':'); m[k] = value(depth + 1); if (eat('}')) break; need(',') }; m }
                '[' -> { i++; val l = ArrayList<Any?>(); if (!eat(']')) while (true) { l.add(value(depth + 1)); if (eat(']')) break; need(',') }; l }
                '"' -> string()
                else -> {
                    val from = i
                    while (i < s.length && s[i] !in ",]} \t\r\n") i++
                    when (val w = s.substring(from, i)) { "true" -> true; "false" -> false; "null" -> null; else -> requireNotNull(w.toDoubleOrNull()) { "not JSON at $from" } }
                }
            }
        }

        private fun string(): String {
            require(i < s.length && s[i] == '"') { "expected a string at $i" }
            val b = StringBuilder()
            i++
            while (true) {
                require(i < s.length) { "cut short" }
                val c = s[i++]
                if (c == '"') return b.toString()
                if (c != '\\') { b.append(c); continue }
                require(i < s.length) { "cut short" }
                when (val e = s[i++]) {
                    'n' -> b.append('\n'); 't' -> b.append('\t'); 'r' -> b.append('\r'); 'b' -> b.append('\b'); 'f' -> b.append('\u000c')
                    'u' -> { require(i + 4 <= s.length) { "cut short" }; b.append(s.substring(i, i + 4).toInt(16).toChar()); i += 4 }
                    '"', '\\', '/' -> b.append(e)
                    else -> throw IllegalArgumentException("bad escape at $i")
                }
            }
        }
    }
}
