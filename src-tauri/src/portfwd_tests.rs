// Port forwarding tests. The watcher ones use a fake «ssh» (PowerShell that opens the -L local port);
// the test against a REAL server is `real_server` (ignored: needs ORCH_PFWD_TEST=user@host:port:key).
use super::*;
use std::io::Write;
use std::net::TcpStream;

fn dest() -> Dest {
    Dest { user: Some("demo".into()), host: "example.org".into(), port: 2222, jump: Some("bastion".into()), ..Default::default() }
}

#[test]
fn args_bind_only_loopback_and_keep_security() {
    let a = tunnel_args(&dest(), 3001, 3000);
    let j = a.join(" ");
    assert!(j.contains("-L 127.0.0.1:3001:localhost:3000"), "{j}");
    assert!(j.contains("-N"));
    assert!(j.contains("ExitOnForwardFailure=yes"));
    assert!(j.contains("StrictHostKeyChecking=yes"));
    assert!(j.contains("ServerAliveInterval="));
    assert!(j.contains("-J bastion"));
    assert!(!j.contains("ClearAllForwardings"), "would erase the -L: {j}");
    assert!(!j.contains("0.0.0.0"));
    // Everything of ours goes BEFORE `--` and the target is last.
    let dd = a.iter().position(|x| x == "--").unwrap();
    assert!(a.iter().position(|x| x == "-L").unwrap() < dd);
    assert_eq!(a.last().unwrap(), "demo@example.org");
}

#[test]
fn pick_port_same_or_next() {
    let none = HashSet::new();
    assert_eq!(pick_port(3000, &none, |_| true), Some(3000));
    assert_eq!(pick_port(3000, &none, |p| p != 3000), Some(3001));
    let taken: HashSet<u16> = [3000, 3001].into_iter().collect();
    assert_eq!(pick_port(3000, &taken, |p| p != 3002), Some(3003));
    assert_eq!(pick_port(65535, &none, |_| false), None);
    assert_eq!(pick_port(65535, &none, |_| true), Some(65535));
    assert_eq!(pick_port(0, &none, |_| true), Some(1));
    assert_eq!(pick_port(8000, &none, |_| false), None);
}

#[test]
fn pick_port_real_socket() {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let busy = l.local_addr().unwrap().port();
    assert!(!local_free(busy));
    let got = pick_port(busy, &HashSet::new(), local_free).unwrap();
    assert_ne!(got, busy);
    assert!(got > busy);
}

#[test]
fn bind_failure_detected() {
    assert!(is_bind_failure("bind [127.0.0.1]:3000: Address already in use\r\nchannel_setup_fwd_listener_tcpip: cannot listen to port: 3000\r\nCould not request local forwarding."));
    assert!(!is_bind_failure("ssh: connect to host x port 22: Connection refused"));
}

#[test]
fn backoff_doubles_with_cap() {
    let (f, m) = (Duration::from_secs(1), Duration::from_secs(30));
    let v: Vec<u64> = (1..=8).map(|n| backoff(n, f, m).as_secs()).collect();
    assert_eq!(v, vec![1, 2, 4, 8, 16, 30, 30, 30]);
    assert_eq!(backoff(0, f, m).as_secs(), 1);
    assert_eq!(backoff(1000, f, m).as_secs(), 30);
}

#[test]
fn rejects_bad_requests() {
    let m = Manager::new(Arc::new(SshSpawner), Cfg::default());
    let mut d = dest();
    d.host = "-oProxyCommand=calc".into();
    assert!(m.start(FwdReq { dest: d, remote_port: 3000, local_port: None }).is_err());
    assert!(m.start(FwdReq { dest: dest(), remote_port: 0, local_port: None }).is_err());
    assert!(m.start(FwdReq { dest: dest(), remote_port: 3000, local_port: Some(0) }).is_err());
    assert!(m.list().is_empty());
}

// ---------- watching with a fake ssh ----------

/// Fake «ssh»: PowerShell that opens 127.0.0.1:<-L local port> (as ssh would) or exits with an ssh error.
struct Fake {
    mode: &'static str,
}
impl Spawner for Fake {
    fn spawn(&self, args: &[String], _env: &[(String, String)]) -> std::io::Result<Child> {
        let l = &args[args.iter().position(|x| x == "-L").unwrap() + 1];
        let local: u16 = l.split(':').nth(1).unwrap().parse().unwrap();
        // When the port is taken (by another program, or by the watcher's own check that it is listening, which binds it
        // for an instant), real ssh with ExitOnForwardFailure says so in these words and exits with 255. The fake said
        // "fake: Only one usage of each socket address..." instead, which the watcher rightly took for an unknown error
        // and gave up on (state Error), so the test failed now and then on a clash that ssh itself would have survived.
        let ps = match self.mode {
            "up" => format!("try {{ $l=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,{local});$l.Start();Start-Sleep 60 }} catch {{ [Console]::Error.WriteLine('bind [127.0.0.1]:{local}: Address already in use'); [Console]::Error.WriteLine('channel_setup_fwd_listener_tcpip: cannot listen to port: {local}'); [Console]::Error.WriteLine('Could not request local forwarding.'); exit 255 }}"),
            "auth" => "[Console]::Error.WriteLine('demo@example.org: Permission denied (publickey).');exit 255".into(),
            _ => "[Console]::Error.WriteLine('ssh: connect to host example.org port 2222: Connection refused');exit 255".into(),
        };
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command", &ps]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        c.spawn()
    }
}

/// Short retry delays. The up timeout stays generous: it is how long a cold PowerShell may take to start on a busy runner,
/// and none of these tests is about it.
fn fast() -> Cfg {
    Cfg { first_delay: Duration::from_millis(300), max_delay: Duration::from_secs(1), up_timeout: Duration::from_secs(30) }
}

fn wait_for(m: &Manager, id: &str, secs: u64, f: impl Fn(&Snap) -> bool) -> Snap {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let s = m.list().into_iter().find(|s| s.id == id).expect("tunnel");
        if f(&s) {
            return s;
        }
        assert!(Instant::now() < end, "timeout: {s:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pid_alive(pid: u32) -> bool {
    let out = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

/// Polls `f` until it holds or `secs` pass (killing a process and freeing its port are not instant).
fn eventually(secs: u64, f: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if f() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A port held by "another program", with the next one free, outside the range Windows hands out to bind(0) and to
/// outgoing connections (49152-65535). The other tests of this binary run in parallel and take ports there all the
/// time: one of them took the tunnel's port while it was down, and it came back on another one (which is right, but
/// not what this test checks). The start is spread by pid and time so that two runs at once don't meet either.
fn held_port() -> TcpListener {
    let seed = std::process::id() as u64 ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos() as u64;
    for i in 0..4000u64 {
        let p = 20_000 + ((seed.wrapping_mul(7919) + i * 211) % 25_000) as u16;
        if let Ok(l) = TcpListener::bind(("127.0.0.1", p)) {
            if local_free(p + 1) {
                return l;
            }
        }
    }
    panic!("no free pair of ports between 20000 and 45000");
}

fn kill_pid(pid: u32) {
    let _ = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
}

#[test]
fn supervise_up_down_up_and_shutdown() {
    let m = Manager::new(Arc::new(Fake { mode: "up" }), fast());
    // Preferred port taken by another program: the tunnel picks the next free one.
    let hold = held_port();
    let busy = hold.local_addr().unwrap().port();
    let s0 = m.start(FwdReq { dest: dest(), remote_port: 3000, local_port: Some(busy) }).unwrap();
    let up = wait_for(&m, &s0.id, 45, |s| s.state == State::Up);
    assert_ne!(up.local_port, busy);
    let pid = up.pid.unwrap();
    // Asking for the same tunnel again doesn't create another one.
    assert_eq!(m.start(FwdReq { dest: dest(), remote_port: 3000, local_port: None }).unwrap().id, s0.id);
    assert_eq!(m.list().len(), 1);
    // The «ssh» dies: it is marked down and comes back on its own, on the SAME local port (the URL doesn't change).
    kill_pid(pid);
    // Down, or already replaced by the next one (if this thread was not scheduled during the whole gap).
    wait_for(&m, &s0.id, 10, |s| s.state != State::Up || s.pid != Some(pid));
    let back = wait_for(&m, &s0.id, 45, |s| s.state == State::Up && s.pid != Some(pid));
    assert_eq!(back.local_port, up.local_port);
    let pid2 = back.pid.unwrap();
    m.shutdown();
    assert!(m.list().is_empty());
    assert!(eventually(10, || !pid_alive(pid2)), "orphan ssh after shutdown");
    assert!(eventually(10, || local_free(up.local_port)), "port {} still taken after shutdown", up.local_port);
}

#[test]
fn supervise_network_retries_auth_stops() {
    let m = Manager::new(Arc::new(Fake { mode: "net" }), fast());
    let s = m.start(FwdReq { dest: dest(), remote_port: 4000, local_port: None }).unwrap();
    let d = wait_for(&m, &s.id, 20, |s| s.state == State::Down && s.attempt >= 2);
    assert!(d.error.as_deref().unwrap_or("").contains("Connection refused"), "{d:?}");
    m.stop(&s.id);
    assert!(m.list().is_empty());

    let m = Manager::new(Arc::new(Fake { mode: "auth" }), fast());
    let s = m.start(FwdReq { dest: dest(), remote_port: 4000, local_port: None }).unwrap();
    let e = wait_for(&m, &s.id, 20, |s| s.state == State::Error);
    assert_eq!(e.attempt, 0, "a bad password is not retried");
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(m.list()[0].state, State::Error);
}

// ---------- real server ----------

fn http_get(port: u16) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n").unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

/// `ORCH_PFWD_TEST=user@host:port:key_path`; the remote must run `python3 -m http.server 8765 --bind 127.0.0.1`.
#[test]
#[ignore]
fn real_server() {
    let spec = std::env::var("ORCH_PFWD_TEST").expect("ORCH_PFWD_TEST");
    let mut it = spec.splitn(4, ':');
    let (uh, port, key) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap().to_string() + &it.next().map(|r| format!(":{r}")).unwrap_or_default());
    let (user, host) = uh.split_once('@').unwrap();
    let d = Dest { user: Some(user.into()), host: host.into(), port: port.parse().unwrap(), identity: Some(key), identities_only: true, ..Default::default() };
    let m = Manager::new(Arc::new(SshSpawner), Cfg { first_delay: Duration::from_millis(500), ..Cfg::default() });

    let t0 = Instant::now();
    let s = m.start(FwdReq { dest: d.clone(), remote_port: 8765, local_port: None }).unwrap();
    let up = wait_for(&m, &s.id, 30, |s| s.state == State::Up);
    eprintln!("up in {:?}: 127.0.0.1:{} -> remote 8765 (pid {:?})", t0.elapsed(), up.local_port, up.pid);
    let r = http_get(up.local_port);
    eprintln!("GET 1: {}", r.lines().next().unwrap_or(""));
    assert!(r.starts_with("HTTP/1.0 200"), "{r}");

    // Kill the ssh: down and recovered.
    let pid = up.pid.unwrap();
    let tk = Instant::now();
    kill_pid(pid);
    let down = wait_for(&m, &s.id, 10, |s| s.state != State::Up);
    eprintln!("after killing pid {pid}: {:?} in {:?}", down.state, tk.elapsed());
    let back = wait_for(&m, &s.id, 30, |s| s.state == State::Up && s.pid != Some(pid));
    eprintln!("recovered in {:?} (attempt {}, port {})", tk.elapsed(), down.attempt, back.local_port);
    assert_eq!(back.local_port, up.local_port);
    assert!(http_get(back.local_port).starts_with("HTTP/1.0 200"));

    // Local port taken by another program: picks the next free one and works.
    m.stop(&s.id);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!pid_alive(back.pid.unwrap()), "stop leaves the ssh alive");
    let hold = TcpListener::bind(("127.0.0.1", up.local_port)).unwrap();
    let s2 = m.start(FwdReq { dest: d.clone(), remote_port: 8765, local_port: None }).unwrap();
    let up2 = wait_for(&m, &s2.id, 30, |s| s.state == State::Up);
    eprintln!("with {} taken -> local {}", up.local_port, up2.local_port);
    assert_ne!(up2.local_port, up.local_port);
    assert!(http_get(up2.local_port).starts_with("HTTP/1.0 200"));
    drop(hold);

    // Remote port with nobody: the tunnel comes up (ssh doesn't know until it connects) but the request goes nowhere.
    let s3 = m.start(FwdReq { dest: d.clone(), remote_port: 8799, local_port: None }).unwrap();
    let up3 = wait_for(&m, &s3.id, 30, |s| s.state == State::Up);
    let r3 = http_get(up3.local_port);
    eprintln!("remote 8799 without a server: {}-byte response", r3.len());
    assert!(r3.is_empty());

    // Exit: no ssh is left alive.
    let pids: Vec<u32> = m.list().iter().filter_map(|s| s.pid).collect();
    m.shutdown();
    std::thread::sleep(Duration::from_millis(500));
    for p in &pids {
        assert!(!pid_alive(*p), "orphan ssh {p}");
    }
    eprintln!("shutdown: {} ssh closed, 0 alive", pids.len());
}

