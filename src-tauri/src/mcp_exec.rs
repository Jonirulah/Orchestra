//! Running a remote command for the MCP tool `run_command` (see mcp.rs).
//!
//! One `ssh` process per call, no terminal, no local shell (arguments as an array), with the same policy as the
//! server metrics (`remote_metrics::base_args`): always `StrictHostKeyChecking=yes`, secret only via the vault's
//! askpass (the environment carries the entry NAME, never the secret). Output is capped per stream and the
//! process is killed when the deadline expires.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::mcp::{CommandRunner, RunOutput, RunRequest};
use crate::remote_metrics::{base_args, build_env};

/// Max bytes kept per stream (stdout and stderr).
pub const MAX_STREAM: usize = 64 * 1024;

/// Reads a whole stream but keeps only the first `cap` bytes (the rest is discarded so the child doesn't block).
fn drain(mut r: impl Read + Send + 'static, cap: usize) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut keep: Vec<u8> = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = cap.saturating_sub(keep.len());
                    if room >= n {
                        keep.extend_from_slice(&buf[..n]);
                    } else {
                        keep.extend_from_slice(&buf[..room]);
                        truncated = true;
                    }
                }
            }
        }
        (keep, truncated)
    })
}

/// Launches `cmd` (already built), waits up to `timeout` and returns what was collected. On expiry, kills the process.
pub fn run_process(cmd: Command, timeout: Duration, cap: usize) -> RunOutput {
    run_process_stdin(cmd, Stdio::null(), timeout, cap)
}

/// Same as `run_process`, but with the given standard input (e.g. a file uploaded over ssh).
pub fn run_process_stdin(cmd: Command, stdin: Stdio, timeout: Duration, cap: usize) -> RunOutput {
    run_with(cmd, stdin, None, timeout, cap, None)
}

/// `run_process_stdin` / `run_process_input` for a call with an in-app login channel (sshprompt.rs): the ticket can kill
/// the child (Cancel), and time spent on a login dialog does not count toward `timeout`. The command must already carry
/// the ticket's environment.
pub fn run_process_login(cmd: Command, stdin: Stdio, input: Option<Vec<u8>>, timeout: Duration, cap: usize, ticket: &crate::sshprompt::Ticket) -> RunOutput {
    run_with(cmd, stdin, input, timeout, cap, Some(ticket))
}

/// Same as `run_process`, with `input` written to the child's standard input (then closed). Used to send a script to
/// a constant remote `sh -s` (remote_claude.rs), so nothing from the script travels as an argument.
pub fn run_process_input(cmd: Command, input: Vec<u8>, timeout: Duration, cap: usize) -> RunOutput {
    run_with(cmd, Stdio::piped(), Some(input), timeout, cap, None)
}

fn run_with(mut cmd: Command, stdin: Stdio, input: Option<Vec<u8>>, timeout: Duration, cap: usize, ticket: Option<&crate::sshprompt::Ticket>) -> RunOutput {
    cmd.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return RunOutput { spawn_error: Some(format!("could not run ssh: {e}")), ..Default::default() };
        }
    };
    // Written from a thread: a child that doesn't read its input must not block us (the deadline still applies).
    if let (Some(data), Some(mut w)) = (input, child.stdin.take()) {
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = w.write_all(&data);
        });
    }
    let out = child.stdout.take().map(|s| drain(s, cap));
    let err = child.stderr.take().map(|s| drain(s, cap));
    let child = Arc::new(parking_lot::Mutex::new(child));
    if let Some(t) = ticket {
        let ch = child.clone();
        t.on_kill(move || {
            let _ = ch.lock().kill();
        });
    }
    let mut end = Instant::now() + timeout;
    let mut timed_out = false;
    let mut code: Option<i32> = None;
    let mut last = Instant::now();
    loop {
        match child.lock().try_wait() {
            Ok(Some(st)) => {
                code = st.code();
                break;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        // A login dialog on screen: its time is not the command's.
        let now = Instant::now();
        if ticket.is_some_and(|t| t.prompting()) {
            end += now - last;
        }
        last = now;
        if now >= end {
            timed_out = true;
            let mut c = child.lock();
            let _ = c.kill();
            let _ = c.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let (so, t1) = out.map(|h| h.join().unwrap_or_default()).unwrap_or_default();
    let (se, t2) = err.map(|h| h.join().unwrap_or_default()).unwrap_or_default();
    RunOutput {
        stdout: so,
        stderr: se,
        exit_code: code,
        truncated: t1 || t2,
        timed_out,
        spawn_error: None,
    }
}

/// Real launcher: `ssh` with the validated arguments and the agent's command as ONE single argument.
pub struct SshRunner;

impl SshRunner {
    pub fn command_for(req: &RunRequest) -> Command {
        let mut a = base_args(&req.dest);
        a.push(req.cmd.clone());
        let mut c = Command::new("ssh");
        c.args(a);
        for (k, v) in build_env(&req.dest) {
            c.env(k, v);
        }
        c
    }
}

impl CommandRunner for SshRunner {
    fn run(&self, req: &RunRequest) -> RunOutput {
        run_process(SshRunner::command_for(req), req.timeout, MAX_STREAM)
    }
}

pub fn ssh_runner() -> Arc<dyn CommandRunner> {
    Arc::new(SshRunner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        if cfg!(windows) {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            c
        }
    }

    #[test]
    fn captures_stdout_stderr_and_exit_code() {
        let o = run_process(
            sh(if cfg!(windows) { "[Console]::Out.Write('out'); [Console]::Error.Write('err'); exit 3" } else { "printf out; printf err >&2; exit 3" }),
            Duration::from_secs(30),
            1024,
        );
        assert_eq!(String::from_utf8_lossy(&o.stdout), "out");
        assert_eq!(String::from_utf8_lossy(&o.stderr), "err");
        assert_eq!(o.exit_code, Some(3));
        assert!(!o.truncated && !o.timed_out && o.spawn_error.is_none());
    }

    #[test]
    fn timeout_kills_the_process() {
        let t = Instant::now();
        let o = run_process(sh(if cfg!(windows) { "Start-Sleep -Seconds 60" } else { "sleep 60" }), Duration::from_millis(800), 1024);
        assert!(o.timed_out, "must flag the timeout");
        assert!(o.exit_code.is_none());
        assert!(t.elapsed() < Duration::from_secs(20), "did not wait for the process: {:?}", t.elapsed());
    }

    #[test]
    fn output_is_truncated_per_stream_without_blocking() {
        let o = run_process(
            sh(if cfg!(windows) { "[Console]::Out.Write('x' * 200000)" } else { "head -c 200000 /dev/zero | tr '\\0' x" }),
            Duration::from_secs(30),
            1000,
        );
        assert_eq!(o.stdout.len(), 1000);
        assert!(o.truncated);
        assert_eq!(o.exit_code, Some(0));
    }

    #[test]
    fn missing_binary_is_a_spawn_error() {
        let o = run_process(Command::new("orchestra-no-such-binary-xyz"), Duration::from_secs(5), 100);
        assert!(o.spawn_error.is_some());
    }

    #[test]
    fn ssh_command_uses_strict_hostkey_one_remote_arg_and_no_secrets_in_args() {
        use crate::remote_metrics::Dest;
        let req = RunRequest {
            dest: Dest { user: Some("deploy".into()), host: "h.example.com".into(), port: 2222, secret_key: Some("host:h1:password".into()), ..Default::default() },
            cmd: "echo 'a b'; ls -l".into(),
            timeout: Duration::from_secs(5),
        };
        let c = SshRunner::command_for(&req);
        let args: Vec<String> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.contains(&"StrictHostKeyChecking=yes".to_string()));
        assert_eq!(args.last().unwrap(), "echo 'a b'; ls -l", "the command goes as a single final argument");
        let dash = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(args[dash + 1], "deploy@h.example.com");
        assert_eq!(args.len(), dash + 3);
        assert!(!args.iter().any(|a| a == "sh" || a == "-s"));
        // The environment only carries the NAME of the vault entry.
        let envs: Vec<(String, String)> = c.get_envs().filter_map(|(k, v)| v.map(|v| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))).collect();
        assert!(envs.iter().any(|(k, v)| k == "ORCHESTRA_ASKPASS_KEY" && v == "host:h1:password"));
    }
}
