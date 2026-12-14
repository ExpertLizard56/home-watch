package io.github.expertlizard56.homewatch.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;

import org.junit.Test;

public class ThreadNetTest {

    // The bedroom box's real answers (Dec 13), with adb's \r\r\n line ends.
    private static final String STATE = "router\r\r\nDone\r\r\n";
    private static final String RLOC = "5c00\r\r\nDone\r\r\n";
    private static final String BR = "running\r\r\nDone\r\r\n";
    private static final String LEADER = "Partition ID: 769255137\nWeighting: 65\nData Version: 120\n"
            + "Stable Data Version: 68\nLeader Router ID: 8\nDone\n";
    private static final String TABLE =
            "| ID | RLOC16 | Next Hop | Path Cost | LQ In | LQ Out | Age | Extended MAC     | Link |\n"
            + "+----+--------+----------+-----------+-------+--------+-----+------------------+------+\n"
            + "|  1 | 0x0400 |        8 |         1 |     3 |      3 |   5 | 2a2cabf7a3f61e47 |    1 |\n"
            + "|  8 | 0x2000 |        1 |         1 |     3 |      2 |   8 | c6b070e58e4e5c3e |    1 |\n"
            + "| 23 | 0x5c00 |       63 |         0 |     0 |      0 |   0 | 0000000000000000 |    0 |\n\nDone\n";
    private static final String NETDATA = "Prefixes:\nfd40:79ba:5dd5:1::/64 paros low 2000\nRoutes:\n"
            + "fd40:79ba:5dd5:2:0:0::/96 sn low 2000\n::/0 s med 0400\n::/0 s med 5c00\n::/0 s med 2000\n"
            + "Services:\n44970 5d fd70 s 0400 1\nContexts:\nfd40:79ba:5dd5:1::/64 1 sc\nDone\n";

    private static String out(String... parts) {
        StringBuilder b = new StringBuilder();
        for (String p : parts) b.append(p).append("---hw---\n");
        return b.toString();
    }

    @Test
    public void routerLinkedAndRouting() {
        assertEquals("Thread router 23, link quality 3/2 to the leader, border routing on",
                ThreadNet.judge(out(STATE, RLOC, BR, LEADER, TABLE, NETDATA)));
    }

    @Test
    public void noLinkToTheLeader() {
        String table = TABLE.replace("c6b070e58e4e5c3e |    1 |", "c6b070e58e4e5c3e |    0 |");
        assertEquals("Thread router 23 but no direct link to the leader (router 8)",
                ThreadNet.judge(out(STATE, RLOC, BR, LEADER, table, NETDATA)));
    }

    @Test
    public void borderRoutingStopped() {
        assertEquals("Thread router 23, link quality 3/2 to the leader, but border routing is disabled",
                ThreadNet.judge(out(STATE, RLOC, "disabled\nDone\n", LEADER, TABLE, NETDATA)));
    }

    @Test
    public void notInNetworkData() {
        String netdata = NETDATA.replace("::/0 s med 5c00\n", "x 5c001\n");
        assertEquals("Thread router 23, link quality 3/2 to the leader, but not offering border routing (not in the network data)",
                ThreadNet.judge(out(STATE, RLOC, BR, LEADER, TABLE, netdata)));
    }

    @Test
    public void detachedOrChild() {
        assertEquals("Not a Thread router (state detached: box off Thread, or it left the network)",
                ThreadNet.judge(out("detached\nDone\n", RLOC, BR, LEADER, TABLE, NETDATA)));
        assertEquals("Not a Thread router (state child: box off Thread, or it left the network)",
                ThreadNet.judge(out("child\nDone\n", RLOC, BR, LEADER, TABLE, NETDATA)));
    }

    @Test
    public void leaderNeedsNoLink() {
        assertEquals("Thread router 23, border routing on",
                ThreadNet.judge(out("leader\nDone\n", RLOC, BR, LEADER, TABLE, NETDATA)));
    }

    @Test
    public void noThreadOnTheBox() {
        String none = "cmd: Can't find service: thread_network\n";
        assertNull(ThreadNet.judge(out(none, none, none, none, none, none)));
    }

    @Test
    public void goodTextIsWhatTheCheckLooksFor() {
        assertEquals("border routing on", ThreadNet.OK);
    }
}
