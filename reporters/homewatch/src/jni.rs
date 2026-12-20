//! The Android apps' one call (`Core.report` in each app): text in, "BODY\nSNAPSHOT" out (the snapshot part is empty
//! when there were no process readings). The report's JSON never holds a raw line break.

use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::jstring;

fn opt(env: &mut JNIEnv, s: &JString) -> Option<String> {
    if s.is_null() {
        return None;
    }
    env.get_string(s).ok().map(Into::into)
}

#[allow(clippy::too_many_arguments)]
fn call(
    mut env: JNIEnv,
    mode: JString,
    machine: JString,
    name: JString,
    readings: JString,
    snapshot: JString,
    meminfo: JString,
    facts: JString,
) -> jstring {
    let mode = opt(&mut env, &mode).unwrap_or_default();
    let machine = opt(&mut env, &machine).unwrap_or_default();
    let name = opt(&mut env, &name).unwrap_or_default();
    let readings = opt(&mut env, &readings);
    let snapshot = opt(&mut env, &snapshot);
    let meminfo = opt(&mut env, &meminfo).unwrap_or_default();
    let facts = opt(&mut env, &facts).unwrap_or_default();
    let (body, snap) = crate::android::report(
        &mode,
        &machine,
        &name,
        readings.as_deref(),
        snapshot.as_deref(),
        &meminfo,
        &facts,
    );
    let out = format!("{body}\n{}", snap.unwrap_or_default());
    env.new_string(out)
        .map(|j| j.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_io_github_expertlizard56_homewatch_tv_Core_report(
    env: JNIEnv,
    _: JClass,
    mode: JString,
    machine: JString,
    name: JString,
    readings: JString,
    snapshot: JString,
    meminfo: JString,
    facts: JString,
) -> jstring {
    call(env, mode, machine, name, readings, snapshot, meminfo, facts)
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_io_github_expertlizard56_homewatch_phone_Core_report(
    env: JNIEnv,
    _: JClass,
    mode: JString,
    machine: JString,
    name: JString,
    readings: JString,
    snapshot: JString,
    meminfo: JString,
    facts: JString,
) -> jstring {
    call(env, mode, machine, name, readings, snapshot, meminfo, facts)
}
