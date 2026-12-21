//! `CM_SAY`(3030) 的**普通说话**面（最小切片）。
//!
//! 移植源（逐条照抄，不按常识重推）：
//!
//! - `PlayObject.Message.cs:1394-1396`：`case Messages.CM_SAY: ProcessUserLineMsg(processMsg.Msg)`；
//! - `PlayObject.Chat.cs:229-...`：`ProcessUserLineMsg` —— 不以 `@` 开头 ⇒ `ProcessSayMsg(sData)`；
//! - `PlayObject.Chat.cs:106-...`：`ProcessSayMsg` —— `/`（私聊）、`!`（喊话/组队/行会）走别的支；
//!   普通行落 `BaseObject.Base.cs:475-479` 的
//!   `SendRefMsg(RM_HEAR, 0, btHearMsgFColor, btHearMsgBColor, 0, sChrName + ':' + sMsg)`；
//! - `BaseObject.Message.cs:383-440`：`SendRefMsg` —— 以自己为中心 ±`SendRefMsgRange`(12) 格的
//!   方格内、`!Ghost && Race==Play` 的 actor 各来一发（**含说话者自己**：oracle 不排除 self，
//!   客户端正是靠这条回声渲染自己发出去的话）；
//! - `PlayObject.Message.cs:1705-1707`：`RM_HEAR` ⇒ `MakeMessage(SM_HEAR, ActorId, MakeWord(FColor,
//!   BColor), 0, 1)` + 尾 `EncodeString(processMsg.Msg)`。
//!
//! **频道入口（本批 `openmir2-channel-chat`）**：`!!` 组队、`!~` 行会、`!` 喊话
//! ⇒ [`parse_channel`] + [`cry_text`]/[`cry_hear_frame`]/[`cry_targets`]/[`shout_decision`]；
//! 发射点在 `lib.rs::handle_say`。逐条照 `PlayObject.Chat.cs:163-208`：
//! - `!!` ⇒ `SendGroupText(ChrName + ": " + sText)`（`PlayObject.cs:5185-5197`，前缀
//!   `GroupMsgPreFix` 由世界侧 [`mir2_world_bevy::World::party_send_group_text`] 拼）；
//! - `!~` **且** `MyGuild != null` ⇒ `MyGuild.SendGuildMsg(...)`（`GuildInfo.cs:431-456`）；
//!   无行会时 `case '~' when MyGuild != null` 不命中 ⇒ 落**喊话**支（正文以 `~` 开头）；
//! - 其余 `!` ⇒ 喊话三门（`boQUIZ` → 10s（**严格 `>`**）→ 等级
//!   `Abil.Level <= CanShoutMsgLevel`）；全过后写 `ShoutMsgTick`，**不投递任何帧**（见下 NRE）。
//!
//! **喊话 `!` 的意图投递（卡 `openmir2-oracle-defect-chat-abil` A03）**：oracle 的 `CryCry`
//! （`src/GameSrv/Word/WorldServer.cs:884-895`）对每个收件人调 `SendMsg(null, RM_CRY, …)`，
//! `BaseObject.SendMsg` 在 `ActorId = baseObject.ActorId`（`src/M2Server/Actor/BaseObject.Message.cs:154`）
//! 抛 `NullReferenceException`，被 `ProcessSayMsg` 的 `catch` 吞掉并记 `LogService.Error`
//! （`src/M2Server/Player/PlayObject.Chat.cs:222-226`）⇒ oracle 字面行为 = **零帧**（`whitelist.md` T-118）。
//! 本仓默认**修**：三门全过后写 `ShoutMsgTick`，再按 [`cry_targets`]（同图、`!Ghost`、
//! `|dx|,|dy| < 50`，**含说话者自己**）逐人投递 [`cry_hear_frame`]——帧源 `Recog` 取
//! **说话者 ActorId**（同族广播 `SendRefMsg` 一律 `targetObject.SendMsg(this, …)`，
//! `BaseObject.Message.cs:433/440/464/470`；`RM_CRY`⇒`SM_HEAR` 用 `processMsg.ActorId`，
//! `PlayObject.Message.cs:1712`）。
//! `MIR2_ORACLE_DEFECTS=literal`（[`mir2_shared::oracle_defects::OracleDefects`]）复刻字面：零帧 +
//! 仅当收件人非空时记一条 ERR（oracle 进循环才会抛）。`FilterSendMsg` 支（`PlayObject.Chat.cs:195`）
//! 本仓未建模，不在本卡范围；行会战比分的第二处 `CryCry`（`PlayObject.Message.cs:544`）与
//! 死代码 `HearMsg`（`BaseObject.cs:1423-1427`）只登记、不动。
//! `BanShout` 唯一写点是 GM 命令/跨服 `SwitchData`（未移植）⇒ 恒 true
//! （`PlayObject.cs:1006`），本仓不建模该门。
//!
//! **仍未接（登记）**（列表于 2026-12-05 订正，见下段）：GM 红字（`sData[2] == GMRedMsgCmd` 支）、
//! `FilterSendMsg`、`DenySayMsgList`（唯一写点 `ShutupCommand` 整段被注释 ⇒ 恒空）、`@@加速处理`
//! 特判、怪物 `WantRefMsg` 支；`SS_208` 跨服无接收端（T-113）。
//!
//! **2026-12-05 订正（卡 `openmir2-chat-parity`）**：旧版本段把 `@` 命令系统也列为「仍未接」——
//! 该条已过时（`@` 在 `ProcessUserLineMsg` 里先于 `ProcessSayMsg` 分流，本仓已接入，见
//! `lib.rs::handle_gm_command`）。同批接入：`SayMsgTime/SayMsgCount/DisableSayMsg` 频率门
//! （[`say_flood_step`]；`PlayObject.Chat.cs:117-141` 的 `SayMsgTime`）、`SayMsgMaxLen` 截断（[`truncate_say`]；
//! `:113-116`）、地图 `boNOCHAT` 门（`:141`）。**`SendRefMsgTick` 的 500ms 收件人缓存
//! 已接入（T-287 C2 批 1 #7）**：普通说词的观察者集合经 `ref_msg_cache::targets`（冷路径 `<= 12`
//! 格；同窗命中改用 `< 11` 格），两者只在**恰好 11/12 格**的近邻上收件人集合不同。
//!
//! **已接（orphan 编码器接线首批）**：私聊 `/`（[`parse_whisper`]/[`whisper_text`]）
//! ⇒ `SM_WHISPER(103)`，发射点见 `lib.rs::handle_whisper`。

// 单测钩子 `TEST_SEND_REF_MSG_RANGE` 的初值已是 `const { Cell::new(None) }`，本工具链
// clippy 仍在 `thread_local!` 宏调用处误报 `missing_const_for_thread_local` ⇒ 仅测试构建放行。
#![cfg_attr(test, allow(clippy::missing_const_for_thread_local))]

use crate::smframe;
use mir2_world_bevy::{World, ACTOR_RACE_PLAY};

/// `Messages.CM_SAY`（`Messages.cs:147`）。
pub const CM_SAY: u16 = 3030;

/// `[Setup] SendRefMsgRange` 的 **oracle 源码缺省**（`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1503`
/// 构造体内的 `SendRefMsgRange = 12;`；部署 `E:/MirServer/M2GameSvr/Server.conf:394` 同为 12）。
///
/// **生产路径一律读 [`send_ref_msg_range`]**（= `[Setup] SendRefMsgRange` 的生效值；
/// oracle 每次 `SendRefMsg` 读全局 `SystemShare.Config.SendRefMsgRange`，
/// 见 `BaseObject.Message.cs:399-402`）。本常量只做两件事：
/// ① 生效值在「未安装」时的进程缺省；② 纯函数/单测显式传入的缺省半径。
pub const SEND_REF_MSG_RANGE: i32 = 12;

/// `[Setup] SendRefMsgRange` 的生效值（oracle `SystemShare.Config.SendRefMsgRange` 的等价物）。
///
/// 由 `bins/game-svr` 的 `sim_loop` 在启动时经 [`install_send_ref_msg_range`] 从
/// `EnterConfig::ref_msg_range`（← [`crate::config::GameSvrConfig::send_ref_msg_range`]，
/// 即 `Server.conf [Setup] SendRefMsgRange`）灌入一次；未安装（单测/未走 `sim_loop`）⇒ 缺省 12。
static SEND_REF_MSG_RANGE_CONFIGURED: std::sync::atomic::AtomicI32 =
    std::sync::atomic::AtomicI32::new(SEND_REF_MSG_RANGE);

/// 安装 `[Setup] SendRefMsgRange` 的生效值（生产：`sim_loop` 启动处调用一次）。
pub fn install_send_ref_msg_range(range: i32) {
    SEND_REF_MSG_RANGE_CONFIGURED.store(range, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(test)]
use std::cell::Cell;

/// **A43g**：按格查询在测试里**访问的格内条目数**（生产零成本；扫描面牙用）。
#[cfg(test)]
static HEAR_TARGETS_VISITS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
thread_local! {
    /// 单测线程内的生效值覆盖（`with_send_ref_msg_range` 用；并行测试互不干扰）。
    static TEST_SEND_REF_MSG_RANGE: Cell<Option<i32>> = const { Cell::new(None) };
}

/// `[Setup] SendRefMsgRange` 的**生效值** —— 所有生产 `SendRefMsg` 收件人集合的半径。
///
/// 口径 = oracle `SystemShare.Config.SendRefMsgRange`：`SendRefMsg` 每次按当时配置值扫
/// `CurrX/Y ± SendRefMsgRange`（`BaseObject.Message.cs:399-402`）。本宿主等价物是启动时安装、
/// 之后只读的进程值（配置在 oracle 侧也是启动加载后不再变）。`#[cfg(test)]` 分支允许本线程
/// 临时覆盖（[`with_send_ref_msg_range`]），用于「配置值 → 生产收件人集合」的接线用例。
#[must_use]
pub fn send_ref_msg_range() -> i32 {
    #[cfg(test)]
    {
        if let Some(range) = TEST_SEND_REF_MSG_RANGE.with(Cell::get) {
            return range;
        }
    }
    SEND_REF_MSG_RANGE_CONFIGURED.load(std::sync::atomic::Ordering::Relaxed)
}

/// 测试专用：本线程内把 [`send_ref_msg_range`] 临时改为 `range`，返回后（含 panic）自动还原。
#[cfg(test)]
pub fn with_send_ref_msg_range<T>(range: i32, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<i32>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_SEND_REF_MSG_RANGE.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(TEST_SEND_REF_MSG_RANGE.with(|c| c.replace(Some(range))));
    f()
}

/// `PlayObject.ProcessUserLineMsg` 的"不以 `@` 开头"这一支。**当前分流**在 `lib.rs::handle_say`：
/// 先 `@`（[`crate::gmcmd`]，命令面**已接**：命中即整条 `CM_SAY` 结束）、再 `/`（[`parse_whisper`]）、
/// 再 `!`（[`parse_channel`]），剩下的非空行才是普通说话；空行直接忽略。
#[must_use]
pub fn is_plain_say(line: &str) -> bool {
    !line.is_empty() && !line.starts_with('@') && !line.starts_with('/') && !line.starts_with('!')
}

/// `PlayObject.Chat.cs:157-166` 的 `/` 私聊支：
///
/// ```text
/// case '/':
///     sText = sData[1..];
///     sText = HUtil32.GetValidStr3(sText, ref sParam1, ' ');
///     if (!FilterSendMsg) Whisper(sParam1, sText);
///     return;
/// ```
///
/// 返回 `Some((目标名, 正文))`；首字符非 `/` ⇒ `None`。切分语义走 [`mir2_shared::hutil32::get_valid_str3`]
/// （与 oracle `.NET Split(div, 2, RemoveEmptyEntries)` 逐例对齐，连续分隔符不留进返回值）。
///
/// `FilterSendMsg` 支（只发自己 `RM_HEAR`）未建模 ⇒ 登记（属 V1-3 已登记片，非本批）。
#[must_use]
pub fn parse_whisper(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix('/')?;
    Some(mir2_shared::hutil32::get_valid_str3(rest, &[' ']))
}

/// `PlayObject.Chat.cs:57` 的私聊文本 `ChrName + "=> " + saystr`（**含** `=>` 后的一个空格；
/// GM 支 `:45` 同形）。GBK 字节拼接，本层不转 UTF-8。
#[must_use]
pub fn whisper_text(chr_name: &[u8], say: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(chr_name.len() + 3 + say.len());
    v.extend_from_slice(chr_name);
    v.extend_from_slice(b"=> ");
    v.extend_from_slice(say);
    v
}

/// `BaseObject.Base.cs:475-479` 的 `sChrName + ':' + sMsg`（GBK 字节拼接，不在本层做编码）。
#[must_use]
pub fn hear_text(chr_name: &[u8], say: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(chr_name.len() + 1 + say.len());
    v.extend_from_slice(chr_name);
    v.push(b':');
    v.extend_from_slice(say);
    v
}

/// `PlayObject.Base.cs:230-242` 的 `IsBlockWhisper`：目标的拒绝名单里是否有 `s_name` 命中——
/// 逐项 `string.Compare(名单项, s_name, OrdinalIgnoreCase) == 0`。
///
/// 名单项 = `@拒绝 名字` 里**原样键入**的名字（`PrvMsgCommand.cs:38` 只加不删）⇒ 比较必须
/// 折大小写，否则 `@拒绝 AAA` 挡不住 `aaa` 发来的私聊（oracle 里能挡住）。
#[must_use]
pub fn is_block_whisper(lock_list: &[String], s_name: &str) -> bool {
    let upper = mir2_shared::hutil32::to_upper(s_name);
    lock_list
        .iter()
        .any(|entry| mir2_shared::hutil32::to_upper(entry) == upper)
}

/// `SendRefMsg` 的收件人集合（`BaseObject.Message.cs:395-440`）：
/// 以说话者为中心 ±`range` 格的方格内、`Race==Play && !Ghost` 的 actor，**含说话者自己**。
/// `ObMode || FixedHideMode` ⇒ 只发自己（`Message.cs:390-394`）。
///
/// 返回按 `ActorId` 升序（本项目要求顺序显式化；oracle 的格子扫描序不同，但收件人集合相同，
/// 帧内容逐字节相同）。
#[must_use]
pub fn hear_targets(world: &World, speaker_id: i32, range: i32) -> Vec<i32> {
    let Some(speaker) = world.entities.get(speaker_id) else {
        return Vec::new();
    };
    hear_targets_at(
        world,
        speaker_id,
        speaker.map_id,
        speaker.x,
        speaker.y,
        range,
    )
}

/// [`hear_targets`] 的**显式坐标**版：收件人按传入的 `(map_id, x, y)` 计算，而不是实体的当前坐标。
///
/// 用于「实体坐标还没写回、但帧必须按该步位置发」的场合——典型是 `CharPushed` 的逐格
/// `SendRefMsg(RM_PUSH, …)`（`BaseObject.cs:871`，oracle 每推进一格立即发，收件人按**该格**算）。
#[must_use]
pub fn hear_targets_at(
    world: &World,
    speaker_id: i32,
    map_id: usize,
    x: i32,
    y: i32,
    range: i32,
) -> Vec<i32> {
    // **M53 可观测**：扫描面累计（cache-first 命中路径不得触发；见 `World::ref_msg_scan_total`）。
    world.note_ref_msg_scan();
    // 慢 tick 段快照的命名子项（默认关闭；关闭态只读一次线程局部槽，不取时钟/不分配）。
    let probe = crate::tick_profile::hear_targets_probe_begin();
    let out = hear_targets_at_scan(world, speaker_id, map_id, x, y, range);
    crate::tick_profile::hear_targets_probe_end(probe);
    out
}

/// [`hear_targets_at`] 的扫描体（探针计时包在外层；谓词、排序、早退逐字不变）。
#[inline]
fn hear_targets_at_scan(
    world: &World,
    speaker_id: i32,
    map_id: usize,
    x: i32,
    y: i32,
    range: i32,
) -> Vec<i32> {
    let Some(speaker) = world.entities.get(speaker_id) else {
        return Vec::new();
    };
    if speaker.ob_mode || speaker.fixed_hide_mode {
        return vec![speaker_id];
    }
    // **A43g**：**按格查询**（半径内格子）——旧实现是全世界表扫，成本 O(世界实体)（含全部镜像）。
    // 谓词逐项不变（map/race/ghost/±range）；末尾 `sort_unstable` 保序（id 升序）⇒ 结果与
    // store 版**逐元素相同**（由"insert 即挂格 + Enter 幂等"保证：见 `World::add_entity`）。
    let Some(map) = world.maps.get(map_id) else {
        // 图不在本 World（不该发生；stub/未拥有图）⇒ 退回 store 扫描，保持旧语义不丢实体。
        return hear_targets_at_store(world, speaker_id, map_id, x, y, range);
    };
    let mut out: Vec<i32> = Vec::new();
    let x0 = (x - range).max(0);
    let x1 = (x + range).min(map.width - 1);
    let y0 = (y - range).max(0);
    let y1 = (y + range).min(map.height - 1);
    if x0 <= x1 && y0 <= y1 {
        for cx in x0..=x1 {
            for cy in y0..=y1 {
                // `BaseObject.Message.cs:411` 的 `Envir.GetCellInfo(nCx,nCy,out cellSuccess)`
                // 门：`cellSuccess` = 界内且 `Valid`（墙格/越界格跳过），再 `IsAvailable`。
                let (cell, cell_success) = map.get_cell_info(cx, cy);
                if !cell_success || !cell.is_available() {
                    continue;
                }
                for obj in &cell.obj_list {
                    #[cfg(test)]
                    HEAR_TARGETS_VISITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let id = obj.cell_obj_id;
                    let Some(t) = world.entities.get(id) else {
                        continue;
                    };
                    if t.map_id == map_id
                        && t.race == ACTOR_RACE_PLAY
                        && !t.ghost
                        && (t.x - x).abs() <= range
                        && (t.y - y).abs() <= range
                    {
                        out.push(id);
                    }
                }
            }
        }
    }
    // **A43g**：并上"已 `add_entity`、`Enter` 尚未处理"的实体（单 tick 窗口）。
    // 旧 store 全扫天然含它们；按格查不并就会与旧实现差一个 tick ⇒ 差分牙会红。
    for id in world.pending_enter_ids() {
        #[cfg(test)]
        HEAR_TARGETS_VISITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(t) = world.entities.get(id) else {
            continue;
        };
        if t.map_id == map_id
            && t.race == ACTOR_RACE_PLAY
            && !t.ghost
            && (t.x - x).abs() <= range
            && (t.y - y).abs() <= range
            && map.get_cell_info(t.x, t.y).1
        {
            out.push(id);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// **同轮旧基线**（等价性用例 + `hostinbound_bench` 用）：改造前 `iter_ref` 版本的逐字副本。
///
/// 只在测试构建里存在。保留它（而不是在 bench 里另抄一份谓词）是为了让旧路径也用同一
/// 生产类型、同一形参，并让「新旧输出逐元素相等」成为可机判断言（广播帧序可观测）。
/// **旧实现的 production 版（store 全量扫）**：`map_id` 不在本 World 时的 fallback，也是
/// 测试差分牙 [`hear_targets_at_legacy`] 的参照实现（两处同一份代码，防漂移）。
fn hear_targets_at_store(
    world: &World,
    speaker_id: i32,
    map_id: usize,
    x: i32,
    y: i32,
    range: i32,
) -> Vec<i32> {
    let Some(speaker) = world.entities.get(speaker_id) else {
        return Vec::new();
    };
    if speaker.ob_mode || speaker.fixed_hide_mode {
        return vec![speaker_id];
    }
    let mut out: Vec<i32> = world
        .entities
        .iter_ref()
        .filter(|e| {
            e.map_id == map_id
                && e.race == ACTOR_RACE_PLAY
                && !e.ghost
                && (e.x - x).abs() <= range
                && (e.y - y).abs() <= range
        })
        .map(|e| e.id)
        .collect();
    out.sort_unstable();
    out
}

#[cfg(test)]
pub(crate) fn hear_targets_at_legacy(
    world: &World,
    speaker_id: i32,
    map_id: usize,
    x: i32,
    y: i32,
    range: i32,
) -> Vec<i32> {
    hear_targets_at_store(world, speaker_id, map_id, x, y, range)
}

/// 喊话的 10s 门（`PlayObject.Chat.cs:183`：`(GetTickCount() - ShoutMsgTick) > 10 * 1000`，**严格大于**）。
pub const SHOUT_INTERVAL_MS: i64 = 10_000;

/// `[Setup]` 的刷屏/截断四键（`GameSvrConf.cs:370-373` 的字段，`ServerConf.cs:273-276` 的
/// `ReadWriteByte`/`ReadWriteInteger` 读点）：`SayMsgMaxLen` / `SayMsgTime` / `SayMsgCount` /
/// `DisableSayMsgTime`。
///
/// 类型照 oracle：`SayMsgMaxLen` / `SayMsgCount` 是 **`byte`**（`GameSvrConf.cs:370/372`），
/// `SayMsgTime` / `DisableSayMsgTime` 是 `int`（`:371/373`）。缺省 = oracle ctor 缺省
/// （`GameSvrConf.cs:1458-1461`：80 / `3 * 1000` / 2 / `60 * 1000`）；部署
/// `E:/MirServer/M2GameSvr/Server.conf:362/575-577` 同值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SayLimits {
    /// `SayMsgMaxLen`：`ProcessSayMsg` 的超长截断长度（`PlayObject.Chat.cs:113-116`）。
    pub max_len: u8,
    /// `SayMsgTime`：刷屏窗口毫秒（`:117`，严格 `<` 比较）。
    pub time_ms: i32,
    /// `SayMsgCount`：窗口内计数阈值（`:120`，`>=` 比较）。
    pub count: u8,
    /// `DisableSayMsgTime`：禁言时长毫秒（`:123`；提示里的分钟数 = 它 / 60000）。
    pub disable_time_ms: i32,
}

impl Default for SayLimits {
    /// oracle ctor 缺省（`GameSvrConf.cs:1458-1461`）；部署件同值。
    fn default() -> Self {
        Self {
            max_len: 80,
            time_ms: 3_000,
            count: 2,
            disable_time_ms: 60_000,
        }
    }
}

/// `CryCry(..., nWide=50, ...)` 的喊话半径（`PlayObject.Chat.cs:199`）。判定是
/// `|dx| < nWide && |dy| < nWide`（`src/GameSrv/Word/WorldServer.cs:755-764`，**严格小于**，
/// 与 `SendRefMsg` 的 `<=` 不同）。
pub const SEND_CRY_RANGE: i32 = 50;

/// `ProcessSayMsg` 的超长截断（`PlayObject.Chat.cs:113-116`：`sData.Length > SayMsgMaxLen`
/// ⇒ `sData[..SayMsgMaxLen]`）。
///
/// `string.Length` 与 `sData[..n]` 都是 **UTF-16 码元**口径；本层文本由 GBK 解码而来
/// （GBK 只映射 BMP 字符、无代理对）⇒ 码元数 == 字符数，`chars()` 即等价，切点不会落在
/// 代理对中间。`max_len == 0` ⇒ 恒空串（oracle 同样截成空串；随后 `sData[0]` 抛
/// `IndexOutOfRangeException` 被 `:222-226` 的 catch 吞掉 ⇒ 零帧）。
#[must_use]
pub fn truncate_say(line: &str, max_len: u8) -> std::borrow::Cow<'_, str> {
    let max = usize::from(max_len);
    if line.chars().count() > max {
        std::borrow::Cow::Owned(line.chars().take(max).collect())
    } else {
        std::borrow::Cow::Borrowed(line)
    }
}

/// `PlayObject` 的刷屏门四字段（`PlayObject.cs:254-257`）：`SayMsgCount`（`int`）/
/// `SayMsgTick`（`int`）/ `DisableSayMsg`（`bool`）/ `DisableSayMsgTick`（`int`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SayFloodState {
    /// `PlayObject.SayMsgCount`。
    pub say_msg_count: i32,
    /// `PlayObject.SayMsgTick`。
    pub say_msg_tick: i32,
    /// `PlayObject.DisableSayMsg`。
    pub disable_say_msg: bool,
    /// `PlayObject.DisableSayMsgTick`。
    pub disable_say_msg_tick: i32,
}

impl SayFloodState {
    /// ctor 值（`PlayObject.cs:927-929`）：两个 tick 都取**构造时刻**的
    /// `HUtil32.GetTickCount()`，`DisableSayMsg = false`；`SayMsgCount` 是 `int` 自动属性 ⇒ 0。
    ///
    /// 本仓在**会话建立**（[`SessionGround`](crate::SessionGround) 构造，即登录/进图）时取这一刻，
    /// 而 oracle 在 `PlayObject` ctor（进世界）——差异窗口内的首句可能少吃/多吃一次计数，
    /// 登记在卡面「已知偏差」（ctor 时机）。
    #[must_use]
    pub fn new(now: i32) -> Self {
        Self {
            say_msg_count: 0,
            say_msg_tick: now,
            disable_say_msg: false,
            disable_say_msg_tick: now,
        }
    }
}

impl Default for SayFloodState {
    fn default() -> Self {
        Self::new(0)
    }
}

/// 一次 `ProcessSayMsg` 过门的判定结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SayGateVerdict {
    /// 本次刚触发禁言 ⇒ 先发 `DisableSayMsg` 红字（`PlayObject.Chat.cs:122-124`）。
    pub ban_triggered: bool,
    /// 本条消息被挡 ⇒ 发 `YouIsDisableSendMsg` 红字（`:220`）且**不投递**。
    pub blocked: bool,
}

/// `ProcessSayMsg` 的频率门本体（`PlayObject.Chat.cs:117-141`），逐句照抄。
///
/// - 时钟 = `HUtil32.GetTickCount()` 的等价物：**i32**（`Environment.TickCount`）、减法按
///   C# `unchecked` 回绕（`now.wrapping_sub`）；`:132` 的 `>=` 是有符号比较、不回绕。
/// - `deny_listed` = `M2Share.DenySayMsgList.ContainsKey(ChrName)`（`:137-139`）：唯一写点
///   `ShutupCommand` 整段被注释、启动建空表 ⇒ 生产恒 `false`（调用方传 `false`；登记在卡面）。
/// - `nochat` = `Envir.Flag.boNOCHAT`（`:141`；**没有 AdminMode 豁免**——与其它 NOCHAT 判点不同）。
///
/// 注意 oracle 的行为（含「禁言期再刷 = 续期并重发提示」）：窗口内每条消息都走
/// `SayMsgCount++` 支，`SayMsgTick` 只在窗口外重置；因此禁言期内继续发（仍处原窗口）会
/// **再次** `DisableSayMsgTick = now + 60s` 并再发一条 `DisableSayMsg` 提示。照搬。
#[must_use]
pub fn say_flood_step(
    now: i32,
    st: &mut SayFloodState,
    limits: SayLimits,
    deny_listed: bool,
    nochat: bool,
) -> SayGateVerdict {
    let mut ban_triggered = false;
    if now.wrapping_sub(st.say_msg_tick) < limits.time_ms {
        st.say_msg_count = st.say_msg_count.wrapping_add(1);
        if st.say_msg_count >= i32::from(limits.count) {
            st.disable_say_msg = true;
            st.disable_say_msg_tick = now.wrapping_add(limits.disable_time_ms);
            ban_triggered = true;
        }
    } else {
        st.say_msg_tick = now;
        st.say_msg_count = 0;
    }
    if now >= st.disable_say_msg_tick {
        st.disable_say_msg = false;
    }
    SayGateVerdict {
        ban_triggered,
        blocked: st.disable_say_msg || deny_listed || nochat,
    }
}

/// `ProcessSayMsg` 的 `switch (sData[0])` 的 `'!'` 支（`PlayObject.Chat.cs:163-208`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelSay<'a> {
    /// `!!` ⇒ `SendGroupText(ChrName + ": " + sText)`（`:167-169`）。
    Group(&'a str),
    /// `!~` **且 `MyGuild != null`** ⇒ `MyGuild.SendGuildMsg(...)`（`:171-176`）。
    Guild(&'a str),
    /// 其余 `!`（**含无行会时的 `!~`**）⇒ 喊话（`:179-208`）。
    Shout(&'a str),
}

/// 解析 `!` 频道行；`has_guild` = `PlayObject.MyGuild != null`。
///
/// 逐条照 `PlayObject.Chat.cs:163-208`：`!!` 组队、有行会时的 `!~` 行会、其余 `!` 喊话
/// （无行会的 `!~` 落到喊话，正文以 `~` 开头——C# 的 `case '~' when MyGuild != null` 不命中）。
///
/// 单个 `!`（长度 1）：oracle `sData[1]` 抛 `IndexOutOfRangeException`，被 `ProcessSayMsg`
/// 的 catch 吞掉 ⇒ **无任何输出**；本函数返回 `None`（宿主记 DBG）。
#[must_use]
pub fn parse_channel(line: &str, has_guild: bool) -> Option<ChannelSay<'_>> {
    let mut chars = line.chars();
    if chars.next() != Some('!') {
        return None;
    }
    match chars.next() {
        Some('!') => Some(ChannelSay::Group(&line[2..])),
        Some('~') if has_guild => Some(ChannelSay::Guild(&line[2..])),
        Some(_) => Some(ChannelSay::Shout(&line[1..])),
        None => None,
    }
}

/// 喊话正文 `"(!)" + ChrName + ": " + sText`（`PlayObject.Chat.cs:192`；GBK 字节拼接）。
#[must_use]
pub fn cry_text(chr_name: &[u8], say: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(3 + chr_name.len() + 2 + say.len());
    v.extend_from_slice(b"(!)");
    v.extend_from_slice(chr_name);
    v.extend_from_slice(b": ");
    v.extend_from_slice(say);
    v
}

/// `RM_CRY` 投递产生的帧（`PlayObject.Message.cs:1711-1712` 的 `RM_CRY` 支）：
/// `SM_HEAR(40)`、`Recog = processMsg.ActorId`（= `CryCry` 的 `baseObject.ActorId`；维修后
/// 传**说话者**，见模块头与 [`mir2_shared::oracle_defects`]）、`Param=MakeWord(f_color, b_color)`、
/// `Tag=0`、`Series=1`、尾 `EncodeString("(!)"+ChrName+": "+sText)`。
///
/// 默认模式由 `lib.rs::handle_local_shout` 对 [`cry_targets`] 逐人投递；`literal` 模式不投递
/// （oracle NRE 字面复刻）。
#[must_use]
pub fn cry_hear_frame(
    actor_id: i32,
    chr_name: &[u8],
    say: &[u8],
    f_color: u8,
    b_color: u8,
) -> Vec<u8> {
    smframe::sm_hear(actor_id, f_color, b_color, &cry_text(chr_name, say))
}

/// `WorldServer.CryCry` 的收件人集合（`src/GameSrv/Word/WorldServer.cs:755-764`）：
/// 同图、`!Ghost`、`|dx| < range && |dy| < range`（**严格小于**）。`PlayObjectList` 只含玩家
/// ⇒ 这里用 `Race == Play` 过滤；`BanShout` 恒 true（见模块头登记）。**含说话者自己**。
#[must_use]
pub fn cry_targets(world: &World, speaker_id: i32, range: i32) -> Vec<i32> {
    // **A43j**：按格查询（与 `hear_targets_at` 同法）——旧实现是 `iter_ref()` 全世界表扫
    // （每条喊话 O(实体数)×重视图构造），而喊话只关心 `|dx| < range` 的格子。
    // 谓词逐项不变（**严格 `<`**，与 oracle `CryCry` 的 `< nWide` 一致）；末尾 `sort_unstable`
    // 保序（id 升序）。`map` 不在本 World ⇒ 退回 store 版，语义不丢。
    let Some(speaker) = world.entities.get(speaker_id) else {
        return Vec::new();
    };
    let (map_id, sx, sy) = (speaker.map_id, speaker.x, speaker.y);
    let Some(map) = world.maps.get(map_id) else {
        return cry_targets_store(world, speaker_id, range);
    };
    let mut out: Vec<i32> = Vec::new();
    if range > 0 {
        // `|dx| < range` ⇒ 偏移 `-(range-1)..=(range-1)`。
        let x0 = (sx - range + 1).max(0);
        let x1 = (sx + range - 1).min(map.width - 1);
        let y0 = (sy - range + 1).max(0);
        let y1 = (sy + range - 1).min(map.height - 1);
        if x0 <= x1 && y0 <= y1 {
            for cx in x0..=x1 {
                for cy in y0..=y1 {
                    let cell = map.cell(cx, cy);
                    if !cell.is_available() {
                        continue;
                    }
                    for obj in &cell.obj_list {
                        #[cfg(test)]
                        HEAR_TARGETS_VISITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let id = obj.cell_obj_id;
                        let Some(e) = world.entities.get(id) else {
                            continue;
                        };
                        if e.map_id == map_id
                            && e.race == ACTOR_RACE_PLAY
                            && !e.ghost
                            && (e.x - sx).abs() < range
                            && (e.y - sy).abs() < range
                        {
                            out.push(id);
                        }
                    }
                }
            }
        }
    }
    // **A43j**：并上"已 `add_entity`、`Enter` 未处理"的实体（单 tick 窗口，同 `hear_targets_at`）。
    for id in world.pending_enter_ids() {
        #[cfg(test)]
        HEAR_TARGETS_VISITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(e) = world.entities.get(id) else {
            continue;
        };
        if e.map_id == map_id
            && e.race == ACTOR_RACE_PLAY
            && !e.ghost
            && (e.x - sx).abs() < range
            && (e.y - sy).abs() < range
        {
            out.push(id);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// **旧实现的 production 版（store 全量扫）**：`map` 不在本 World 时的 fallback，也是测试差分牙
/// [`cry_targets`] 的参照实现（同一份代码，防漂移）。
fn cry_targets_store(world: &World, speaker_id: i32, range: i32) -> Vec<i32> {
    let Some(speaker) = world.entities.get(speaker_id) else {
        return Vec::new();
    };
    let mut out: Vec<i32> = world
        .entities
        .iter_ref()
        .filter(|e| {
            e.map_id == speaker.map_id
                && e.race == ACTOR_RACE_PLAY
                && !e.ghost
                && (e.x - speaker.x).abs() < range
                && (e.y - speaker.y).abs() < range
        })
        .map(|e| e.id)
        .collect();
    out.sort_unstable();
    out
}

/// 喊话支的判定结果（`PlayObject.Chat.cs:179-208` 的分支树，按 oracle 的判定**顺序**）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShoutDecision {
    /// 三门全过 ⇒ `ShoutMsgTick = now` 并广播 `RM_CRY`。
    Send,
    /// 10s 门未过 ⇒ `SysMsg(YouCanSendCyCyLaterMsg(剩余秒), Red, Hint)`；`0` 值 = 剩余秒。
    TooSoon(i32),
    /// `Abil.Level <= CanShoutMsgLevel` ⇒ `SysMsg(YouNeedLevelMsg(CanShoutMsgLevel+1), Red, Hint)`。
    LevelTooLow(i32),
    /// `Envir.Flag.boQUIZ` ⇒ `SysMsg(ThisMapDisableSendCyCyMsg, Red, Hint)`。
    MapDisable,
}

/// `ProcessSayMsg` 的 `!` 喊话三门（顺序照 oracle）：
/// `!boQUIZ` → `now - ShoutMsgTick > 10_000` → `Abil.Level > CanShoutMsgLevel`。
///
/// **`last_tick == 0` 视为「从未喊过」**：oracle 的 `now` 是 `HUtil32.GetTickCount()`（机器
/// uptime），`ShoutMsgTick` ctor 为 0 ⇒ 只要 uptime > 10s，`now - 0 > 10_000` 恒真。
/// 本仓未注入时钟时 `world.clock_ms` 从 0 起（每 tick +200ms），按字面比较会把**起服后
/// 前 10 秒**的所有 `!` 判成 `TooSoon`（oracle 不会）⇒ 用 0 作哨兵直接放行。0 只可能是
/// uptime/进程时钟 < 10s 的退化窗口。
#[must_use]
pub fn shout_decision(
    now_ms: i64,
    last_tick: i64,
    level: u8,
    can_shout_level: i32,
    map_quiz: bool,
) -> ShoutDecision {
    if map_quiz {
        return ShoutDecision::MapDisable;
    }
    let elapsed = now_ms - last_tick;
    // `last_tick == 0` = 从未喊过（哨兵；见函数 doc）。
    if last_tick == 0 || elapsed > SHOUT_INTERVAL_MS {
        if i32::from(level) <= can_shout_level {
            ShoutDecision::LevelTooLow(can_shout_level + 1)
        } else {
            ShoutDecision::Send
        }
    } else {
        // `10 - (now - tick) / 1000`（C# int 除法，向零截断）。
        let secs = i32::try_from(elapsed / 1000).unwrap_or(10);
        ShoutDecision::TooSoon(10 - secs)
    }
}

/// `BaseObject.Format(str, par)`（`BaseObject.cs:2851`）的 1:1 子集：只替换 `{0}`。
///
/// C# 的 `string.Format` 对**没有** `{0}` 占位符的模板原样返回——现网 `String.conf:244-246`
/// 用的是 `%d`（`YouCanSendCyCyLaterMsg=%d秒后...`）⇒ oracle 的提示文本里 `%d` **不被替换**。
/// 本函数同样不碰 `%`。这是**默认模式**的渲染器（白名单 D-22）；带模式分派的入口是
/// [`format_int_with`]。
#[must_use]
pub fn format_int(template: &str, value: i32) -> String {
    template.replace("{0}", &value.to_string())
}

/// 喊话两道门提示（`ShoutDecision::TooSoon` / `LevelTooLow`）的渲染入口——白名单 D-22，部署
/// 开关 `MIR2_NAME_TEMPLATE_FORMAT`（模式随 `StringConf` 入参传入；本函数保持纯函数，不读进程环境）。
///
/// - `NameTemplateFormat::DotNet`（默认）= [`format_int`]（只换 `{0}`），**逐字节不变**：现网
///   `String.conf` 的两条模板是 `%d` 写法 ⇒ 提示文本里 `%d` 原样出现（C# oracle 的缺陷复刻）；
/// - `NameTemplateFormat::Delphi` = 原版服务端的 `format(模板, [整数])` 语义
///   （[`crate::enter::delphi_format_int`]：`%d` 替换为整数）。原版这两处 `SysMsg(format(...))`
///   外没有 `try/except`，`format` 抛 `EConvertError` ⇒ 那条提示不发 ⇒ 这里返回 `None`，调用方
///   不出帧。
pub fn format_int_with(
    template: &str,
    value: i32,
    format: crate::strings::NameTemplateFormat,
) -> Option<String> {
    match format {
        crate::strings::NameTemplateFormat::DotNet => Some(format_int(template, value)),
        crate::strings::NameTemplateFormat::Delphi => {
            crate::enter::delphi_format_int(template, value)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_world_bevy::World;

    fn put(world: &mut World, name: &str, x: i32, y: i32) -> i32 {
        let mut e = mir2_world_bevy::EntitySpawn::new(0, name.to_string(), x, y);
        e.race = ACTOR_RACE_PLAY;
        world.add_entity(e)
    }

    #[test]
    fn plain_say_only() {
        assert!(is_plain_say("hello"));
        assert!(is_plain_say("你好"));
        assert!(!is_plain_say(""));
        assert!(!is_plain_say("@move 1 1")); // 命令系统（`ProcessUserLineMsg` 的 `@` 支）
        assert!(!is_plain_say("/whisper hi")); // 私聊
        assert!(!is_plain_say("!shout")); // 喊话/组队/行会
    }

    #[test]
    fn hear_text_is_name_colon_say() {
        assert_eq!(hear_text(b"aaa", b"hi"), b"aaa:hi".to_vec());
        assert_eq!(hear_text(b"", b"x"), b":x".to_vec());
    }

    /// `parse_whisper` 逐例对齐 oracle `GetValidStr3(sText, ref sParam1, ' ')`：
    /// `/目标名 正文` ⇒ `(目标名, 正文)`；`/目标名`（无正文）⇒ `(目标名, "")`；
    /// 连续空格不留进正文；非 `/` 开头 ⇒ `None`。
    #[test]
    fn parse_whisper_splits_name_and_text() {
        assert_eq!(
            parse_whisper("/bob hello world"),
            Some(("bob".to_string(), "hello world".to_string()))
        );
        assert_eq!(
            parse_whisper("/bob"),
            Some(("bob".to_string(), String::new()))
        );
        // 连续分隔符：oracle `.NET Split(div, 2, RemoveEmptyEntries)` ⇒ 正文不带前导空格。
        assert_eq!(
            parse_whisper("/bob  hi"),
            Some(("bob".to_string(), "hi".to_string()))
        );
        assert_eq!(parse_whisper("hello"), None);
        assert_eq!(parse_whisper(""), None);
    }

    /// `IsBlockWhisper`（`PlayObject.Base.cs:230-242`）：`OrdinalIgnoreCase`（`@拒绝` 名单项是
    /// 原样键入的名字，大小写必须折叠）。
    ///
    /// 红检：把 [`is_block_whisper`] 改成逐字节 `==` ⇒ 本用例红。
    #[test]
    fn is_block_whisper_is_ordinal_ignore_case() {
        let list = vec!["ZhaoSan".to_string(), "李四".to_string()];
        assert!(is_block_whisper(&list, "zhaosan"));
        assert!(is_block_whisper(&list, "ZHaoSAN"));
        assert!(is_block_whisper(&list, "李四"), "非 ASCII 相同串必中");
        assert!(!is_block_whisper(&list, "wangwu"));
        assert!(!is_block_whisper(&[], "zhaosan"), "空名单不挡");
    }

    #[test]
    fn whisper_text_is_name_arrow_space_say() {
        assert_eq!(whisper_text(b"bob", b"hi"), b"bob=> hi".to_vec());
        assert_eq!(whisper_text(b"", b""), b"=> ".to_vec());
    }

    /// 收件人 = ±range 格内的 Play 且非 Ghost，**含自己**；远者与怪物不收。
    #[test]
    fn hear_targets_include_self_and_near_players_only() {
        let mut world = World::new(100, 100);
        let a = put(&mut world, "a", 10, 10); // 说话者
        let b = put(&mut world, "b", 22, 22); // dx=dy=12 ⇒ 边界内
        let c = put(&mut world, "c", 23, 10); // dx=13 ⇒ 界外
                                              // 怪物（Race != Play）即便在格内也不收（本切片不接 WantRefMsg）
        let mut mon = mir2_world_bevy::EntitySpawn::new(0, "mon".to_string(), 11, 10);
        mon.race = mir2_world_bevy::ACTOR_RACE_MONSTER;
        let m = world.add_entity(mon);
        let mut ghost = mir2_world_bevy::EntitySpawn::new(0, "g".to_string(), 12, 10);
        ghost.ghost = true;
        let g = world.add_entity(ghost);

        let got = hear_targets(&world, a, SEND_REF_MSG_RANGE);
        assert_eq!(
            got,
            vec![a, b],
            "含自己 + 边界内 Play；界外 c / 怪物 / Ghost 不收"
        );
        assert!(!got.contains(&c) && !got.contains(&m) && !got.contains(&g));

        // ObMode ⇒ 只发自己（`Message.cs:390-394`）
        world.entities.get_mut(a).unwrap().flags.ob_mode = true;
        assert_eq!(hear_targets(&world, a, SEND_REF_MSG_RANGE), vec![a]);
    }

    /// 显式坐标版：收件人按传入的 `(map_id,x,y)` 算，不看实体当前坐标。
    /// `CharPushed` 逐格发 `RM_PUSH` 时实体坐标尚未写回最终值，必须用该步坐标。
    #[test]
    fn hear_targets_at_uses_given_coords_not_entity_position() {
        let mut world = World::new(64, 64);
        let speaker = put(&mut world, "speaker", 10, 10);
        let observer = put(&mut world, "observer", 22, 10); // 距实体坐标 (10,10) 恰 12
        assert_eq!(
            hear_targets(&world, speaker, SEND_REF_MSG_RANGE),
            vec![speaker, observer],
            "实体坐标口径：observer 在 ±12 边界内"
        );
        // 显式坐标 (9,10)：observer 距离 13 ⇒ 出界（实体仍在 (10,10)，证明没有读实体坐标）。
        assert_eq!(
            hear_targets_at(&world, speaker, 0, 9, 10, SEND_REF_MSG_RANGE),
            vec![speaker],
            "显式坐标口径：observer 出界必须被剔除"
        );
        // 显式坐标 (11,10)：observer 距离 11 ⇒ 仍在（且含自己）。
        assert_eq!(
            hear_targets_at(&world, speaker, 0, 11, 10, SEND_REF_MSG_RANGE),
            vec![speaker, observer]
        );
    }

    /// **P1-2 等价性判据**：轻量收件人派生（4 组件视图）与改造前 `iter_ref` 路径
    /// **逐元素相等**（集合**与顺序**——广播帧序可观测，必须是断言而不是人工比对）。
    ///
    /// 覆盖面：跨图、Ghost、三种 race、±range 边界、说话者自己、`ob_mode` /
    /// `fixed_hide_mode` 早退、未知说话者、以及删除后槽位复用（bevy 表序被打乱）。
    #[test]
    fn hear_targets_at_lightweight_matches_legacy_exactly() {
        let mut world = World::new(200, 200);
        let mut ids = Vec::new();
        for map_id in [0usize, 1] {
            for i in 0..80i32 {
                let mut e = mir2_world_bevy::EntitySpawn::new(
                    0,
                    format!("e{map_id}_{i}"),
                    10 + (i % 9) * 3,
                    10 + (i / 9) * 3,
                );
                e.map_id = map_id;
                e.race = match i % 5 {
                    0 => mir2_world_bevy::ACTOR_RACE_MONSTER,
                    1 => mir2_world_bevy::ACTOR_RACE_NPC,
                    _ => ACTOR_RACE_PLAY,
                };
                e.ghost = i % 7 == 0;
                ids.push(world.add_entity(e));
            }
        }
        let speaker0 = ids[5]; // map 0
        let speaker1 = ids[85]; // map 1

        let check = |world: &World, speaker: i32, label: &str| {
            for (map_id, sx, sy) in [
                (0usize, 10, 10),
                (0, 13, 13),
                (0, 40, 40),
                (1, 10, 10),
                (1, 25, 25),
            ] {
                for range in [0i32, 1, 5, 12, 50] {
                    let got = hear_targets_at(world, speaker, map_id, sx, sy, range);
                    let want = hear_targets_at_legacy(world, speaker, map_id, sx, sy, range);
                    assert_eq!(
                        got, want,
                        "{label}: map={map_id} pos=({sx},{sy}) range={range} 新旧收件人必须逐元素相等"
                    );
                    assert!(
                        got.windows(2).all(|w| w[0] <= w[1]),
                        "{label}: 收件人必须按 ActorId 升序（帧序契约）"
                    );
                }
            }
        };

        check(&world, speaker0, "初始");
        check(&world, speaker1, "初始/map1");

        // 早退面：ObMode / FixedHideMode ⇒ 只发自己（oracle `Message.cs:390-394`）。
        world.entities.get_mut(speaker0).unwrap().flags.ob_mode = true;
        check(&world, speaker0, "ob_mode");
        world.entities.get_mut(speaker0).unwrap().flags.ob_mode = false;
        world
            .entities
            .get_mut(speaker0)
            .unwrap()
            .flags
            .fixed_hide_mode = true;
        check(&world, speaker0, "fixed_hide_mode");

        // 未知说话者：两条路径都必须空。
        assert_eq!(
            hear_targets_at(&world, 999_999, 0, 10, 10, 12),
            hear_targets_at_legacy(&world, 999_999, 0, 10, 10, 12)
        );
        assert!(hear_targets_at(&world, 999_999, 0, 10, 10, 12).is_empty());

        // 删除 + 槽位复用（bevy 表序 swap-remove ⇒ 迭代顺序变化；排序吸收，但集合必须仍等价）。
        assert!(world.entities.remove(ids[7]).is_some());
        let mut reused = mir2_world_bevy::EntitySpawn::new(0, "reused", 12, 12);
        reused.race = ACTOR_RACE_PLAY;
        let reused_id = world.add_entity(reused);
        assert!(reused_id > 0, "复用槽位后的业务 id 必须是新的正 id");
        check(&world, speaker0, "删除+槽位复用");
    }

    /// **A43g 牙一（扫描面）**：按格查询只访问半径内格子的条目。
    /// 1 万怪物铺满全图 + 说话者周围 20 名玩家 ⇒ 访问数 ≪ 10_021；
    /// 且结果与 store 全量版（`hear_targets_at_legacy`）**逐元素相等**。
    /// 变异：把 `hear_targets_at_scan` 改回 `hear_targets_at_store` ⇒ 访问计数为 0 ⇒ 红。
    #[test]
    fn hear_targets_scans_cells_only_and_matches_store_scan() {
        use std::sync::atomic::Ordering;
        let mut world = World::new(200, 200);
        for i in 0..10_000i32 {
            let mut e = mir2_world_bevy::EntitySpawn::new(0, format!("m{i}"), i % 200, i / 200);
            e.race = mir2_world_bevy::ACTOR_RACE_MONSTER;
            world.add_entity(e);
        }
        let mut speaker = mir2_world_bevy::EntitySpawn::new(0, "spk".to_string(), 50, 50);
        speaker.race = ACTOR_RACE_PLAY;
        let speaker_id = world.add_entity(speaker);
        for i in 0..20i32 {
            let mut e =
                mir2_world_bevy::EntitySpawn::new(0, format!("p{i}"), 50 + i % 5, 50 + i / 5);
            e.race = ACTOR_RACE_PLAY;
            world.add_entity(e);
        }
        // 先 tick 一次：让 `Enter` 落格（否则 1 万实体全在待落格队列里，扫描面不具代表性）。
        let _ = world.tick();
        let before = HEAR_TARGETS_VISITS.load(Ordering::Relaxed);
        let got = hear_targets_at(&world, speaker_id, 0, 50, 50, 12);
        let visits = HEAR_TARGETS_VISITS.load(Ordering::Relaxed) - before;
        assert!(visits >= 1, "按格查必须真的访问格内条目（实得 {visits}）");
        assert!(
            visits <= 2_000,
            "扫描面必须是半径内格子（实得 {visits}；store 全量版是 10_021）"
        );
        assert_eq!(
            got,
            hear_targets_at_legacy(&world, speaker_id, 0, 50, 50, 12),
            "按格查必须与 store 全量扫逐元素相等"
        );
    }

    /// **P1-3 牙**：`hear_targets_at` 的真实调用被慢 tick 子探针累计（关闭态零采集）。
    ///
    /// 变异：删掉 `hear_targets_at` 里的 `hear_targets_probe_begin`/`_end` 接线 ⇒ 开启态
    /// `win.2 == 0` 且快照无该行 ⇒ 本用例红。
    #[test]
    fn hear_targets_at_feeds_slow_tick_probe() {
        use crate::tick_profile;
        struct ResetAcc;
        impl Drop for ResetAcc {
            fn drop(&mut self) {
                tick_profile::set_hear_targets_probe_for_test(false);
            }
        }
        let _reset = ResetAcc;
        let name = tick_profile::HEAR_TARGETS_PROBE_NAME;

        let mut world = World::new(64, 64);
        let speaker = put(&mut world, "speaker", 10, 10);
        for i in 0..20 {
            put(&mut world, &format!("p{i}"), 10 + i % 5, 10 + i / 5);
        }

        // ① 关闭态：累加器未置位 ⇒ 调用多少次都不出现该项（负例，防「恒有行」假绿）。
        tick_profile::set_hear_targets_probe_for_test(false);
        let mut p_off = tick_profile::HostTickProfile::with_slow_threshold_ns(1);
        let slot = p_off.begin().expect("开启态");
        for _ in 0..5 {
            let _ = hear_targets_at(&world, speaker, 0, 10, 10, SEND_REF_MSG_RANGE);
        }
        // 显式睡 1ms：让本 tick 的工作段可测到（0ns 时慢门阈值判不出 ⇒ 无快照）。
        std::thread::sleep(std::time::Duration::from_millis(1));
        p_off.end_tick(Some(slot));
        let off = p_off.take_slow_tick().expect("慢 tick 快照");
        assert!(
            !off.probes.iter().any(|(n, _)| *n == name),
            "关闭态不得出现 {name} 项"
        );

        // ② 开启态：20 次真实调用必须被累计（次数 + 耗时都断言）。
        tick_profile::set_hear_targets_probe_for_test(true);
        let mut p_on = tick_profile::HostTickProfile::with_slow_threshold_ns(1);
        let slot = p_on.begin().expect("开启态");
        for _ in 0..20 {
            let _ = hear_targets_at(&world, speaker, 0, 10, 10, SEND_REF_MSG_RANGE);
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
        p_on.end_tick(Some(slot));
        let slow = p_on.take_slow_tick().expect("慢 tick 快照");
        let row = slow
            .probes
            .iter()
            .find(|(n, _)| *n == name)
            .expect("开启态必须在慢 tick 快照里出现该项");
        assert!(row.1 > 0, "耗时必须 > 0（真实调用被计时）");
        let win = p_on
            .probes()
            .iter()
            .find(|(n, _, _)| *n == name)
            .expect("窗口累计必须含该项");
        assert_eq!(win.2, 20, "调用次数必须等于真实 hear_targets_at 调用次数");
    }

    #[test]
    fn hear_targets_unknown_speaker_is_empty() {
        let world = World::new(10, 10);
        assert!(hear_targets(&world, 999, SEND_REF_MSG_RANGE).is_empty());
    }
    #[test]
    fn parse_channel_covers_all_branches() {
        assert_eq!(parse_channel("!!hi", false), Some(ChannelSay::Group("hi")));
        assert_eq!(parse_channel("!!", true), Some(ChannelSay::Group("")));
        // 有行会 ⇒ `!~` 走行会
        assert_eq!(parse_channel("!~hi", true), Some(ChannelSay::Guild("hi")));
        // 无行会 ⇒ `case '~' when MyGuild != null` 不命中，落喊话且正文保留 `~`
        assert_eq!(parse_channel("!~hi", false), Some(ChannelSay::Shout("~hi")));
        assert_eq!(parse_channel("!hi", true), Some(ChannelSay::Shout("hi")));
        assert_eq!(
            parse_channel("!", true),
            None,
            "oracle 单个 ! 下标越界被 catch"
        );
        assert_eq!(parse_channel("@move 1 1", true), None);
        assert_eq!(parse_channel("hi", true), None);
        assert_eq!(parse_channel("", true), None);
    }

    #[test]
    fn cry_text_and_frame_are_gbk_byte_concats() {
        assert_eq!(cry_text(b"aaa", b"hi"), b"(!)aaa: hi".to_vec());
        assert_eq!(cry_text(b"", b""), b"(!): ".to_vec());
        // 维修后的帧形状（A03：Recog = 说话者 ActorId，见模块头）。
        let body = cry_hear_frame(77, b"aaa", b"hi", 0x00, 0x97);
        assert_eq!(
            i32::from_le_bytes([body[0], body[1], body[2], body[3]]),
            77,
            "Recog = 说话者 ActorId（SendMsg(this) 同族口径）"
        );
        assert_eq!(
            u16::from_le_bytes([body[4], body[5]]),
            mir2_protocol::messages::SM_HEAR,
            "RM_CRY ⇒ SM_HEAR(40)"
        );
        assert_eq!(
            u16::from_le_bytes([body[6], body[7]]),
            u16::from(0x97u8) << 8,
            "Param = MakeWord(0x00, 0x97)"
        );
        assert_eq!(u16::from_le_bytes([body[8], body[9]]), 0, "Tag=0");
        assert_eq!(u16::from_le_bytes([body[10], body[11]]), 1, "Series=1");
        assert_eq!(
            mir2_protocol::edcode::decode(&body[12..]),
            b"(!)aaa: hi".to_vec()
        );
    }

    /// **A43j 牙**：按格查与 store 全量版**逐元素相等**（多格/同格多人/半径边界/无图）。
    /// 变异：把半径边界写成 `<= range`（或 `range+1`）⇒ 本牙红（严格 `<` 与 oracle 一致）。
    #[test]
    fn cry_targets_cell_scan_matches_store_scan() {
        let mut world = World::new(80, 80);
        let mut ids = Vec::new();
        for i in 0..60i32 {
            let mut e = mir2_world_bevy::EntitySpawn::new(
                0,
                format!("c{i}"),
                20 + (i % 7) * 5,
                20 + (i / 7) * 5,
            );
            e.race = if i % 6 == 0 {
                mir2_world_bevy::ACTOR_RACE_MONSTER
            } else {
                ACTOR_RACE_PLAY
            };
            e.ghost = i % 9 == 0;
            ids.push(world.add_entity(e));
        }
        // 先 tick 一次让 `Enter` 落格（否则实体全在待落格队列，格路径测不到）。
        let _ = world.tick();
        for (sx, sy) in [(20, 20), (25, 25), (45, 45), (10, 10)] {
            for range in [1i32, 2, 5, 50] {
                assert_eq!(
                    cry_targets(&world, ids[0], range),
                    cry_targets_store(&world, ids[0], range),
                    "喊话收件人必须与全量版逐元素相等（pos=({sx},{sy}) range={range}）"
                );
            }
        }
        assert!(cry_targets(&world, 999_999, 50).is_empty());
    }

    /// `CryCry` 的半径是**严格 `< 50`**（与 [`hear_targets`] 的 `<= 12` 不同）；
    /// 同图 + 非 Ghost + 玩家；含自己。**线上不投递**（oracle NRE 搬运，T-118）——
    /// 本用例只钉住将来 bug-fix 批次（意图投递）的候选收件人语义，不是线上判据。
    #[test]
    fn cry_targets_strict_range_50() {
        let mut world = World::new(200, 200);
        let a = put(&mut world, "a", 100, 100);
        let inside = put(&mut world, "in", 149, 100); // dx=49 ⇒ 收
        let edge = put(&mut world, "edge", 150, 100); // dx=50 ⇒ 不收（严格 <）
        let mut other_map = mir2_world_bevy::EntitySpawn::new(0, "map".to_string(), 100, 100);
        other_map.race = ACTOR_RACE_PLAY;
        other_map.map_id = 1;
        let om = world.add_entity(other_map);
        let mut ghost = mir2_world_bevy::EntitySpawn::new(0, "g".to_string(), 101, 100);
        ghost.race = ACTOR_RACE_PLAY;
        ghost.ghost = true;
        let g = world.add_entity(ghost);
        let mut mon = mir2_world_bevy::EntitySpawn::new(0, "mon".to_string(), 102, 100);
        mon.race = mir2_world_bevy::ACTOR_RACE_MONSTER;
        let m = world.add_entity(mon);

        let got = cry_targets(&world, a, SEND_CRY_RANGE);
        assert_eq!(
            got,
            vec![a, inside],
            "含自己 + dx=49；50/异图/Ghost/怪物不收"
        );
        assert!(
            !got.contains(&edge) && !got.contains(&om) && !got.contains(&g) && !got.contains(&m)
        );
        assert!(cry_targets(&world, 999, SEND_CRY_RANGE).is_empty());
    }

    /// 10s 门：`(now - tick) > 10_000` **严格大于**；剩余秒 = `10 - elapsed/1000`。
    /// `ShoutMsgTick == 0` 是「从未喊过」哨兵（见下一条用例），不参与字面比较。
    #[test]
    fn shout_decision_time_gate_is_strict_and_reports_remaining_seconds() {
        assert_eq!(
            shout_decision(11_000, 1_000, 40, 34, false),
            ShoutDecision::TooSoon(0),
            "恰好 10.000s 仍不过（C# 是 `>`）"
        );
        assert_eq!(
            shout_decision(11_001, 1_000, 40, 34, false),
            ShoutDecision::Send
        );
        assert_eq!(
            shout_decision(29_999, 20_000, 40, 34, false),
            ShoutDecision::TooSoon(1),
            "9.999s / 1000 = 9 ⇒ 10-9 = 1"
        );
        assert_eq!(
            shout_decision(30_001, 20_000, 40, 34, false),
            ShoutDecision::Send
        );
    }

    /// **时钟原点**：未注入 `MIR2_CLOCK_MS` 时 `world.clock_ms` 从 0 起（每 tick +200ms），
    /// oracle 的 `now` 是 `HUtil32.GetTickCount()`（机器 uptime）。新会话 `ShoutMsgTick = 0`
    /// 只可能是「从未喊过」⇒ 必须立即放行；否则起服后前 10 秒的 `!` 会被 oracle 不存在的
    /// `TooSoon` 拒掉。等级门仍在时间门之后照常生效。
    #[test]
    fn shout_decision_treats_zero_tick_as_never_shouted() {
        assert_eq!(
            shout_decision(0, 0, 40, 34, false),
            ShoutDecision::Send,
            "clock_ms=0（未注入时钟的起服原点）⇒ 立即放行"
        );
        assert_eq!(
            shout_decision(5_000, 0, 40, 34, false),
            ShoutDecision::Send,
            "0 = 从未喊过，不看 elapsed"
        );
        assert_eq!(
            shout_decision(0, 0, 34, 34, false),
            ShoutDecision::LevelTooLow(35),
            "放行时间门后等级门照常判"
        );
    }

    /// 等级门在时间门**之后**：`Abil.Level <= CanShoutMsgLevel` ⇒ 提示 `CanShoutMsgLevel+1`；
    /// 等于也拒（`<=`）。
    #[test]
    fn shout_decision_level_gate_is_after_time_gate_and_inclusive() {
        assert_eq!(
            shout_decision(20_001, 1_000, 34, 34, false),
            ShoutDecision::LevelTooLow(35),
            "level == CanShoutMsgLevel ⇒ 拒"
        );
        assert_eq!(
            shout_decision(20_001, 1_000, 35, 34, false),
            ShoutDecision::Send
        );
        // 时间门未过时先报时间，不报等级。
        assert_eq!(
            shout_decision(5_000, 1_000, 1, 34, false),
            ShoutDecision::TooSoon(6)
        );
    }

    #[test]
    fn shout_decision_quiz_map_blocks_first() {
        assert_eq!(
            shout_decision(1_000_000, 0, 99, 0, true),
            ShoutDecision::MapDisable,
            "boQUIZ 优先于时间/等级门"
        );
    }

    #[test]
    fn format_int_substitutes_braces_not_percent() {
        assert_eq!(
            format_int("{0}秒后才可以再发文字!!!", 3),
            "3秒后才可以再发文字!!!"
        );
        assert_eq!(
            format_int("%d秒后才可以再发文字!!!", 3),
            "%d秒后才可以再发文字!!!",
            "现网 String.conf 的 `%d` 在 C# string.Format 下不被替换"
        );
        assert_eq!(format_int("no placeholder", 1), "no placeholder");
    }

    /// **白名单 D-22（喊话两道门）· 默认模式逐字节不变**：`format_int_with` 的 `DotNet` 臂 ≡
    /// [`format_int`]；现网两条模板（`%d` 写法）原样输出。期望手写。
    #[test]
    fn format_int_with_dotnet_mode_keeps_deployed_templates_verbatim() {
        use crate::strings::NameTemplateFormat::DotNet;
        const LATER: &str = "%d秒后才可以再发文字!!!";
        const NEED: &str = "你的等级要在%d级以上才能用此功能!!!";
        assert_eq!(format_int_with(LATER, 7, DotNet).as_deref(), Some(LATER));
        assert_eq!(format_int_with(NEED, 35, DotNet).as_deref(), Some(NEED));
        assert_eq!(
            format_int_with("{0}秒后", 3, DotNet).as_deref(),
            Some("3秒后")
        );
        assert_eq!(
            format_int_with("no placeholder", 1, DotNet).as_deref(),
            Some("no placeholder")
        );
        for t in [LATER, NEED, "{0}秒后", "no placeholder"] {
            assert_eq!(
                format_int_with(t, 9, DotNet),
                Some(format_int(t, 9)),
                "`DotNet` 臂必须就是 `format_int`：{t:?}"
            );
        }
    }

    /// **白名单 D-22（喊话两道门）· `delphi` 模式**：`%d` 按整数替换——期望按原版
    /// `format(g_sYouCanSendCyCyLaterMsg, [秒])` / `format(g_sYouNeedLevelMsg, [等级])` 手写。
    #[test]
    fn format_int_with_delphi_mode_substitutes_percent_d_as_integer() {
        use crate::strings::NameTemplateFormat::Delphi;
        assert_eq!(
            format_int_with("%d秒后才可以再发文字!!!", 7, Delphi).as_deref(),
            Some("7秒后才可以再发文字!!!")
        );
        assert_eq!(
            format_int_with("你的等级要在%d级以上才能用此功能!!!", 35, Delphi).as_deref(),
            Some("你的等级要在35级以上才能用此功能!!!")
        );
        // 边界：索引 0 / 左对齐 / 右对齐宽度 / 负数 / `%%` / 花括号非占位符 / 无说明符。
        assert_eq!(format_int_with("%0:d", 5, Delphi).as_deref(), Some("5"));
        assert_eq!(
            format_int_with("[%-4d]", 7, Delphi).as_deref(),
            Some("[7   ]")
        );
        assert_eq!(
            format_int_with("[%4d]", 7, Delphi).as_deref(),
            Some("[   7]")
        );
        assert_eq!(format_int_with("%d", -3, Delphi).as_deref(), Some("-3"));
        assert_eq!(
            format_int_with("%%done=%d%%", 9, Delphi).as_deref(),
            Some("%done=9%")
        );
        assert_eq!(
            format_int_with("{0}秒后", 3, Delphi).as_deref(),
            Some("{0}秒后"),
            "Delphi `Format` 里花括号不是占位符"
        );
        assert_eq!(
            format_int_with("没有说明符", 3, Delphi).as_deref(),
            Some("没有说明符"),
            "实参未被消费不报错"
        );
    }

    /// **白名单 D-22（喊话两道门）· `delphi` 模式的异常模板 ⇒ `None`**（原版 `format` 抛
    /// `EConvertError`，`SysMsg` 不执行、这条提示不发）：逐类各留一条；默认模式对同一批模板不受影响。
    #[test]
    fn format_int_with_delphi_mode_abnormal_templates_yield_none() {
        use crate::strings::NameTemplateFormat::{Delphi, DotNet};
        // 依次覆盖：字符串转换符配整数实参（`%s`、大写 `%S`）、未核实的数值转换符（`%u` / `%x` /
        // `%f`）、宽度取自实参（`%*d`）、实参索引越界（`%1:d`）、第二个要实参的说明符（`%d %d`、
        // `%d%s`）、串尾孤立 `%`、说明符在串尾截断（`%5`、`%0:`、`%-`）、带精度（`%.2d`、`%.d`、
        // `%.10000d`）、补零宽度（`%05d`）、数字 > 9999（`%10000d`）。
        let abnormal: [&str; 18] = [
            "%s", "%S", "%u", "%x", "%f", "%*d", "%1:d", "%d %d", "%d%s", "%", "%5", "%0:", "%.2d",
            "%05d", "%10000d", "%.10000d", "%.d", "%-",
        ];
        for t in abnormal {
            assert_eq!(format_int_with(t, 3, Delphi), None, "模板 {t:?}");
            assert_eq!(
                format_int_with(t, 3, DotNet),
                Some(format_int(t, 3)),
                "默认模式不受影响：{t:?}"
            );
        }
    }

    /// **卡 `openmir2-sendrefmsg-range-config` 判据③**：未安装（未走 `sim_loop`）⇒ 生效值是
    /// oracle **源码缺省 12**（`GameSvrConf.cs:1503` 的 `SendRefMsgRange = 12;`），**不是 15**。
    ///
    /// 牙（③）：把 `config.rs` 的缺省写成 15（`send_ref_msg_range.unwrap_or(15)`）⇒
    /// `config::tests::setup_drop_pickup_keys_and_defaults` 的缺键断言红（本条的「未安装缺省」
    /// 是同一常量，见 [`SEND_REF_MSG_RANGE`]）。
    #[test]
    fn send_ref_msg_range_defaults_to_oracle_default_12() {
        assert_eq!(send_ref_msg_range(), SEND_REF_MSG_RANGE);
        assert_eq!(send_ref_msg_range(), 12);
        assert_ne!(send_ref_msg_range(), 15, "oracle 源码缺省是 12，不是 15");
    }

    /// **卡 `openmir2-sendrefmsg-range-config` 判据①②**：收件人集合随生效值变化 ——
    /// ① 缺省 12 ⇒ 与今天一致（12 格内，13 格起不收）；
    /// ② 显式 15（`[Setup] SendRefMsgRange=15`）⇒ 12 格外、15 格内的玩家**能收到**，16 格不收。
    ///
    /// 覆盖走线程本地（[`with_send_ref_msg_range`]），并行测试互不干扰。
    #[test]
    fn hear_targets_follow_configured_range() {
        let mut world = World::new(64, 64);
        let a = put(&mut world, "a", 10, 10);
        let d12 = put(&mut world, "d12", 22, 10); // dx=12
        let d13 = put(&mut world, "d13", 23, 10); // dx=13
        let d15 = put(&mut world, "d15", 25, 10); // dx=15
        let d16 = put(&mut world, "d16", 26, 10); // dx=16
        assert_eq!(
            hear_targets(&world, a, send_ref_msg_range()),
            vec![a, d12],
            "① 缺省 12 ⇒ 今天的收件人集合（12 格内；13 格起不收）"
        );
        let got = with_send_ref_msg_range(15, || hear_targets(&world, a, send_ref_msg_range()));
        assert_eq!(
            got,
            vec![a, d12, d13, d15],
            "② 生效值 15 ⇒ 12 格外、15 格内的玩家能收到"
        );
        assert!(!got.contains(&d16), "16 格外不收");
        assert_eq!(
            send_ref_msg_range(),
            SEND_REF_MSG_RANGE,
            "本线程覆盖退出后回到缺省 12"
        );
    }

    // ==================== chat-parity（S1 #4/#6）· 截断与刷屏门 ====================

    /// **S1 #6**：`SayMsgMaxLen` 截断按**字符**切（GBK 解码只出 BMP ⇒ 字符数 == UTF-16 码元数）；
    /// 未超长时零拷贝（`Cow::Borrowed`）。
    ///
    /// 牙：把 `>` 改成 `>=` ⇒ 恰 80 字返回 `Owned`/空串断言红；按字节切 ⇒ 汉字数断言红。
    #[test]
    fn truncate_say_matches_oracle_utf16_length() {
        let at = "啊".repeat(80);
        assert!(
            matches!(truncate_say(&at, 80), std::borrow::Cow::Borrowed(_)),
            "恰好 80 字（`Length > MaxLen` 不成立）⇒ 原样借用"
        );
        let over = "啊".repeat(81);
        let cut = truncate_say(&over, 80);
        assert_eq!(cut.chars().count(), 80, "截到恰 80 个字符");
        assert_eq!(cut.as_ref(), "啊".repeat(80).as_str());
        assert_ne!(cut.len(), 80, "不是字节口径（80 字节切不到字边界）");
    }

    /// `max_len == 0` ⇒ 恒空串（oracle 截成空串后 `sData[0]` 越界被 catch ⇒ 零帧）。
    #[test]
    fn truncate_say_zero_max_is_empty() {
        assert!(truncate_say("abc", 0).is_empty());
        assert!(truncate_say("", 0).is_empty());
    }

    /// **S1 #4**：3 秒窗口内的第 3 句触发禁言（`PlayObject.Chat.cs:117-124`，部署
    /// `SayMsgTime=3000` / `SayMsgCount=2` / `DisableSayMsgTime=60000`）；触发禁言的**那一句本身**
    /// 也被挡（`:136-141` 随后判 `boDisableSayMsg`）。禁言期内继续发（仍处原窗口）⇒ 计数继续 +1、
    /// **再次**续期 60s 并重发提示（oracle 原样，`:117-124`）。
    ///
    /// 牙：阈值 `>=` 改 `>` ⇒ 第 3 句不再禁言；`time_ms` 方向反 ⇒ 第 2 句断言红。
    #[test]
    fn flood_third_message_in_window_bans_for_sixty_seconds() {
        let mut st = SayFloodState::new(0);
        let l = SayLimits::default();
        let v1 = say_flood_step(10_000, &mut st, l, false, false);
        assert_eq!(
            v1,
            SayGateVerdict {
                ban_triggered: false,
                blocked: false
            }
        );
        assert_eq!(
            (st.say_msg_tick, st.say_msg_count),
            (10_000, 0),
            "窗口外 ⇒ 重置 tick、计数清零（:127-130）"
        );
        let v2 = say_flood_step(10_800, &mut st, l, false, false);
        assert_eq!(
            v2,
            SayGateVerdict {
                ban_triggered: false,
                blocked: false
            },
            "第 2 句：计数 1 < 2 ⇒ 放行"
        );
        assert_eq!(st.say_msg_count, 1);
        let v3 = say_flood_step(11_600, &mut st, l, false, false);
        assert_eq!(
            v3,
            SayGateVerdict {
                ban_triggered: true,
                blocked: true
            },
            "第 3 句：计数 2 >= 2 ⇒ 禁言 + 本条被挡"
        );
        assert!(st.disable_say_msg);
        assert_eq!(st.disable_say_msg_tick, 11_600 + 60_000);
        let v4 = say_flood_step(12_000, &mut st, l, false, false);
        assert_eq!(
            v4,
            SayGateVerdict {
                ban_triggered: true,
                blocked: true
            },
            "禁言期内仍处原窗口 ⇒ 再次触发（续期 + 重发提示）"
        );
        assert_eq!(st.disable_say_msg_tick, 12_000 + 60_000, "续期 = now + 60s");
    }

    /// T：负相位 `now`（低 32 位为负）下窗口外/窗口内分类仍按 wrapping 差值语义：
    /// 夹具 `now - 10s` ⇒ 过期重置；`now - 1s` ⇒ 同负相位窗口内计数第 2 句禁言。
    #[test]
    fn flood_negative_now_window_expired_and_in_window_classification() {
        let l = SayLimits::default();
        let now = -2_146_205_213_i32;
        let mut st = SayFloodState::new(now.wrapping_sub(10_000));
        let v = say_flood_step(now, &mut st, l, false, false);
        assert_eq!(
            v,
            SayGateVerdict {
                ban_triggered: false,
                blocked: false
            },
            "负 now + 窗口已过期夹具 ⇒ 放行并重置"
        );
        assert_eq!((st.say_msg_tick, st.say_msg_count), (now, 0));

        let mut st = SayFloodState::new(now.wrapping_sub(1_000));
        let v1 = say_flood_step(now, &mut st, l, false, false);
        assert_eq!(
            v1,
            SayGateVerdict {
                ban_triggered: false,
                blocked: false
            },
            "负 now 窗口内第 1 句：计数 1 < 2 放行"
        );
        assert_eq!(st.say_msg_count, 1);
        let now2 = now.wrapping_add(100);
        let v2 = say_flood_step(now2, &mut st, l, false, false);
        assert_eq!(
            v2,
            SayGateVerdict {
                ban_triggered: true,
                blocked: true
            },
            "负 now 窗口内第 2 句：计数 2 >= 2 禁言且本条被挡"
        );
        assert!(st.disable_say_msg);
        assert_eq!(
            st.disable_say_msg_tick,
            now2.wrapping_add(l.disable_time_ms)
        );
    }

    /// `:132` 的 `GetTickCount() >= DisableSayMsgTick` ⇒ 解除（**恰好到点**即解除，`>=`；
    /// 有符号比较、不回绕）。
    ///
    /// 牙：`>=` 改 `>` ⇒ 恰好到点那条断言红。
    #[test]
    fn flood_unbans_at_disable_tick() {
        let mut st = SayFloodState {
            say_msg_count: 0,
            say_msg_tick: 0,
            disable_say_msg: true,
            disable_say_msg_tick: 60_000,
        };
        let v = say_flood_step(60_000, &mut st, SayLimits::default(), false, false);
        assert!(!v.blocked);
        assert!(!v.ban_triggered);
        assert!(!st.disable_say_msg);
        assert_eq!(
            (st.say_msg_tick, st.say_msg_count),
            (60_000, 0),
            "同一次判定里窗口也是新的"
        );
    }

    /// `boNOCHAT` 与 `DenySayMsgList` 只挡投递：计数逻辑**无条件**先跑（`:117-141` 的顺序 ⇒
    /// 在禁言地图说话也算进窗口）。
    #[test]
    fn flood_nochat_and_deny_list_block_after_counting() {
        let mut st = SayFloodState::new(0);
        let v = say_flood_step(5_000, &mut st, SayLimits::default(), false, true);
        assert!(v.blocked, "`boNOCHAT` ⇒ 挡（提示 YouIsDisableSendMsg）");
        assert!(!v.ban_triggered, "本次不触发禁言（计数 1 < 2）");
        assert_eq!(st.say_msg_count, 0, "窗口外重置在计数之前");
        let v2 = say_flood_step(5_500, &mut st, SayLimits::default(), false, true);
        assert_eq!(st.say_msg_count, 1, "NOCHAT 不短路计数");
        assert!(v2.blocked && !v2.ban_triggered);

        let mut st2 = SayFloodState::new(0);
        let v3 = say_flood_step(5_000, &mut st2, SayLimits::default(), true, false);
        assert!(
            v3.blocked,
            "`DenySayMsgList` 命中 ⇒ 挡（生产恒空，见卡面登记）"
        );
        assert!(!v3.ban_triggered);
        assert!(!st2.disable_say_msg);
    }

    /// `HUtil32.GetTickCount()` 是 `Environment.TickCount`（i32，约 24.8 天回绕）；`:117` 的减法
    /// 在 C# `unchecked` 下**回绕**。跨回绕的 1000ms 间隔必须仍判「窗口内」。
    ///
    /// 牙：`wrapping_sub` 改成裸 `-`（debug 溢出 panic）或 saturating ⇒ 计数断言红。
    #[test]
    fn flood_window_subtraction_wraps_like_csharp() {
        let tick = i32::MAX - 500;
        let mut st = SayFloodState::new(tick);
        let now = tick.wrapping_add(1_000);
        assert!(now < 0, "构造到回绕后的负毫秒");
        let v = say_flood_step(now, &mut st, SayLimits::default(), false, false);
        assert!(!v.blocked);
        assert_eq!(
            st.say_msg_count, 1,
            "回绕后仍距上一句 1000ms < 3000 ⇒ 窗口内"
        );
    }
}
