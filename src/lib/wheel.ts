// The mouse wheel over a Claude pane. Pure, tested with node --test.
//
// On the alternate screen, when the program has not asked for the mouse, xterm turns the wheel into Up/Down arrow keys
// (there is no scrollback to move there). Claude Code reads Up as "previous message", so a scroll would fill its prompt with
// old messages. In a Claude pane (local, or on an SSH host) that case is swallowed. Kept-alive panes run in tmux with
// `mouse on` (remote_launch.rs), so tmux asks for the mouse and the wheel scrolls tmux's own history instead.

export interface WheelCtx { claude: boolean; altBuffer: boolean; mouseTracking: boolean }

/** True = drop this wheel event (it would reach Claude as arrow keys). */
export function swallowWheel(c: WheelCtx): boolean {
  return c.claude && c.altBuffer && !c.mouseTracking;
}
