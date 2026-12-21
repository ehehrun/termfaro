libssh2 1.11.1 is vendored without source changes under `Vendor/libssh2`.

- Upstream: https://github.com/libssh2/libssh2
- Commit: `a312b43325e3383c865a87bb1d26cb52e3292641`
- Source archive: https://codeload.github.com/libssh2/libssh2/tar.gz/a312b43325e3383c865a87bb1d26cb52e3292641
- SHA-256: `2501e79b036b7fa50ac1f43d0151398049770fc5696d12bc8e4e293e082c545d`
- License: `Vendor/libssh2/COPYING` (BSD-3-Clause)

The SwiftPM target compiles the C sources for Apple platforms and links pinned
OpenSSL 3.6.5 through OpenSSL-Package 3.6.5000. SwiftPM verifies its upstream
XCFramework checksum. Dependency downloads happen during development/build;
the app never downloads executable components.
