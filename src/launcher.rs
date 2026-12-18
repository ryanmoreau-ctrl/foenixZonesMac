//! Start the editor / settings as separate processes.

use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

fn spawn_self(args: &[&str]) -> Option<Child> {
    let exe = std::env::current_exe().ok()?;
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null());
    // Detach into a new session so parent termination / Ctrl-C does not kill child windows.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().ok()
}

pub fn launch_editor(monitor_id: Option<&str>) -> Option<Child> {
    match monitor_id {
        Some(mid) => spawn_self(&["--editor", "--monitor", mid]),
        None => spawn_self(&["--editor"]),
    }
}

pub fn launch_settings() -> Option<Child> {
    spawn_self(&["--settings"])
}
