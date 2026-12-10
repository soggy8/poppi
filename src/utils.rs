use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Write `text` through a temporary file renamed into place, so a crash or
/// a full disk never leaves a half-written file. `mode` sets permissions
/// before the file appears under its name. Creates missing parent folders.
pub fn write_atomically(path: &Path, text: &str, mode: Option<u32>) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp{}", std::process::id()));
    let tmp = path.with_file_name(name);
    let result = std::fs::write(&tmp, text)
        .and_then(|()| match mode {
            Some(mode) => std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode)),
            None => Ok(()),
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

pub fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// This program's file, when it was replaced on disk after this process
/// started (an update was installed), so the process can restart into it.
pub fn replaced_executable() -> Option<PathBuf> {
    let link = std::fs::read_link("/proc/self/exe").ok()?;
    let path = PathBuf::from(link.to_str()?.strip_suffix(" (deleted)")?);
    is_executable(&path).then_some(path)
}

/// Set when quitting so that the systemd service restarts Poppi.
pub static RESTART_BY_SERVICE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether this process runs as Poppi's systemd user service
/// (poppi-launcher.service), rather than from autostart or a shortcut.
pub fn in_own_service() -> bool {
    std::fs::read_to_string("/proc/self/cgroup").is_ok_and(|cgroup| is_own_service_cgroup(&cgroup))
}

fn is_own_service_cgroup(cgroup: &str) -> bool {
    cgroup
        .lines()
        .any(|line| line.trim_end().ends_with("/poppi-launcher.service"))
}

/// Look `cmd` up in the given directories without involving a shell.
pub fn find_in_dirs<I, P>(cmd: &str, dirs: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    if cmd.is_empty() {
        return None;
    }
    if cmd.contains('/') {
        let path = PathBuf::from(cmd);
        return is_executable(&path).then_some(path);
    }
    dirs.into_iter()
        .map(|dir| dir.as_ref().join(cmd))
        .find(|candidate| is_executable(candidate))
}

/// Resolve an executable through `$PATH`.
pub fn find_in_path(cmd: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    find_in_dirs(cmd, std::env::split_paths(&path))
}

pub fn has_command(cmd: &str) -> bool {
    find_in_path(cmd).is_some()
}

pub fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE")
            .map(|s| s == "wayland")
            .unwrap_or(false)
}

/// Upper-case the first character, leaving the rest untouched (UTF-8 safe).
pub fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Quote a string for a POSIX shell.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Add the usual per-user program folders (~/.local/bin, ~/.cargo/bin…) to
/// PATH when they exist and are missing. Started at login or from a
/// shortcut, Poppi gets the session's PATH, which often lacks them, and
/// then would not find the `claude` CLI or commands installed there.
/// Call before GTK starts, while there is only one thread.
pub fn complete_path() {
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(&current).collect();
    let mut changed = false;
    for extra in [
        ".local/bin",
        "bin",
        ".cargo/bin",
        ".npm-global/bin",
        ".bun/bin",
        ".deno/bin",
        "go/bin",
        ".volta/bin",
    ] {
        let dir = home.join(extra);
        if dir.is_dir() && !dirs.contains(&dir) {
            dirs.push(dir);
            changed = true;
        }
    }
    if changed {
        if let Ok(joined) = std::env::join_paths(dirs) {
            std::env::set_var("PATH", joined);
        }
    }
}

/// Whether Poppi chose GTK's renderer itself (see `use_software_renderer`).
static OWN_RENDERER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Draw with GTK's cairo renderer unless `GSK_RENDERER` is already set.
/// Call before GTK starts, while there is only one thread.
pub fn use_software_renderer() {
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
        OWN_RENDERER.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Keep Poppi's own renderer choice out of what it starts, so GTK apps
/// opened from it use their usual (GPU) renderer.
pub fn clean_child_env(command: &mut Command) -> &mut Command {
    if OWN_RENDERER.load(std::sync::atomic::Ordering::Relaxed) {
        command.env_remove("GSK_RENDERER");
    }
    command
}

/// The same for apps and files opened through GIO.
pub fn clean_launch_context(context: &gtk::gio::AppLaunchContext) {
    use gtk::prelude::AppLaunchContextExt;
    if OWN_RENDERER.load(std::sync::atomic::Ordering::Relaxed) {
        context.unsetenv("GSK_RENDERER");
    }
}

/// Give memory freed by worker threads back to the system. glibc keeps
/// each thread's freed memory in that thread's arena otherwise, so a
/// resident process grows with every rebuild of a large index.
pub fn release_free_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> std::os::raw::c_int;
        }
        // SAFETY: malloc_trim only inspects and releases glibc's free lists.
        unsafe {
            malloc_trim(0);
        }
    }
}

/// Let all threads share two malloc arenas instead of one each. The file
/// index is built and searched on up to eight threads; with an arena per
/// thread, each keeps megabytes of fragments for the life of the resident
/// process (about 9 MB of 50 here). Indexing, in the background, takes a
/// little longer; searches do not. `MALLOC_ARENA_MAX` set by the user wins.
/// Call first thing in `main`, before any thread starts.
pub fn limit_malloc_arenas() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        if std::env::var_os("MALLOC_ARENA_MAX").is_some() {
            return;
        }
        extern "C" {
            fn mallopt(
                param: std::os::raw::c_int,
                value: std::os::raw::c_int,
            ) -> std::os::raw::c_int;
        }
        const M_ARENA_MAX: std::os::raw::c_int = -8;
        // SAFETY: mallopt only changes glibc's allocator tuning.
        unsafe {
            mallopt(M_ARENA_MAX, 2);
        }
    }
}

/// Spawn a process we never talk to again, reaping it in the background so a
/// long-running launcher does not collect zombies.
pub fn spawn_detached(command: &mut Command) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = clean_child_env(command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start {}: {}", program, e))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn pipe_to(program: &str, args: &[&str], text: &str) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start {}: {}", program, e))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("Could not write to {}: {}", program, e))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("{} failed: {}", program, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} exited with {}", program, status))
    }
}

/// Copy text using whichever clipboard tool is installed. These tools keep
/// serving the selection after the launcher window is gone.
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    let tools: [(&str, &[&str]); 3] = [
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    let wayland = is_wayland();
    let mut last_error = None;
    for (program, args) in tools {
        if program == "wl-copy" && !wayland {
            continue;
        }
        if !has_command(program) {
            continue;
        }
        match pipe_to(program, args, text) {
            Ok(()) => return Ok(()),
            Err(e) => last_error = Some(e),
        }
    }
    Err(last_error
        .unwrap_or_else(|| "No clipboard tool available (wl-copy, xclip or xsel)".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_unit_counts_as_the_service() {
        let base = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/";
        assert!(is_own_service_cgroup(&format!(
            "{base}poppi-launcher.service\n"
        )));
        assert!(!is_own_service_cgroup(&format!(
            "{base}app-gnome-com.poppi.launcher-4359.scope\n"
        )));
        assert!(!is_own_service_cgroup(&format!(
            "{base}app-gnome-albert-1.scope\n"
        )));
    }

    #[test]
    fn our_renderer_choice_is_not_passed_on() {
        OWN_RENDERER.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut command = Command::new("env");
        command.env("GSK_RENDERER", "cairo").env("KEEP_ME", "1");
        let output = clean_child_env(&mut command).output().unwrap();
        let env = String::from_utf8_lossy(&output.stdout);
        assert!(!env.contains("GSK_RENDERER"));
        assert!(env.contains("KEEP_ME=1"));
    }

    #[test]
    fn capitalize_handles_ascii_and_unicode() {
        assert_eq!(capitalize("kitty"), "Kitty");
        assert_eq!(capitalize("über"), "Über");
        assert_eq!(capitalize("x"), "X");
        assert_eq!(capitalize(""), "");
    }

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("ls -la"), "'ls -la'");
        assert_eq!(shell_quote("echo 'hi'"), "'echo '\\''hi'\\'''");
    }

    #[test]
    fn find_in_dirs_never_runs_a_shell() {
        let dirs = ["/usr/bin", "/bin"];
        assert!(find_in_dirs("sh", dirs).is_some());
        assert!(find_in_dirs("", dirs).is_none());
        // Shell metacharacters are just part of a file name that does not exist.
        assert!(find_in_dirs("sh;poweroff", dirs).is_none());
        assert!(find_in_dirs("$(poweroff)", dirs).is_none());
        assert!(find_in_dirs("definitely-not-a-command-xyz", dirs).is_none());
    }
}
