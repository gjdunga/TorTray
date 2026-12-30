# Security Policy

TorTray is maintained by Gabriel J. Dungan (DunganSoft Technologies) <gjdunga@gmail.com>.

## Reporting a vulnerability

Do not open a public issue for a security problem.

Use GitHub private vulnerability reporting: open this repository's **Security** tab and click **Report a vulnerability**. The report goes to the maintainers in private.

Please include:

- the TorTray version or commit you tested
- steps to reproduce the problem
- what an attacker can do (impact)

## Supported versions

Only the latest release gets security fixes.

## Scope

TorTray starts the bundled Tor Expert Bundle (`tor.exe`) and writes its `torrc`. A bug in `tor.exe` or another part of the Tor Expert Bundle belongs to the [Tor Project](https://www.torproject.org/). Report it there.
