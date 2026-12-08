# Third-party notices

Orchestra reuses or adapts code from the projects below. Each notice is kept as its license requires. The bundled Windows
console host (`conpty.dll`, `OpenConsole.exe`) has its own notice in [src-tauri/vendor/conpty/LICENSE](src-tauri/vendor/conpty/LICENSE).

## Agentrium

The usage-limit notice patterns and the reset-time parsing in `src/lib/autorotate.ts` (`LIMIT_PATTERNS`, `findUsageLimitLine`,
`parseResetTime`, `limitUntil`) are ported from Agentrium (https://github.com/talayash/agentrium), MIT license.

The token handshake of remote Claude panes (`src-tauri/src/remote_launch.rs`: a ready marker with a per-launch nonce printed
by the remote script, which then reads `<nonce>:T:<token>` lines with the terminal echo off until `<nonce>.`) is adapted from
Agentrium's `ssh_session.rs`, through a port by the same contributor in another project. The Orchestra code is a new
implementation.

```
MIT License

Copyright (c) 2026 ADE-1

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
