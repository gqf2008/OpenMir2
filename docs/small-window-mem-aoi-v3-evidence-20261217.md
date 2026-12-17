# small-window v3（Mem/AOI/queue）证据指针（2026-12-17）

- 卡：`openmir2-small-window-mem-aoi`（v3 两级执行；仅证据指针，不改冻结回执/证据文件）。
- 执行单：`E:/OPC/docs/small-window-mem-aoi-v3-20261216.md` sha256 `45c88a9e711086f49d86278a537ac5e235eb7bd912b9612564e6ea179c515f31`（freeze receipt `028b6e13…`，pin-frozen `b4f469b7…`）。
- 证据根：`E:/OPC/evidence/small-window-mem-aoi-v3-20261216/`
  - `RECEIPT-small-window-v3.md` sha256 `a59171b8b781958546a7ff4eab1c33cd788fae775e9fc4e07a2098e0d65aa705`；
  - `MANIFEST.sha256` sha256 `395cb1ba72a0270dfa7bb82d7e8abd5eac011cb2b54604855c961006b6d31ef1`（`sha256sum -c` 185/185 OK）；
  - `ADDENDUM-1-tier2000-p0-restore.md` sha256 `da8245d4781082f6b505f36a6f66cc100495855a5a490cf197926793ff11a2fa`。
- issue accept：`a76704f5f12d0d09439f8ad192240476b51b8ade`（`E:/UserFleet/evidence-issues-20261216/accept-small-window-v3.md`）。
- 结果口径：**tier1000 GREEN / tier2000 GREEN**（仅披露 v3 实测；不宣称 5000 PASS、不宣称 inworld-mem 收益、不宣称 D PASS）。
- 过程偏差与 Leader waiver（含 tier2000 attempt3 P0 子集沿用 23:22 记录、mid-window restore 授权、编号更正、未来窗口纪律）见 `ADDENDUM-1-tier2000-p0-restore.md` 与 accept 记录。
- 相关 issue 证据索引：`openmir2-p3-cleanup-20261216`（IW-6/IW-10/AOI-5 结项引用）。
