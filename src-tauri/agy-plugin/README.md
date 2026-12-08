# Orchestra plugin for the Antigravity CLI (`agy`)

These three files are what **Settings > Add-ons > Antigravity hooks > Install Orchestra hooks** writes, per Antigravity
account, into `<config home>\.gemini\config\plugins\orchestra\` (nothing else is created or edited there; **Remove**
deletes exactly these files):

| File | What it is |
| --- | --- |
| `plugin.json` | The plugin manifest `agy` asks for. |
| `hooks.json` | Four hooks (`PreInvocation`, `PreToolUse`, `PostToolUse`, `Stop`), each running `.\hook.cmd <event>`. |
| `hook.cmd` | Calls `orchestra.exe --agent-hook agy <event> <data folder>` — only inside a terminal opened by Orchestra. |

The files are the same for every account and every Orchestra version: `hook.cmd` holds no path. Orchestra sets three
environment variables on the Antigravity terminals it opens (`ORCHESTRA_AGENT_HOOKS=agy`, `ORCHESTRA_AGENT_HOOK_EXE`,
`ORCHESTRA_AGENT_HOOK_DIR`); `agy` passes its environment on to the hooks, and without those variables `hook.cmd` exits
at once with code 0 and no output. So the plugin is inert in any `agy` you start yourself.

The exe side is `src-tauri/src/hooks_agy.rs`: it translates the hook payload of `agy` to the input of the same decision
code Claude Code panes use (Super Intelligence mode, guard rules) and the answer back. Everything fails open.
