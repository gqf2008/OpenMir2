# tools/run-cadence-hp — T-237 formal A1 HP pace adjudication harness

Card: `openmir2-t237-a1-hp-pace-adjudication-20261224` (implementer `openmir2-16`).

Offline, construction-level bare C# driver for the oracle `BaseObject.Run` base segment
(`src/M2Server/Actor/BaseObject.Base.cs:25`, non-virtual `OpCodes.Call`), built strictly outside
`src/` via `-p:DirectoryBuildPropsPath`. It does **not** touch `tools/run-cadence-probe/` (the
9 reviewed spike files remain untouched; code was copied here and evolved).

Pre-registered thresholds, exact per-line formulas, non-overlap proof and UNCLEAN/UNDECIDABLE
stop conditions: see [`design-t237-a1-hp-pace.md`](design-t237-a1-hp-pace.md).

## Two-phase lock

- **Phase 1 (smoke, now)**: every timing run has `--mode smoke` and `--duration-sec <= 20` (hard
  cap in both C# and PowerShell; violation -> `rc=2` with zero files written). Smoke data are tagged
  `mode="smoke"` in `meta` and carry `smoke_` label prefixes; they are **never** formal 3x120s evidence.
- **Phase 2 (formal 3x120s, later)**: locked behind **both** `run-hp-matrix.ps1 -IncludeFormal3x120s
  -CleanLoadGoToken <Leader CLEAN_LOAD_GO token>` and C# `--mode formal --clean-load-go-token <token>`.
  Without the token formal mode refuses with `rc=2`. Formal runs force `AboveNormal` priority and
  record pre/post `cargo/rustc/MSBuild` compile process counts plus `dotnet` build-like counts.

## Red lines enforced

- **Zero deletion**: scripts contain no `Remove-Item`, `rmtree`, `os.remove`, `File.Delete` or
  `Directory.Delete` (unlike spike `run-spike.ps1`, no stamp file is deleted or reused).
  `verify_hp.py --selftest` is pure in-memory (zero files written).
- **Unique non-overwriting `--out`**: C# uses `FileMode.CreateNew` and checks `File.Exists` before
  any write -> existing file refused `rc=2`, sentinel bytes unchanged. Existing `--out` target or
  non-empty `OutDir`/`BuildRoot`/`WorkRoot` refused `rc=2`. `--out` inside worktree or protected
  deployment roots refused `rc=2`. Preflight errors write `.preflight-error.json` with `CreateNew`.
- **`src/` zero writes**: all `obj/`/`bin/` paths redirected under fresh out-of-repo `BuildRoot`
  via `outside-build.props`. Full `src/` SHA-256 manifest + file count + `bin`/`obj` dir count +
  git porcelain checked before and after build and before and after the whole run matrix.
- **Zero ports, no stack, no DB, no `_tickOverride`**: real `Environment.TickCount` only
  (`HUtil32.GetTickCount()` verified equal within 50ms in preflight; `_tickOverride` never touched).
  Each process checks its own PID against TCP IPv4/IPv6 listener tables and UDP IPv4/IPv6 bound
  endpoint tables (`GetExtendedTcpTable` / `GetExtendedUdpTable`); verifier requires both `[]`.

## Entry points (run from Git Bash / PowerShell; python `-B` recommended)

```powershell
# Verifier unit selftest (instant, pure in-memory, no build)
python -B tools/run-cadence-hp/verify_hp.py --selftest

# Phase 1 smoke matrix: build + 5 parameter guards + 4 main smoke runs (2 methods x 2 HP groups,
# 20s each) + 2 action disturbance runs (2s RunTick -= 100, separate report) + 3 red runs + 7 cross reds
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-cadence-hp/run-hp-matrix.ps1 -WorkRoot E:\UserTemp\t237-hp-pace-smoke-<unique>

# Phase 2 formal 3x120s ONLY after Leader CLEAN_LOAD_GO (2 methods x 2 HP groups x 3 = 12 x 120s runs):
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-cadence-hp/run-hp-matrix.ps1 -WorkRoot E:\UserTemp\t237-hp-pace-formal-<unique> -IncludeFormal3x120s -CleanLoadGoToken <token>
```

`verify_hp.py` exit codes (sole authority is exit code, never pipe exit codes):
- `0` = PASS for the selected `--profile`.
- `1` = FAIL or UNDECIDABLE (stdout JSON `verdict` field distinguishes them; `failed_checks` names exact failing checks).
- `2` = malformed NDJSON / bad CLI arguments (never acceptable for a cross red).

## Non-virtual invocation and teeth

- `probe_call`: `ProbeObject.RunBase() { base.Run(); }` — IL bytecode decoded and checked for
  `OpCodes.Call` (0x28) to `BaseObject.Run` and absence of `OpCodes.Callvirt` (0x6F) to it.
  A deliberate `callvirt` method `VirtualControlMethod` is decoded as a **negative control** and
  must be flagged by the same decoder, otherwise preflight fails (`il_decoder_catches_callvirt_mutation`).
- `dynamicmethod_call`: `DynamicMethod` emitting `OpCodes.Call` to `BaseObject.Run`; emission trace
  checked for `Call` present and `Callvirt` absent, plus behavioral trap proof below.
- `OverrideTrapObject` (real subclass overriding `BaseObject.Run` to throw `VIRTUAL_OVERRIDE_TRAP_HIT`):
  `MethodInfo.Invoke` MUST throw the trap (proves `Invoke` virtual-dispatches), whereas BOTH
  `probe_call` and `dynamicmethod_call` delegates MUST bypass the override and execute `BaseObject.Run`
  (observed via `HealthTick` gain with zero trap exception).
