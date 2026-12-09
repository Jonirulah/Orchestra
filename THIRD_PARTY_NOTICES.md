# Third-party notices

Orchestra reuses or adapts code from the projects below. Each notice is kept as its license requires. The bundled Windows
console host (`conpty.dll`, `OpenConsole.exe`) has its own notice in [src-tauri/vendor/conpty/LICENSE](src-tauri/vendor/conpty/LICENSE).

## Bundled fonts

The terminal fonts in `src/fonts.css` are licensed under the SIL Open Font License 1.1; the full texts with each copyright
notice are in [licenses/fonts/](licenses/fonts/):

- **Cascadia Code**: Copyright (c) 2019 - Present, Microsoft Corporation, with Reserved Font Name Cascadia Code
  ([CascadiaCode-OFL.txt](licenses/fonts/CascadiaCode-OFL.txt), the `LICENSE` of microsoft/cascadia-code at tag `v2407.24`).
  Shipped **unmodified** as Microsoft distributes it: `src/fonts/CascadiaCode.woff2` is `woff2/CascadiaCode.woff2` from
  `CascadiaCode-2407.24.zip` of the release https://github.com/microsoft/cascadia-code/releases/tag/v2407.24 (SHA-256
  `3ec1f7e7250c055d35504a1500e8a9ba12b26f25214a86da6537e28abc60dccc`). No subset or converted copy is shipped under the reserved
  name.
- **JetBrains Mono** and **Fira Code** are woff2 subsets taken unmodified from the Fontsource npm packages
  `@fontsource-variable/jetbrains-mono` 5.3.0 and `@fontsource/fira-code` 5.3.0 (the Google Fonts builds; neither font has a
  reserved name).
- **JetBrains Mono**: Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono)
  ([JetBrainsMono-OFL.txt](licenses/fonts/JetBrainsMono-OFL.txt)).
- **Fira Code**: Copyright (c) 2014, The Fira Code Project Authors (https://github.com/tonsky/FiraCode)
  ([FiraCode-OFL.txt](licenses/fonts/FiraCode-OFL.txt)).

The fonts are not sold on their own and keep their names as distributed.

## Agentrium

The usage-limit notice patterns and the reset-time parsing in `src/lib/autorotate.ts` (`LIMIT_PATTERNS`, `findUsageLimitLine`,
`parseResetTime`, `limitUntil`) are ported from Agentrium (https://github.com/talayash/agentrium), MIT license.

The token handshake of remote Claude panes (`src-tauri/src/remote_launch.rs`: a ready marker with a per-launch nonce printed by
the remote script, which then reads `<nonce>:T:<token>` lines with the echo off until `<nonce>.`) is adapted from Agentrium's
`ssh_session.rs`, MIT license (a new implementation).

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
