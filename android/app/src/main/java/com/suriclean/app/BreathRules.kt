package com.suriclean.app

import kotlin.math.abs
import kotlin.math.log10
import kotlin.math.max

/**
 * «Fiato corto» (docs/RISORSE.md): the statistics and the rules, with no Android in sight, so the
 * JVM unit tests can run them. The Android side (Breath.kt) only collects the numbers.
 */
object BreathRules {
    /** Iglewicz and Hoaglin's limit for outliers on the robust z. */
    const val Z_LIMIT = 3.5
    /** 1.4826 · MAD estimates the standard deviation of normal data. */
    const val MAD_SCALE = 1.4826
    /** Smallest MAD for CPU (% of a core) and for memory (log10 of bytes). */
    const val MAD_MIN_CPU = 0.5
    const val MAD_MIN_LOGMEM = 0.05

    /** One app (all its processes summed). Null when the phone did not tell us. */
    data class Group(
        val key: String,
        /** W: CPU now, % of one core, over the observation window. */
        val cpuNow: Double,
        /** L: CPU over its life, % of one core (CPU time / age). */
        val cpuLife: Double?,
        /** E: age in seconds (oldest process of the group). */
        val ageSec: Long?,
        /** M: memory in bytes (PSS). */
        val memBytes: Long,
        /** G: memory growth in bytes during the window. */
        val growthBytes: Long = 0,
    )

    data class Verdict(
        val hot: Boolean,       // 🔥 Brucia CPU
        val heavy: Boolean,     // 🐘 Mangia memoria
        val growing: Boolean,   // 📈 Cresce
        val zNow: Double,
        val zLife: Double,
        val zMem: Double,
    )

    fun median(xs: List<Double>): Double {
        if (xs.isEmpty()) return 0.0
        val s = xs.sorted()
        val n = s.size
        return if (n % 2 == 1) s[n / 2] else (s[n / 2 - 1] + s[n / 2]) / 2.0
    }

    /** Median absolute deviation around [med]. */
    fun mad(xs: List<Double>, med: Double = median(xs)): Double = median(xs.map { abs(it - med) })

    fun robustZ(x: Double, med: Double, mad: Double, minMad: Double): Double =
        (x - med) / (MAD_SCALE * max(mad, minMad))

    private fun log10Mem(b: Long): Double = log10(max(b, 1L).toDouble())

    /**
     * The rules of docs/RISORSE.md §4 on the user's apps (system ones must be left out by the caller).
     * [ramBytes] is the phone's total RAM.
     */
    fun classify(groups: List<Group>, ramBytes: Long): Map<String, Verdict> {
        val now = groups.map { it.cpuNow }
        val life = groups.mapNotNull { it.cpuLife }
        val mem = groups.filter { it.memBytes > 0 }.map { log10Mem(it.memBytes) }
        val mNow = median(now); val dNow = mad(now, mNow)
        val mLife = median(life); val dLife = mad(life, mLife)
        val mMem = median(mem); val dMem = mad(mem, mMem)
        val ram = ramBytes.coerceAtLeast(1).toDouble()
        return groups.associate { g ->
            val zNow = robustZ(g.cpuNow, mNow, dNow, MAD_MIN_CPU)
            val zLife = g.cpuLife?.let { robustZ(it, mLife, dLife, MAD_MIN_CPU) } ?: 0.0
            val zMem = if (g.memBytes > 0 && mem.isNotEmpty()) robustZ(log10Mem(g.memBytes), mMem, dMem, MAD_MIN_LOGMEM) else 0.0
            val l = g.cpuLife ?: 0.0
            val e = g.ageSec ?: 0L
            val known = g.cpuLife != null && g.ageSec != null
            val hot = (known && g.cpuNow >= 60.0 && l >= 20.0 && e >= 120) ||
                (known && l >= 50.0 && e >= 600) ||
                (g.cpuLife != null && zNow >= Z_LIMIT && zLife >= Z_LIMIT && g.cpuNow >= 30.0)
            val heavy = g.memBytes >= 0.10 * ram || (zMem >= Z_LIMIT && g.memBytes >= 0.05 * ram)
            val growing = g.growthBytes > 0 && g.growthBytes >= 0.05 * g.memBytes && g.growthBytes >= 50L * 1_000_000
            g.key to Verdict(hot, heavy, growing, zNow, zLife, zMem)
        }
    }

    /** Memory pressure from ActivityManager: 0 green, 1 yellow (< 20 % available), 2 red (< 10 % or lowMemory). */
    fun pressure(availBytes: Long, totalBytes: Long, lowMemory: Boolean): Int {
        if (totalBytes <= 0) return 0
        val f = availBytes.toDouble() / totalBytes
        return when {
            lowMemory || f < 0.10 -> 2
            f < 0.20 -> 1
            else -> 0
        }
    }

    // ───────── parsers of the shell output (Shizuku) ─────────

    /** "[[dd-]hh:]mm:ss" (toybox ps TIME and ETIME) in seconds. */
    fun parseClock(s: String): Long? {
        val t = s.trim()
        if (t.isEmpty()) return null
        val days = if ('-' in t) t.substringBefore('-').toLongOrNull() ?: return null else 0L
        val parts = t.substringAfter('-').split(':')
        if (parts.isEmpty() || parts.size > 3) return null
        var sec = 0L
        for (p in parts) sec = sec * 60 + (p.substringBefore('.').toLongOrNull() ?: return null)
        return days * 86_400 + sec
    }

    /** "123M", "1.5G", "800K", "4096" (KB) → bytes. */
    fun parseSize(s: String): Long? {
        val t = s.trim()
        if (t.isEmpty()) return null
        val mult = when (t.last().uppercaseChar()) {
            'K' -> 1024.0; 'M' -> 1024.0 * 1024; 'G' -> 1024.0 * 1024 * 1024; 'T' -> 1024.0 * 1024 * 1024 * 1024
            else -> null
        }
        val num = (if (mult != null) t.dropLast(1) else t).toDoubleOrNull() ?: return null
        return (num * (mult ?: 1024.0)).toLong()
    }

    data class Ps(val pid: Int, val user: String, val cpuSec: Long, val ageSec: Long, val name: String)

    /** Output of `ps -A -o PID,USER,TIME,ETIME,NAME`. */
    fun parsePs(out: String): Map<Int, Ps> {
        val m = HashMap<Int, Ps>()
        for (line in out.lineSequence()) {
            val f = line.trim().split(Regex("\\s+"), limit = 5)
            if (f.size < 5) continue
            val pid = f[0].toIntOrNull() ?: continue
            val cpu = parseClock(f[2]) ?: continue
            val age = parseClock(f[3]) ?: continue
            m[pid] = Ps(pid, f[1], cpu, age, f[4].trim())
        }
        return m
    }

    data class Top(val pid: Int, val cpu: Double, val resBytes: Long, val name: String)

    /** Frames of `top -b -n 2 -d 10 -o PID,USER,%CPU,RES,ARGS` (each frame: pid → row). */
    fun parseTop(out: String): List<Map<Int, Top>> {
        val frames = ArrayList<Map<Int, Top>>()
        var cur: HashMap<Int, Top>? = null
        for (raw in out.lineSequence()) {
            val line = raw.trim()
            if (line.isEmpty()) continue
            val f = line.split(Regex("\\s+"), limit = 5)
            // toybox marks the sort column with brackets: "PID USER [%CPU] RES ARGS"
            if (f.firstOrNull() == "PID" && line.contains("%CPU")) {
                cur?.let { frames.add(it) }
                cur = HashMap()
                continue
            }
            val c = cur ?: continue
            if (f.size < 5) continue
            val pid = f[0].toIntOrNull() ?: continue
            val cpu = f[2].trimEnd('%').toDoubleOrNull() ?: continue
            val res = parseSize(f[3]) ?: 0L
            c[pid] = Top(pid, cpu, res, f[4].trim())
        }
        cur?.let { frames.add(it) }
        return frames
    }

    private val MEMINFO_ROW = Regex("^\\s*([\\d,.]+)K: (\\S+) \\(pid (\\d+)")

    /** The «Total PSS by process» section of `dumpsys meminfo`: pid → (process name, bytes). */
    fun parseMeminfo(out: String): Map<Int, Pair<String, Long>> {
        val m = HashMap<Int, Pair<String, Long>>()
        var inside = false
        for (line in out.lineSequence()) {
            if (line.trim().startsWith("Total PSS by process")) { inside = true; continue }
            if (!inside) continue
            if (line.isBlank()) { if (m.isNotEmpty()) break else continue }
            val r = MEMINFO_ROW.find(line) ?: continue
            val kb = r.groupValues[1].replace(",", "").replace(".", "").toLongOrNull() ?: continue
            val pid = r.groupValues[3].toIntOrNull() ?: continue
            m[pid] = r.groupValues[2] to kb * 1024
        }
        return m
    }

    /** "com.foo:remote" → "com.foo". */
    fun packageOf(processName: String): String = processName.trim().substringBefore(':').substringBefore(' ')

    /**
     * Sums every process of the same app. [keep] says whether a package is a user app (not of the
     * system, not SuriClean). The window CPU comes from top's last frame; growth from RES between frames.
     */
    fun aggregate(ps: Map<Int, Ps>, top: List<Map<Int, Top>>, pss: Map<Int, Pair<String, Long>>, keep: (String) -> Boolean): List<Group> {
        val last = top.lastOrNull() ?: emptyMap()
        val first = if (top.size >= 2) top.first() else emptyMap()
        val pids = ps.keys + last.keys + pss.keys
        class Acc { var now = 0.0; var cpuSec = 0L; var age: Long? = null; var mem = 0L; var grow = 0L; var lifeKnown = false }
        val acc = LinkedHashMap<String, Acc>()
        for (pid in pids) {
            val name = ps[pid]?.name ?: last[pid]?.name ?: pss[pid]?.first ?: continue
            val pkg = packageOf(name)
            if (pkg.isEmpty() || !keep(pkg)) continue
            val a = acc.getOrPut(pkg) { Acc() }
            last[pid]?.let { a.now += it.cpu }
            ps[pid]?.let { p ->
                a.cpuSec += p.cpuSec
                a.lifeKnown = true
                a.age = max(a.age ?: 0L, p.ageSec)
            }
            val mem = pss[pid]?.second ?: last[pid]?.resBytes ?: 0L
            a.mem += mem
            val r0 = first[pid]?.resBytes
            val r1 = last[pid]?.resBytes
            if (r0 != null && r1 != null) a.grow += r1 - r0
        }
        return acc.map { (pkg, a) ->
            val age = a.age
            val life = if (a.lifeKnown && age != null && age > 0) 100.0 * a.cpuSec / age else null
            Group(pkg, a.now, life, age, a.mem, a.grow.coerceAtLeast(0))
        }
    }
}
