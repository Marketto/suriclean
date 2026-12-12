package com.suriclean.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The rules of «Fiato corto» (docs/RISORSE.md §3–4) without Android. */
class BreathRulesTest {
    private val gb = 1L shl 30
    private val mb = 1L shl 20

    private fun calm(i: Int) = BreathRules.Group("app$i", cpuNow = 1.0 + i % 3, cpuLife = 0.5 + (i % 4) * 0.3, ageSec = 3600L * (i + 1), memBytes = (80 + i * 10) * mb)

    @Test fun medianAndMad() {
        assertEquals(3.0, BreathRules.median(listOf(5.0, 1.0, 3.0)), 1e-9)
        assertEquals(2.5, BreathRules.median(listOf(1.0, 2.0, 3.0, 4.0)), 1e-9)
        // one crazy value does not move them
        val xs = listOf(1.0, 2.0, 3.0, 4.0, 1000.0)
        assertEquals(3.0, BreathRules.median(xs), 1e-9)
        assertEquals(1.0, BreathRules.mad(xs), 1e-9)
        // the minimum MAD keeps z finite when everybody is the same
        assertEquals((10.0 - 1.0) / (1.4826 * 0.5), BreathRules.robustZ(10.0, 1.0, 0.0, BreathRules.MAD_MIN_CPU), 1e-9)
    }

    @Test fun clockAndSize() {
        assertEquals(83L, BreathRules.parseClock("01:23"))
        assertEquals(7283L, BreathRules.parseClock("02:01:23"))
        assertEquals(86_400L + 7283L, BreathRules.parseClock("1-02:01:23"))
        assertNull(BreathRules.parseClock("abc"))
        assertEquals(123 * mb, BreathRules.parseSize("123M"))
        assertEquals((1.5 * gb).toLong(), BreathRules.parseSize("1.5G"))
        assertEquals(800L * 1024, BreathRules.parseSize("800K"))
        assertEquals(4096L * 1024, BreathRules.parseSize("4096"))
    }

    @Test fun rules() {
        val ram = 8 * gb
        val groups = (0 until 12).map { calm(it) } + listOf(
            // burns since an hour: 🔥
            BreathRules.Group("burner", cpuNow = 90.0, cpuLife = 40.0, ageSec = 3600, memBytes = 200 * mb),
            // just opened, a normal spike: not 🔥
            BreathRules.Group("spike", cpuNow = 95.0, cpuLife = 2.0, ageSec = 30, memBytes = 150 * mb),
            // little at a time but for hours: 🔥 by its life average
            BreathRules.Group("slow", cpuNow = 5.0, cpuLife = 55.0, ageSec = 7200, memBytes = 120 * mb),
            // 1.2 GB of 8: 🐘 (≥ 10 % of the RAM)
            BreathRules.Group("big", cpuNow = 1.0, cpuLife = 0.5, ageSec = 7200, memBytes = 1200 * mb),
            // grows by 200 MB in the window: 📈
            BreathRules.Group("leak", cpuNow = 2.0, cpuLife = 1.0, ageSec = 7200, memBytes = 600 * mb, growthBytes = 200 * mb),
        )
        val v = BreathRules.classify(groups, ram)
        assertTrue(v.getValue("burner").hot)
        assertFalse(v.getValue("spike").hot)
        assertTrue(v.getValue("slow").hot)
        assertTrue(v.getValue("big").heavy)
        assertFalse(v.getValue("big").hot)
        assertTrue(v.getValue("leak").growing)
        assertTrue(v.getValue("leak").heavy)   // 600 MB is far above the others (z) and ≥ 5 % of 8 GB
        for (i in 0 until 12) {
            val c = v.getValue("app$i")
            assertFalse("app$i", c.hot || c.heavy || c.growing)
        }
    }

    @Test fun pressure() {
        assertEquals(0, BreathRules.pressure(4 * gb, 8 * gb, false))
        assertEquals(1, BreathRules.pressure((1.2 * gb).toLong(), 8 * gb, false))
        assertEquals(2, BreathRules.pressure((0.5 * gb).toLong(), 8 * gb, false))
        assertEquals(2, BreathRules.pressure(4 * gb, 8 * gb, true))
    }

    @Test fun parseAndAggregate() {
        val ps = """
              PID USER           TIME    ETIME NAME
                1 root       00:00:12 3-01:00:00 init
             1200 u0_a100    00:30:00 01:00:00 com.foo
             1201 u0_a100    00:06:00 01:00:00 com.foo:remote
             1300 system     00:10:00 1-00:00:00 com.android.systemui
             1400 u0_a200    00:00:01    00:30 com.bar
        """.trimIndent()
        val top = """
            Tasks: 500 total,   1 running
            800%cpu  10%user   0%nice
              PID USER         [%CPU]  RES ARGS
             1200 u0_a100        80.0 300M com.foo
             1201 u0_a100        10.0 100M com.foo:remote
             1400 u0_a200         1.0  50M com.bar
            Tasks: 500 total,   1 running
            800%cpu  10%user   0%nice
              PID USER         [%CPU]  RES ARGS
             1200 u0_a100        70.0 400M com.foo
             1201 u0_a100         5.0 100M com.foo:remote
             1300 system          3.0 200M com.android.systemui
             1400 u0_a200         0.5  50M com.bar
        """.trimIndent()
        val mem = """
            Applications Memory Usage (in Kilobytes):
            Uptime: 1000 Realtime: 1000

            Total PSS by process:
                307,200K: com.foo (pid 1200 / activities)
                 51,200K: com.foo:remote (pid 1201)
                204,800K: com.android.systemui (pid 1300 / activities)
                 40,960K: com.bar (pid 1400)

            Total PSS by OOM adjustment:
                 10,000K: Native
        """.trimIndent()
        val frames = BreathRules.parseTop(top)
        assertEquals(2, frames.size)
        assertEquals(70.0, frames[1].getValue(1200).cpu, 1e-9)
        val pss = BreathRules.parseMeminfo(mem)
        assertEquals(4, pss.size)
        assertEquals(307_200L * 1024, pss.getValue(1200).second)
        val groups = BreathRules.aggregate(BreathRules.parsePs(ps), frames, pss) { it != "com.android.systemui" && it != "init" }
            .associateBy { it.key }
        assertEquals(setOf("com.foo", "com.bar"), groups.keys)
        val foo = groups.getValue("com.foo")
        assertEquals(75.0, foo.cpuNow, 1e-9)                    // window CPU summed over its processes
        assertEquals(3600L, foo.ageSec)
        assertEquals(100.0 * 2160 / 3600, foo.cpuLife!!, 1e-9)  // 36 min of CPU in 1 h
        assertEquals((307_200L + 51_200L) * 1024, foo.memBytes)
        assertEquals(100 * mb, foo.growthBytes)
        assertEquals("com.foo", BreathRules.packageOf("com.foo:remote"))
    }
}
