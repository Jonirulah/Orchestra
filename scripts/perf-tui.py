"""Full-screen TUI redraw emulator for the terminal output benchmark (see `perf_output_delivery_over_ssh` in src-tauri/src/pty.rs).

Usage on the test server: python3 tui.py <frames> <seconds between frames> [title]
Each frame repaints 38 rows with SGR colors, like Claude Code's TUI; `title` also sets the terminal title with a spinner
(OSC 0) on every frame, as Claude Code does while it works. Prints TUI-DONE at the end.
"""
import sys
import time

frames = int(sys.argv[1]) if len(sys.argv) > 1 else 600
gap = float(sys.argv[2]) if len(sys.argv) > 2 else 0.005
title = len(sys.argv) > 3 and sys.argv[3] == "title"
out = sys.stdout.buffer
for f in range(frames):
    rows = [("\x1b]0;%s Refactor parser\x07" % "✢✳✶✻✽"[f % 5] if title else "") + "\x1b[H"]
    for r in range(38):
        rows.append("\x1b[%dm%3d \x1b[1m%s\x1b[0m %s\x1b[K\r\n" % (31 + (r + f) % 7, r, "#" * ((r * 7 + f) % 50), "lorem ipsum dolor sit amet " * 2))
    rows.append("\x1b[7m frame %d \x1b[0m" % f)
    out.write("".join(rows).encode())
    out.flush()
    if gap:
        time.sleep(gap)
out.write(b"\r\nTUI-DONE\r\n")
out.flush()
