package io.github.expertlizard56.homewatch.phone;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import android.os.BatteryManager;
import java.util.LinkedHashMap;
import java.util.Map;
import org.junit.Test;

public class ReportTest {

    @Test
    public void slug() {
        assertEquals("galaxy-s26", Settings.slug("  Galaxy S26! "));
        assertEquals("phone", Settings.slug("***"));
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
        assertEquals("{\"x\":\"1\"}", Json.strings(m));
    }

    @Test
    public void battery() {
        Map<String, Number> metrics = new LinkedHashMap<>();
        Map<String, String> notes = new LinkedHashMap<>();
        Map<String, String> problems = new LinkedHashMap<>();
        Report.battery(85, BatteryManager.BATTERY_STATUS_CHARGING, BatteryManager.BATTERY_PLUGGED_USB, 31.5,
                metrics, notes, problems);
        assertEquals(85, metrics.get("battery"));
        assertEquals(1, metrics.get("charging"));
        assertEquals(31.5, metrics.get("temp"));
        assertEquals("85%, charging (USB)", notes.get("Battery"));
        assertTrue(problems.isEmpty());

        Report.battery(12, BatteryManager.BATTERY_STATUS_DISCHARGING, 0, null, metrics, notes, problems);
        assertEquals("12%, on battery", notes.get("Battery"));
        assertEquals("Battery at 12%, not charging", problems.get("battery-low"));
        assertEquals(0, metrics.get("charging"));

        problems.clear();
        Report.battery(100, BatteryManager.BATTERY_STATUS_FULL, BatteryManager.BATTERY_PLUGGED_AC, null,
                metrics, notes, problems);
        assertEquals("100%, full (charger)", notes.get("Battery"));
        assertTrue(problems.isEmpty());
    }

    @Test
    public void body() {
        Map<String, Number> metrics = new LinkedHashMap<>();
        metrics.put("battery", 85);
        String json = Report.body("s26", "Galaxy S26", metrics, new LinkedHashMap<>(), new LinkedHashMap<>(),
                new LinkedHashMap<>());
        assertEquals("{\"machine\":\"s26\",\"name\":\"Galaxy S26\",\"kind\":\"phone\","
                + "\"metrics\":{\"battery\":85},\"counters\":{},\"problems\":{},\"notes\":{}}", json);
    }
}
