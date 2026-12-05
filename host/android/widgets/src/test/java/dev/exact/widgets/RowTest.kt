package dev.exact.widgets

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class RowTest {
    @Test
    fun a_row_reads_its_titles_preview_and_parameters_and_defaults_each_parameter() {
        val row = Row.parse(JSONObject("""
            {"kind":"next-trains","title":"Next Trains","description":"Departures.","preview":{"station":"Mountain View"},
             "requiresSecrets":true,"defaultWidthDp":250,"defaultHeightDp":110,
             "configuration":{"parameters":[
               {"name":"rows","type":"enum","title":"Departures","default":"two",
                "values":[{"value":"one","title":"1"},{"value":"two"}]},
               {"name":"book","type":"entity","title":"Book","entity":"book","entityTitle":"Book"}
             ]}}
        """))
        assertEquals("Next Trains", row.title)
        assertEquals("Mountain View", JSONObject(row.preview).getString("station"))
        assertTrue(row.requiresSecrets)
        assertEquals(250f, row.defaultWidthDp, 0.01f)
        assertEquals(110f, row.defaultHeightDp, 0.01f)
        assertEquals(2, row.parameters.size)
        val enumParam = row.parameters[0] as Row.Parameter.Enum
        assertEquals(listOf("one" to "1", "two" to "two"), enumParam.values)
        val entityParam = row.parameters[1] as Row.Parameter.Entity
        assertEquals("book", entityParam.entity)
        assertEquals("Book", entityParam.entityTitle)

        val defaults = row.defaults()
        assertEquals("two", defaults.getString("rows"))
        assertTrue(defaults.isNull("book"))
        // Sorted keys: "book" precedes "rows".
        assertEquals("""{"book":null,"rows":"two"}""", row.canonicalize(null))
    }

    @Test
    fun canonicalize_drops_unknown_keys_resets_removed_enums_and_preserves_unknown_entity_ids() {
        val row = Row.parse(JSONObject("""
            {"kind":"shelf","configuration":{"parameters":[
              {"name":"layout","type":"enum","title":"Layout","default":"compact",
               "values":[{"value":"compact","title":"Compact"},{"value":"full","title":"Full"}]},
              {"name":"book","type":"entity","title":"Book","entity":"book","entityTitle":"Book"}
            ]}}
        """))
        val saved = JSONObject("""{"layout":"removed","book":"saved-after-signout","obsolete":"x"}""")
        assertEquals("""{"book":"saved-after-signout","layout":"compact"}""", row.canonicalize(saved))
    }

    @Test
    fun canonicalize_clears_child_entity_moved_to_another_parent_and_keeps_unlisted_or_global_entries() {
        val row = Row.parse(JSONObject("""
            {"kind":"progress","configuration":{"parameters":[
              {"name":"shelf","type":"entity","title":"Shelf","entity":"shelf","entityTitle":"Shelf"},
              {"name":"book","type":"entity","title":"Book","entity":"book","entityTitle":"Book","within":"shelf"}
            ]}}
        """))
        val published = mapOf(
            "shelf" to listOf(
                ContentEntities.Entry("s1", "Sci-Fi", ""),
                ContentEntities.Entry("s2", "History", ""),
            ),
            "book" to listOf(
                ContentEntities.Entry("b1", "Dune", "", within = listOf("s2")),
                ContentEntities.Entry("b-global", "Notes", "", within = null),
                ContentEntities.Entry("b-none", "Orphan", "", within = emptyList()),
            ),
        )
        // b1 moved from s1 to s2 -> canonicalize clears book to null.
        assertEquals(
            """{"book":null,"shelf":"s1"}""",
            row.canonicalize(JSONObject("""{"shelf":"s1","book":"b1"}"""), published),
        )
        // b-global has within == null (belongs to every parent) -> kept under s1.
        assertEquals(
            """{"book":"b-global","shelf":"s1"}""",
            row.canonicalize(JSONObject("""{"shelf":"s1","book":"b-global"}"""), published),
        )
        // b-none has within == [] (belongs to no parent) -> cleared under s1, kept when no shelf chosen.
        assertEquals(
            """{"book":null,"shelf":"s1"}""",
            row.canonicalize(JSONObject("""{"shelf":"s1","book":"b-none"}"""), published),
        )
        assertEquals(
            """{"book":"b-none","shelf":null}""",
            row.canonicalize(JSONObject("""{"shelf":null,"book":"b-none"}"""), published),
        )
        // Saved child absent from published index (e.g. across sign-out) is still preserved.
        assertEquals(
            """{"book":"b-signed-out","shelf":"s1"}""",
            row.canonicalize(JSONObject("""{"shelf":"s1","book":"b-signed-out"}"""), published),
        )
    }

    @Test
    fun a_bare_row_takes_its_kind_as_its_title_and_has_no_parameters() {
        val row = Row.parse(JSONObject("""{"kind":"library"}"""))
        assertEquals("library", row.title)
        assertEquals("{}", row.preview)
        assertFalse(row.requiresSecrets)
        assertEquals(0, row.parameters.size)
        assertEquals("{}", row.defaults().toString())
        assertNull(row.canonicalize(JSONObject("""{"x":1}""")))
    }

    @Test
    fun content_entities_read_published_entries_in_order_and_filter_title_and_description() {
        val context = RuntimeEnvironment.getApplication()
        val file = File(context.filesDir, "exact-content-index.json")
        try {
            file.writeText("""{"entries":[
                {"kind":"book","id":"b1","title":"Dune","description":"Frank Herbert","url":"/books/b1"},
                {"kind":"author","id":"a1","title":"Ursula","description":"Le Guin","url":"/authors/a1"},
                {"kind":"book","id":"b2","title":"Left Hand of Darkness","description":"Sci-fi classic","url":"/books/b2"}
            ]}""")
            val books = ContentEntities.read(context, "book")
            assertEquals(listOf("b1", "b2"), books.map { it.id })
            assertEquals(listOf("b1"), ContentEntities.filter(books, "herbert").map { it.id })
            assertEquals(listOf("b2"), ContentEntities.filter(books, "darkness").map { it.id })
            assertEquals(listOf("b1", "b2"), ContentEntities.filter(books, "  ").map { it.id })
        } finally {
            file.delete()
        }
    }

    @Test
    fun content_entities_enforces_ten_mib_stream_cap_and_rejects_symlink() {
        val context = RuntimeEnvironment.getApplication()
        val file = File(context.filesDir, "exact-content-index.json")
        val external = File(context.cacheDir, "external-index.json")
        try {
            file.delete()
            assertEquals("absent content index returns valid empty map", emptyMap<String, List<ContentEntities.Entry>>(), ContentEntities.readAll(context))

            external.writeText("""{"entries":[{"kind":"book","id":"b1","title":"Leak"}]}""")
            java.nio.file.Files.createSymbolicLink(file.toPath(), external.toPath())
            assertNull("symlinked content index must return null (fail-closed)", ContentEntities.readAll(context))

            file.delete()
            // Write slightly over 10 MiB containing a valid entry to prove the bounded reader rejects oversized files.
            file.outputStream().use { out ->
                val chunk = ByteArray(1024 * 1024) { ' '.code.toByte() }
                out.write("""{"entries":[{"kind":"book","id":"b1","title":"Oversize"}]""".toByteArray())
                repeat(10) { out.write(chunk) }
                out.write("}".toByteArray())
            }
            assertNull("over-10-MiB content index must return null (fail-closed)", ContentEntities.readAll(context))

            file.writeText("{not valid json")
            assertNull("malformed content index must return null (fail-closed)", ContentEntities.readAll(context))

            // Malformed `within` metadata (non-array, non-string element, or empty element) fails closed.
            for (bad in listOf(
                """{"entries":[{"kind":"book","id":"b1","title":"Bad","within":"shelf-a"}]}""",
                """{"entries":[{"kind":"book","id":"b1","title":"Bad","within":[123]}]}""",
                """{"entries":[{"kind":"book","id":"b1","title":"Bad","within":[""]}]}""",
                """{"entries":[{"kind":"book","id":"b1","title":"Bad","within":[null]}]}""",
            )) {
                file.writeText(bad)
                assertNull("malformed within metadata must reject index: $bad", ContentEntities.readAll(context))
            }
            // Valid array of nonempty strings and explicit null/absent within remain accepted.
            file.writeText("""{"entries":[{"kind":"book","id":"b1","title":"Scoped","within":["shelf-a"]},{"kind":"book","id":"b2","title":"Open","within":null}]}""")
            val parsed = ContentEntities.readAll(context)!!
            assertEquals(listOf("shelf-a"), parsed["book"]!![0].within)
            assertNull(parsed["book"]!![1].within)

            // JSON null for description (option<string> none) becomes empty string (never "null"),
            // and null kind/id/title entries are skipped rather than bucketed under "null".
            file.writeText(
                """{"entries":[
                    {"kind":"shelf","id":"s1","title":"Reading","description":null},
                    {"kind":null,"id":"u1","title":"Untyped","description":null},
                    {"kind":"shelf","id":null,"title":"MissingId","description":"ignored"}
                ]}""",
            )
            val nullParsed = ContentEntities.readAll(context)!!
            assertEquals(setOf("shelf"), nullParsed.keys)
            assertEquals(1, nullParsed["shelf"]!!.size)
            assertEquals("", nullParsed["shelf"]!![0].description)
            assertTrue("searching 'null' must not match description=null entries", ContentEntities.filter(nullParsed["shelf"]!!, "null").isEmpty())
        } finally {
            file.delete()
            external.delete()
        }
    }
}
