//! What the Kotlin side calls. Everything goes through [`Node::call`] as
//! JSON, the same interface that the desktop window uses.
#![cfg(target_os = "android")]

use anyhow::{Context, Result, ensure};
use jambatan_node::{Node, Options};
use jni::JNIEnv;
use jni::objects::{GlobalRef, JClass, JObject, JString};
use jni::sys::jstring;
use serde_json::{Value, json};
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use tokio::runtime::Runtime;

struct App {
    node: Node,
    runtime: Runtime,
    /// The context stays valid for as long as the process.
    _context: GlobalRef,
}

static APP: OnceLock<App> = OnceLock::new();

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(prio: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
}

/// Sends the log to logcat, one line at a time.
struct Logcat;

impl Write for Logcat {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let text: Vec<u8> = b.iter().copied().filter(|c| *c != 0).collect();
        if let Ok(text) = std::ffi::CString::new(text) {
            unsafe { __android_log_write(4, c"jambatan".as_ptr(), text.as_ptr()) };
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn start(env: &mut JNIEnv, context: &JObject, dir: &JString, name: &JString) -> Result<()> {
    if APP.get().is_some() {
        return Ok(());
    }
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new("warn,jambatan_node=info"))
        .with_ansi(false)
        .without_time()
        .with_writer(|| Logcat)
        .try_init();
    let dir: String = env.get_string(dir)?.into();
    let name: String = env.get_string(name)?.into();
    let context = env.new_global_ref(context)?;
    let vm = env.get_java_vm()?.get_java_vm_pointer();
    // SAFETY: the machine lives as long as the process, and the reference is
    // kept in APP. This runs once, because Kotlin starts it under a lock.
    unsafe { iroh::dns::install_android_jni_context(vm.cast(), context.as_obj().as_raw().cast()) };
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let node = {
        let _inside = runtime.enter();
        Node::start(Options { dir: dir.into(), backend: None, device_name: name, port: 0, force_offline: false })?
    };
    ensure!(APP.set(App { node, runtime, _context: context }).is_ok(), "started twice");
    Ok(())
}

fn call(env: &mut JNIEnv, method: &JString, args: &JString) -> Result<Value> {
    let app = APP.get().context("not started")?;
    let method: String = env.get_string(method)?.into();
    let args: String = env.get_string(args)?.into();
    app.runtime.block_on(app.node.call(&method, serde_json::from_str(&args)?))
}

/// Turns a result, or even a crash, into `{"ok": …}` or `{"error": "…"}`.
fn answer(env: &mut JNIEnv, f: impl FnOnce(&mut JNIEnv) -> Result<Value>) -> jstring {
    let r = catch_unwind(AssertUnwindSafe(|| f(env))).unwrap_or_else(|_| Err(anyhow::anyhow!("internal error")));
    // A pending Java exception would forbid every further call.
    let _ = env.exception_clear();
    let v = match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": format!("{e:#}") }),
    };
    env.new_string(v.to_string()).map_or(std::ptr::null_mut(), |s| s.into_raw())
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_jambatan_Native_start(mut env: JNIEnv, _: JClass, context: JObject, dir: JString, name: JString) -> jstring {
    answer(&mut env, |env| start(env, &context, &dir, &name).map(|()| Value::Null))
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_jambatan_Native_call(mut env: JNIEnv, _: JClass, method: JString, args: JString) -> jstring {
    answer(&mut env, |env| call(env, &method, &args))
}
