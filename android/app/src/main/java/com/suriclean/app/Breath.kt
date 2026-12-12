package com.suriclean.app

import android.app.ActivityManager
import android.app.usage.UsageEvents
import android.app.usage.UsageStatsManager
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * «Fiato corto» on Android (docs/RISORSE.md, section «Android»). Android does not let an app see the
 * CPU and memory of the others, so:
 * - with the «usage access» switch: the most used apps and those working in background lately;
 * - with Shizuku (optional): `dumpsys meminfo`, `ps` and `top` for memory and CPU, `am force-stop`.
 * The rules and the statistics are in BreathRules (pure, tested on the JVM).
 * Nothing stays running: Suri measures only while this page is open.
 */
data class BreathApp(
    val pkg: String,
    val label: String,
    /** Foreground time in the last 24 hours and in the last 7 days (ms). */
    val fgDay: Long = 0,
    val fgWeek: Long = 0,
    /** Foreground-service time in the last 24 hours (ms, Android 10+), its starts, and whether it is still on. */
    val bgDay: Long = 0,
    val bgStarts: Int = 0,
    val bgNow: Boolean = false,
    val lastUsed: Long = 0,
    /** With Shizuku: what was measured and the verdict of the rules. */
    val measure: BreathRules.Group? = null,
    val verdict: BreathRules.Verdict? = null,
) {
    val flagged: Boolean get() = verdict?.let { it.hot || it.heavy || it.growing } == true
}

data class BreathMem(val avail: Long, val total: Long, val low: Boolean) {
    /** 0 green, 1 yellow, 2 red. */
    val level: Int get() = BreathRules.pressure(avail, total, low)
}

data class BreathReport(
    val mem: BreathMem,
    val apps: List<BreathApp>,
    val usage: Boolean,
    /** CPU and memory came from Shizuku. */
    val measured: Boolean = false,
    val measureFailed: Boolean = false,
)

object Breath {
    private const val DAY = 86_400_000L
    private const val MAX_ROWS = 30
    /** The observation window of `top` (two frames, seconds). */
    const val WINDOW_SEC = 20   // docs/RISORSE.md: 20 s, like systemd-oomd

    fun memory(ctx: Context): BreathMem {
        val am = ctx.getSystemService(ActivityManager::class.java)
        val mi = ActivityManager.MemoryInfo()
        am.getMemoryInfo(mi)
        return BreathMem(mi.availMem, mi.totalMem, mi.lowMemory)
    }

    /** A user app: installed, not of the system (FLAG_SYSTEM), not SuriClean itself. */
    fun isUserApp(ctx: Context, pkg: String): Boolean {
        if (pkg == ctx.packageName) return false
        return try {
            @Suppress("DEPRECATION")
            val ai = ctx.packageManager.getApplicationInfo(pkg, 0)
            ai.flags and ApplicationInfo.FLAG_SYSTEM == 0
        } catch (e: Exception) { false }
    }

    @Suppress("DEPRECATION")
    fun label(ctx: Context, pkg: String): String = try {
        ctx.packageManager.getApplicationLabel(ctx.packageManager.getApplicationInfo(pkg, 0)).toString()
    } catch (e: Exception) { pkg }

    private class Use { var fgDay = 0L; var fgWeek = 0L; var bgDay = 0L; var bgStarts = 0; var bgNow = false; var lastUsed = 0L }

    /** Usage stats of the last 1 and 7 days, per package (needs the usage access). */
    @Suppress("DEPRECATION")   // MOVE_TO_FOREGROUND/BACKGROUND: same values as ACTIVITY_RESUMED/PAUSED, and they exist on Android 8
    private fun usage(ctx: Context): Map<String, Use> {
        val usm = ctx.getSystemService(UsageStatsManager::class.java) ?: return emptyMap()
        val now = System.currentTimeMillis()
        val out = HashMap<String, Use>()
        try {
            for ((pkg, s) in usm.queryAndAggregateUsageStats(now - 7 * DAY, now)) {
                val u = out.getOrPut(pkg) { Use() }
                u.fgWeek = s.totalTimeInForeground
                u.lastUsed = s.lastTimeUsed
            }
        } catch (e: Exception) { }
        // the last 24 hours exactly, from the events (the daily buckets may cover more)
        try {
            val ev = usm.queryEvents(now - DAY, now)
            val fgOpen = HashMap<String, Long>()
            val bgOpen = HashMap<String, Long>()
            val e = UsageEvents.Event()
            val fgsStart = if (Build.VERSION.SDK_INT >= 29) UsageEvents.Event.FOREGROUND_SERVICE_START else -1
            val fgsStop = if (Build.VERSION.SDK_INT >= 29) UsageEvents.Event.FOREGROUND_SERVICE_STOP else -1
            while (ev.hasNextEvent()) {
                ev.getNextEvent(e)
                val pkg = e.packageName ?: continue
                val key = pkg + "/" + (e.className ?: "")
                when (e.eventType) {
                    UsageEvents.Event.MOVE_TO_FOREGROUND -> fgOpen[key] = e.timeStamp
                    UsageEvents.Event.MOVE_TO_BACKGROUND -> {
                        val start = fgOpen.remove(key) ?: (now - DAY)
                        out.getOrPut(pkg) { Use() }.fgDay += (e.timeStamp - start).coerceAtLeast(0)
                    }
                    fgsStart -> {
                        bgOpen[key] = e.timeStamp
                        out.getOrPut(pkg) { Use() }.bgStarts++
                    }
                    fgsStop -> {
                        val start = bgOpen.remove(key) ?: (now - DAY)
                        out.getOrPut(pkg) { Use() }.bgDay += (e.timeStamp - start).coerceAtLeast(0)
                    }
                }
            }
            for ((key, start) in fgOpen) out.getOrPut(key.substringBefore('/')) { Use() }.fgDay += (now - start).coerceAtLeast(0)
            for ((key, start) in bgOpen) out.getOrPut(key.substringBefore('/')) { Use() }.let { it.bgDay += (now - start).coerceAtLeast(0); it.bgNow = true }
        } catch (e: Exception) { }
        return out
    }

    /** CPU and memory with Shizuku (about [WINDOW_SEC] seconds). Null if Shizuku did not answer. */
    private suspend fun measure(ctx: Context): List<BreathRules.Group>? = withContext(Dispatchers.IO) {
        coroutineScope {
            val topD = async {
                val fields = "PID,USER,%CPU,RES,ARGS"
                val r = ShizukuBridge.exec("top", "-b", "-n", "2", "-d", "$WINDOW_SEC", "-m", "400", "-o", fields)
                // an older toybox without -m: try again without it
                if (r == null || !r.second.contains("PID")) ShizukuBridge.exec("top", "-b", "-n", "2", "-d", "$WINDOW_SEC", "-o", fields) else r
            }
            val psD = async { ShizukuBridge.exec("ps", "-A", "-o", "PID,USER,TIME,ETIME,NAME") }
            val memD = async { ShizukuBridge.exec("dumpsys", "meminfo") }
            val top = topD.await()?.second
            val ps = psD.await()?.second
            val mem = memD.await()?.second
            if (top == null && ps == null && mem == null) return@coroutineScope null
            val cache = HashMap<String, Boolean>()
            BreathRules.aggregate(
                BreathRules.parsePs(ps ?: ""),
                BreathRules.parseTop(top ?: ""),
                BreathRules.parseMeminfo(mem ?: ""),
            ) { pkg -> cache.getOrPut(pkg) { isUserApp(ctx, pkg) } }
        }
    }

    /** Puts usage and measures together; flagged apps first, then the busiest. */
    private fun build(ctx: Context, use: Map<String, Use>, groups: List<BreathRules.Group>?, ramBytes: Long): List<BreathApp> {
        val verdicts = groups?.let { BreathRules.classify(it, ramBytes) } ?: emptyMap()
        val byPkg = groups?.associateBy { it.key } ?: emptyMap()
        val pkgs = LinkedHashSet<String>()
        use.filter { (_, u) -> u.fgDay > 0 || u.fgWeek > 0 || u.bgDay > 0 || u.bgStarts > 0 }.keys.forEach { pkgs += it }
        pkgs += byPkg.keys
        val cache = HashMap<String, Boolean>()
        val apps = pkgs.filter { p -> byPkg.containsKey(p) || cache.getOrPut(p) { isUserApp(ctx, p) } }.map { p ->
            val u = use[p]
            BreathApp(p, label(ctx, p), u?.fgDay ?: 0, u?.fgWeek ?: 0, u?.bgDay ?: 0, u?.bgStarts ?: 0, u?.bgNow == true, u?.lastUsed ?: 0,
                byPkg[p], verdicts[p])
        }
        return apps.sortedWith(
            compareByDescending<BreathApp> { it.flagged }
                .thenByDescending { it.bgNow }
                .thenByDescending { (it.measure?.cpuNow ?: 0.0) }
                .thenByDescending { it.fgDay + it.bgDay }
                .thenByDescending { it.fgWeek }
        ).take(MAX_ROWS)
    }

    suspend fun report(ctx: Context, withMeasure: Boolean): BreathReport {
        val mem = withContext(Dispatchers.IO) { memory(ctx) }
        val hasUsage = AppsInfo.hasUsageAccess(ctx)
        val use = if (hasUsage) withContext(Dispatchers.IO) { usage(ctx) } else emptyMap()
        val groups = if (withMeasure && ShizukuBridge.ready()) measure(ctx) else null
        val apps = withContext(Dispatchers.IO) { build(ctx, use, groups, mem.total) }
        return BreathReport(mem, apps, hasUsage, measured = groups != null, measureFailed = withMeasure && groups == null)
    }

    /** "3 h 20 min", "2 g 4 h"… */
    fun duration(ms: Long): String {
        val min = ms / 60_000
        return when {
            min < 1 -> L.t("and.breath.dur.less")
            min < 60 -> L.t("and.breath.dur.min", min)
            min < 24 * 60 -> L.t("and.breath.dur.hm", min / 60, min % 60)
            else -> L.t("and.breath.dur.dh", min / (24 * 60), (min / 60) % 24)
        }
    }

    fun pct(v: Double): String = String.format(L.locale, "%.0f", v)
}

// ───────── actions (on the view model) ─────────

fun AppVM.openBreath() {
    if (needsLegal) return
    showBreath = true
    loadBreath(ShizukuBridge.ready())
}

fun AppVM.closeBreath() { showBreath = false; breathReload = false }

/** Reads usage (fast) and, if asked and Shizuku is ready, measures CPU and memory (about 10 s). */
fun AppVM.loadBreath(withMeasure: Boolean) {
    if (breathMeasuring) return
    val ctx = getApplication<android.app.Application>()
    val measure = withMeasure && ShizukuBridge.ready()
    if (measure) breathMeasuring = true
    viewModelScope.launch {
        try {
            // first what is quick, keeping the previous measures on screen while new ones arrive
            val quick = Breath.report(ctx, false)
            val old = breath
            breath = if (old != null && old.measured) quick.copy(apps = mergeMeasures(quick.apps, old.apps), measured = true) else quick
            memLevel = quick.mem.level
            if (measure) {
                val r = Breath.report(ctx, true)
                breath = r
                memLevel = r.mem.level
                Chiptune.sfx(if (r.apps.any { it.verdict?.hot == true }) Sfx.ERROR else Sfx.COIN)
            }
        } finally { if (measure) breathMeasuring = false }
    }
}

private fun mergeMeasures(fresh: List<BreathApp>, old: List<BreathApp>): List<BreathApp> {
    val m = old.associateBy { it.pkg }
    return fresh.map { a -> m[a.pkg]?.let { o -> a.copy(measure = o.measure, verdict = o.verdict) } ?: a }
}

/** «Forza arresto»: with Shizuku `am force-stop`, otherwise the app's system page (the user presses the button there). */
fun AppVM.forceStop(app: BreathApp) {
    val ctx = getApplication<android.app.Application>()
    // the native side decides: never the system, never SuriClean
    if (!Breath.isUserApp(ctx, app.pkg)) { showToast(L.t("and.breath.stop.never")); return }
    if (!ShizukuBridge.ready()) { openBreathPage(app); return }
    viewModelScope.launch {
        val r = withContext(Dispatchers.IO) { ShizukuBridge.exec("am", "force-stop", app.pkg) }
        if (r != null && r.first == 0) {
            Chiptune.sfx(Sfx.COIN)
            showToast(L.t("and.breath.stop.done", app.label))
            breath = breath?.let { b -> b.copy(apps = b.apps.map { if (it.pkg == app.pkg) it.copy(bgNow = false, measure = null, verdict = null) else it }) }
        } else {
            Chiptune.sfx(Sfx.ERROR)
            showToast(L.t("and.breath.stop.fail", app.label))
        }
    }
}

/** The app's system page (Forza arresto, batteria). */
fun AppVM.openBreathPage(app: BreathApp) {
    val ctx = getApplication<android.app.Application>()
    if (!Breath.isUserApp(ctx, app.pkg)) { showToast(L.t("and.breath.stop.never")); return }
    breathReload = true
    // a system toast stays visible on top of the Settings app
    android.widget.Toast.makeText(ctx, L.t("and.breath.stop.hint", app.label), android.widget.Toast.LENGTH_LONG).show()
    pendingIntent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${app.pkg}"))
}

fun AppVM.askUsageForBreath() {
    breathReload = true
    pendingIntent = Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS)
}

// ───────── screen ─────────

@Composable
fun BreathScreen(vm: AppVM) {
    BackHandler { vm.closeBreath() }
    var confirm by remember { mutableStateOf<BreathApp?>(null) }
    val r = vm.breath
    LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(48.dp).background(Kawaii.orange.copy(alpha = 0.22f), RoundedCornerShape(16.dp)), contentAlignment = Alignment.Center) { KText("😮‍💨", 24.sp) }
                Column(Modifier.weight(1f).padding(horizontal = 10.dp)) {
                    KText(L.t("and.breath.title"), 20.sp)
                    KText(L.t("and.breath.subtitle"), 11.sp, bold = false, alpha = 0.6f)
                }
                Suri(if (vm.breathMeasuring) Act.DETECTIVE else Act.LOOKOUT, 74.dp)
            }
        }
        item { KText(L.t("and.breath.explain"), 11.5.sp, bold = false, alpha = 0.68f) }
        item { r?.let { MemoryCard(it.mem) } }
        if (!vm.hasUsage) item {
            Column(Modifier.fillMaxWidth().kawaiiCard(Kawaii.orange).padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                KText(L.t("and.breath.usage.need"), 12.sp, bold = false, alpha = 0.8f)
                BubblyButton(L.t("and.breath.usage.btn"), Kawaii.orange) { vm.askUsageForBreath() }
            }
        }
        item { ShizukuBox(vm) }
        if (vm.breathMeasuring) item {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                KText(L.t("and.breath.measuring", Breath.WINDOW_SEC), 12.sp, color = Kawaii.lilac.darker())
                StripedProgress(null, Kawaii.lilac, Modifier.fillMaxWidth().height(12.dp))
            }
        }
        if (r?.measureFailed == true && !vm.breathMeasuring) item { KText(L.t("and.breath.measureFail"), 11.5.sp, color = Kawaii.coral.darker()) }
        item {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    KText(L.t("and.breath.list"), 17.sp)
                    KText(L.t("and.breath.listNote"), 10.5.sp, bold = false, alpha = 0.55f)
                }
                BubblyButton("🔄", Kawaii.sky, enabled = !vm.breathMeasuring) { vm.loadBreath(ShizukuBridge.ready()) }
            }
        }
        if (r != null && r.apps.any { it.flagged || it.bgNow }) item { KText(L.t("and.breath.legend"), 10.5.sp, bold = false, alpha = 0.6f) }
        when {
            r == null -> item { StripedProgress(null, Kawaii.orange, Modifier.fillMaxWidth().height(12.dp)) }
            r.apps.isEmpty() -> item {
                Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                    Suri(Act.CELEBRATING, 120.dp)
                    KText(if (r.usage || r.measured) L.t("and.breath.empty") else L.t("and.breath.emptyNoAccess"), 14.sp, modifier = Modifier.padding(8.dp))
                }
            }
            else -> items(r.apps, key = { it.pkg }) { a -> BreathRow(vm, a) { confirm = a } }
        }
    }
    confirm?.let { a ->
        ConfirmDialog(L.t("and.breath.stop.askTitle", a.label),
            if (ShizukuBridge.ready()) L.t("and.breath.stop.askShizuku") else L.t("and.breath.stop.askGuided"),
            L.t("and.breath.stop.askOk"), onDismiss = { confirm = null }) { confirm = null; vm.forceStop(a) }
    }
}

@Composable
private fun MemoryCard(m: BreathMem) {
    val color = when (m.level) { 2 -> Kawaii.coral; 1 -> Kawaii.lemon; else -> Kawaii.mint }
    val used = (m.total - m.avail).coerceAtLeast(0)
    Column(Modifier.fillMaxWidth().kawaiiCard(color).padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        KText(L.t("and.breath.mem.title"), 13.sp, alpha = 0.7f)
        KText(when (m.level) { 2 -> L.t("and.breath.mem.bad"); 1 -> L.t("and.breath.mem.warn"); else -> L.t("and.breath.mem.ok") }, 16.sp, color = color.darker())
        SizeBar(if (m.total > 0) used.toFloat() / m.total else 0f, color, Modifier.fillMaxWidth().height(10.dp))
        KText(L.t("and.breath.mem.free", Fs.bytes(m.avail), Fs.bytes(m.total)), 11.sp, bold = false, alpha = 0.65f)
    }
}

@Composable
private fun ShizukuBox(vm: AppVM) {
    Column(Modifier.fillMaxWidth().kawaiiCard(Kawaii.lilac, 18.dp).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (vm.shizuku == 3) {
            KText(L.t("and.breath.shizuku.on"), 11.5.sp, bold = false, alpha = 0.75f)
            BubblyButton(L.t("and.breath.measure"), Kawaii.lilac, enabled = !vm.breathMeasuring) { vm.loadBreath(true) }
        } else {
            KText(L.t("and.breath.shizuku.off"), 11.5.sp, bold = false, alpha = 0.75f)
            when (vm.shizuku) {
                2 -> BubblyButton(L.t("and.shizuku.btnGrant"), Kawaii.lilac) { vm.shizukuAction() }
                1 -> BubblyButton(L.t("and.shizuku.btnOpen"), Kawaii.lilac) { vm.shizukuAction() }
            }
        }
    }
}

@Composable
private fun BreathRow(vm: AppVM, a: BreathApp, askStop: () -> Unit) {
    val v = a.verdict
    val g = a.measure
    Column(Modifier.fillMaxWidth()
        .background(if (a.flagged) Kawaii.coral.copy(alpha = 0.12f) else Color.White.copy(alpha = 0.85f), RoundedCornerShape(16.dp))
        .padding(horizontal = 12.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.padding(end = 8.dp).size(34.dp), contentAlignment = Alignment.Center) { AppIcon(a.pkg) }
            Column(Modifier.weight(1f)) {
                KText(a.label, 13.5.sp, maxLines = 1)
                val tags = buildList {
                    if (v?.hot == true) add(L.t("and.breath.tag.hot") to Kawaii.coral)
                    if (v?.heavy == true) add(L.t("and.breath.tag.heavy") to Kawaii.orange)
                    if (v?.growing == true) add(L.t("and.breath.tag.growing") to Kawaii.pink)
                    if (a.bgNow) add(L.t("and.breath.tag.bg") to Kawaii.lilac)
                    if (a.fgDay >= 3_600_000L) add(L.t("and.breath.tag.used") to Kawaii.sky)
                }
                if (tags.isNotEmpty()) Row(Modifier.horizontalScroll(rememberScrollState()).padding(vertical = 2.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    tags.forEach { (t, c) -> Pill(t, c) }
                }
            }
        }
        if (a.fgDay > 0 || a.fgWeek > 0) KText(L.t("and.breath.used", Breath.duration(a.fgDay), Breath.duration(a.fgWeek)), 10.5.sp, bold = false, alpha = 0.65f)
        else if (vm.hasUsage) KText(L.t("and.breath.notUsed"), 10.5.sp, bold = false, alpha = 0.65f)
        if (a.bgDay > 0 || a.bgStarts > 0) KText(L.tp("and.breath.bg", a.bgStarts, Breath.duration(a.bgDay), a.bgStarts), 10.5.sp, bold = false, alpha = 0.65f)
        if (g != null) {
            val age = g.ageSec
            val life = g.cpuLife
            if (age != null && life != null) KText(L.t("and.breath.life", Breath.duration(age * 1000), Breath.pct(life)), 10.5.sp, bold = false, alpha = 0.75f)
            KText(L.t("and.breath.now", Breath.pct(g.cpuNow), Fs.bytes(g.memBytes)), 10.5.sp, bold = false, alpha = 0.75f)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.padding(top = 4.dp)) {
            if (vm.shizuku == 3) {
                BubblyButton(L.t("and.breath.stopBtn"), Kawaii.coral, enabled = !vm.breathMeasuring) { askStop() }
                BubblyButton(L.t("and.breath.page"), Kawaii.sky) { vm.openBreathPage(a) }
            } else BubblyButton(L.t("and.breath.stopBtn"), Kawaii.coral) { vm.openBreathPage(a) }
        }
    }
}
