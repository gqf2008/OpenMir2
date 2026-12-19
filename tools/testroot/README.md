# tools/testroot — test-root guard (openmir2-temp-sweep-incident-20261215)

Offline implementation of design R2 (`E:/UserFleet/evidence-temp-sweep-20261215/DESIGN-R2.md`,
approved by 1d + 7c). Read-only / fail-closed; the tools perform no delete/remove/unlink
operations at all.

## Layout

- `testroot_lib.py` — core: path normalization (Win32 long path / reparse / junction),
  TEMP-root fail-closed check, manifest build/parse, dual-copy manifest store with
  `MANIFESTS.sha256`, `verify_tree`, `restore` (dry-run default; **only-add = fill missing +
  repair mismatched files from verified source, never delete extra files**; path whitelist;
  post-apply re-verify), copy-only migration helper.
- `root_base.py` — single root-base helper. Default base `E:/Mir2TestRoots`
  (env `MIR2_TEST_ROOT_BASE` override). Refuses any base/path resolving inside TEMP
  (`%TEMP%`, `%TMP%`, `E:/UserTemp`, `C:/Windows/Temp`, `GetTempPath`, junctions/8.3 short names).
- `preflight.py` — fail-closed check of a root against its manifest (exit 0 clean, 1 fail, 2 error).
- `restore.py` — restore missing/mismatched files from `E:/tmp/conformance` verified source.
  Default dry-run; `--apply` refuses when root manifest status is `unconfirmed`; never deletes
  extra files; verifies source before writing and re-verifies target after apply.
- `make_manifest.py` — read-only manifest generator (`--write` publishes to both copies and
  rebuilds `MANIFESTS.sha256`).
- `migrate_root.py` — copy-only migration helper (refuses existing destination; source untouched).
  **TS-1 措辞澄清**：实现只做「复制→校验新根 manifest→保留旧根只读」，不做 move、不删除旧根；
  设计 R2 §A.5 T-TR-11 / §B.5 的「复制/移动」按本实现统一解释为仅复制（旧根字节不变，T-TR-11 断言）。
- `scan_temp_roots.py` — read-only inventory of TEMP/test-root creation call sites
  (current snapshot: `temp_root_scan.txt`).
- `manifests/` — repo copy of manifests (`conformance`, per-root, `MANIFESTS.sha256`,
  `roots.json` listing root_rel/root_id/status/source_id). Runtime copy: `E:/Mir2TestRoots/_manifests`.
  **TS-6**：`roots.json` 是 root_rel→root_id 的**提示性查找表**，不列入 `MANIFESTS.sha256`
  （索引只校验 manifest 双副本）；权威 root_id 始终取 manifest 自身 `root_id` 字段，CLI 以
  manifest 校验结果为准（将 roots.json 纳入索引会改变 store 格式/夹具，另行评估）。
- `selftest.py` — offline red-teeth selftest T-TR-1..11 (all fixtures under
  `E:/UserFleet/evidence-temp-sweep-20261215/selftest/`; never touches real roots).

## Usage

```sh
python -I -B tools/testroot/root_base.py --join lane/root
python -I -B tools/testroot/preflight.py --root 'E:/UserTemp/<root>/M2GameSvr'
python -I -B tools/testroot/restore.py --root 'E:/UserTemp/<root>/M2GameSvr'   # dry-run
python -I -B tools/testroot/make_manifest.py --root 'E:/Mir2TestRoots/new/<lane>/...' --root-id 'new-<lane>-...' --write   # 新根显式 --root-id；勿用自动 e-mir2testroots-...
python -I -B tools/testroot/selftest.py
```

## Restore/migration 语义（TS-3/TS-1）
- **only-add**：restore `--apply` 只补缺失文件并修复（覆盖）与 manifest 不一致的文件；
  **绝不删除**目标根中的多余文件（`extra_files` 保留并报告）。
- **迁移 copy-only**：`migrate_root.py`/`copy_root_only` 只复制到新根并校验 manifest；
  源/旧根保持只读不变，不 move、不删除。

## Root-id 命名规范（TS-2）
- `root_id_for(path)` = `slug + "-" + sha256(normalize(path).casefold())[:8]`；`slug` 先把
  `E:/UserTemp/` 前缀剥离（仅该旧根前缀），其余路径把非 `[a-z0-9._-]` 折叠为 `-`；`slug` 超过
  40 字符时**截取最后 40 字符**（尾段可读性差，SHA 后缀保证唯一；因会改既有 manifest 名/夹具，
  本轮不改规则，仅文档注明）。
- 新根基 `E:/Mir2TestRoots`：不在 `E:/UserTemp` 前缀下（`root_id_for` 仅剥 `E:/UserTemp/`
  前缀）⇒ 自动命名会产出 `e-mir2testroots-...`（完整路径进 slug 后截尾），易与旧 slug 撞键/
  难读。新根请使用带命名空间的显式 root-id，例如路径 `new/<lane>/...` 对应规范 root-id 前缀
  `new-<lane>-...`（manifest 文件名/root-id 仅允许 `[A-Za-z0-9._-]`，用 `-` 表达 `/` 层级），
  生成 manifest/迁移时显式传 `--root-id new-<lane>-...`，并在 `roots.json` 与 manifest 内保持
  同一 `root_id`；不要复用旧无命名空间 slug。**非阻断说明，不改代码**（`root_id_for` 规则保持）。

## 旧根迁移 / restore 执行边界（TS-4/TS-5/TS-7）
- **TS-4（root 与 roots.json 不交叉校验）**：`preflight.py`/`restore.py` 只按 manifest 的
  `root_id` 校验，不校验目标 root 路径是否与 `roots.json` 登记一致；对“被移走/重建同名根”仅
  按 manifest 校验。执行迁移/恢复前的人工/授权步骤必须保留根路径核对（目标根目录实路径/
  重新计算 `root_id_for` 对照 `roots.json` 与 manifest `root_id`），并记录在授权执行单。
- **TS-5（`--apply` 失败不回滚）**：apply 先写后整树 `post_verify`；若 post_verify 失败抛错，
  已写入文件不回滚（工具只补/修、绝不删除 extras）。执行前必须先 dry-run、确认 `status=confirmed`
  与源校验通过，并按授权步骤保留目标根备份/恢复点。
- **TS-7（运行期 manifest 副本保护）**：运行期副本 `E:/Mir2TestRoots/_manifests` 必须纳入备份与
  ACL 保护，且不在 Storage Sense 清理目标内；`restore --apply` 的检查后写 TOCTOU 在本地单用户
  受控目录可接受（写入前已 normalize + `safe_join` 复检）；不删除、不清理该目录。

## Manifest notes

- Root path passed to preflight/restore is the `M2GameSvr` directory (manifest scope =
  `Envir/**` + `Map/**`; 66 top-level Envir items / 572 Map files for conformance-derived roots).
- `conformance` manifest was generated read-only from `E:/tmp/conformance/rust-root/M2GameSvr`
  (1214 files); `csharp-root/M2GameSvr` was checked to have an identical file set/hashes.
- Per-root manifests for `diag643-root-*`, `d24-root-*`, `cf-diag-bd/*`, `l3-w3-asym/*` are
  confirmed with `source_id conformance`; `negfix-root-20261213-2008/M2GameSvr` and
  `negfix-rs-20261213/M2GameSvr` are marked `status unconfirmed` (restore `--apply` refuses;
  dry-run only reports) until their expected set is confirmed.
- Real old-root migration/restore execution is NOT performed by this implementation; it is
  queued separately under Owner authorization.
