package com.misterdownloadmanager.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The Scheduler's alarm as it is kept and set again after a restart (#2515). */
class AlarmsTest {
    private val now = 1_800_000_000L

    @Test
    fun `the app's times are read as they are given, anything else is none`() {
        assertEquals(Alarms.Plan(now, now + 60), Alarms.parseTimes("$now,${now + 60}"))
        assertEquals(Alarms.Plan(now, now + 60), Alarms.parseTimes(" $now , ${now + 60} "))
        assertNull(Alarms.parseTimes(null))
        assertNull(Alarms.parseTimes(""))
        assertNull(Alarms.parseTimes("$now"))
        assertNull(Alarms.parseTimes("$now,soon"))
        assertNull(Alarms.parseTimes("1,2,3"))
    }

    @Test
    fun `a start to come is set again as it was`() {
        assertEquals(Alarms.Plan(now + 3600, now + 3660), Alarms.rearmPlan(now + 3600, now + 3660, now))
    }

    @Test
    fun `an alarm whose time passed while its start is to come goes off in a moment`() {
        // The phone restarted in the minute between the alarm's time and the start.
        assertEquals(Alarms.Plan(now + 5, now + 30), Alarms.rearmPlan(now - 30, now + 30, now))
    }

    @Test
    fun `a start that passed while the phone was off is not made up for`() {
        // A minute from now, the app only works out the queues' next start (start 0).
        assertEquals(Alarms.Plan(now + 60, 0), Alarms.rearmPlan(now - 7200, now - 7140, now))
        assertEquals(Alarms.Plan(now + 60, 0), Alarms.rearmPlan(now - 10, 0, now))
    }

    @Test
    fun `no alarm kept, none set`() {
        assertNull(Alarms.rearmPlan(0, 0, now))
    }
}
