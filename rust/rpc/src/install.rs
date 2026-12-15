//! `lumisound-discord-rpc install` / `uninstall`: signs in (same as `login`)
//! and registers the daemon to start with the user's session. Replaces the
//! old install.sh / install-macos.sh / install-windows.ps1 scripts.
//!
//! - Linux with OpenRC (Gentoo, Alpine, Artix...): an OpenRC user service
//!   (`~/.config/rc/init.d/lumisound-discord-rpc`, in the user's `default`
//!   runlevel, kept alive by supervise-daemon; needs OpenRC 0.60+ user mode)
//! - Linux with systemd: a systemd user unit (`~/.config/systemd/user/lumisound-discord-rpc.service`)
//! - macOS: a LaunchAgent (`~/Library/LaunchAgents/com.lumisound.discord-rpc.plist`)
//! - Windows: a Scheduled Task (`LumisoundDiscordRPC`, at log-on, restarts on failure)
//!
//! The service runs this very binary (its current path), so put it somewhere
//! permanent before installing.

use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(all(unix, not(target_os = "macos")))]
const UNIT_NAME: &str = "lumisound-discord-rpc.service";
#[cfg(all(unix, not(target_os = "macos")))]
const RC_NAME: &str = "lumisound-discord-rpc";
#[cfg(target_os = "macos")]
const LAUNCH_LABEL: &str = "com.lumisound.discord-rpc";
#[cfg(windows)]
const TASK_NAME: &str = "LumisoundDiscordRPC";

pub const HELP: &str = "lumisound-discord-rpc setup            (what double-clicking it does: sign in with a code, install, start)\n\
     lumisound-discord-rpc install [--config-only] [--force] [--bridge-url URL] [--code CODE] [--token TOKEN] [--identifier EMAIL_OR_USERNAME]\n\
     lumisound-discord-rpc uninstall";

struct Opts {
    force: bool,
    config_only: bool,
    login_args: Vec<String>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts { force: false, config_only: false, login_args: vec![] };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--force" => o.force = true,
            "--config-only" => o.config_only = true,
            "--bridge-url" | "--token" | "--identifier" | "--code" => {
                let v = it.next().ok_or_else(|| format!("{a} needs a value."))?;
                o.login_args.push(a.clone());
                o.login_args.push(v.clone());
            }
            other => return Err(format!("Unknown option: {other}\n{HELP}")),
        }
    }
    Ok(o)
}

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default()
}

fn this_binary() -> Result<PathBuf, String> {
    let p = std::env::current_exe().map_err(|e| format!("Can't find this program's path: {e}"))?;
    Ok(p.canonicalize().unwrap_or(p))
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let name = format!("{:?}", cmd.get_program());
    let st = cmd.status().map_err(|e| format!("{name} failed to start: {e}"))?;
    if st.success() { Ok(()) } else { Err(format!("{name} exited with {st}")) }
}

pub fn install(args: &[String]) -> Result<(), String> {
    let o = parse(args)?;
    preflight(&o)?;
    crate::login::main(&o.login_args)?;
    if o.config_only {
        println!("\nConfig written; no service files touched (--config-only).");
        println!("If the service is already installed, restart it to pick up the new token.");
        return Ok(());
    }
    let bin = install_copy()?;
    register(&bin)
}

/// Where the program lives once set up (a zip's folder, or Windows' temp
/// copy of a zip opened in Explorer, can disappear; the autostart entry must
/// point somewhere permanent).
fn install_dir() -> PathBuf {
    if cfg!(windows) {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData").join("Local"));
        base.join("Programs").join("Lumisound RPC")
    } else {
        home().join(".local").join("bin")
    }
}

/// Copies this program (and on Windows its window-less background twin,
/// `lumisound-discord-rpc-bg.exe`, from the same folder) to [`install_dir`].
/// Returns the program the autostart entry should run.
pub fn install_copy() -> Result<PathBuf, String> {
    let me = this_binary()?;
    let dir = install_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let name = if cfg!(windows) { "lumisound-discord-rpc.exe" } else { "lumisound-discord-rpc" };
    let dest = dir.join(name);
    if me != dest {
        // A running copy (an older install) can't be overwritten on Windows: stop it first.
        let _ = unregister_quiet();
        std::fs::copy(&me, &dest).map_err(|e| format!("Couldn't copy to {}: {e}", dest.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
        }
        println!("Installed to {}", dest.display());
    }
    if cfg!(windows) {
        let bg = me.with_file_name("lumisound-discord-rpc-bg.exe");
        let bg_dest = dir.join("lumisound-discord-rpc-bg.exe");
        if bg.exists() && bg != bg_dest {
            std::fs::copy(&bg, &bg_dest).map_err(|e| format!("Couldn't copy to {}: {e}", bg_dest.display()))?;
        }
        if bg_dest.exists() {
            return Ok(bg_dest);
        }
    }
    Ok(dest)
}

/// `setup`: what double-clicking the program does when it isn't signed in
/// yet. Sign in with a code from the app, install, start, and keep the
/// window open long enough to read the result.
pub fn setup(args: &[String]) -> Result<(), String> {
    println!("Lumisound Discord Rich Presence {} -- setup\n", crate::VERSION);
    let r = (|| {
        let o = parse(args)?;
        preflight(&o)?;
        crate::login::main(&o.login_args)?;
        let bin = install_copy()?;
        register(&bin)
    })();
    match &r {
        Ok(()) => println!(
            "\nAll set. Lumisound now shows on your Discord profile while you listen, and starts by itself when you sign in to this computer.\n\
             Keep the Discord desktop app open (Settings > Activity Privacy > \"Share your detected activities\" on)."
        ),
        Err(e) => println!("\nSetup didn't finish: {e}"),
    }
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        println!("\nPress Enter to close this window.");
        let mut s = String::new();
        let _ = std::io::stdin().read_line(&mut s);
    }
    r
}

/// Stops a previous install so its files can be replaced (no output).
fn unregister_quiet() -> Result<(), String> {
    #[cfg(windows)]
    {
        let _ = Command::new("schtasks").args(["/End", "/TN", TASK_NAME]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        // The task's program may outlive /End by a moment.
        std::thread::sleep(std::time::Duration::from_millis(800));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let quiet = |c: &mut Command| {
            let _ = c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        };
        match init_system() {
            Init::OpenRc => quiet(Command::new("rc-service").args(["--user", RC_NAME, "stop"])),
            Init::Systemd => quiet(Command::new("systemctl").args(["--user", "stop", UNIT_NAME])),
        }
    }
    Ok(())
}

pub fn uninstall(args: &[String]) -> Result<(), String> {
    if let Some(a) = args.first() {
        return Err(format!("Unknown option: {a}\n{HELP}"));
    }
    unregister()
}

// MARK: - Linux: which init system

#[cfg(all(unix, not(target_os = "macos")))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Init {
    OpenRc,
    Systemd,
}

/// The init system this session runs. `LUMISOUND_RPC_INIT=openrc|systemd`
/// overrides; otherwise OpenRC when it's the running init (`/run/openrc`),
/// else systemd.
#[cfg(all(unix, not(target_os = "macos")))]
fn init_system() -> Init {
    pick_init(std::env::var("LUMISOUND_RPC_INIT").ok().as_deref(), Path::new("/run/openrc").is_dir(), Path::new("/run/systemd/system").is_dir())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn pick_init(forced: Option<&str>, openrc_running: bool, systemd_running: bool) -> Init {
    match forced.map(str::to_ascii_lowercase).as_deref() {
        Some("openrc") => Init::OpenRc,
        Some("systemd") => Init::Systemd,
        _ if openrc_running && !systemd_running => Init::OpenRc,
        _ => Init::Systemd,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn preflight(o: &Opts) -> Result<(), String> {
    if unsafe { libc_geteuid() } == 0 {
        return Err("Don't run this as root: it installs a *user* service; as root it would configure root's account, not yours.".into());
    }
    if o.config_only {
        return Ok(());
    }
    match init_system() {
        Init::OpenRc => openrc_preflight(o),
        Init::Systemd => systemd_preflight(o),
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn register(bin: &Path) -> Result<(), String> {
    match init_system() {
        Init::OpenRc => openrc_register(bin),
        Init::Systemd => systemd_register(bin),
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn unregister() -> Result<(), String> {
    match init_system() {
        Init::OpenRc => openrc_unregister()?,
        Init::Systemd => systemd_unregister()?,
    }
    println!("Uninstalled. Your sign-in (config.json) is kept; revoke it in Account → Active Sessions if you like.");
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(".config"))
}

// MARK: - Linux (OpenRC user services)

#[cfg(all(unix, not(target_os = "macos")))]
fn rc_init_dir() -> PathBuf {
    config_home().join("rc").join("init.d")
}

/// Where supervise-daemon writes the program's output (`tail -f` it).
#[cfg(all(unix, not(target_os = "macos")))]
fn rc_log_path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(".local").join("state")).join("lumisound-discord-rpc.log")
}

/// A value for an `sh` script: single-quoted, with `'` closed and reopened.
#[cfg(all(unix, not(target_os = "macos")))]
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The service script. supervise-daemon restarts it if it ever exits
/// (it waits for Discord and the bridge by itself, so an exit is a crash):
/// 15 s apart, at most 10 times in 10 minutes, then it gives up instead of
/// spinning. Low priority (nice 10), output to one log file.
#[cfg(all(unix, not(target_os = "macos")))]
fn rc_script(bin: &Path, log: &Path) -> String {
    format!(
        "#!/sbin/openrc-run\n\
         # Written by `lumisound-discord-rpc install`; `lumisound-discord-rpc uninstall` removes it.\n\
         description=\"Lumisound Discord Rich Presence (shows what you're playing in Lumisound on Discord)\"\n\
         supervisor=supervise-daemon\n\
         command={}\n\
         output_log={}\n\
         error_log={}\n\
         respawn_delay=15\n\
         respawn_max=10\n\
         respawn_period=600\n\
         supervise_daemon_args=\"--nicelevel 10\"\n\
         \n\
         depend() {{\n\
         \tafter dbus pipewire\n\
         }}\n\
         \n\
         start_pre() {{\n\
         \tmkdir -p {}\n\
         \t# Keep the log from growing without end: start fresh past 5 MB.\n\
         \tif [ -f {} ] && [ \"$(wc -c < {})\" -gt 5242880 ]; then mv -f {} {}.1; fi\n\
         }}\n",
        sh_quote(&bin.to_string_lossy()),
        sh_quote(&log.to_string_lossy()),
        sh_quote(&log.to_string_lossy()),
        sh_quote(&log.parent().unwrap_or(Path::new("/tmp")).to_string_lossy()),
        sh_quote(&log.to_string_lossy()),
        sh_quote(&log.to_string_lossy()),
        sh_quote(&log.to_string_lossy()),
        sh_quote(&log.to_string_lossy()),
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn openrc_preflight(o: &Opts) -> Result<(), String> {
    match Command::new("rc-status").args(["--user"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status() {
        Err(_) => return Err("rc-status not found. This installs an OpenRC user service; use --config-only and start lumisound-discord-rpc however your system runs programs at sign-in.".into()),
        Ok(s) if !s.success() => {
            return Err("OpenRC user services aren't running for this session (`rc-status --user` failed). They need OpenRC 0.60 or newer and pam_openrc in your login stack \
                        (Gentoo: `-session optional pam_openrc.so` in /etc/pam.d/system-login), then sign out and back in. Or re-run with --config-only."
                .into())
        }
        Ok(_) => {}
    }
    let dest = rc_init_dir().join(RC_NAME);
    let managed = Path::new("/etc/user/init.d").join(RC_NAME);
    if managed.exists() && !dest.is_symlink() {
        if o.force {
            eprintln!("Warning: {} exists; --force given, shadowing it with {}.", managed.display(), dest.display());
        } else {
            return Err(format!(
                "{RC_NAME} is already provided system-wide at {} (a package or your own setup).\n\
                 You probably want: lumisound-discord-rpc install --config-only\n\
                 To install your own copy over it anyway, re-run with --force.",
                managed.display()
            ));
        }
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn openrc_register(bin: &Path) -> Result<(), String> {
    let dir = rc_init_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let log = rc_log_path();
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let dest = dir.join(RC_NAME);
    // Written next to it and renamed: a half-written script never runs.
    let tmp = dir.join(format!(".{RC_NAME}.new"));
    std::fs::write(&tmp, rc_script(bin, &log)).map_err(|e| format!("Couldn't write {}: {e}", tmp.display()))?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, &dest).map_err(|e| format!("Couldn't install {}: {e}", dest.display()))?;
    println!("Installed {}", dest.display());
    // Already in the runlevel is fine (a reinstall).
    let _ = Command::new("rc-update").args(["--user", "add", RC_NAME, "default"]).stdout(std::process::Stdio::null()).status();
    // A reinstall over a running daemon must pick up the new token/binary:
    // stop (ignored when not running), then start.
    let _ = Command::new("rc-service").args(["--user", RC_NAME, "stop"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    run(Command::new("rc-service").args(["--user", RC_NAME, "start"]))?;
    println!(
        "\nService started; it starts by itself each time you sign in. Check it with:\n  rc-service --user {RC_NAME} status\n  tail -f {}",
        log.display()
    );
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn openrc_unregister() -> Result<(), String> {
    let _ = Command::new("rc-service").args(["--user", RC_NAME, "stop"]).status();
    let _ = Command::new("rc-update").args(["--user", "del", RC_NAME, "default"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    let dest = rc_init_dir().join(RC_NAME);
    if dest.exists() {
        std::fs::remove_file(&dest).map_err(|e| e.to_string())?;
        println!("Removed {}", dest.display());
    }
    Ok(())
}

// MARK: - Linux (systemd --user)

#[cfg(all(unix, not(target_os = "macos")))]
fn unit_dir() -> PathBuf {
    config_home().join("systemd").join("user")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn unit_text(bin: &Path) -> String {
    format!(
        "[Unit]\nDescription=Lumisound Discord Rich Presence bridge\nAfter=graphical-session.target\n\n\
         [Service]\nType=simple\nExecStart={}\nRestart=on-failure\nRestartSec=10\n\n\
         [Install]\nWantedBy=default.target\n",
        systemd_quote(&bin.to_string_lossy())
    )
}

/// ExecStart takes a command line; quote paths with spaces or specials.
#[cfg(all(unix, not(target_os = "macos")))]
fn systemd_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c)) {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%"))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn systemd_preflight(o: &Opts) -> Result<(), String> {
    let ok = Command::new("systemctl").args(["--user", "show-environment"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    match ok {
        Err(_) => return Err("systemctl not found. This installs a systemd user service; use --config-only and start lumisound-discord-rpc however your system runs services.".into()),
        Ok(s) if !s.success() => {
            return Err("No systemd user session (systemctl --user can't reach its bus). On WSL enable systemd in /etc/wsl.conf; over SSH log in properly or use 'machinectl shell'. Or re-run with --config-only.".into())
        }
        Ok(_) => {}
    }
    let dest = unit_dir().join(UNIT_NAME);
    for managed in ["/etc/systemd/user", "/run/systemd/user", "/usr/lib/systemd/user"] {
        let m = Path::new(managed).join(UNIT_NAME);
        if m.exists() && !dest.is_symlink() {
            if o.force {
                eprintln!("Warning: {} exists; --force given, shadowing it with {}.", m.display(), dest.display());
            } else {
                return Err(format!(
                    "{UNIT_NAME} is already provided system-wide at {}.\n\
                     That usually means it's managed declaratively (NixOS, home-manager, Guix or a distro package);\n\
                     a unit in {} would override it and later rebuilds would silently have no effect.\n\
                     You probably want: lumisound-discord-rpc install --config-only\n\
                     To shadow the managed unit anyway, re-run with --force.",
                    m.display(),
                    unit_dir().display()
                ));
            }
        }
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
unsafe extern "C" {
    #[link_name = "geteuid"]
    fn libc_geteuid() -> u32;
}

#[cfg(all(unix, not(target_os = "macos")))]
fn systemd_register(bin: &Path) -> Result<(), String> {
    let dir = unit_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(UNIT_NAME);
    std::fs::write(&dest, unit_text(bin)).map_err(|e| format!("Couldn't write {}: {e}", dest.display()))?;
    println!("Installed {}", dest.display());
    run(Command::new("systemctl").args(["--user", "daemon-reload"]))?;
    run(Command::new("systemctl").args(["--user", "enable", "--now", UNIT_NAME]))?;
    // A reinstall over a running daemon must pick up the new token/binary.
    let _ = Command::new("systemctl").args(["--user", "restart", UNIT_NAME]).status();
    println!("\nService started. Check it with:\n  systemctl --user status {UNIT_NAME}\n  journalctl --user -u {UNIT_NAME} -f");
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn systemd_unregister() -> Result<(), String> {
    let _ = Command::new("systemctl").args(["--user", "disable", "--now", UNIT_NAME]).status();
    let dest = unit_dir().join(UNIT_NAME);
    if dest.exists() {
        std::fs::remove_file(&dest).map_err(|e| e.to_string())?;
        println!("Removed {}", dest.display());
    }
    let _ = Command::new("systemctl").args(["--user", "daemon-reload"]).status();
    Ok(())
}

// MARK: - macOS (LaunchAgent)

#[cfg(target_os = "macos")]
fn plist_path() -> PathBuf {
    home().join("Library").join("LaunchAgents").join(format!("{LAUNCH_LABEL}.plist"))
}

#[cfg(target_os = "macos")]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(target_os = "macos")]
fn plist_text(bin: &Path, log: &Path) -> String {
    let (b, l) = (xml_escape(&bin.to_string_lossy()), xml_escape(&log.to_string_lossy()));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\
         \t<key>Label</key>\n\t<string>{LAUNCH_LABEL}</string>\n\
         \t<key>ProgramArguments</key>\n\t<array>\n\t\t<string>{b}</string>\n\t</array>\n\
         \t<key>RunAtLoad</key>\n\t<true/>\n\
         \t<key>KeepAlive</key>\n\t<true/>\n\
         \t<key>StandardOutPath</key>\n\t<string>{l}</string>\n\
         \t<key>StandardErrorPath</key>\n\t<string>{l}</string>\n\
         </dict>\n</plist>\n"
    )
}

#[cfg(target_os = "macos")]
fn preflight(_o: &Opts) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "macos")]
fn register(bin: &Path) -> Result<(), String> {
    let log_dir = crate::default_config_path().parent().map(Path::to_path_buf).unwrap_or_else(|| home().join(".config/lumisound-discord-rpc"));
    std::fs::create_dir_all(&log_dir).map_err(|e| e.to_string())?;
    let plist = plist_path();
    if let Some(d) = plist.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let log = log_dir.join("daemon.log");
    std::fs::write(&plist, plist_text(bin, &log)).map_err(|e| format!("Couldn't write {}: {e}", plist.display()))?;
    println!("Installed {}", plist.display());
    let _ = Command::new("launchctl").arg("unload").arg(&plist).stderr(std::process::Stdio::null()).status();
    run(Command::new("launchctl").arg("load").arg(&plist))?;
    println!("\nStarted. Check it with:\n  launchctl list | grep lumisound\n  tail -f {}", log.display());
    Ok(())
}

#[cfg(target_os = "macos")]
fn unregister() -> Result<(), String> {
    let plist = plist_path();
    if plist.exists() {
        let _ = Command::new("launchctl").arg("unload").arg(&plist).status();
        std::fs::remove_file(&plist).map_err(|e| e.to_string())?;
        println!("Removed {}", plist.display());
    }
    println!("Uninstalled. Your sign-in (config.json) is kept; revoke it in Account → Active Sessions if you like.");
    Ok(())
}

// MARK: - Windows (Scheduled Task)

#[cfg(windows)]
fn preflight(_o: &Opts) -> Result<(), String> {
    Ok(())
}

/// Task Scheduler XML: at log-on, no time limit, restart every minute on
/// failure. `bin` is the window-less `lumisound-discord-rpc-bg.exe` when it's
/// installed (a console program would open a window at every log-on).
#[cfg(windows)]
fn task_xml(bin: &Path) -> String {
    let b = bin.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
         <Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
         <Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers>\r\n\
         <Principals><Principal id=\"Author\"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>\r\n\
         <Settings><Hidden>true</Hidden><ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\
         <RestartOnFailure><Interval>PT1M</Interval><Count>999</Count></RestartOnFailure>\
         <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\
         <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy></Settings>\r\n\
         <Actions Context=\"Author\"><Exec><Command>{b}</Command></Exec></Actions>\r\n\
         </Task>\r\n"
    )
}

#[cfg(windows)]
fn register(bin: &Path) -> Result<(), String> {
    // schtasks wants the XML as UTF-16 LE with a BOM.
    let xml = task_xml(bin);
    let mut bytes = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let tmp = std::env::temp_dir().join("lumisound-discord-rpc-task.xml");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    let r = run(Command::new("schtasks").args(["/Create", "/F", "/TN", TASK_NAME, "/XML"]).arg(&tmp));
    let _ = std::fs::remove_file(&tmp);
    r?;
    println!("Registered scheduled task '{TASK_NAME}' (runs at log-on). Starting it now...");
    run(Command::new("schtasks").args(["/Run", "/TN", TASK_NAME]))?;
    println!("\nCheck it with:\n  schtasks /Query /TN {TASK_NAME}\nStop it with:\n  lumisound-discord-rpc uninstall");
    Ok(())
}

#[cfg(windows)]
fn unregister() -> Result<(), String> {
    let _ = Command::new("schtasks").args(["/End", "/TN", TASK_NAME]).status();
    let _ = Command::new("schtasks").args(["/Delete", "/F", "/TN", TASK_NAME]).status();
    println!("Uninstalled. Your sign-in (config.json) is kept; revoke it in Account → Active Sessions if you like.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_options() {
        let a: Vec<String> = ["--config-only", "--bridge-url", "https://x", "--identifier", "me"].iter().map(|s| s.to_string()).collect();
        let o = parse(&a).unwrap();
        assert!(o.config_only && !o.force);
        assert_eq!(o.login_args, vec!["--bridge-url", "https://x", "--identifier", "me"]);
        assert!(parse(&["--token".to_string()]).is_err());
        assert!(parse(&["--nope".to_string()]).is_err());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn picks_the_running_init() {
        assert_eq!(pick_init(None, true, false), Init::OpenRc);
        assert_eq!(pick_init(None, false, true), Init::Systemd);
        assert_eq!(pick_init(None, false, false), Init::Systemd);
        assert_eq!(pick_init(Some("OpenRC"), false, true), Init::OpenRc);
        assert_eq!(pick_init(Some("systemd"), true, false), Init::Systemd);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn openrc_script_quotes_and_supervises() {
        let s = rc_script(Path::new("/home/it's me/.local/bin/lumisound-discord-rpc"), Path::new("/home/x/.local/state/lumisound-discord-rpc.log"));
        assert!(s.starts_with("#!/sbin/openrc-run\n"));
        assert!(s.contains("supervisor=supervise-daemon\n"));
        assert!(s.contains("command='/home/it'\\''s me/.local/bin/lumisound-discord-rpc'\n"));
        assert!(s.contains("output_log='/home/x/.local/state/lumisound-discord-rpc.log'\n"));
        assert!(s.contains("respawn_delay=15\n") && s.contains("respawn_max=10\n"));
        assert!(s.contains("mkdir -p '/home/x/.local/state'"));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn unit_quotes_odd_paths() {
        assert!(unit_text(Path::new("/home/a/.local/bin/lumisound-discord-rpc")).contains("ExecStart=/home/a/.local/bin/lumisound-discord-rpc\n"));
        assert!(unit_text(Path::new("/home/a b/rpc")).contains("ExecStart=\"/home/a b/rpc\"\n"));
    }
}
