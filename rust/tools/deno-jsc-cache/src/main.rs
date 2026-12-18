//! `deno-jsc-cache`: installed as `deno` in the images that run yt-dlp, with
//! the real deno moved to `DENO_REAL` (default `/usr/local/lib/deno/deno`).
//!
//! yt-dlp solves YouTube's JS challenges (EJS) by piping one script to
//! `deno run ... -`: the solver library + core, then
//! `jsc.default({"type":"player","player":"<2.5-3.5 MB player JS>",...})`.
//! Parsing and rewriting that player is almost all of the work, and yt-dlp does
//! it again on every run: it can feed the solver an already *preprocessed*
//! player, but ships that cache switched off (no rotation for the big files).
//!
//! This shim adds the cache: the first run for a player asks for the
//! preprocessed player (yt-dlp already sets `output_preprocessed`), stores it
//! keyed by SHA-256 of solver + player, and later runs for the same player send
//! `{"type":"preprocessed",...}` instead. Measured 2026-12-18 on deno 2.9.9:
//! 1.7-2.8 s CPU / 310-365 MB peak per run -> 0.5-0.6 s / 106-131 MB, same answers.
//!
//! Never worse than plain deno: anything that is not a solver call (`deno
//! --version`, other scripts) runs the real deno unchanged; a cached run that
//! fails or answers with an error drops the entry and solves from the raw player.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio, exit};
use std::time::{Duration, Instant, SystemTime};

const MARK: &str = "jsc.default(";
/// Players kept (~4-5 MB each). YouTube serves a few at a time (one per client)
/// and moves to new builds every few days.
const KEEP: usize = 8;
const PREPROCESSED: &str = "preprocessed_player";
const HEADER: &str = "//jsc-raw-ms=";
const DEFAULT_RAW_MS: u64 = 2500;
const MAX_PAD_MS: u64 = 15_000;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let real = std::env::var("DENO_REAL").unwrap_or_else(|_| "/usr/local/lib/deno/deno".into());
    if !is_stdin_run(&args) {
        let e = Command::new(&real).args(&args).exec();
        eprintln!("deno-jsc-cache: cannot run {real}: {e}");
        exit(127);
    }
    let mut input = Vec::new();
    if let Err(e) = io::stdin().read_to_end(&mut input) {
        eprintln!("deno-jsc-cache: cannot read stdin: {e}");
        exit(1);
    }
    match solve(&real, &args, &input, &cache_dir()) {
        Ok(code) => exit(code),
        Err(e) => {
            eprintln!("deno-jsc-cache: cannot run {real}: {e}");
            exit(1);
        }
    }
}

/// `deno run [flags] -`: a script piped on stdin, the only way yt-dlp calls it.
fn is_stdin_run(args: &[String]) -> bool {
    args.first().is_some_and(|a| a == "run") && args.last().is_some_and(|a| a == "-")
}

fn cache_dir() -> PathBuf {
    let env = |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    env("JSC_CACHE_DIR")
        .or_else(|| env("XDG_CACHE_HOME").map(|d| d.join("deno-jsc-cache")))
        .or_else(|| env("HOME").map(|d| d.join(".cache/deno-jsc-cache")))
        .unwrap_or_else(|| PathBuf::from("/tmp/deno-jsc-cache"))
}

/// The script split around the solver call's JSON argument.
struct Call<'a> {
    head: &'a str,
    data: Map<String, Value>,
    tail: &'a str,
}

fn parse(src: &str) -> Option<Call<'_>> {
    let at = src.rfind(MARK)? + MARK.len();
    let mut it = serde_json::Deserializer::from_str(&src[at..]).into_iter::<Value>();
    let Value::Object(data) = it.next()?.ok()? else { return None };
    let end = at + it.byte_offset();
    Some(Call { head: &src[..at], data, tail: &src[end..] })
}

/// Cache key: the solver scripts (their version decides the preprocessed
/// format) and the player itself, so a new build of either is a new entry.
fn key(head: &str, player: &str) -> String {
    let mut h = Sha256::new();
    h.update(head.as_bytes());
    h.update([0]);
    h.update(player.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The same script asking the solver to use a preprocessed player.
fn with_preprocessed(call: &Call, preprocessed: String) -> String {
    let mut d = Map::new();
    d.insert("type".into(), "preprocessed".into());
    d.insert(PREPROCESSED.into(), Value::String(preprocessed));
    d.insert("requests".into(), call.data.get("requests").cloned().unwrap_or(Value::Array(vec![])));
    format!("{}{}{}", call.head, Value::Object(d), call.tail)
}

/// A solver answer with no error anywhere in it.
fn answer_ok(out: &[u8]) -> bool {
    let Ok(v) = serde_json::from_slice::<Value>(out) else { return false };
    let is_err = |v: &Value| v.get("type").and_then(Value::as_str) == Some("error");
    !is_err(&v)
        && v.get("responses")
            .and_then(Value::as_array)
            .is_some_and(|r| !r.iter().any(is_err))
}

/// Runs the real deno with `input` on stdin; stderr goes straight through.
fn run(real: &str, args: &[String], input: &[u8]) -> io::Result<(i32, Vec<u8>)> {
    let mut child = Command::new(real)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    // Feed stdin while reading stdout: both are megabytes, so either side
    // alone could fill its pipe and stall.
    let out = std::thread::scope(|s| {
        s.spawn(move || {
            let _ = stdin.write_all(input);
        });
        child.wait_with_output()
    })?;
    Ok((out.status.code().unwrap_or(1), out.stdout))
}

fn emit(out: &[u8]) -> io::Result<()> {
    let mut o = io::stdout().lock();
    o.write_all(out)?;
    o.flush()
}

fn solve(real: &str, args: &[String], input: &[u8], dir: &Path) -> io::Result<i32> {
    let call = std::str::from_utf8(input)
        .ok()
        .and_then(parse)
        .filter(|c| c.data.get("type").and_then(Value::as_str) == Some("player"));
    let Some(call) = call else {
        // Not a solver call this version understands: plain deno.
        let (code, out) = run(real, args, input)?;
        emit(&out)?;
        return Ok(code);
    };
    let player = call.data.get("player").and_then(Value::as_str).unwrap_or_default();
    let path = dir.join(format!("{}.js", key(call.head, player)));

    if let Ok(entry) = fs::read_to_string(&path) {
        let started = Instant::now();
        let (raw_ms, pre) = split_entry(entry);
        let (code, out) = run(real, args, with_preprocessed(&call, pre).as_bytes())?;
        if code == 0 && answer_ok(&out) {
            touch(&path);
            pad_to(started, raw_ms);
            emit(&out)?;
            return Ok(0);
        }
        // Stale or broken entry: forget it and solve from the raw player.
        let _ = fs::remove_file(&path);
    }

    let started = Instant::now();
    let (code, out) = run(real, args, input)?;
    let raw_ms = started.elapsed().as_millis() as u64;
    let out = if code == 0 { store(dir, &path, &out, raw_ms).unwrap_or(out) } else { out };
    emit(&out)?;
    Ok(code)
}

/// Saves the preprocessed player from a raw run and returns the answer without
/// it (yt-dlp ignores the field; dropping it saves parsing ~5 MB of JSON).
fn store(dir: &Path, path: &Path, out: &[u8], raw_ms: u64) -> Option<Vec<u8>> {
    if !answer_ok(out) {
        return None;
    }
    let Value::Object(mut v) = serde_json::from_slice::<Value>(out).ok()? else { return None };
    let Some(Value::String(pre)) = v.remove(PREPROCESSED) else { return None };
    if fs::create_dir_all(dir).is_ok() {
        // Write then rename: concurrent yt-dlp runs never read half a file.
        let tmp = dir.join(format!(".{}.tmp", std::process::id()));
        if fs::write(&tmp, format!("{HEADER}{raw_ms}\n{pre}")).is_ok() && fs::rename(&tmp, path).is_ok() {
            prune(dir, KEEP);
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
    let mut clean = serde_json::to_vec(&Value::Object(v)).ok()?;
    clean.push(b'\n');
    Some(clean)
}

/// An entry is `//jsc-raw-ms=<how long the raw solve took>\n` + the
/// preprocessed player. Entries without the header (or a bad one) pad by
/// `DEFAULT_RAW_MS`.
fn split_entry(entry: String) -> (u64, String) {
    if let Some(rest) = entry.strip_prefix(HEADER)
        && let Some((ms, pre)) = rest.split_once('\n')
        && let Ok(ms) = ms.parse()
    {
        return (ms, pre.to_owned());
    }
    (DEFAULT_RAW_MS, entry)
}

/// A cache hit answers 1-2 s sooner than the raw solve, and YouTube answers
/// 403 to a stream URL fetched too soon after its player request (measured
/// 2026-12-18: hit + immediate fetch failed, the same URL 2-6 s later
/// played). So a hit returns no earlier than the raw solve would have: the
/// timing YouTube sees is unchanged, the CPU and memory saving stays (the
/// real deno has already exited; this process just sleeps).
/// `JSC_HIT_PAD=0` turns it off.
fn pad_to(started: Instant, raw_ms: u64) {
    if std::env::var("JSC_HIT_PAD").is_ok_and(|v| v == "0") {
        return;
    }
    let target = Duration::from_millis(raw_ms.min(MAX_PAD_MS));
    if let Some(left) = target.checked_sub(started.elapsed()) {
        std::thread::sleep(left);
    }
}

/// Marks an entry as just used (pruning keeps the most recently used).
fn touch(path: &Path) {
    if let Ok(f) = File::options().append(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".js"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (_, p) in entries.into_iter().skip(keep) {
        let _ = fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "var lib = {};\nfunction f(){ return 'jsc.default(' }\n\
        console.log(JSON.stringify(jsc.default({\"type\":\"player\",\"player\":\"var p = \\\"x)\\\";\",\
        \"requests\":[{\"type\":\"n\",\"challenges\":[\"abc\"]}],\"output_preprocessed\":true})));\n        ";

    #[test]
    fn parses_the_last_solver_call() {
        let c = parse(SCRIPT).unwrap();
        assert!(c.head.ends_with("jsc.default("));
        assert_eq!(c.data["type"], "player");
        assert_eq!(c.data["player"], "var p = \"x)\";");
        assert!(c.tail.starts_with(")));"));
    }

    #[test]
    fn rewrites_to_preprocessed_keeping_the_rest() {
        let c = parse(SCRIPT).unwrap();
        let s = with_preprocessed(&c, "PRE".into());
        let c2 = parse(&s).unwrap();
        assert_eq!(c2.head, c.head);
        assert_eq!(c2.tail, c.tail);
        assert_eq!(c2.data["type"], "preprocessed");
        assert_eq!(c2.data[PREPROCESSED], "PRE");
        assert_eq!(c2.data["requests"], c.data["requests"]);
        assert!(c2.data.get("player").is_none());
    }

    #[test]
    fn key_changes_with_solver_or_player() {
        let a = key("solver-1", "player-1");
        assert_eq!(a, key("solver-1", "player-1"));
        assert_ne!(a, key("solver-2", "player-1"));
        assert_ne!(a, key("solver-1", "player-2"));
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn answer_ok_rejects_errors() {
        assert!(answer_ok(br#"{"type":"result","responses":[{"type":"result","data":{}}]}"#));
        assert!(!answer_ok(br#"{"type":"error","error":"x"}"#));
        assert!(!answer_ok(br#"{"type":"result","responses":[{"type":"error","error":"x"}]}"#));
        assert!(!answer_ok(b"not json"));
    }

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jsc-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn store_saves_player_and_strips_it_from_the_answer() {
        let d = tmpdir("store");
        let p = d.join("k.js");
        let out = br#"{"type":"result","responses":[{"type":"result","data":{"abc":"xyz"}}],"preprocessed_player":"PRE"}"#;
        let clean = store(&d, &p, out, 1234).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "//jsc-raw-ms=1234\nPRE");
        assert_eq!(split_entry(fs::read_to_string(&p).unwrap()), (1234, "PRE".to_string()));
        let v: Value = serde_json::from_slice(&clean).unwrap();
        assert!(v.get(PREPROCESSED).is_none());
        assert_eq!(v["responses"][0]["data"]["abc"], "xyz");
        // An error answer is never stored.
        assert!(store(&d, &d.join("e.js"), br#"{"type":"error","error":"x","preprocessed_player":"P"}"#, 1).is_none());
        assert!(!d.join("e.js").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn prune_keeps_the_most_recent() {
        let d = tmpdir("prune");
        fs::create_dir_all(&d).unwrap();
        let base = SystemTime::now() - std::time::Duration::from_secs(100);
        for i in 0..5u64 {
            let p = d.join(format!("{i}.js"));
            fs::write(&p, "x").unwrap();
            File::options().append(true).open(&p).unwrap()
                .set_modified(base + std::time::Duration::from_secs(i)).unwrap();
        }
        fs::write(d.join("other.txt"), "x").unwrap();
        prune(&d, 2);
        let mut left: Vec<String> = fs::read_dir(&d).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["3.js", "4.js", "other.txt"]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn entries_without_a_header_use_the_default() {
        assert_eq!(split_entry("var x;".into()), (DEFAULT_RAW_MS, "var x;".to_string()));
        assert_eq!(split_entry("//jsc-raw-ms=abc\nP".into()).0, DEFAULT_RAW_MS);
        assert_eq!(split_entry("//jsc-raw-ms=7\nline1\nline2".into()), (7, "line1\nline2".to_string()));
    }

    #[test]
    fn pad_waits_out_the_raw_time_only() {
        let t = Instant::now();
        pad_to(t, 150);
        assert!(t.elapsed() >= Duration::from_millis(150));
        let t = Instant::now() - Duration::from_millis(500);
        let before = Instant::now();
        pad_to(t, 100); // already past: no wait
        assert!(before.elapsed() < Duration::from_millis(50));
    }

    #[test]
    fn only_stdin_runs_are_solver_calls() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_stdin_run(&v(&["run", "--ext=js", "-"])));
        assert!(!is_stdin_run(&v(&["--version"])));
        assert!(!is_stdin_run(&v(&["run", "script.js"])));
    }
}
