# openmir2-masterlist-lifecycle-b2-20261220 — B2 复核返工记录（R1/R2 + P3）

- 卡：`openmir2-masterlist-lifecycle-b2-20261220`；分支 `card/masterlist-lifecycle-b2`；基线 master `86a93e0bf`。
- R2：`World::master_tick_cleanup` 的非师父侧按 `is_none_or(|e| e.death || e.ghost)` 处理已从 `entities` 摘除的 `MasterHuman` 目标（等价 oracle 下线后保留的 Ghost 引用）；缺失/死亡/幽灵过 30s 严格 `>` 门清 None，健康目标不清。
- R1：白名单 `T-350`（`mir2-rs/tests/parity/whitelist.md`）登记 oracle 早退分支：`src/M2Server/Player/PlayObject.cs:3493-3496` 在 `!IsMaster && MasterHuman==null && MasterList.Count>0` 时跳过 `base.MakeGhost()`；Rust `notify_master_on_leave` 只复刻师徒清理早退（不发通知/不清对方表），仍执行 `world.disconnect` 实体摘除与本 actor 表项摘除并留 WRN。
- 备注：登录 `CheckMaster` 的 `SM_USERNAME(42)`/`RM_ADJUST_BONUS`(811) 当前为直发 gate，未做 login-tail/MsgQueue 顺序测试；脚本尾写回/区 k 断线统一 leave helper 留 B3b/另卡。
