package io.github.expertlizard56.homewatch.tv;

import android.content.Context;
import android.util.Log;

import java.util.Locale;

/**
 * The box's own Thread border router, in words, for the "Thread" note (a Home Watch note check turns it into the
 * box's Thread check). Read as root with Android's ot-ctl (cmd thread_network ot-ctl needs a permission only root and
 * the system have). Fine when the box is a Thread router with a direct link to the network's leader, its border
 * routing is running and its address is in the network data (it offers the route): the text then ends in
 * "border routing on". Without root it says so; on a box with no Thread radio there is no note.
 */
final class ThreadNet {

    static final String LABEL = "Thread";
    static final String OK = "border routing on";
    private static final String SEP = "---hw---";
    private static final String[] ASKS = {"state", "rloc16", "br state", "leaderdata", "router table", "netdata show"};

    private ThreadNet() {
    }

    /** The note's text, or null for a box with no Thread. Blocks up to Root's 15 s. */
    static String note(Context context) {
        if (!Root.knownAllowed(context)) return "Can't read Thread without root (Allow root on the app's screen)";
        StringBuilder cmd = new StringBuilder();
        for (String ask : ASKS) cmd.append("cmd thread_network ot-ctl ").append(ask).append("; echo ").append(SEP).append('\n');
        try {
            return judge(Root.shell(cmd.toString()));
        } catch (Exception e) {
            Log.w(Report.TAG, "Thread not read: " + e.getMessage());
            return "Couldn't read Thread (" + e.getMessage() + ")";
        }
    }

    /** The note's text from the answers to ASKS, separated by SEP lines; null when the box has no Thread service. */
    static String judge(String out) {
        String[] part = out.replace("\r", "").split(SEP + "\n?", -1);
        if (part.length < ASKS.length) return "Couldn't read Thread (short answer)";
        String state = first(part[0]);
        if (state.contains("Can't find service") || state.contains("Unknown command")) return null;
        if (!part[0].contains("Done")) return "Thread isn't answering (" + cut(state) + ")";
        if (!state.equals("router") && !state.equals("leader")) {
            return "Not a Thread router (state " + state + ": box off Thread, or it left the network)";
        }
        String rloc = first(part[1]).toLowerCase(Locale.ROOT);
        int id;
        try {
            id = Integer.parseInt(rloc, 16) >> 10;
        } catch (NumberFormatException e) {
            return "Couldn't read Thread (address " + cut(rloc) + ")";
        }
        int leader = -1;
        for (String line : part[3].split("\n")) {
            if (line.startsWith("Leader Router ID:")) leader = Integer.parseInt(line.substring(17).trim());
        }
        String linkNote = "";
        if (!state.equals("leader")) {
            String[] row = null;
            for (String line : part[4].split("\n")) {
                String[] c = line.trim().replaceAll("^\\||\\|$", "").split("\\|", -1);
                if (c.length == 9 && c[0].trim().equals(String.valueOf(leader))) row = c;
            }
            if (row == null || !row[8].trim().equals("1")) {
                return "Thread router " + id + " but no direct link to the leader (router " + leader + ")";
            }
            linkNote = ", link quality " + row[4].trim() + "/" + row[5].trim() + " to the leader";
        }
        String br = first(part[2]);
        if (!br.equals("running")) return "Thread router " + id + linkNote + ", but border routing is " + br;
        if (!(" " + part[5].replace("\n", " \n") + " ").contains(" " + rloc + " ")) {
            return "Thread router " + id + linkNote + ", but not offering border routing (not in the network data)";
        }
        return "Thread router " + id + linkNote + ", " + OK;
    }

    private static String first(String part) {
        for (String line : part.split("\n")) {
            if (!line.trim().isEmpty()) return line.trim();
        }
        return "";
    }

    private static String cut(String s) {
        return s.length() > 60 ? s.substring(0, 60) : s;
    }
}
