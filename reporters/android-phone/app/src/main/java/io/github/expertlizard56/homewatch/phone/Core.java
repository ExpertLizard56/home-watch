package io.github.expertlizard56.homewatch.phone;

/**
 * Home watch's shared Rust core (reporters/homewatch, libhomewatch.so): the same report code as the Linux, PC and
 * TV reporters. See Report.build for what goes in.
 */
final class Core {

    static {
        System.loadLibrary("homewatch");
    }

    private Core() {
    }

    /** The report's JSON, a line break, then the process snapshot to keep for next time. */
    static native String report(String mode, String machine, String name, String readings, String snapshot,
            String meminfo, String facts);
}
