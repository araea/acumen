# Acumen 5.1.0 architecture and build upgrade

## Boundary

Acumen is the host. It owns lifecycle, permissions, scheduling, storage transactions, delivery
receipts, media limits, unified Satori orchestration, and the console. `satori-wx` and `satori-qq`
own only their kernel bindings, accounts, event conversion, media transport, and platform-specific
send confirmation. Plugins receive normalized events and use host services through the SDK.

The SDK exposes `TargetRef`. A plugin asks the host to resolve a user target (`target.resolve`) and
receives a short-lived, generation-scoped opaque handle (`r1_…`). The handle carries only a handle,
a conversation kind, and an optional label; it contains no platform name, wire ID, adapter URL, or
retry state. `message.send` and `media.upload` resolve it inside the host and run the regular
permission, scope, capability, backpressure, and receipt paths. Handles are bound to the issuing
plugin worker and generation, expire after five minutes, and are capped at 4096 entries. Revoking
all grants also clears the route table.

`anti_recall 1.2.1` uses the target account when re-uploading media, fixing cross-platform transfers
such as a WeChat recall forwarded to a QQ destination (previously a WeChat `internal:` handle was
sent to QQ and returned 404). `stats 1.3.1` adds the missing section metadata for its default
platform field. The other 26 packages are reused from the verified 5.0.0 release.

## Workspace layout

| Layer | Path | Build policy |
| --- | --- | --- |
| host | `crates/host` | default member, checked independently |
| proto | `crates/proto` | versioned frames and manifests |
| contract/runtime crates | `crates/contract` … `crates/video-links` | host-owned support libraries |
| sdk | `crates/sdk` | plugin RPC, cancellation, neutral targets |
| mock | `crates/mock-satori` | deterministic contract test adapter |
| probe | `crates/probe-plugin` | lifecycle, upload and throughput probe |
| optional plugins | `crates/plugins/*` | checked only when requested |

`workspace-layout.toml` is the machine-readable source for these roles. `default-members` remains
the host so a normal host build never compiles optional plugin dependencies. The boundary script
rejects adapter transports, a second host, or platform implementation imports inside plugins.

## Build and validation entry points

```sh
scripts/araea check host
scripts/araea check contract
scripts/araea check plugin [name]
scripts/araea test smoke
scripts/araea test e2e
scripts/araea perf baseline [--measure-build]
scripts/araea perf live
scripts/araea build host|plugin [name]
```

The same operations are available as `make check-host`, `make check-contract`, `make check-plugin`,
`make test-smoke`, `make test-e2e`, `make perf-baseline`, `make perf-live`, `make build-host`, and
`make build-plugin`.

Build output defaults to `${XDG_CACHE_HOME:-$HOME/.cache}/araea`. `sccache` is used when installed;
`SOURCE_DATE_EPOCH` is taken from the checked-out commit. Release builds use thin LTO,
`codegen-units = 8`, symbol stripping, and abort-on-panic. The release profile choice is
data-driven: on this 8-core phone `cgu=1` produced 22.0 MB in 269 s, while `cgu=8` produced 27.0 MB
in 128 s and the final 5.1.0 artifact is 26,213,080 B. WX reuses per-source native objects with
header dependency checks. QQ reuses javac output for changed source units, hashes class files for
D8, and caches the native link by source/dex digest. Module zips, DEX output, logs, and release
packages stay under the external cache; source checkouts contain no `target/` or `build/` output.

## Measurements

Raw data: `docs/performance/`.

| Metric | Pre-upgrade snapshot | 5.1.0 | Change |
| --- | --- | --- | --- |
| Host release binary | 40,183,264 B (shipped 5.0.0) / 32,562,120 B (isolated rebuild at old HEAD) | 26,213,080 B | -34.8% vs shipped / -19.5% vs isolated rebuild |
| Release compile | 155.968 s (isolated old HEAD) | 159.746 s isolated final (127.603 s first cgu=8 run) | parity with pre-upgrade while using thin LTO; cgu=1 was 268.715 s |
| Cold dev compile | 62.123 s (isolated old HEAD) | 63.534 s | parity |
| Incremental dev rebuild | 0.720 s | 0.632 s | -12% |
| Host startup / READY | 1079.227 ms | 843.246 ms | -21.9% |
| Mock event end-to-end latency | — | 14.078 ms | deterministic mock adapter |
| Mock send throughput (32 distinct channels) | — | 204.452 msg/s | deterministic mock adapter |
| Control-plane p95 during 1 s slow send | — | 9.438 ms (max 10.936 ms) | slow send does not block control plane |
| 32 MiB streaming upload host RSS | — | peak +940 KiB (56,716 → 57,656 KiB), 639 ms | host stays bounded; mock fixture peak 94,596 KiB reported separately |
| Production process count / RSS | 10 processes / 153,408 KiB | 11 processes / 160,844 KiB | observational snapshot |

The live probe uses `acumen-mock-satori` and the local probe plugin; real WX/QQ kernel media
endpoints are not available on this host, so the mock fixture's own in-memory buffering is
reported separately and never attributed to the host. No busy-wait or unbounded queue is used to
improve a number; the host streaming buffer remains 64 KiB.

WX warm rebuild is about 2.8 s and QQ warm rebuild about 4.1 s with their caches
(`docs/performance/build-cache-timings.json`).

## Correctness findings fixed during the upgrade

- Capability prechecks now fold a `<message forward>` card into one `message` element and treat
  literal angle-bracket placeholders in plain text as text, so help/card/recall messages are not
  rejected by element-count or unsupported-element checks.
- Event log platform filtering uses the host platform catalog, so aliases such as `qq` match the
  canonical `red` platform.
- Pinning/unpinning a plugin invalidates the console plugin snapshot cache immediately.
- The mock adapter advertises the methods/actions it really implements, assigns and broadcasts
  event sequences in order, and no longer loses concurrent events.
- Tests honor `ACUMEN_BIN_DIR` and keep standalone SDK project builds free of the external cargo
  target directory.

Validation: `scripts/araea check host/contract/plugin`, `test smoke`, `test e2e` 58/58, and the
full regression suite 43/43 (including `target_ref` 9/9, `delivery_and_recall` 42/42,
`plugins` 306/306). WX `./test.sh` + build v0.34.0 and QQ `./test.sh` (44 JVM + qqguard) + build
0.66.0 pass.

## Deploy and rollback

- Local: `scripts/deploy_local.sh --binary … --assets … --package …` backs up the host binary,
  config, and console resources, installs changed packages and console assets atomically, restarts
  runit `acumen3`, and waits for host READY; on failure it restores the previous binary/console.
- Cloud: `scripts/deploy_cloud.sh` is a dry-run wrapper around `scripts/publish_repo.py`, which
  uploads immutable targets and versioned metadata, verifies hashes, then atomically switches
  `metadata/timestamp.json`. Aliyun remains a read-only update mirror (plus Caddy edge cache);
  the WeChat/QQ kernels are Android-only, so no bot daemon runs there.
- Rollback: restore the `backups/architecture-upgrade-*` host/config/console files (or the full
  `~/dev/backups/acumen3-pre-5.1.0-*` snapshot), or use `acumen rollback <id>` for a plugin. The
  v40 TUF metadata and old targets remain online for client rollback.
