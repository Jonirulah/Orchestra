//! This exe run as a hook of an agent that is not Claude Code: `orchestra.exe --agent-hook <kind> <event> <dir>`
//! (like the askpass mode: no window, it answers on stdout and exits).
//!
//! One adapter per agent kind (`hooks_<kind>.rs`) translates that agent's hook payload to the Claude-Code-shaped
//! input of the decision cores (`si_mode::hook_decide`, `guard_hook::hook_decide`) and their answer back to what the
//! agent expects. `<event>` = the agent's own event name, `<dir>` = Orchestra's data folder.
//!
//! Fail OPEN: an unknown kind, a missing argument or any error in an adapter prints nothing and exits 0.

use std::path::Path;

pub const HOOK_FLAG: &str = "--agent-hook";

pub fn is_hook_invocation(args: &[String]) -> bool {
    args.get(1).map(String::as_str) == Some(HOOK_FLAG)
}

/// Entry point from `main`. Always exit code 0.
pub fn run(args: &[String]) -> i32 {
    let (Some(kind), Some(event), Some(dir)) = (args.get(2), args.get(3), args.get(4)) else { return 0 };
    if dir.is_empty() {
        return 0;
    }
    match kind.as_str() {
        "codex" => crate::hooks_codex::run(event, Path::new(dir)),
        "agy" => crate::hooks_agy::run(event, Path::new(dir)),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_the_flag_in_second_place_is_a_hook_invocation() {
        assert!(is_hook_invocation(&args(&["orchestra.exe", "--agent-hook", "codex", "Stop", "C:/data"])));
        assert!(is_hook_invocation(&args(&["orchestra.exe", "--agent-hook", "agy", "Stop", "C:/data"])));
        assert!(!is_hook_invocation(&args(&["orchestra.exe"])));
        assert!(!is_hook_invocation(&args(&["orchestra.exe", "--si-hook", "C:/data/si"])));
        assert!(!is_hook_invocation(&args(&["orchestra.exe", "x", "--agent-hook"])));
    }

    #[test]
    fn unknown_kind_or_missing_arguments_exit_0() {
        assert_eq!(run(&args(&["orchestra.exe", "--agent-hook"])), 0);
        assert_eq!(run(&args(&["orchestra.exe", "--agent-hook", "codex"])), 0);
        assert_eq!(run(&args(&["orchestra.exe", "--agent-hook", "codex", "Stop"])), 0);
        assert_eq!(run(&args(&["orchestra.exe", "--agent-hook", "codex", "Stop", ""])), 0);
        assert_eq!(run(&args(&["orchestra.exe", "--agent-hook", "agy"])), 0);
        assert_eq!(run(&args(&["orchestra.exe", "--agent-hook", "agy", "Stop"])), 0);
        assert_eq!(run(&args(&["orchestra.exe", "--agent-hook", "agy", "Stop", ""])), 0);
        assert_eq!(run(&args(&["orchestra.exe", "--agent-hook", "nope", "Stop", "C:/data"])), 0);
    }
}
