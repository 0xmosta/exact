import groovy.json.JsonSlurper
import java.net.URI

pluginManagement {
    repositories { google(); mavenCentral(); gradlePluginPortal() }
}

data class ScopedMavenRepo(val url: String, val groups: List<String>)

fun parseScopedMavenRepositories(): List<ScopedMavenRepo> {
    val raw = providers.gradleProperty("mavenRepositories").orNull?.trim().orEmpty()
    if (raw.isEmpty()) return emptyList()
    val hasMaven = providers.gradleProperty("maven").orNull?.split(',')?.any { it.isNotEmpty() } == true
    if (!hasMaven) {
        throw GradleException("mavenRepositories requires at least one pinned coordinate in -Pmaven (LLP 1133.001 D9)")
    }
    val reserved = listOf(
        "dev.exact",
        "androidx",
        "com.android",
        "com.google.android",
        "org.jetbrains.kotlin",
        "org.jetbrains.kotlinx",
        "junit",
        "org.robolectric",
    )
    val groupPattern = Regex("^[A-Za-z0-9_]+(?:\\.[A-Za-z0-9_-]+)+(?:\\.\\*)?$")
    fun overlaps(a: String, b: String): Boolean {
        val aWild = a.endsWith(".*")
        val bWild = b.endsWith(".*")
        val aPre = if (aWild) a.removeSuffix(".*") else a
        val bPre = if (bWild) b.removeSuffix(".*") else b
        return aPre == bPre || (aWild && bPre.startsWith("$aPre.")) || (bWild && aPre.startsWith("$bPre."))
    }
    val parsed = JsonSlurper().parseText(raw) as? List<*>
        ?: throw GradleException("mavenRepositories must be a JSON array of {url, groups} objects")
    val merged = linkedMapOf<String, MutableSet<String>>()
    val claims = mutableListOf<Pair<String, String>>()
    for (item in parsed) {
        val obj = item as? Map<*, *> ?: throw GradleException("mavenRepositories entries must be objects with url and groups")
        if (obj.keys.map { it.toString() }.toSet() != setOf("url", "groups")) {
            throw GradleException("mavenRepositories entries must contain only url and groups")
        }
        val urlRaw = obj["url"] as? String ?: throw GradleException("mavenRepositories url must be a string")
        if (urlRaw.isEmpty() || urlRaw.any { it <= ' ' || it == '\u007f' } || '?' in urlRaw || '#' in urlRaw) {
            throw GradleException("mavenRepositories url \"$urlRaw\" must be an https:// URL without whitespace, query or fragment")
        }
        val uri = try { URI(urlRaw) } catch (e: Exception) {
            throw GradleException("mavenRepositories url \"$urlRaw\" is not a valid URI", e)
        }
        val afterScheme = if (urlRaw.startsWith("https://", ignoreCase = true)) urlRaw.substring(8) else ""
        if (uri.scheme?.lowercase() != "https" || uri.host.isNullOrEmpty() || uri.rawUserInfo != null ||
            uri.rawQuery != null || uri.rawFragment != null || afterScheme.substringBefore('/').contains('@')
        ) {
            throw GradleException("mavenRepositories url \"$urlRaw\" must be https:// with a host and no credentials, query or fragment")
        }
        val canonical = uri.toString().trimEnd('/')
        val groups = (obj["groups"] as? List<*>)?.map {
            it as? String ?: throw GradleException("mavenRepositories groups must contain strings")
        } ?: throw GradleException("mavenRepositories groups must be a non-empty array")
        if (groups.isEmpty()) throw GradleException("mavenRepositories groups for $canonical must be non-empty")
        val bucket = merged.getOrPut(canonical) { linkedSetOf() }
        for (spec in groups) {
            if (!groupPattern.matches(spec)) {
                throw GradleException("mavenRepositories group \"$spec\" must be an exact group or subgroup prefix with at least two segments")
            }
            val conflict = reserved.firstOrNull { overlaps(spec, "$it.*") }
            if (conflict != null) {
                throw GradleException("mavenRepositories group \"$spec\" overlaps reserved group \"$conflict\"")
            }
            for ((prevUrl, prevSpec) in claims) {
                if (prevUrl != canonical && overlaps(prevSpec, spec)) {
                    throw GradleException("mavenRepositories group \"$spec\" ($canonical) overlaps \"$prevSpec\" ($prevUrl)")
                }
            }
            claims.add(canonical to spec)
            bucket.add(spec)
        }
    }
    return merged.map { (url, groups) -> ScopedMavenRepo(url, groups.toList()) }
}

val extraMavenRepositories = parseScopedMavenRepositories()

dependencyResolutionManagement {
    // CI init scripts may add project repositories. Keep this list authoritative (LLP 1030.003 D8, LLP 1133.001 D9).
    repositoriesMode.set(RepositoriesMode.PREFER_SETTINGS)
    repositories {
        google()
        mavenCentral()
        for (repo in extraMavenRepositories) {
            maven {
                url = uri(repo.url)
                mavenContent { releasesOnly() }
                content {
                    for (spec in repo.groups) {
                        if (spec.endsWith(".*")) {
                            includeGroupAndSubgroups(spec.removeSuffix(".*"))
                        } else {
                            includeGroup(spec)
                        }
                    }
                }
            }
        }
    }
}
rootProject.name = "exact-android"
// The reader (a library), and the shell that packages one app with it: `-Papp=<name>` names the app (app/build.gradle.kts).
include(":canvas")
// The `video` element's player, Media3's ExoPlayer: linked only into an APK whose plan has a `video` or an `audio`, and
// every development build (LLP 1042.001 D2).
include(":video")
// Home-screen widgets (LLP 1126.003): linked only into an APK whose app.json declares a widget Android draws.
include(":widgets")
// The Material reference of LLP 1115.001.001: Compose Material 3 drawn on the JVM, in no app.
include(":reference")
if (providers.gradleProperty("app").isPresent) include(":app")
