# Third-party notices

Orchestra reuses or adapts code from the projects below and ships the data and images listed after them. Each notice is kept as
its license requires. The bundled Windows
console host (`conpty.dll`, `OpenConsole.exe`) has its own notice in [src-tauri/vendor/conpty/LICENSE](src-tauri/vendor/conpty/LICENSE).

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

## DB-IP Lite (IP to country and IP to ASN databases)

The country flags and network (ASN) shown next to SSH hosts come from the DB-IP Lite databases `dbip-country-lite` and
`dbip-asn-lite` (MaxMind DB format), which are embedded in the Orchestra executable. They are refreshed with
`scripts/geoip-update.mjs`; the month of the copy in a build is shown in Settings → SSH keys.

[IP Geolocation by DB-IP](https://db-ip.com), licensed under the
[Creative Commons Attribution 4.0 International License](https://creativecommons.org/licenses/by/4.0/). The databases are
redistributed unmodified.

## country-flag-icons (flag images)

The SVG flags of the sidebar are the `3x2` images of country-flag-icons (https://gitlab.com/catamphetamine/country-flag-icons),
bundled unmodified, MIT license.

```
(The MIT License)

Copyright (c) 2020 @catamphetamine <purecatamphetamine@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
'Software'), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## maxminddb (Rust crate)

The embedded databases are read with the `maxminddb` crate (https://github.com/oschwald/maxminddb-rust), ISC license.

```
ISC License

Copyright (c) 2015, Gregory J. Oschwald <oschwald@gmail.com>

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
```
