<!-- Copyright (c) Michael Grier. -->

# Completed checklist

Append-only archive of completed checklist groups and large items moved out of
[CHECKLIST.md](CHECKLIST.md).

## Moved 2026-12-30 -- Pin file for the TLC toolchain

### <a id="pt-1"></a>PT-1 -- Add the pin file the launcher reads, naming the JDK and TLC entries and stating that changing a digest is a breaking change. *(completed 2026-12-30 20:50:28 -05:00)*

- [x] **PT-1** -- Add the pin file the launcher reads, at
  [crates/master-control/tlc-toolchain.json](crates/master-control/tlc-toolchain.json).
  The JDK entry names the vendor, the build `25.0.5.1+2-LTS`, the archive URL,
  and the SHA-256 of that archive. The TLC entry names the release asset URL
  and the SHA-256 of `tla2tools.jar`. The file states that changing a digest
  is a breaking change.

## Moved 2026-12-30 -- JDK archive digest

### <a id="pt-2"></a>PT-2 -- Record the Microsoft OpenJDK 25.0.5.1 archive digest in the pin. *(completed 2026-12-30 20:53:46 -05:00)*

- [x] **PT-2** -- Record the Microsoft OpenJDK 25.0.5.1 archive digest in that
  pin. Hash the zip for the host target and write the digest before any launch
  accepts the install. The installed tree may be used only when `java` reports
  build `25.0.5.1+2-LTS` and the digest of the file about to run matches the
  pin. The installer path is not the pin.

The digest `0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee`
is the SHA-256 of the downloaded
`microsoft-jdk-25.0.5.1-1-windows-x64.zip`. It matches the vendor checksum
file for that download. The pin states the installed-tree rule. The resolver
that enforces it is a later item.

## Moved 2026-12-30 -- tla2tools.jar digest and cache

### <a id="pt-3"></a>PT-3 -- Record the `tla2tools.jar` digest before trusting a download. *(completed 2026-12-30 21:00:03 -05:00)*

- [x] **PT-3** -- Record the `tla2tools.jar` digest before trusting a download.
  The v1.8.0 release asset was hashed and that digest written into the pin.
  The jar is stored in the user cache under a directory named by that digest.
  A mismatch, an unpinned digest, a missing file, and a corrupt cached file
  are not a launch path.

The digest `649f217632db06cd5ae2f6e4fc82a0ea0872e6471f7b6b59fe19a3e02db5abdf`
is the SHA-256 of the downloaded `tla2tools.jar`. The cache accepts a file
only when its bytes hash to the pin. The resolver that binds `java` is the
next item.

## Moved 2026-12-30 -- Resolve pinned java and jar

### <a id="pt-4"></a>PT-4 -- Resolve the pinned `java` and the pinned jar by absolute path, and refuse a missing pin, a digest mismatch, or a build that is not the pin. *(completed 2026-12-30 21:19:15 -05:00)*

- [x] **PT-4** -- Implement `toolchain` in
  [crates/master-control](crates/master-control). Resolve the pinned `java` and
  the pinned jar by absolute path. Check the recorded digest. Do not search
  `PATH`. Refuse a missing pin, a digest mismatch, and a `java` whose reported
  build is not the pin. Tests cover a matching fixture, a mismatched digest, a
  missing pin, and a `java` that is on `PATH` but is not the pin.

The reported build is the token after `(build `, before a comma, whitespace,
or the closing parenthesis. The VM line keeps `, mixed mode, sharing` in the
same parentheses; that suffix is not part of the build id. Both lines must
report the same token. The archive digest is required to be present and is
not compared to `java.exe`. A relative `java` is refused without probing.
