//! Process classification and ownership (which Orchestra pane a process belongs to). Pure: no I/O.
//!
//! Ownership: a process belongs to a pane when walking up its parents reaches the pane's root process (the shell
//! Orchestra spawned). Windows reuses pids and does not re-parent orphans, so a parent only counts if it started no later
//! than the child (a reused pid started later is someone else); the walk has a depth cap and stops on cycles.

use std::collections::{HashMap, HashSet};

/// What the walk needs of each process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub parent: Option<u32>,
    /// Start time (epoch s).
    pub start: u64,
}

/// Slack between parent and child start times (whole seconds on both sides).
const START_SLACK: u64 = 1;
const MAX_DEPTH: usize = 64;

/// pid -> index of the root in `roots` it descends from. A root maps to itself.
pub fn owners(nodes: &HashMap<u32, Node>, roots: &[u32]) -> HashMap<u32, usize> {
    let root_ix: HashMap<u32, usize> = roots.iter().enumerate().map(|(i, p)| (*p, i)).collect();
    let mut memo: HashMap<u32, Option<usize>> = HashMap::new();
    for &pid in nodes.keys() {
        resolve(pid, nodes, &root_ix, &mut memo);
    }
    memo.into_iter().filter_map(|(k, v)| v.map(|v| (k, v))).collect()
}

fn resolve(pid: u32, nodes: &HashMap<u32, Node>, roots: &HashMap<u32, usize>, memo: &mut HashMap<u32, Option<usize>>) -> Option<usize> {
    if let Some(r) = memo.get(&pid) {
        return *r;
    }
    let mut chain = vec![pid];
    let mut seen: HashSet<u32> = HashSet::from([pid]);
    let mut cur = pid;
    let mut found: Option<usize> = None;
    let mut capped = false;
    loop {
        if let Some(&r) = roots.get(&cur) {
            found = Some(r);
            break;
        }
        if let Some(r) = memo.get(&cur) {
            found = *r;
            break;
        }
        if chain.len() > MAX_DEPTH {
            capped = true;
            break;
        }
        let Some(n) = nodes.get(&cur) else { break };
        let Some(par) = n.parent else { break };
        let Some(pn) = nodes.get(&par) else { break };
        // A parent started after the child is a reused pid: the real parent is gone.
        if pn.start > n.start + START_SLACK || !seen.insert(par) {
            break;
        }
        chain.push(par);
        cur = par;
    }
    // A walk cut by the cap knows nothing about the processes it went through: one of them may be a step away from its
    // root (the last one here can be the direct child of a pane's shell). Only the start is "no owner"; the others get
    // their own walk. Memoising the whole chain made the result depend on the order the map was walked in.
    if capped {
        memo.insert(pid, None);
        return None;
    }
    for p in chain {
        memo.insert(p, found);
    }
    found
}

/// A process started this long (s) after its pane's root was started by what runs in the pane later (a build, a dev server, a
/// test watcher), not with it (Claude's MCP servers start within seconds of Claude).
pub const LATE_SECS: u64 = 30;

/// Was a process of a pane (started at `start`, epoch s) started later on, rather than with the pane's root (`root_start`)?
pub fn started_late(start: u64, root_start: u64) -> bool {
    start > root_start.saturating_add(LATE_SECS)
}

/// Coarse kind of a process, from its executable name (and, for Python, whether it looks like ComfyUI).
pub fn kind_of(name: &str, comfy_hint: bool) -> &'static str {
    let n = name.to_ascii_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    if n.starts_with("godot") {
        "godot"
    } else if matches!(n, "cargo" | "rustc" | "rustdoc" | "clippy-driver" | "cargo-clippy" | "build-script-build") || n.starts_with("rust-") {
        "cargo"
    } else if matches!(n, "node" | "bun" | "deno") {
        "node"
    } else if n.starts_with("python") || n == "py" {
        if comfy_hint { "comfyui" } else { "python" }
    } else if let Some(kind) = crate::agent_kinds::machine_kind(n) {
        // kinds: "agy" | "claude" | "codex", from `process.machine` of the agent descriptors.
        kind
    } else {
        "other"
    }
}

/// Needs the command line to tell Python from ComfyUI? (Only then is it read, and never returned.)
pub fn needs_cmd(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("python") || n == "py.exe" || n == "py"
}

/// Does a command line / folder look like ComfyUI?
pub fn looks_comfy(text: &str) -> bool {
    text.to_ascii_lowercase().contains("comfyui")
}

/// Path for an agent: the user's home folder replaced by `~`, control characters removed, capped.
pub fn tidy_path(p: &str, home: Option<&str>) -> String {
    let mut s = p.trim_end_matches(['\\', '/']).to_string();
    if let Some(h) = home.map(|h| h.trim_end_matches(['\\', '/'])).filter(|h| !h.is_empty()) {
        if s.len() >= h.len() && s[..h.len()].eq_ignore_ascii_case(h) && (s.len() == h.len() || matches!(s.as_bytes()[h.len()], b'\\' | b'/')) {
            s = format!("~{}", &s[h.len()..]);
        }
    }
    crate::mcp::clean_text(&s, 200)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(parent: Option<u32>, start: u64) -> Node {
        Node { parent, start }
    }

    #[test]
    fn a_process_started_well_after_the_root_is_late() {
        assert!(!started_late(100, 100), "the root itself");
        assert!(!started_late(100 + LATE_SECS, 100), "started with it (an MCP server)");
        assert!(started_late(101 + LATE_SECS, 100), "started later (a build)");
        assert!(!started_late(50, 100), "a clock oddity: not late");
        assert!(!started_late(u64::MAX, u64::MAX), "no overflow");
    }

    #[test]
    fn descendants_map_to_their_pane() {
        // 100 = pane A shell; 101 claude; 102 bash; 103 godot. 200 = pane B shell; 201 cargo. 300 unrelated.
        let nodes = HashMap::from([
            (100, n(Some(1), 10)), (101, n(Some(100), 11)), (102, n(Some(101), 12)), (103, n(Some(102), 13)),
            (200, n(Some(1), 10)), (201, n(Some(200), 20)), (300, n(Some(1), 5)), (1, n(None, 0)),
        ]);
        let o = owners(&nodes, &[100, 200]);
        assert_eq!(o.get(&103), Some(&0));
        assert_eq!(o.get(&101), Some(&0));
        assert_eq!(o.get(&100), Some(&0), "the root maps to itself");
        assert_eq!(o.get(&201), Some(&1));
        assert_eq!(o.get(&300), None);
        assert_eq!(o.get(&1), None);
    }

    /// The pane's shell died and Windows gave its pid to a later process: a child of the old one is not adopted
    /// through the reused pid, and the newcomer's own children do belong to it only if they started after it.
    #[test]
    fn reused_parent_pid_is_not_followed() {
        // 500 started at t=50 but is the parent of 501 started at t=20: pid reused, 501 is an orphan.
        let nodes = HashMap::from([(500, n(Some(1), 50)), (501, n(Some(500), 20)), (1, n(None, 0))]);
        let o = owners(&nodes, &[1]);
        assert_eq!(o.get(&501), None);
        assert_eq!(o.get(&500), Some(&0));
    }

    #[test]
    fn orphan_and_cycle_end_the_walk() {
        // 600's parent no longer exists; 700 <-> 701 is a cycle (pid reuse can produce one).
        let nodes = HashMap::from([(600, n(Some(999), 10)), (700, n(Some(701), 10)), (701, n(Some(700), 10)), (1, n(None, 0))]);
        let o = owners(&nodes, &[1]);
        assert_eq!(o, HashMap::from([(1, 0)]), "only the root itself");
    }

    #[test]
    fn deep_chains_are_capped() {
        let mut nodes = HashMap::new();
        nodes.insert(1, n(None, 0));
        for p in 2..200u32 {
            nodes.insert(p, n(Some(p - 1), 0));
        }
        let o = owners(&nodes, &[1]);
        // Memoised walks reach the root in steps, but no single walk goes further than MAX_DEPTH without memo help.
        assert_eq!(o.get(&2), Some(&0));
        assert!(o.len() <= nodes.len());
    }

    /// The walk that hits the cap must not mark the processes it went through as ownerless. `owners` walks a HashMap, so
    /// the order (and this failure, about 1 run in 150) was random; here the order is fixed: the deepest walk goes first.
    /// Processes more than MAX_DEPTH steps below a root still depend on the order (a walk may end on a memoised answer
    /// before the cap): only the ones within reach of the root are checked here.
    #[test]
    fn a_capped_walk_does_not_disown_the_chain() {
        let mut nodes = HashMap::new();
        nodes.insert(1, n(None, 0));
        for p in 2..200u32 {
            nodes.insert(p, n(Some(p - 1), 0));
        }
        let roots = HashMap::from([(1, 0)]);
        let mut memo = HashMap::new();
        // From 66 the walk passes 65 processes (66 down to 2) and stops at the cap one step short of the root.
        assert_eq!(resolve(66, &nodes, &roots, &mut memo), None);
        assert_eq!(resolve(2, &nodes, &roots, &mut memo), Some(0), "2 is the direct child of the root");
        assert_eq!(resolve(65, &nodes, &roots, &mut memo), Some(0), "65 is exactly MAX_DEPTH steps away");
        // Whatever order the map is walked in, every process within MAX_DEPTH steps of the root is owned.
        for _ in 0..50 {
            let o = owners(&nodes, &[1]);
            for p in 1..=65u32 {
                assert_eq!(o.get(&p), Some(&0), "pid {p}");
            }
        }
    }

    #[test]
    fn kinds() {
        for (name, k) in [
            ("Godot_v4.7-stable_win64.exe", "godot"), ("godot.windows.editor.x86_64.exe", "godot"), ("cargo.exe", "cargo"),
            ("rustc.exe", "cargo"), ("node.exe", "node"), ("python.exe", "python"), ("python3.12", "python"),
            ("agy.exe", "agy"), ("claude.exe", "claude"), ("codex.exe", "codex"), ("codex-linux-sandbox", "codex"),
            ("chrome.exe", "other"), ("agyle.exe", "other"), ("claudette.exe", "other"),
        ] {
            assert_eq!(kind_of(name, false), k, "{name}");
        }
        assert_eq!(kind_of("python.exe", true), "comfyui");
        assert_eq!(kind_of("node.exe", true), "node", "only Python can be ComfyUI");
        assert!(needs_cmd("python.exe") && !needs_cmd("node.exe"));
        assert!(looks_comfy("E:\\ComfyUI\\main.py --listen") && !looks_comfy("server.py"));
    }

    #[test]
    fn paths_hide_the_home_folder() {
        let h = Some("C:\\Users\\Someone");
        assert_eq!(tidy_path("C:\\Users\\Someone\\proj\\", h), "~\\proj");
        assert_eq!(tidy_path("c:\\users\\someone", h), "~");
        assert_eq!(tidy_path("C:\\Users\\SomeoneElse\\x", h), "C:\\Users\\SomeoneElse\\x", "prefix of another name");
        assert_eq!(tidy_path("E:\\Orchestra-wt\\machine", h), "E:\\Orchestra-wt\\machine");
        assert_eq!(tidy_path("E:\\a\u{202e}b", None), "E:\\ab");
    }
}
