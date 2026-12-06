package io.github.expertlizard56.homewatch.tv;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import java.util.LinkedHashMap;
import java.util.Map;
import org.junit.Test;

public class ReportTest {

    @Test
    public void slug() {
        assertEquals("living-room-tv-3", Settings.slug("  Living Room TV 3 "));
        assertEquals("onn-4k-pro", Settings.slug("Onn 4K Pro!"));
        assertEquals("tv-box", Settings.slug("***"));
    }

    @Test
    public void reportUrl() {
        assertEquals("", Settings.reportUrl(" "));
        assertEquals("http://192.168.1.50:8790/report", Settings.reportUrl("192.168.1.50:8790"));
        assertEquals("http://hub:8790/report", Settings.reportUrl("http://hub:8790/"));
        assertEquals("https://hub/report", Settings.reportUrl("https://hub/report"));
    }

    @Test
    public void jsonStrings() {
        assertEquals("\"a\\\"b\\\\c\\nd\\u0001\"", Json.str("a\"b\\c\nd\u0001"));
        Map<String, String> m = new LinkedHashMap<>();
        m.put("x", "1");
        m.put("y", "two");
        assertEquals("{\"x\":\"1\",\"y\":\"two\"}", Json.strings(m));
        assertEquals("{}", Json.strings(new LinkedHashMap<>()));
    }

    @Test
    public void cpuTicks() {
        assertArrayEquals(new long[] {28, 9}, Report.cpuTicks("cpu  1 2 3 4 5 6 7"));
        assertNull(Report.cpuTicks("cpu0 1 2 3 4 5"));
    }

    @Test
    public void boxKeeperNotes() {
        Map<String, String> status = new LinkedHashMap<>();
        status.put("version", "0.1.3");
        status.put("lastTidy", "Today 3:00 AM");
        status.put("tvRemote", "Roku TV");
        status.put("tvRemoteProblem", "The TV doesn't answer.");
        Map<String, String> notes = new LinkedHashMap<>();
        Map<String, String> problems = new LinkedHashMap<>();
        Report.boxKeeper(status, notes, problems);
        assertEquals("0.1.3", notes.get("Box Keeper"));
        assertEquals("Today 3:00 AM", notes.get("Last cleanup"));
        assertEquals("Roku TV", notes.get("TV remote"));
        assertEquals("The TV doesn't answer.", problems.get("tv-remote"));

        notes.clear();
        problems.clear();
        status.put("tvRemoteProblem", "");
        Report.boxKeeper(status, notes, problems);
        assertTrue(problems.isEmpty());
    }

    @Test
    public void body() {
        Map<String, Number> metrics = new LinkedHashMap<>();
        metrics.put("mem", 41.5);
        String json = Report.body("bedroom", "Bedroom", new long[] {10, 4}, metrics, new LinkedHashMap<>(),
                new java.util.ArrayList<>(), new LinkedHashMap<>(), new LinkedHashMap<>());
        assertEquals("{\"machine\":\"bedroom\",\"name\":\"Bedroom\",\"kind\":\"android\",\"cpu_ticks\":[10,4],"
                + "\"metrics\":{\"mem\":41.5},\"counters\":{},\"problems\":{},\"notes\":{}}", json);
    }

    @Test
    public void bodyWithProcs() {
        java.util.List<Object[]> procs = new java.util.ArrayList<>();
        procs.add(new Object[] {"com.stremio.one", 12.5});
        String json = Report.body("b", "B", null, new LinkedHashMap<>(), new LinkedHashMap<>(), procs,
                new LinkedHashMap<>(), new LinkedHashMap<>());
        assertTrue(json, json.contains(",\"procs\":[[\"com.stremio.one\",12.5]],"));
    }

    @Test
    public void readingsAsRoot() {
        String out = "cpu  100 0 50 800 50 0 0 0 0 0\n"
                + "load 1.10\n"
                + "tz 36400\ntz \ntz 41250\n"
                + "mValue=35.0\n"
                + "disk  179       0 mmcblk0 45815 15346 3066606 126193 29060 2194 1377912 78920 0 67984 208336\n"
                + "name 1 init\nname 2 [kthreadd]\nname 900 com.stremio.one\n"
                + "1 (init) S 0 1 1 0 -1 4194560 0 0 0 0 30 20 0 0 20 0 1 0 1\n"
                + "2 (kthreadd) S 0 0 0 0 -1 2129984 0 0 0 0 0 1 0 0 20 0 1 0 1\n"
                + "900 (tremio.one) S 1 1 1 0 -1 0 0 0 0 0 400 100 0 0 20 0 1 0 1\n";
        Readings r = Readings.parse(out);
        assertArrayEquals(new long[] {1000, 850}, r.ticks);
        assertEquals(1.10, r.load, 1e-9);
        assertEquals(41.3, r.temp, 1e-9);
        assertEquals(3066606L * 512, r.diskRead);
        assertEquals(1377912L * 512, r.diskWrite);
        assertEquals(50L, r.procs.get("1")[0]);
        assertEquals("kthreadd", r.procs.get("2")[1]);
        assertEquals("com.stremio.one", r.procs.get("900")[1]);
    }

    @Test
    public void readingsAsShell() {
        Readings r = Readings.parse("cpu  1 2 3 4 5 6 7\nload 0.5\ntz \nmValue=36.0\ngrep: /proc/diskstats: Permission denied\n");
        assertEquals(36.0, r.temp, 1e-9);
        assertEquals(-1, r.diskRead);
        assertTrue(r.procs.isEmpty());
    }

    @Test
    public void procShare() {
        Map<String, Object[]> before = new java.util.HashMap<>();
        before.put("1", new Object[] {50L, "init"});
        before.put("900", new Object[] {500L, "com.stremio.one"});
        Map<String, Object[]> now = new java.util.HashMap<>();
        now.put("1", new Object[] {60L, "init"});
        now.put("900", new Object[] {700L, "com.stremio.one"});
        now.put("901", new Object[] {40L, "new.app"});
        java.util.List<Object[]> share = Readings.share(now, 2000, before, 1000);
        assertEquals("com.stremio.one", share.get(0)[0]);
        assertEquals(20.0, share.get(0)[1]);
        assertEquals("new.app", share.get(1)[0]);
        assertEquals(4.0, share.get(1)[1]);
        assertEquals(1.0, share.get(2)[1]);
        assertTrue(Readings.share(now, 2000, before, 0).isEmpty());

        Map<String, Object[]> back = new java.util.HashMap<>();
        assertEquals(2000, Readings.fromSnapshot(Readings.snapshot(now, 2000), back));
        assertEquals(700L, back.get("900")[0]);
        assertEquals("com.stremio.one", back.get("900")[1]);
    }
}
