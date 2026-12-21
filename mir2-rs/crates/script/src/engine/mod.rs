//! 脚本求值引擎：控制流 + 派发（对应 `src/Modules/ScriptEngine/ScriptEngine.cs`）。
//!
//! 设计要点：
//! - 游戏世界通过 [`ScriptPlayer`] / [`ScriptNpc`] 两个 trait 注入，引擎自身不依赖具体实现；
//! - 派发键沿用 C# 语义：解析器产出的 `CmdCode`（普通命令 = 枚举值-1，见 whitelist B-8），
//!   注册表以枚举值为键 ⇒ 引擎按 CmdCode 直接查表；
//! - **未实现的处理器必须显式报错**（验收③）：[`EngineError::NotImplemented`] 计入
//!   [`Engine::errors`]，绝不静默跳过；
//! - C# 语义缺陷照搬（如 `goto` 落到 `EndQuest` 分支、`take` 落到 `Set` 处理器）。

use crate::model::{QuestActionInfo, QuestConditionInfo, ScriptInfo};

/// `Grobal2.MaxBagItem`（`src/OpenMir2/Grobal2.cs`）。
pub const MAX_BAG_ITEM: i32 = 46;

/// `SystemShare.Config.GameGoldName` 的部署缺省（`GameSvrConf.cs:1320`）。
pub const DEFAULT_GAME_GOLD_NAME: &str = "元宝";

/// `MessageSettings.*` 婚姻/脚本改 HP-MP 模板的 C# 源码缺省（`MessageSettings.cs:145-154/244-245`）。
///
/// 卡 `openmir2-string-template-config-20261221`：`String.conf` 缺失/空值时用这些缺省，键存在时
/// 由宿主经 [`ScriptTemplates`] 覆盖；消费按 oracle `string.Format`（[`format_dotnet`]）语义
/// （部署 `%n/%s/%d` 模板会原样露出 `%`，= oracle 配现网行为）。
pub const DEFAULT_START_MARRY_MAN_MSG: &str = "[{0}]: {1} 与 {2} 的婚礼现在开始...";
/// `MessageSettings.StartMarryWoManMsg`（`MessageSettings.cs:146`，与男版同文）。
pub const DEFAULT_START_MARRY_WO_MAN_MSG: &str = "[{0}]: {1} 与 {2} 的婚礼现在开始...";
/// `MessageSettings.StartMarryManAskQuestionMsg`（`MessageSettings.cs:147`）。
pub const DEFAULT_START_MARRY_MAN_ASK_QUESTION_MSG: &str =
    "[{0}]: {1} 你愿意娶 {2} 小姐为妻，并照顾她一生一世吗？";
/// `MessageSettings.StartMarryWoManAskQuestionMsg`（`MessageSettings.cs:148`，与男版同文）。
pub const DEFAULT_START_MARRY_WO_MAN_ASK_QUESTION_MSG: &str =
    "[{0}]: {1} 你愿意娶 {2} 小姐为妻，并照顾她一生一世吗？";
/// `MessageSettings.MarryWoManAnswerQuestionMsg`（`MessageSettings.cs:151`）。
pub const DEFAULT_MARRY_WO_MAN_ANSWER_QUESTION_MSG: &str =
    "[{0}]: 我愿意!!!，{2} 先生我愿意让你来照顾我，保护我。";
/// `MessageSettings.MarryWoManGetMarryMsg`（`MessageSettings.cs:152`）。
pub const DEFAULT_MARRY_WO_MAN_GET_MARRY_MSG: &str =
    "[{0}]: 我宣布 {1} 先生与 {2} 小姐正式成为合法夫妻。";
/// `MessageSettings.MarryWoManDenyMsg`（`MessageSettings.cs:153`）。
pub const DEFAULT_MARRY_WO_MAN_DENY_MSG: &str =
    "[{0}]: {1} 你这个好色之徒，谁会愿意嫁给你呀!!!，癞蛤蟆想吃天鹅肉。";
/// `MessageSettings.MarryWoManCancelMsg`（`MessageSettings.cs:154`）。
pub const DEFAULT_MARRY_WO_MAN_CANCEL_MSG: &str =
    "[{0}]: 真是可惜，二个人这个时候才翻脸，你们培养好感情后再来找我吧!!!";
/// `MessageSettings.ScriptChangeHumanHPMsg`（`MessageSettings.cs:244`）。
pub const DEFAULT_SCRIPT_CHANGE_HUMAN_HP_MSG: &str = "当前HP值为:{0}";
/// `MessageSettings.ScriptChangeHumanMPMsg`（`MessageSettings.cs:245`）。
pub const DEFAULT_SCRIPT_CHANGE_HUMAN_MP_MSG: &str = "当前MP值为:{0}";

/// `String.conf` `[String]` 中脚本引擎消费的 10 个字符串模板键（T-306..T-315）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptTemplateKey {
    StartMarryManMsg,
    StartMarryWoManMsg,
    StartMarryManAskQuestionMsg,
    StartMarryWoManAskQuestionMsg,
    MarryWoManAnswerQuestionMsg,
    MarryWoManGetMarryMsg,
    MarryWoManDenyMsg,
    MarryWoManCancelMsg,
    ScriptChangeHumanHpMsg,
    ScriptChangeHumanMpMsg,
}

/// [`ScriptTemplateKey`] 的 C# 源码缺省。
#[must_use]
pub fn default_script_template(key: ScriptTemplateKey) -> &'static str {
    match key {
        ScriptTemplateKey::StartMarryManMsg => DEFAULT_START_MARRY_MAN_MSG,
        ScriptTemplateKey::StartMarryWoManMsg => DEFAULT_START_MARRY_WO_MAN_MSG,
        ScriptTemplateKey::StartMarryManAskQuestionMsg => DEFAULT_START_MARRY_MAN_ASK_QUESTION_MSG,
        ScriptTemplateKey::StartMarryWoManAskQuestionMsg => {
            DEFAULT_START_MARRY_WO_MAN_ASK_QUESTION_MSG
        }
        ScriptTemplateKey::MarryWoManAnswerQuestionMsg => DEFAULT_MARRY_WO_MAN_ANSWER_QUESTION_MSG,
        ScriptTemplateKey::MarryWoManGetMarryMsg => DEFAULT_MARRY_WO_MAN_GET_MARRY_MSG,
        ScriptTemplateKey::MarryWoManDenyMsg => DEFAULT_MARRY_WO_MAN_DENY_MSG,
        ScriptTemplateKey::MarryWoManCancelMsg => DEFAULT_MARRY_WO_MAN_CANCEL_MSG,
        ScriptTemplateKey::ScriptChangeHumanHpMsg => DEFAULT_SCRIPT_CHANGE_HUMAN_HP_MSG,
        ScriptTemplateKey::ScriptChangeHumanMpMsg => DEFAULT_SCRIPT_CHANGE_HUMAN_MP_MSG,
    }
}

/// 脚本引擎消费的 10 个字符串模板（宿主从 `StringConf` 填充；缺省 = C# 源码缺省）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptTemplates {
    pub start_marry_man_msg: String,
    pub start_marry_wo_man_msg: String,
    pub start_marry_man_ask_question_msg: String,
    pub start_marry_wo_man_ask_question_msg: String,
    pub marry_wo_man_answer_question_msg: String,
    pub marry_wo_man_get_marry_msg: String,
    pub marry_wo_man_deny_msg: String,
    pub marry_wo_man_cancel_msg: String,
    pub script_change_human_hp_msg: String,
    pub script_change_human_mp_msg: String,
}

impl Default for ScriptTemplates {
    fn default() -> Self {
        Self {
            start_marry_man_msg: DEFAULT_START_MARRY_MAN_MSG.to_string(),
            start_marry_wo_man_msg: DEFAULT_START_MARRY_WO_MAN_MSG.to_string(),
            start_marry_man_ask_question_msg: DEFAULT_START_MARRY_MAN_ASK_QUESTION_MSG.to_string(),
            start_marry_wo_man_ask_question_msg: DEFAULT_START_MARRY_WO_MAN_ASK_QUESTION_MSG
                .to_string(),
            marry_wo_man_answer_question_msg: DEFAULT_MARRY_WO_MAN_ANSWER_QUESTION_MSG.to_string(),
            marry_wo_man_get_marry_msg: DEFAULT_MARRY_WO_MAN_GET_MARRY_MSG.to_string(),
            marry_wo_man_deny_msg: DEFAULT_MARRY_WO_MAN_DENY_MSG.to_string(),
            marry_wo_man_cancel_msg: DEFAULT_MARRY_WO_MAN_CANCEL_MSG.to_string(),
            script_change_human_hp_msg: DEFAULT_SCRIPT_CHANGE_HUMAN_HP_MSG.to_string(),
            script_change_human_mp_msg: DEFAULT_SCRIPT_CHANGE_HUMAN_MP_MSG.to_string(),
        }
    }
}

impl ScriptTemplates {
    /// 按 key 取模板（空串/缺省已由 [`Default`] 填好）。
    #[must_use]
    pub fn get(&self, key: ScriptTemplateKey) -> &str {
        match key {
            ScriptTemplateKey::StartMarryManMsg => &self.start_marry_man_msg,
            ScriptTemplateKey::StartMarryWoManMsg => &self.start_marry_wo_man_msg,
            ScriptTemplateKey::StartMarryManAskQuestionMsg => {
                &self.start_marry_man_ask_question_msg
            }
            ScriptTemplateKey::StartMarryWoManAskQuestionMsg => {
                &self.start_marry_wo_man_ask_question_msg
            }
            ScriptTemplateKey::MarryWoManAnswerQuestionMsg => {
                &self.marry_wo_man_answer_question_msg
            }
            ScriptTemplateKey::MarryWoManGetMarryMsg => &self.marry_wo_man_get_marry_msg,
            ScriptTemplateKey::MarryWoManDenyMsg => &self.marry_wo_man_deny_msg,
            ScriptTemplateKey::MarryWoManCancelMsg => &self.marry_wo_man_cancel_msg,
            ScriptTemplateKey::ScriptChangeHumanHpMsg => &self.script_change_human_hp_msg,
            ScriptTemplateKey::ScriptChangeHumanMpMsg => &self.script_change_human_mp_msg,
        }
    }

    /// 覆盖单个模板（宿主从 `String.conf` 装配 / 测试用）。
    pub fn set(&mut self, key: ScriptTemplateKey, value: impl Into<String>) {
        let value = value.into();
        match key {
            ScriptTemplateKey::StartMarryManMsg => self.start_marry_man_msg = value,
            ScriptTemplateKey::StartMarryWoManMsg => self.start_marry_wo_man_msg = value,
            ScriptTemplateKey::StartMarryManAskQuestionMsg => {
                self.start_marry_man_ask_question_msg = value
            }
            ScriptTemplateKey::StartMarryWoManAskQuestionMsg => {
                self.start_marry_wo_man_ask_question_msg = value
            }
            ScriptTemplateKey::MarryWoManAnswerQuestionMsg => {
                self.marry_wo_man_answer_question_msg = value
            }
            ScriptTemplateKey::MarryWoManGetMarryMsg => self.marry_wo_man_get_marry_msg = value,
            ScriptTemplateKey::MarryWoManDenyMsg => self.marry_wo_man_deny_msg = value,
            ScriptTemplateKey::MarryWoManCancelMsg => self.marry_wo_man_cancel_msg = value,
            ScriptTemplateKey::ScriptChangeHumanHpMsg => self.script_change_human_hp_msg = value,
            ScriptTemplateKey::ScriptChangeHumanMpMsg => self.script_change_human_mp_msg = value,
        }
    }
}

/// `ActorRace.Play`（`src/OpenMir2/Enums/Race.cs`）。
pub const ACTOR_RACE_PLAY: i32 = 0;

/// `PlayerGender`（`src/OpenMir2/Enums/PlayerGender.cs`）。
pub const GENDER_MAN: i32 = 0;
pub const GENDER_WOMAN: i32 = 1;

/// `baseObject.GetPoseCreate()` 的快照（面向/重叠判定用）。
///
/// C# 里 `GetPoseCreate()` 返回 `IActor`，各处理器按需读 `Race / Gender / Abil.Level /
/// DearName / MasterName / IsMaster`，以及"对方是否也面向我"（`poseHuman.GetPoseCreate() == self`）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PoseInfo {
    /// `IActor.Race`（`ActorRace.Play = 0`）
    pub race: i32,
    /// `IPlayerActor.Gender`（`PlayerGender.Man = 0 / WoMan = 1`）
    pub gender: i32,
    /// `IActor.Abil.Level`
    pub level: i32,
    /// `poseHuman.GetPoseCreate() == baseObject`（互相面对）
    pub is_mutual: bool,
    /// `IPlayerActor.ChrName`（结婚/离婚文案用）
    pub chr_name: String,
    /// `IPlayerActor.DearName`
    pub dear_name: String,
    /// `IPlayerActor.MasterName`
    pub master_name: String,
    /// `IPlayerActor.IsMaster`
    pub is_master: bool,
}

/// 脚本动作产生的**世界副作用请求**（`CLEARMAPMON` / `MONGENEX`），按脚本动作序入队。
///
/// 为什么排队而不是动作内执行：引擎侧 [`ScriptPlayer`] 不持有 `&mut World`（trait 面刻意与
/// 世界解耦，见模块头），而 oracle 的 `ActionOfClearMapMon`/`ActionOfMonGenEx` 是**动作内同步**
/// 执行。宿主在脚本跑完后按**同一队列的入队序**应用 ⇒「清场 → 刷怪」的相对次序与 oracle 一致
/// （分两遍应用会先刷后清，把新刷的怪一起清掉，见卡 `openmir2-clearmapmon-impl` 的 scope
/// amendment）。RNG 面差异（`CreateMonster` 的抽数从动作点移到脚本尾）已在同卡登记为窗口项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorldAction {
    /// `CLEARMAPMON <map>`（`ActionOfClearMapMon`，`ExecutionProcessingSys.cs:2983-3003`）。
    ClearMapMonsters { map: String },
    /// `MONGENEX <map> <x> <y> <name> …` 的**单次**生成请求
    /// （`ActionOfMonGenEx`，`ExecutionProcessingSys.cs:5466-5487`；每次循环一条）。
    RegenMonster {
        map: String,
        x: i32,
        y: i32,
        name: String,
    },
}

/// 玩家侧（脚本可见的最小面；随处理器移植逐步扩充）。
pub trait ScriptPlayer {
    /// `playerActor.LastNpc`
    fn last_npc(&self) -> i32;
    fn set_last_npc(&mut self, actor_id: i32);
    /// `playerActor.Script`（用脚本下标标识，`None` 表示 null）
    fn script_index(&self) -> Option<usize>;
    fn set_script_index(&mut self, idx: Option<usize>);
    /// `playerActor.ScriptGotoCount`
    fn script_goto_count(&self) -> i32;
    fn set_script_goto_count(&mut self, v: i32);
    /// `playerActor.GetQuestFalgStatus(flag)`
    fn quest_flag_status(&self, flag: i16) -> u8;
    /// `playerActor.GetQuestUnitStatus(flag)`（`ConditionCheckUnit` 的取数口）。
    ///
    /// 位语义见 [`crate::engine::quest_state::QuestBitmap`]；默认返回 0 —— 引擎本身不持有任务态，
    /// 真世界/夹具按需覆写。
    fn quest_unit_status(&self, _flag: i16) -> u8 {
        0
    }
    /// `playerActor.GetQuestUnitOpenStatus(flag)`（`ConditionOfCheckOpen` 的取数口）。
    fn quest_unit_open_status(&self, _flag: i16) -> u8 {
        0
    }
    /// `playerActor.Gold`
    fn gold(&self) -> i32;
    /// `IPlayerActor.DecGold`（`GotoLableTakeItem` 的金币分支）。
    fn dec_gold(&mut self, n: i32);
    /// `IPlayerActor.IncGold`（`GotoLableGiveItem` 的金币分支）。
    fn inc_gold(&mut self, n: i32);
    /// `playObject.GoldChanged()`（`BaseObject.cs:585-591`）：`Race == Play` 时
    /// `SendUpdateMsg(RM_GOLDCHANGED, 0,0,0,0, "")`。
    ///
    /// oracle 的两个调用点都在脚本动作里（`ScriptEngine.cs:653-660` 的 `GotoLableTakeItem` 与
    /// `:697` 的 `GotoLableGiveItem`）——**无论 `DecGold`/`IncGold` 是否成功都发**（返回值被
    /// 丢弃）。默认空实现：C# flow 夹具的 DispatchProxy 不落该帧。
    fn gold_changed(&mut self) {}
    /// `IPlayerActor.SpaceMove`（`ActionOfMapMove`）。
    /// 默认空实现：flow 夹具的 C# 侧用 DispatchProxy，`SpaceMove`/`SendRefMsg` 不落日志，
    /// 故默认不产生可观察副作用（与两侧对拍口径一致）；真世界适配层可覆写。
    fn space_move(&mut self, _map: &str, _x: i16, _y: i16) {}
    fn actor_id(&self) -> i32;
    /// `playerActor.Abil.Level`
    fn level(&self) -> i32;
    /// `RandomNumber.Random(value)`（`value <= 0` 时 C# 走 `Next()`）
    fn random(&mut self, value: i32) -> i32;
    /// `playerActor.SendMsg([baseObject,] wIdent, wParam, nParam1, nParam2, nParam3[, sMsg])`
    /// （`IActor.SendMsg` 重载；ident 取 `Messages` 常量）。
    ///
    /// 五个数值参数一个都不能少：flow 夹具按实参位次逐个打印
    /// （`msg <wIdent> <wParam> <nParam1> <nParam2> <nParam3> <sMsg>`），
    /// 少一位就会把 `nParam3` 与文本挤到错误的列上。
    fn send_msg(
        &mut self,
        ident: i32,
        w_param: i32,
        n_param1: i32,
        n_param2: i32,
        n_param3: i32,
        msg: Option<&str>,
    );
    /// `playerActor.MNVal[n]`（0..99）
    fn mn_val(&self, n: usize) -> i32;
    fn set_mn_val(&mut self, n: usize, v: i32);
    /// `playerActor.MDyVal[n]`
    fn mdy_val(&self, n: usize) -> i32;
    /// `playerActor.MNMval[n]`
    fn mnmval(&self, n: usize) -> i32;
    /// `playerActor.MNInteger[n]`
    fn mn_integer(&self, n: usize) -> i32;
    /// `playerActor.MSString[n]`
    fn ms_string(&self, n: usize) -> String;
    /// `playerActor.SetQuestUnitStatus(index, value)`
    fn set_quest_unit_status(&mut self, index: i32, value: i32);
    /// `playerActor.SetQuestFlagStatus(flag, value)`（位语义在实现侧，日志记原始实参）
    fn set_quest_flag_status(&mut self, flag: i32, value: i32);
    /// `playerActor.SetQuestUnitOpenStatus(index, value)`
    fn set_quest_unit_open_status(&mut self, index: i32, value: i32);
    /// **背包**中该名字的物品件数——`PlayObject.QuestCheckItem`（`PlayObject.Base.cs:2600`）的
    /// `ref nCount`；`CHECKITEM` 条件用它（A30 核定：`QuestCheckItem` 只扫 `ItemList`）。
    ///
    /// 注意：`PlayObject.CheckItemCount`（`PlayObject.cs:5332`）**同名但不同表**（只扫佩戴位
    /// `UseItems`）——那个语义见 [`ScriptPlayer::use_item_name_count`]（`CHECKITEMW` 名字型）。
    fn item_count(&self, name: &str) -> i32;
    /// `playerActor.CheckItemCount(sItemName, ref nCount)`（`PlayObject.cs:5332`）：
    /// **只扫佩戴位 `UseItems`**（13 槽）——oracle 首行 `if (UseItems[i] == null) continue;`
    /// ⇒ **空槽跳过、不参与比较**；非空槽按 `GetStdItemName(UseItems[i].Index)` 比较计数。
    /// `GetStdItemName`（`GameItemSystem.cs:82`）对 `Index == 0`/越界返回 `""`
    /// ⇒ **空槽跳过；非空但名解析为空（`Index 0`/未知模板）的槽会被空参数命中**（oracle 同形，照抄）。
    ///
    /// 比较口径：`eq_ignore_ascii_case` ≡ `OrdinalIgnoreCase` 的**前提**是物品名只含 ASCII/CJK
    /// （CJK 无大小写折叠）；不是"任意文化的忽略大小写"。
    ///
    /// `CheckGotoLableItemW`（`ScriptEngine.cs:175`）的**名字型兜底**用它；槽位前缀
    /// （`[WEAPON]` 等）走各自分支、不计数。默认 0（flow 夹具无佩戴态）。
    fn use_item_name_count(&self, _name: &str) -> i32 {
        0
    }
    /// `playerActor.SlaveList.Count`（宝宝/随从数量）
    fn slave_count(&self) -> i32;
    /// `playerActor.ItemList.Count`（背包件数上限判定用）
    fn bag_count(&self) -> i32;
    /// 是否佩戴着该位置的装备（`UseItems[...].Index > 0`）；位置名同 C#（"NECKLACE" 等）
    fn has_worn(&self, location: &str) -> bool;
    /// 把物品交给玩家（`SendAddItem`）
    fn give_item(&mut self, name: &str, count: i32);
    /// `GotoLableGiveItem` 的**背包满**支（`ScriptEngine.cs:735-741`）：
    /// `CopyToUserItemFromName(sItemName, ref userItem)` 后
    /// `DropItemDown(userItem, 3, false, playerActor.ActorId, 0)`。
    ///
    /// 默认空实现：C# flow 夹具的 DispatchProxy 对此支不落日志（`DropItemDown` 在 oracle 上
    /// 又因 `MapItem.ItemId == 0` 恒失败，见 `ground.rs` 的 T-19）⇒ 两侧同形。
    fn drop_item_on_full_bag(&mut self, _name: &str) {}
    /// 从背包移除物品（`SendDelItems`）；返回实际移除件数
    fn remove_item(&mut self, name: &str, count: i32) -> i32;
    /// `normNpc.GetLineVariableText(playerActor, sMsg)` 的玩家侧部分；缺省实现原样返回
    fn line_variable_text(&mut self, msg: &str) -> String {
        msg.to_string()
    }
    /// `GotoLableSendMerChantSayMsg` 里变量展开**抛异常**的中止信号（取走并清零）。
    ///
    /// oracle 的展开（`ScriptEngine.cs:987-999` → `NormNpc.GetLineVariableText` →
    /// `GetVariableText` 覆写）会抛：典型是 `CastleOfficial.$CASTLEDOORSTATE` 对
    /// `Castle.MainDoor.BaseObject`（`CastleOfficial.cs:54`）**无 null 检查** ⇒ `NullReferenceException`
    /// 从 `GotoLable` 逃出、由 `Merchant.UserSelect` 的 catch（`Merchant.cs:944-947`）吞掉
    /// ⇒ **整页说词不发、`GotoLable` 余下段不执行**。
    ///
    /// 本 trait 用「说词发出去之前查一次」的显式信号复刻该副作用；缺省恒 `false`
    /// （实现方不产生展开异常）。
    fn take_say_abort(&mut self) -> bool {
        false
    }
    /// `ProcessingBase.GetLineVariableText(playerActor, sMsg)`（`ProcessingBase.cs:1438-1459`）：
    /// **动作 / 条件参数**文本展开。缺省实现按 oracle 逐行（循环骨架见
    /// [`expand_action_line_variable_text`]）。
    ///
    /// **与说词版 [`Self::line_variable_text`] 是两支，不可混用**：
    /// - 说词（`NormNpc.cs:245-273`）**丢弃** `ArrestStringEx` 的剩余串 ⇒ 扫描**不前进**；
    /// - 本支把返回的剩余串赋回 `tempstr` ⇒ 扫描**前进**（首个非 `$` token 不再挡路）。
    ///
    /// 展开规则交给 [`Self::action_variable_text`]（缺省不认任何变量）；注意 oracle 这一侧的
    /// `GetVariableText` 与说词侧的 `NormNpc.GetVariableText` **不是同一张表**，实现方不得
    /// 拿说词展开器顶替（`bins/game-svr/src/npc.rs` 的 `NpcPlayer::line_variable_text` 文档
    /// 「两支的展开器也不是同一张表」一节有逐行证据）。
    fn action_line_variable_text(&mut self, msg: &str) -> String {
        expand_action_line_variable_text(msg, |variable, s_msg| {
            self.action_variable_text(variable, s_msg)
        })
    }
    /// `ProcessingBase.GetVariableText(playerActor, ref sMsg, sVariable)` 的玩家侧部分。
    /// 缺省空实现（与 [`Self::line_variable_text`] 的缺省同形：不认任何变量）。
    fn action_variable_text(&mut self, _variable: &str, _msg: &mut String) {}

    // ---- B2/M4 条件批次新增（`ConditionProcessingSys`）----
    // 说明：世界服务尚未接入的取值一律以「世界缺省」返回（0 / 空 / false / None），
    // 与 C# flow 夹具（DispatchProxy 回默认值）一致；真世界适配层按 M2/M4 接上后覆写。

    /// `playerActor.ChrName`
    fn chr_name(&self) -> String {
        String::new()
    }
    /// `playerActor.IsEnoughBag()`：`ItemList.Count < Grobal2.MaxBagItem(46)`
    fn is_enough_bag(&self) -> bool {
        self.bag_count() < MAX_BAG_ITEM
    }
    /// `playerActor.Permission`
    fn permission(&self) -> i32 {
        0
    }
    /// `playerActor.Gender`（`PlayerGender`）
    fn gender(&self) -> i32 {
        GENDER_MAN
    }
    /// `playerActor.Job`（`PlayerJob`：Warrior=0 / Wizard=1 / Taoist=2）
    fn job(&self) -> i32 {
        0
    }
    /// `playerActor.GameGold`
    fn game_gold(&self) -> i32 {
        0
    }
    /// `playerActor.GamePoint`
    fn game_point(&self) -> i32 {
        0
    }
    /// `playerActor.CreditPoint`
    fn credit_point(&self) -> i32 {
        0
    }
    /// `playerActor.ReLevel`
    fn re_level(&self) -> i32 {
        0
    }
    /// `playerActor.MemberLevel`
    fn member_level(&self) -> i32 {
        0
    }
    /// `playerActor.BonusAbil` 九项之和 + `playerActor.BonusPoint`
    fn bonus_total_point(&self) -> i32 {
        0
    }
    /// `playerActor.DearName`
    fn dear_name(&self) -> String {
        String::new()
    }
    /// `playerActor.MasterName`
    fn master_name(&self) -> String {
        String::new()
    }
    /// `playerActor.IsMaster`
    fn is_master(&self) -> bool {
        false
    }
    /// `playerActor.MyGuild?.GuildName`
    fn guild_name(&self) -> Option<String> {
        None
    }
    /// `playerActor.MyGuild != null && playerActor.IsGuildMaster()`
    fn is_guild_master(&self) -> bool {
        false
    }
    /// `playerActor.IsNewHuman`
    fn is_new_human(&self) -> bool {
        false
    }
    /// `playerActor.MapName`
    fn map_name(&self) -> String {
        String::new()
    }
    /// `playerActor.UserAccount`
    fn user_account(&self) -> String {
        String::new()
    }
    /// `playerActor.CurrX / CurrY`
    fn curr_pos(&self) -> (i32, i32) {
        (0, 0)
    }
    /// `playerActor.UseItems.GetUpperBound(0)`（佩戴位最大下标；-1 = 无佩戴位表）
    fn use_items_upper_bound(&self) -> i32 {
        -1
    }
    /// `playerActor.UseItems[i].Index`（0 = 空位）
    fn use_item_index(&self, _where_: i32) -> i32 {
        0
    }
    /// `playerActor.UseItems[i].Desc` 各项之和（`None` = 空位 `Index == 0`）
    fn worn_item_add_value(&self, _where_: i32) -> Option<i32> {
        None
    }
    /// `playerActor.QuestCheckItem(name, ref n1C, ref nMaxDura, ref nDura)`
    /// 返回 `(n1C, nMaxDura, nDura)`（件数 / 最大持久 / 当前持久）
    fn quest_check_item(&self, _name: &str) -> (i32, i32, i32) {
        (0, 0, 0)
    }
    /// `playerActor.GetMagicInfo(name)?.Level`
    fn magic_level(&self, _name: &str) -> Option<i32> {
        None
    }
    /// `playerActor.InSafeZone()`
    fn in_safe_zone(&self) -> bool {
        false
    }
    /// `SystemShare.WorldEngine.GetPlayObject(name) != null`
    fn is_player_online(&self, _name: &str) -> bool {
        false
    }
    /// `SystemShare.WorldEngine.GetMapHuman(map)`
    fn map_human_count(&self, _map: &str) -> i32 {
        0
    }
    /// `SystemShare.MapMgr.FindMap(name) != null`
    fn map_exists(&self, _map: &str) -> bool {
        false
    }
    /// `playerActor.Envir` 对应的地图名（`None` = 不在任何地图）
    fn envir_map_name(&self) -> Option<String> {
        None
    }
    /// `playerActor.Envir.GetXYObjCount(x, y)`（`None` = 无地图）
    fn xy_obj_count(&self) -> Option<i32> {
        None
    }
    /// `playerActor.LastHiter?.Race`（最后一次攻击者；`None` = 无）
    fn last_hiter_race(&self) -> Option<i32> {
        None
    }
    /// `playerActor.LastHiter?.ChrName`（`None` = 无）
    fn last_hiter_name(&self) -> Option<String> {
        None
    }
    /// `playerActor.TargetCret?.ChrName`（`None` = 无目标）
    fn target_name(&self) -> Option<String> {
        None
    }
    /// `playerActor.GetPoseCreate()` 的快照（`None` = 无面向对象）
    fn pose(&self) -> Option<PoseInfo> {
        None
    }
    /// `SystemShare.Config.GlobalVal[n]`（全局数值变量，`G` 前缀）
    fn global_val(&self, _n: usize) -> i32 {
        0
    }
    /// `SystemShare.Config.GlobaDyMval[n]`
    fn globa_dy_mval(&self, _n: usize) -> i32 {
        0
    }
    /// `SystemShare.Config.GlobalAVal[n]`（全局文本变量，`A` 前缀）
    fn global_a_val(&self, _n: usize) -> String {
        String::new()
    }
    /// `playerActor.ServerIntVal[n]`
    fn server_int_val(&self, _n: usize) -> i32 {
        0
    }
    /// `playerActor.ServerStrVal[n]`
    fn server_str_val(&self, _n: usize) -> String {
        String::new()
    }

    // ---- B2/M4 var 家族批次（2026-10-11）：编号槽位 setter 与 `DynamicVar` 存储 ----
    // 说明：默认实现为空（世界适配层尚未接上）；引擎侧 `SetMovDataValNameValue` /
    // `SetMovDataDynamicVarValue` 走这些方法写回。

    /// `SystemShare.Config.GlobalVal[n] = v`
    fn set_global_val(&mut self, _n: usize, _v: i32) {}
    /// `SystemShare.Config.GlobaDyMval[n] = v`
    fn set_globa_dy_mval(&mut self, _n: usize, _v: i32) {}
    /// `SystemShare.Config.GlobalAVal[n] = v`
    fn set_global_a_val(&mut self, _n: usize, _v: String) {}
    /// `playerActor.MDyVal[n] = v`
    fn set_mdy_val(&mut self, _n: usize, _v: i32) {}
    /// `playerActor.MNMval[n] = v`
    fn set_mnmval(&mut self, _n: usize, _v: i32) {}
    /// `playerActor.MNInteger[n] = v`
    fn set_mn_integer(&mut self, _n: usize, _v: i32) {}
    /// `playerActor.MSString[n] = v`
    fn set_ms_string(&mut self, _n: usize, _v: String) {}
    /// `playerActor.ServerIntVal[n] = v`
    fn set_server_int_val(&mut self, _n: usize, _v: i32) {}
    /// `playerActor.ServerStrVal[n] = v`
    fn set_server_str_val(&mut self, _n: usize, _v: String) {}

    /// `GetDynamicVarMap(playerActor, kind)` 取变量值（`TryGetValue` 语义）。
    fn dyn_var_get(&self, _kind: DynVarKind, _name: &str) -> Option<DynVar> {
        None
    }
    /// 写回**已存在**的变量（`SetMovDataDynamicVarValue` 的 `TryGetValue` 命中分支）；
    /// 返回 false 表示变量不存在（或类型不匹配），调用方据此报错。
    fn dyn_var_set(&mut self, _kind: DynVarKind, _name: &str, _v: DynVar) -> bool {
        false
    }
    /// `VAR` 声明：不存在则新增，返回是否新增（已存在返回 false）。
    fn dyn_var_insert(&mut self, _kind: DynVarKind, _name: &str, _v: DynVar) -> bool {
        false
    }

    // ---- B2/M4 动作批次（2026-10-11）：非 var 家族动作处理器所需的世界面 ----
    // 说明：默认实现一律取「世界缺省」（0 / 空 / false / 空实现），与 C# flow 夹具
    // （DispatchProxy 未实现的方法回默认值且不落日志）一致；真世界适配层随之接上后覆写。

    /// `HUtil32.GetTickCount()`（世界时钟，毫秒）
    fn tick_count(&self) -> i32 {
        0
    }
    /// `playerActor.SysMsg(msg, color, msgType)`（`MsgColor` / `MsgType` 取值见本模块常量）
    fn sys_msg(&mut self, _msg: &str, _color: i32, _msg_type: i32) {}
    /// `SystemShare.WorldEngine.SendBroadCastMsg(msg, msgType)`（`MsgType` 取值见本模块常量：
    /// LINE MSG 0-3 为 `System`、其余广播为 `Say`；世界适配层据此选择广播类型）。
    ///
    /// oracle 落点 `WorldServer.cs:1867-1908`：`ShowPreFixMsg` 时按 `msgType` 拼前缀
    /// （`System` ⇒ `SysMsgPreFix`）→ `EnableChatServer` 为真时**什么也不发** →
    /// 否则 `PlayObjectList` 里每个 `!Ghost` 的玩家各来一发
    /// `SysMsg(sMsg, MsgColor.Red, msgType)`（⇒ `SendMsg(RM_SYSMESSAGE, 0, RedMsgFColor,
    /// RedMsgBColor, 0, sMsg)`，见 `BaseObject.cs:1666-1686`）。
    ///
    /// 本仓宿主（[`crate::engine::ScriptPlayer`] 的实现方）把「本例玩家自己」的那一份压进
    /// 自己的帧表（与其它脚本帧共用同一次 `NetPriorityQueue` 排水，入队序 = 动作序），
    /// 其余在线玩家的那一份由宿主在排水点按**各自的** `NetPriorityQueue` 扇出。
    /// 缺省 no-op（其它实现方仍可用缺省）。
    fn world_broadcast(&mut self, _msg: &str, _msg_type: i32) {}
    /// `playerActor.SendGroupText(msg)`
    fn send_group_text(&mut self, _msg: &str) {}
    /// `playerActor.GroupOwner`（0 = 无组）。
    ///
    /// 供 §1.O 扩展面脚本读侧使用：
    /// `ConditionOfCheckGroupCount`（`ConditionProcessingSys.cs:2670`）/ `ConditionOfIsGroupMaster`（`:4466`）/
    /// `ActionOfGroupRecall`（`ExecutionProcessingSys.cs:3918`）。默认 0 = 无组。
    fn group_owner(&self) -> i32 {
        0
    }
    /// `playerActor.GroupMembers` 各成员的 `Job`（`PlayerJob`：Warrior=0 / Wizard=1 /
    /// Taoist=2）。oracle 只有**团长自己**持有这份列表（`PlayObject.Operate.cs:834-835/875`），
    /// 非团长为空 ⇒ 默认空表与 oracle 一致。供 `ConditionOfCheckGroupClass`
    /// （`ConditionProcessingSys.cs:262`）读侧使用。
    fn group_member_jobs(&self) -> Vec<i32> {
        Vec::new()
    }
    /// `playerActor.MyGuild.SendGuildMsg(msg)`（仅在 `MyGuild != null` 时调用）
    fn guild_send_msg(&mut self, _msg: &str) {}
    /// `playerActor.SendDefMessage(ident, param, tag1, tag2, series[, msg])`
    fn send_def_message(
        &mut self,
        _ident: i32,
        _param: i32,
        _tag1: i32,
        _tag2: i32,
        _series: i32,
        _msg: &str,
    ) {
    }
    /// `playerActor.SendRefMsg(ident, p1, p2, p3, p4, msg)`
    fn send_ref_msg(&mut self, _ident: i32, _p1: i32, _p2: i32, _p3: i32, _p4: i32, _msg: &str) {}
    /// `playerActor.MapRandomMove(map, range)`
    fn map_random_move(&mut self, _map: &str, _range: i32) {}

    /// `playerActor.GameGold = v`
    fn set_game_gold(&mut self, _v: i32) {}
    /// `playerActor.SaleDeal`（是否已开通元宝寄售；`ActionOfOpenSaleDeal` 的前置读）。
    ///
    /// 默认 `false` = C# flow 夹具（DispatchProxy 回默认值）口径。
    fn sale_deal(&self) -> bool {
        false
    }
    /// `playerActor.SaleDeal = v`（`ActionOfOpenSaleDeal` 成功写）。
    ///
    /// **默认 no-op**：引擎只表达「触发元宝寄售」的脚本语义，寄售态与 GoldDeal 的世界面
    /// 由宿主适配层（`bins/game-svr` 的 `NpcPlayer`/进世界快照）覆写落地；接线前保持缺省。
    fn set_sale_deal(&mut self, _v: bool) {}
    /// `SystemShare.Config.GameGoldName`（缺省 = `GameSvrConf.cs:1320` 的部署缺省 "元宝"）
    fn config_game_gold_name(&self) -> String {
        DEFAULT_GAME_GOLD_NAME.to_string()
    }
    /// `playerActor.BoIncGameGold = v`（`ExecutionProcessingSys.cs:2678/2684`，
    /// `AUTOADDGAMEGOLD` 的 START/STOP；START 在当前 oracle 源码下不可达，见 `actions.rs`）。
    fn set_bo_inc_game_gold(&mut self, _v: bool) {}
    /// `playerActor.BoDecGameGold = v`（`:2744/2750`，`AUTOSUBGAMEGOLD`）。
    fn set_bo_dec_game_gold(&mut self, _v: bool) {}
    /// `playerActor.GameGoldChanged()`（`GameGold` 与 `GamePoint` 变更后共用）
    fn game_gold_changed(&mut self) {}
    /// `playerActor.GamePoint = v`
    fn set_game_point(&mut self, _v: i32) {}
    /// `playerActor.CreditPoint = v`（C# 字段类型 `byte`）
    fn set_credit_point(&mut self, _v: i32) {}
    /// `playerActor.Abil.Exp`
    fn abil_exp(&self) -> i32 {
        0
    }
    fn set_abil_exp(&mut self, _v: i32) {}
    /// `playerActor.Abil.Level = v`
    fn set_abil_level(&mut self, _v: i32) {}
    /// `playerActor.HasLevelUp(oldLevel)`
    fn has_level_up(&mut self, _old_level: i32) {}
    /// `playerActor.Abil.HP`（C# 字段类型 `ushort`，取值 0..=65535）
    fn abil_hp(&self) -> i32 {
        0
    }
    fn set_abil_hp(&mut self, _v: i32) {}
    /// `playerActor.Abil.MP`（C# 字段类型 `ushort`）
    fn abil_mp(&self) -> i32 {
        0
    }
    fn set_abil_mp(&mut self, _v: i32) {}
    /// `playerActor.WAbil.HP`
    fn wabil_hp(&self) -> i32 {
        0
    }
    /// `playerActor.WAbil.MaxHP`
    fn wabil_max_hp(&self) -> i32 {
        0
    }
    /// `playerActor.WAbil.MP`
    fn wabil_mp(&self) -> i32 {
        0
    }
    /// `playerActor.WAbil.MaxMP`
    fn wabil_max_mp(&self) -> i32 {
        0
    }
    /// `playerActor.PkPoint`
    fn pk_point(&self) -> i32 {
        0
    }
    fn set_pk_point(&mut self, _v: i32) {}
    /// `playerActor.PvpLevel()`（C# 返回 `byte`）
    fn pvp_level(&self) -> i32 {
        0
    }
    /// `playerActor.RefNameColor()`
    fn ref_name_color(&mut self) {}
    /// `playerActor.RefShowName()`
    fn ref_show_name(&mut self) {}
    /// `playerActor.Hair = v`（C# 字段类型 `byte`）
    fn set_hair(&mut self, _v: u8) {}
    /// `playerActor.FeatureChanged()`
    fn feature_changed(&mut self) {}
    /// `playerActor.BonusPoint`
    fn bonus_point(&self) -> i32 {
        0
    }
    fn set_bonus_point(&mut self, _v: i32) {}
    /// `playerActor.ReLevel = v`（C# 字段类型 `byte`）
    fn set_re_level(&mut self, _v: i32) {}
    /// `SystemShare.Config.ShowScriptActionMsg`
    fn config_show_script_action_msg(&self) -> bool {
        false
    }
    /// `MessageSettings.*` 字符串模板（`String.conf` `[String]` 读键；缺省 = C# 源码缺省）。
    ///
    /// 宿主适配层（`bins/game-svr` 的 `NpcPlayer`）从 `NpcVars.script_templates` 覆盖；缺省实现
    /// 供 `MockPlayer`/`NoopPlayer`/`PanicPlayer` 与未装配配置的夹具使用源码缺省。
    fn script_template(&self, key: ScriptTemplateKey) -> &str {
        default_script_template(key)
    }
    /// `SystemShare.Config.ReNewLevelClearExp`（C# 分支体已注释，仅读配置）
    fn config_renewlevel_clear_exp(&self) -> bool {
        false
    }

    /// **PL-3 / P27**：`ActionOfKillMonExpRate`（`ExecutionProcessingSys.cs:5449-5464`）写
    /// `playerActor.KillMonExpRate = nRate; KillMonExpRateTime = nTime;`。
    fn set_kill_mon_exp_rate(&mut self, _rate: i32, _time: i32) {}
    /// **PL-3 / P27**：`ActionOfPowerRate`（`ExecutionProcessingSys.cs:5539-5554`）写
    /// `playerActor.PowerRate = nRate; PowerRateTime = nTime;`。
    fn set_power_rate(&mut self, _rate: i32, _time: i32) {}
    /// `playerActor.AdminMode`
    fn admin_mode(&self) -> bool {
        false
    }
    fn set_admin_mode(&mut self, _v: bool) {}
    /// `playerActor.SuperMan`
    fn super_man(&self) -> bool {
        false
    }
    fn set_super_man(&mut self, _v: bool) {}
    /// `playerActor.ObMode`
    fn ob_mode(&self) -> bool {
        false
    }
    fn set_ob_mode(&mut self, _v: bool) {}
    /// `playerActor.BoSendMsgFlag = v`
    fn set_bo_send_msg_flag(&mut self, _v: bool) {}
    /// `playerActor.BoChangeItemNameFlag = v`
    fn set_bo_change_item_name_flag(&mut self, _v: bool) {}
    /// `playerActor.BoKickFlag = BoReconnection = BoSoftClose = true`
    fn set_kick_flags(&mut self) {}
    /// `playerActor.Permission = v`（C# 字段类型 `byte`）
    fn set_permission(&mut self, _v: i32) {}
    /// `playerActor.ProcessUserLineMsg(line)`
    fn process_user_line_msg(&mut self, _line: &str) {}
    /// `playerActor.NoItem = v`
    fn set_no_item(&mut self, _v: bool) {}
    /// `playerActor.Die()`
    fn die(&mut self) {}
    /// `playerActor.SetLastHiter(normNpc)`
    fn set_last_hiter_npc(&mut self) {}
    /// `SystemShare.MissionMap / MissionX / MissionY`（全局任务坐标）
    fn set_mission(&mut self, _map: &str, _x: i32, _y: i32) {}

    /// `IsTimeGoto = false; TimeGotoLable = ""; TimeGotoNpc = null`
    fn clear_delay_goto(&mut self) {}
    /// `playerActor.IsTimeRecall = v`
    fn set_is_time_recall(&mut self, _v: bool) {}
    /// `IsTimeRecall = true; TimeRecallMoveMap/X/Y = 当前位置; TimeRecallTick = tick`
    fn set_time_recall(&mut self, _map: &str, _x: i32, _y: i32, _tick: i32) {}
    /// `ActionOfDelayCall`：`DelayCall / DelayCallLabel / DelayCallTick / IsDelayCall /
    /// DelayCallNpc` + `IsTimeGoto = true; TimeGotoTick; TimeGotoLable; TimeGotoNpc = normNpc`
    fn set_delay_call(&mut self, _delay: i32, _label: &str, _npc_id: i32, _goto_tick: i32) {}

    /// `ValLabel / ValType / GotoNpcLabel / ValNpcType`（`ActionOfQueryValue`）
    fn set_val_query(
        &mut self,
        _val_label: u8,
        _val_type: u8,
        _goto_npc_label: &str,
        _val_npc_type: i32,
    ) {
    }
    /// `TakeDlgItem / GotoNpcLabel`（`ActionOfQueryItemDlg`）
    fn set_dlg_query(&mut self, _take_dlg_item: bool, _goto_npc_label: &str) {}
    /// `playerActor.PlayDiceLabel = v`（`ActionOfPlayDice` 写 `sParam2`）
    fn set_play_dice_label(&mut self, _label: &str) {}
    /// `playerActor.PlayDiceLabel`（`LableIsCanJmp` 第三支的比较/取数口）。
    ///
    /// C# 是**未初始化自动属性**（`PlayObject.cs:588` ⇒ 引用初值 `null`），只在
    /// `ActionOfPlayDice`（`ExecutionProcessingSys.cs:2030-2032`）写入、`LableIsCanJmp`
    /// 命中后清成 `string.Empty`（`PlayObject.Base.cs:2826`）。
    /// `string.Compare(sLabel, null)` 对任何非 null 的 `sLabel` 都 != 0 ⇒ `None` **不**参与
    /// 第三支匹配（**与 `Some("")` 不等价**）；默认 `None` = 从未掷骰。
    fn play_dice_label(&self) -> Option<String> {
        None
    }

    /// `AutoGetExpInSafeZone / AutoGetExpEnvir / AutoGetExpTime / AutoGetExpPoint`
    fn set_auto_get_exp(
        &mut self,
        _safe_zone: bool,
        _envir_map: Option<&str>,
        _time_ms: i32,
        _point: i32,
    ) {
    }
    /// `ActionOfSetMapMode`（`ExecutionProcessingSys.cs:4423`）落地到的**地图 Flag 写入**。
    ///
    /// oracle 在 `SystemShare.MapMgr.FindMap(sMapName)` 命中后按 `sMapMode` 分支写
    /// `envir.Flag.*`（SAFE/DARK/FIGHT/DECHP/… 共十余支）。本钩子按**原样四参数**下发，
    /// 由世界适配层按分支表落地（脚本层不做大小写折叠以外的判定）。
    /// 默认 no-op：未接线时动作不产生副作用（与「world 未建模该 Flag」一致）。
    fn set_map_mode(&mut self, _map_name: &str, _mode: &str, _param1: &str, _param2: &str) {}

    /// `AutoGetExp*`（挂机口径）+ `OffLineFlag = true` + `KickOffLineTick`
    fn set_offline(
        &mut self,
        _envir_map: Option<&str>,
        _time_ms: i32,
        _point: i32,
        _kick_tick: i32,
    ) {
    }

    /// `SystemShare.WorldEngine.FindMagic(name)` → `(MagicId, MagicName)`
    fn find_magic(&self, _name: &str) -> Option<(i32, String)> {
        None
    }
    /// `playerActor.IsTrainingSkill(magicId)`
    fn is_training_skill(&self, _magic_id: i32) -> bool {
        false
    }
    /// `MagicList.Add(userMagic) + SendAddMagic(userMagic) + RecalcAbilitys()`
    /// （`UserMagic.Level = (byte)nLevel`，由实现侧按 `u8` 取用）
    fn learn_magic(&mut self, _magic_id: i32, _magic_name: &str, _level: u8) {}

    /// `playerActor.UseItems.Length`
    fn use_items_len(&self) -> i32 {
        0
    }
    /// `playerActor.UseItems[i].Index = v`
    fn set_use_item_index(&mut self, _i: i32, _v: i32) {}
    /// `SystemShare.ItemSystem.GetStdItemName(UseItems[i].Index)`
    fn use_item_std_name(&self, _i: i32) -> String {
        String::new()
    }
    /// `playerActor.UseItems[i] != null`（`UseItems = new UserItem[13]`，`CharacterObject.cs:89`
    /// 是**全 null 数组**；oracle 直接解引用 `UseItems[i]` 的代码在空槽上抛
    /// `NullReferenceException` 穿出 `GotoLable`）。
    ///
    /// 缺省 `true` = 宿主未建模槽对象（视为「有槽」），与既有实现口径一致；
    /// 真实宿主（`NpcPlayer`）覆写为按槽对象判空。
    fn use_item_slot_present(&self, _i: i32) -> bool {
        true
    }
    /// `SystemShare.ItemSystem.GetStdItem(UseItems[i].Index) != null`
    fn use_item_std_item_present(&self, i: i32) -> bool {
        self.use_item_index(i) > 0
    }
    /// `playerActor.SendDelItems(UseItems[i])`
    fn send_del_use_item(&mut self, _i: i32) {}
    /// `playerActor.UseItems[i].Dura`
    fn use_item_dura(&self, _i: i32) -> i32 {
        0
    }
    fn set_use_item_dura(&mut self, _i: i32, _v: i32) {}
    /// `playerActor.UseItems[i].DuraMax`
    fn use_item_dura_max(&self, _i: i32) -> i32 {
        0
    }

    // ---- B2/M4 var 家族 / 剩余动作批次（2026-10-11）：世界面钩子 ----
    // 约定：默认实现为「世界缺省」（no-op / 0 / false），与 C# flow 夹具（DispatchProxy
    // 回默认值且不落日志）口径一致；真世界适配层接入后覆写。

    /// `playerActor.UseItems[i].Desc[attr]`（属性附加点）
    fn use_item_desc(&self, _i: i32, _attr: i32) -> i32 {
        0
    }
    /// `playerActor.UseItems[i].Desc[attr] = v`
    fn set_use_item_desc(&mut self, _i: i32, _attr: i32, _v: i32) {}
    /// `playerActor.UseItems[i].DuraMax = v`
    fn set_use_item_dura_max(&mut self, _i: i32, _v: i32) {}
    /// `playerActor.SendUpdateItem(UseItems[i])`
    fn send_update_item(&mut self, _i: i32) {}
    /// `SystemShare.WorldEngine.RegenMonsterByName(map, x, y, name) != null`
    fn regen_monster(&mut self, _map: &str, _x: i32, _y: i32, _name: &str) -> bool {
        false
    }
    /// `ActionOfClearMapMon`：把地图上的怪物（排除 Master / NoClearMonList）置 NoItem + MakeGhost
    fn clear_map_monsters(&mut self, _map: &str) {}
    /// 取走本脚本执行期间排队的**世界副作用请求**（[`WorldAction`]，按动作序）。
    ///
    /// 缺省空 = 该实现不接世界面（C# flow 夹具的 DispatchProxy 口径）。接线的宿主实现
    /// （`NpcPlayer`）在 `clear_map_monsters`/`regen_monster` 里入队，由宿主脚本结束后按序应用。
    fn take_world_actions(&mut self) -> Vec<WorldAction> {
        Vec::new()
    }
    /// `DateTime.Today` 的 `ToString()` 文本（`ActionOfAddUseDateList` 用）
    fn today_string(&self) -> String {
        String::new()
    }

    // ---- Marry / UnMarry 的自身侧与对方（pose）侧钩子 ----
    /// `playerActor.IsStartMarry`
    fn is_start_marry(&self) -> bool {
        false
    }
    fn set_is_start_marry(&mut self, _v: bool) {}
    /// `playerActor.IsStartUnMarry`
    fn is_start_un_marry(&self) -> bool {
        false
    }
    fn set_is_start_un_marry(&mut self, _v: bool) {}
    /// `playerActor.DearName = v`
    fn set_dear_name(&mut self, _v: &str) {}
    /// `playerActor.DearHuman = poseHuman`（`ExecutionProcessingSys.cs:3310`）。
    ///
    /// 与 `DearName` 分开成钩子：`DearHuman` 是**对象引用**，生命周期与 `DearName`（存档字段）
    /// 不同——`MakeGhost` 清空、登录时按名字重解、30s 无效判定都只看引用侧。
    fn bind_dear_human(&mut self) {}
    /// `playerActor.MarryCount++`
    fn inc_marry_count(&mut self) {}
    /// `playerActor.GetPoseCreate().ActorId`
    fn pose_actor_id(&self) -> i32 {
        0
    }
    /// `poseHuman.DearName`
    fn pose_dear_name(&self) -> String {
        String::new()
    }
    fn set_pose_dear_name(&mut self, _v: &str) {}
    /// `poseHuman.DearHuman = playerActor`（`ExecutionProcessingSys.cs:3312`）。
    fn bind_pose_dear_human(&mut self) {}
    fn pose_is_start_marry(&self) -> bool {
        false
    }
    fn set_pose_is_start_marry(&mut self, _v: bool) {}
    fn pose_is_start_un_marry(&self) -> bool {
        false
    }
    fn set_pose_is_start_un_marry(&mut self, _v: bool) {}
    fn inc_pose_marry_count(&mut self) {}
    fn pose_ref_show_name(&mut self) {}
    /// `ActionOfUnMarry` FORCE 支的 `poseHuman = GetPlayObject(DearName)`
    /// （`ExecutionProcessingSys.cs:3663-3671`）：对方**在线**时清其 `DearName`、
    /// `MarryCount++`、`RefShowName()`。离线 ⇒ 无动作（oracle 的 `UnMarry.txt` 追加整段
    /// 被注释）。缺省 no-op（C# flow 夹具口径）。
    fn clear_force_un_marry_dear(&mut self) {}
    /// `normNpc.GotoLable(poseHuman, label, false)`
    fn pose_goto_label(&mut self, _label: &str) {}

    // ---- 师徒脚本 4 动作的自身侧与对方（pose）侧钩子（卡 openmir2-masterlist-script-actions-b3b-20261220）----
    /// `playerActor.IsStartMaster`（`PlayObject.cs:710`；`ExecutionProcessingSys.cs:3334-3414`）。
    fn is_start_master(&self) -> bool {
        false
    }
    fn set_is_start_master(&mut self, _v: bool) {}
    /// `playerActor.IsStartUnMaster`（`PlayObject.cs:712`；`ExecutionProcessingSys.cs:4328-4421`）。
    fn is_start_un_master(&self) -> bool {
        false
    }
    fn set_is_start_un_master(&mut self, _v: bool) {}
    /// `playerActor.PoseBaseObject`（`PlayObject.cs:666`，`int`）。
    fn my_pose_base_object(&self) -> i32 {
        0
    }
    fn set_my_pose_base_object(&mut self, _v: i32) {}
    /// `playerActor.MasterName = v`（`ActionOfGetMaster/ActionOfMaster/ActionOfUnMaster/ActionOfDelMaster`）。
    fn set_master_name(&mut self, _v: &str) {}
    /// `playerActor.IsMaster = v`。
    fn set_is_master(&mut self, _v: bool) {}
    /// `poseHuman.IsStartMaster`。
    fn pose_is_start_master(&self) -> bool {
        false
    }
    fn set_pose_is_start_master(&mut self, _v: bool) {}
    /// `poseHuman.IsStartUnMaster`。
    fn pose_is_start_un_master(&self) -> bool {
        false
    }
    fn set_pose_is_start_un_master(&mut self, _v: bool) {}
    /// `poseHuman.PoseBaseObject`。
    fn pose_base_object(&self) -> i32 {
        0
    }
    fn set_pose_base_object(&mut self, _v: i32) {}
    /// `poseHuman.MasterName = v`。
    fn set_pose_master_name(&mut self, _v: &str) {}
    /// `poseHuman.IsMaster = v`。
    fn set_pose_is_master(&mut self, _v: bool) {}
    /// `playerActor.MasterList.Add(poseHuman)`（`ActionOfMaster` RESPONSEMASTER OK 成功支）。
    fn add_pose_to_master_list(&mut self) {}
    /// `ActionOfUnMaster` FORCE 支的 `GetPlayObject(player.MasterName)`：对方**在线**时清其
    /// `MasterName` 并 `RefShowName()`；离线无动作（oracle `UnForceMasterList` 两行被注释）。
    fn clear_force_un_master_target(&mut self) {}
}

/// `NormNpc.SendSayMsg` 的返回侧（卡 `openmir2-script-sendmsg-host`）。
///
/// oracle 的 `ProcessSayMsg`（`BaseObject.Base.cs:475-478`）自己组帧并投递；本仓把
/// 「组文本 + 取色词」留在宿主侧、把「压进 `playerActor` 的帧表」放在引擎侧（见
/// [`ScriptNpc::send_say_msg`]），因此需要一个把两者串起来的载体。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HearSay {
    /// `sChrName + ':' + sMsg`（`sChrName` = `Race == Play ? ChrName : FilterShowName(ChrName)`）。
    pub text: String,
    /// `SystemShare.Config.btHearMsgFColor`（`SendRefMsg` 的 `wParam`）。
    pub f_color: i32,
    /// `SystemShare.Config.btHearMsgBColor`（`SendRefMsg` 的 `nParam1`）。
    pub b_color: i32,
}

/// NPC 侧。
pub trait ScriptNpc {
    fn actor_id(&self) -> i32;
    fn chr_name(&self) -> String;
    fn map_name(&self) -> String;
    fn curr_x(&self) -> i32;
    fn curr_y(&self) -> i32;
    fn script_list(&self) -> &Vec<ScriptInfo>;
    /// `GotoLableSendMerChantSayMsg`：把说词发给玩家（`priority=true` 为优先消息）
    fn send_say(&mut self, msg: &str, priority: bool);
    /// `ScriptGotoCountLimit`（`SystemShare.Config.ScriptGotoCountLimit`）
    fn script_goto_count_limit(&self) -> i32;
    /// `normNpc.Path`（NPC 脚本所在目录，供文件列表类条件拼路径）
    fn path(&self) -> String {
        String::new()
    }
    /// Envir 根目录（host 注入）；`None` ⇒ 文件列表类条件按"文件不存在"处理并记错误
    fn envir_root(&self) -> Option<String> {
        None
    }
    /// `normNpc.SendSayMsg(msg)`（`ActionOfLineMsg` 的 nParam1=4 分支）。
    ///
    /// oracle：`NormNpc.cs:76-79` ⇒ `BaseObject.Base.cs:475-478` 的 `ProcessSayMsg`：
    /// ```text
    /// sChrName = Race == Play ? ChrName : M2Share.FilterShowName(ChrName);
    /// SendRefMsg(RM_HEAR, 0, btHearMsgFColor, btHearMsgBColor, 0, sChrName + ':' + sMsg);
    /// ```
    /// `SendRefMsg`（`BaseObject.Message.cs:383-440`）以 **NPC** 为中心 ±`SendRefMsgRange` 格扫格，
    /// 对 `!Ghost && Race == Play` 的 actor 各入一发（**含发话者视距内的本例玩家**）；
    /// `Envir == null`（隐藏 NPC `QManage`/`QFunction`）时首行记 Error 后 return ⇒ **零帧**。
    ///
    /// 本仓拆两步：**宿主**返回组好的线缆文本 + 色词，引擎把 `RM_HEAR` 帧压进
    /// `playerActor` 自己的帧表（[`ScriptPlayer::send_msg`]）⇒ 本例玩家的那一发与其它脚本帧
    /// 共用同一次 `NetPriorityQueue` 排水（入队序 = 动作序）；其余视距内玩家由宿主在排水点扇出。
    ///
    /// `None` = 缺省 no-op（未接宿主）/ `Envir == null`（隐藏 NPC ⇒ 与 oracle 同为零帧）。
    fn send_say_msg(&mut self, _msg: &str) -> Option<HearSay> {
        None
    }
}

/// `ProcessingBase.GetLineVariableText(playerActor, sMsg)` 的**循环骨架**
/// （`src/Modules/ScriptEngine/ProcessingBase.cs:1438-1459`）：
///
/// ```text
/// tempstr = sMsg;
/// while (tempstr.IndexOf('>') > 0) {                              // `<= 0` ⇒ 无 `>` / `>` 在位置 0 即止
///     tempstr = HUtil32.ArrestStringEx(tempstr, "<", ">", ref sText);   // **前进**（返回值赋回）
///     if (sText != "" && sText[0] == '$') GetVariableText(playerActor, ref sMsg, sText);
///     if (++nC >= 101) break;
/// }
/// return sMsg;
/// ```
///
/// 要点（照搬，不修）：
/// - 替换只写 `sMsg`（`ref` 实参），**不写** `tempstr` ⇒ 后续 token 仍按**原文**定位，
///   因此同一变量出现两次时，`ReplaceVariableText`/`CombineStr` 的「只换第一处」仍逐个生效；
/// - 循环门是 `IndexOf('>') <= 0`，与说词版的 `< 1` **等价**；
/// - `ArrestStringEx` 失败时 C# 不覆盖 `sText`（保留上一轮的值）⇒ 本函数同样保留；
/// - 最多 101 轮（含首个非 `$` token 时也不会死循环：每轮 `tempstr` 都前进）。
///
/// `expand(variable, &mut s_msg)` 对应该行的 `GetVariableText(playerActor, ref sMsg, sVariable)`。
/// 抽成自由函数只为可测（见下方 `action_line_variable_text_tests` 用闭包钉死「前进扫描」）；
/// 生产路径由 [`ScriptPlayer::action_line_variable_text`] 的缺省实现调用。
pub fn expand_action_line_variable_text<F>(msg: &str, mut expand: F) -> String
where
    F: FnMut(&str, &mut String),
{
    let mut s_msg = msg.to_string();
    let mut tempstr = msg.to_string();
    let mut s_text = String::new();
    let mut n_c = 0i32;
    loop {
        // `tempstr.IndexOf('>') <= 0`：没有 `>` 或 `>` 在位置 0 ⇒ 立即中止。
        if tempstr.find('>').is_none_or(|p| p == 0) {
            break;
        }
        let (write, rest) = mir2_shared::hutil32::arrest_string_ex_ref(&tempstr, '<', '>');
        // **前进**：把 `ArrestStringEx` 的返回值赋回 `tempstr`（说词版在这里丢弃它）。
        tempstr = rest;
        match write {
            mir2_shared::hutil32::ArrestWrite::Value(v) => s_text = v,
            mir2_shared::hutil32::ArrestWrite::Unchanged => {}
        }
        if !s_text.is_empty() && s_text.starts_with('$') {
            expand(&s_text, &mut s_msg);
        }
        n_c += 1;
        if n_c >= 101 {
            break;
        }
    }
    s_msg
}

/// `PlayObject.LableIsCanJmp`（`PlayObject.Base.cs:2814-2829`）的 1:1 移植——**按序**三支，
/// 比较一律 `OrdinalIgnoreCase`：
///
/// 1. `@main` 恒可跳（**先于**其它两支，且**不消费** `PlayDiceLabel`）；
/// 2. `CanJmpScriptLableMap` 命中（最近一次说词重建的表，由调用方传入；该表在 oracle 用
///    `StringComparer.OrdinalIgnoreCase` 构造，`PlayObject.cs:938`）；
/// 3. `PlayDiceLabel` 命中 ⇒ **一次性**：命中即 `PlayDiceLabel = string.Empty`。
///
/// `PlayDiceLabel` 是 C# **未初始化自动属性**（`PlayObject.cs:588`，初值 `null`），由
/// `ActionOfPlayDice`（`ExecutionProcessingSys.cs:2030-2032`）写入 `sParam2`、第三支命中时清成
/// `string.Empty`（`PlayObject.Base.cs:2826`）。按 .NET `string.Compare` 的定义，
/// 任何非 null 串都大于 `null` ⇒ `None` 与 `Some("")` **不等价**：只有 `Some` 才参与第 3
/// 支比较（`Some("")` 与空 `label` 相等，`None` 永不相等）；调用方按 oracle 只在
/// `sData` 以 `@` 开头后进入本判定，生产上 `label` 非空。
#[must_use]
pub fn lable_is_can_jmp(
    can_jmp_labels: &[String],
    play_dice_label: &mut Option<String>,
    label: &str,
) -> bool {
    if label.eq_ignore_ascii_case("@main") {
        return true;
    }
    if can_jmp_labels.iter().any(|l| l.eq_ignore_ascii_case(label)) {
        return true;
    }
    if let Some(dice_label) = play_dice_label.as_deref() {
        if label.eq_ignore_ascii_case(dice_label) {
            *play_dice_label = Some(String::new());
            return true;
        }
    }
    false
}

/// 运行时错误/显式报告项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// 未实现的处理器（验收③：必须显式报错并进入清单，不许静默跳过）
    NotImplemented {
        kind: &'static str,
        code: i32,
        handler: &'static str,
    },
    /// C# `[脚本死循环]`：goto 次数超限
    GotoCountLimit {
        npc: String,
        map: String,
        x: i32,
        y: i32,
        label: String,
    },
    /// 脚本变量层尚未覆盖的取值（`<$VAR>` 等）
    UnsupportedVariable { text: String },
    /// C# `LogService.Error` 的脚本错误文本，两侧需逐字一致
    ScriptError { text: String },
}

/// `GotoLabParams`（`ScriptEngine.cs` 同名结构）。
#[derive(Debug, Default, Clone)]
pub struct GotoLabParams {
    pub item_name: String,
    pub send_say_msg: bool,
}

/// 求值上下文。
pub struct Engine<'n, 'p> {
    pub npc: &'n mut dyn ScriptNpc,
    pub player: &'p mut dyn ScriptPlayer,
    pub goto_params: GotoLabParams,
    pub errors: Vec<EngineError>,
    /// 当前脚本下标（进入 GotoLable 后可能被改写）
    pub current_script: Option<usize>,
    /// **异常式中止信号**：C# 的 `ActionOfAutoGetExp` 在 `sParam3[1]` 越界时抛
    /// `IndexOutOfRangeException`，异常从 `ScriptEngine.GotoLable` 逃出 ⇒ **整个 GotoLable
    /// 中止**（当前动作列表后续动作、后续 procedure、以及 `sSendMsg` 说词都不执行）。
    /// Rust 不 panic，用本字段表达同一次展开：动作处理器置 `true`，[`Engine::run_actions`]
    /// 与 [`Engine::goto_label`] 见旗即返回（whitelist B-108）。嵌套 `Goto`/`GoQuest`
    /// 递归返回后由 `run_actions` 的 switch 分支续查，保证异常穿出每一层 GotoLable；
    /// `goto_label` 的**调用方尾部**不在本建模范围（B-108 口径按实收窄）。
    pub abort_goto: bool,
}

impl<'n, 'p> Engine<'n, 'p> {
    pub fn new(npc: &'n mut dyn ScriptNpc, player: &'p mut dyn ScriptPlayer) -> Self {
        Self {
            npc,
            player,
            goto_params: GotoLabParams::default(),
            errors: Vec::new(),
            current_script: None,
            abort_goto: false,
        }
    }

    /// `ScriptEngine.GotoLable`（1:1 移植，含 C# 的选脚本顺序与 break 语义）。
    pub fn goto_label(&mut self, label: &str, bo_ext_jmp: bool) {
        // 上一次（嵌套）GotoLable 的异常中止不得泄漏到本次调用。
        self.abort_goto = false;
        if self.player.last_npc() != self.npc.actor_id() {
            self.player.set_last_npc(0);
        }
        let mut script: Option<usize> = None;
        let count = self.npc.script_list().len();
        if label.eq_ignore_ascii_case("@main") {
            for i in 0..count {
                if self.npc.script_list()[i].contains_label(label) {
                    script = Some(i);
                    self.player.set_script_index(Some(i));
                    self.player.set_last_npc(self.npc.actor_id());
                    break;
                }
            }
        }
        if script.is_none() {
            if let Some(cur) = self.player.script_index() {
                // 从后往前找同一个脚本（C# 保留最后一个匹配，实际等价于 cur）
                for i in (0..count).rev() {
                    if i == cur {
                        script = Some(i);
                    }
                }
            }
            if script.is_none() {
                for i in (0..count).rev() {
                    if Self::check_quest_status(self.player, &self.npc.script_list()[i]) {
                        script = Some(i);
                        self.player.set_script_index(Some(i));
                        self.player.set_last_npc(self.npc.actor_id());
                    }
                }
            }
        }
        let Some(si) = script else { return };
        self.current_script = Some(si);
        let record = self.npc.script_list()[si].find_record(label).cloned();
        let Some(record) = record else { return };
        if bo_ext_jmp && !record.bo_ext_jmp {
            return;
        }
        let mut s_send_msg = String::new();
        self.goto_params = GotoLabParams::default();
        let proc_count = record.procedure_list.len();
        for i in 0..proc_count {
            let proc_ = record.procedure_list[i].clone();
            let ok = self.check_conditions(&proc_.condition_list);
            if ok {
                s_send_msg.push_str(&proc_.s_say_msg);
                if !self.run_actions(&proc_.action_list) {
                    // C# 的越界异常会从 GotoLable 逃出 ⇒ 后续 procedure 与说词都不执行。
                    if self.abort_goto {
                        return;
                    }
                    break;
                }
                if self.goto_params.send_say_msg {
                    let msg = self.player.line_variable_text(&s_send_msg);
                    // 展开抛异常（oracle `NullReferenceException`）⇒ 整个 `GotoLable` 中止。
                    if self.player.take_say_abort() {
                        return;
                    }
                    self.npc.send_say(&msg, true);
                }
            } else {
                s_send_msg.push_str(&proc_.s_else_say_msg);
                if !self.run_actions(&proc_.else_action_list) {
                    if self.abort_goto {
                        return;
                    }
                    break;
                }
                if self.goto_params.send_say_msg {
                    let msg = self.player.line_variable_text(&s_send_msg);
                    // 展开抛异常（oracle `NullReferenceException`）⇒ 整个 `GotoLable` 中止。
                    if self.player.take_say_abort() {
                        return;
                    }
                    self.npc.send_say(&msg, true);
                }
            }
        }
        if !s_send_msg.is_empty() {
            let msg = self.player.line_variable_text(&s_send_msg);
            if self.player.take_say_abort() {
                return;
            }
            self.npc.send_say(&msg, false);
        }
    }

    /// `CheckGotoLableQuestStatus`。
    fn check_quest_status(player: &dyn ScriptPlayer, script: &ScriptInfo) -> bool {
        if !script.is_quest {
            return true;
        }
        for q in script.quest_info.iter().take(10) {
            // C# 里 nRandRage 走 RandomNumber.Random(n)，此处随机源由调用方注入；
            // 语料中该分支不可达（scriptType==1 死分支，见 whitelist B-13），保守按 0 处理。
            if q.n_rand_rage > 0 {
                return false;
            }
            if player.quest_flag_status(q.w_flag) != q.bt_value {
                return false;
            }
        }
        true
    }

    /// C# `ScriptActionError`：文本逐字符对齐（"[脚本错误] " 后为两空格）。
    pub(crate) fn script_action_error(&mut self, cmd_member: &str, info: &QuestActionInfo) {
        self.script_action_error_msg("", cmd_member, info);
    }

    /// C# `ScriptActionError(normNpc, playerActor, sErrMsg, questActionInfo, sCmd)`：
    /// `sErrMsg` 非空时插在 "[脚本错误] " 之后（var 家族的「变量…不存在」等文本）。
    pub(crate) fn script_action_error_msg(
        &mut self,
        err_msg: &str,
        cmd_member: &str,
        info: &QuestActionInfo,
    ) {
        let msg = format!(
            "[脚本错误] {} 脚本命令:{} NPC名称:{} 地图:{}({}:{}) 参数1:{} 参数2:{} 参数3:{} 参数4:{} 参数5:{} 参数6:{}",
            err_msg,
            cmd_member,
            self.npc.chr_name(),
            self.npc.map_name(),
            self.npc.curr_x(),
            self.npc.curr_y(),
            info.s_param1,
            info.s_param2,
            info.s_param3,
            info.s_param4,
            info.s_param5,
            info.s_param6
        );
        self.errors.push(EngineError::ScriptError { text: msg });
    }

    /// C# `ConditionProcessingSys.ScriptConditionError(normNpc, baseObject, questConditionInfo, ConditionCode sCmd)`
    /// —— **注意是 `ConditionProcessingSys` 类内的本地重载**（不是 `ScriptEngine` 的那两个），
    /// 文本格式为 `[脚本参数不正确] Cmd:{枚举成员名} NPC名称:… 地图:… 座标:x:y 参数1:… 参数5:`
    /// （只到参数 5，且分隔用 "座标"/"Cmd"）。条件处理器的报错都走这一条。
    pub(crate) fn script_condition_error(&mut self, cmd_member: &str, info: &QuestConditionInfo) {
        let msg = format!(
            "[脚本参数不正确] Cmd:{cmd_member} NPC名称:{} 地图:{} 座标:{}:{} 参数1:{} 参数2:{} 参数3:{} 参数4:{} 参数5:{}",
            self.npc.chr_name(),
            self.npc.map_name(),
            self.npc.curr_x(),
            self.npc.curr_y(),
            info.s_param1,
            info.s_param2,
            info.s_param3,
            info.s_param4,
            info.s_param5
        );
        self.errors.push(EngineError::ScriptError { text: msg });
    }

    /// C# `ProcessingBase.GetValValue(playerActor, sMsg, ref int nValue)`：
    /// 按 `SystemShare.GetValNameNo` 的槽号区间取数值；未命中返回 `None`（C# `result = false`）。
    pub(crate) fn get_val_value_int(&self, name: &str) -> Option<i32> {
        if name.is_empty() {
            return None;
        }
        let n01 = crate::engine::vars::get_val_name_no(name);
        if n01 < 0 {
            return None;
        }
        let p = &*self.player;
        let v = match n01 {
            0..=99 => p.mn_val(n01 as usize),
            100..=199 => p.global_val((n01 - 100) as usize),
            200..=299 => p.mdy_val((n01 - 200) as usize),
            300..=399 => p.mnmval((n01 - 300) as usize),
            400..=499 => p.globa_dy_mval((n01 - 400) as usize),
            500..=599 => p.mn_integer((n01 - 500) as usize),
            600..=699 => mir2_shared::hutil32::str_to_int(&p.ms_string((n01 - 600) as usize), 0),
            700..=799 => mir2_shared::hutil32::str_to_int(&p.global_a_val((n01 - 700) as usize), 0),
            800..=1199 => p.global_val((n01 - 700) as usize),
            1200..=1599 => {
                mir2_shared::hutil32::str_to_int(&p.global_a_val((n01 - 1100) as usize), 0)
            }
            1600..=1699 => {
                mir2_shared::hutil32::str_to_int(&p.server_str_val((n01 - 1600) as usize), 0)
            }
            1700..=1799 => p.server_int_val((n01 - 1700) as usize),
            _ => return None,
        };
        Some(v)
    }

    /// C# `ProcessingBase.GetValValue(playerActor, sMsg, ref string sValue)`：
    /// 按槽号区间取文本变量；未命中返回 `None`（C# `result = false`，`sValue` 不变）。
    pub(crate) fn get_val_value_string(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        let n01 = crate::engine::vars::get_val_name_no(name);
        if n01 < 0 {
            return None;
        }
        let p = &*self.player;
        let v = match n01 {
            600..=699 => p.ms_string((n01 - 600) as usize),
            700..=799 => p.global_a_val((n01 - 700) as usize),
            1200..=1599 => p.global_a_val((n01 - 1100) as usize),
            1600..=1699 => p.server_str_val((n01 - 1600) as usize),
            _ => return None,
        };
        Some(v)
    }

    // ---- B2/M4 var 家族批次（2026-10-11）：`ProcessingBase` 取值/写值层 ----

    /// `HUtil32.IsVarNumber`：`HUMAN`/`GUILD`/`GLOBAL` 前缀判断。
    pub(crate) fn is_var_number(s: &str) -> bool {
        use mir2_shared::hutil32::compare_lstr_prefix as p;
        p(s, "HUMAN", 5) || p(s, "GUILD", 5) || p(s, "GLOBAL", 6)
    }

    /// C# `HUtil32.ArrestStringEx(s, "(", ")", ref sParam)`（仅当以 `<$STR(` 开头）。
    pub(crate) fn arrest_str_param(&self, s: &str) -> String {
        if mir2_shared::hutil32::compare_lstr_prefix(s, "<$STR(", 6) {
            match mir2_shared::hutil32::arrest_string_ex_ref(s, '(', ')').0 {
                mir2_shared::hutil32::ArrestWrite::Value(v) => v,
                mir2_shared::hutil32::ArrestWrite::Unchanged => String::new(),
            }
        } else {
            s.to_string()
        }
    }

    /// `ProcessingBase.GetMovDataValNameValue`：编号槽位取值（命中 `(0,99)…(1200,1599)`）。
    pub(crate) fn get_mov_data_val_name_value(&self, name: &str) -> Option<VarVal> {
        let n100 = crate::engine::vars::get_val_name_no(name);
        if n100 < 0 {
            return None;
        }
        let p = &*self.player;
        let v = match n100 {
            0..=99 => VarVal::Int(p.mn_val(n100 as usize)),
            100..=199 => VarVal::Int(p.global_val((n100 - 100) as usize)),
            200..=299 => VarVal::Int(p.mdy_val((n100 - 200) as usize)),
            300..=399 => VarVal::Int(p.mnmval((n100 - 300) as usize)),
            400..=499 => VarVal::Int(p.globa_dy_mval((n100 - 400) as usize)),
            500..=599 => VarVal::Int(p.mn_integer((n100 - 500) as usize)),
            600..=699 => VarVal::Str(p.ms_string((n100 - 600) as usize)),
            700..=799 => VarVal::Str(p.global_a_val((n100 - 700) as usize)),
            800..=1199 => VarVal::Int(p.global_val((n100 - 700) as usize)),
            1200..=1599 => VarVal::Str(p.global_a_val((n100 - 1100) as usize)),
            _ => return None,
        };
        Some(v)
    }

    /// `ProcessingBase.SetMovDataValNameValue`：按 `nDataType`（1 数值 / 0 文本）写回编号槽位。
    pub(crate) fn set_val_name_value(
        &mut self,
        name: &str,
        s_value: &str,
        n_value: i32,
        n_data_type: i32,
    ) -> bool {
        let n100 = crate::engine::vars::get_val_name_no(name);
        if n100 < 0 {
            return false;
        }
        match n_data_type {
            1 => match n100 {
                0..=99 => self.player.set_mn_val(n100 as usize, n_value),
                100..=199 => self.player.set_global_val((n100 - 100) as usize, n_value),
                200..=299 => self.player.set_mdy_val((n100 - 200) as usize, n_value),
                300..=399 => self.player.set_mnmval((n100 - 300) as usize, n_value),
                400..=499 => self
                    .player
                    .set_globa_dy_mval((n100 - 400) as usize, n_value),
                500..=599 => self.player.set_mn_integer((n100 - 500) as usize, n_value),
                600..=699 => self
                    .player
                    .set_ms_string((n100 - 600) as usize, n_value.to_string()),
                700..=799 => self
                    .player
                    .set_global_a_val((n100 - 700) as usize, n_value.to_string()),
                800..=1199 => self.player.set_global_val((n100 - 700) as usize, n_value),
                1200..=1599 => self
                    .player
                    .set_global_a_val((n100 - 1100) as usize, n_value.to_string()),
                _ => return false,
            },
            0 => {
                let iv = mir2_shared::hutil32::str_to_int(s_value, 0);
                match n100 {
                    0..=99 => self.player.set_mn_val(n100 as usize, iv),
                    100..=199 => self.player.set_global_val((n100 - 100) as usize, iv),
                    200..=299 => self.player.set_mdy_val((n100 - 200) as usize, iv),
                    300..=399 => self.player.set_mnmval((n100 - 300) as usize, iv),
                    400..=499 => self.player.set_globa_dy_mval((n100 - 400) as usize, iv),
                    500..=599 => self.player.set_mn_integer((n100 - 500) as usize, iv),
                    600..=699 => self
                        .player
                        .set_ms_string((n100 - 600) as usize, s_value.to_string()),
                    700..=799 => self
                        .player
                        .set_global_a_val((n100 - 700) as usize, s_value.to_string()),
                    800..=1199 => self.player.set_global_val((n100 - 700) as usize, iv),
                    1200..=1599 => self
                        .player
                        .set_global_a_val((n100 - 1100) as usize, s_value.to_string()),
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }

    fn dyn_var_name(&self, kind: DynVarKind) -> Option<String> {
        match kind {
            DynVarKind::Human => Some(self.player.chr_name()),
            DynVarKind::Guild => self.player.guild_name(),
            DynVarKind::Global => Some("GLOBAL".to_string()),
            DynVarKind::Account => Some(self.player.user_account()),
        }
    }

    /// `GetDynamicVarMap` 的 null 判定 + `sName` 解析：`(kind, sName)`。
    /// `GUILD` 且无行会 ⇒ `None`（C# 返回 null）；含 `Account`（VAR/CALCVAR/MOV 等动作口径）。
    pub(crate) fn dyn_var_resolve(&self, s_type: &str) -> Option<(DynVarKind, String)> {
        let kind = crate::engine::vars::dyn_var_kind_of(s_type)?;
        Some((kind, self.dyn_var_name(kind)?))
    }

    /// `GeDynamicVarList`（仅 `ConditionOfCheckVar`）的 null 判定 + `sName` 解析：`(kind, sName)`。
    /// oracle 侧只认 `HUMAN`/`GUILD`/`GLOBAL`；`Account` ⇒ `None`（ScriptConditionError + false）。
    pub(crate) fn checkvar_dyn_var_resolve(&self, s_type: &str) -> Option<(DynVarKind, String)> {
        let kind = crate::engine::vars::checkvar_dyn_var_kind_of(s_type)?;
        Some((kind, self.dyn_var_name(kind)?))
    }

    /// `ProcessingBase.GetMovDataDynamicVarValue`。
    pub(crate) fn get_mov_data_dynamic_var_value(
        &self,
        kind: DynVarKind,
        name: &str,
    ) -> Option<VarVal> {
        match self.player.dyn_var_get(kind, name)? {
            DynVar::Integer(v) => Some(VarVal::Int(v)),
            DynVar::Str(s) => Some(VarVal::Str(s)),
        }
    }

    /// `ProcessingBase.SetMovDataDynamicVarValue`（类型匹配才写回）。
    pub(crate) fn set_mov_data_dynamic_var_value(
        &mut self,
        kind: DynVarKind,
        name: &str,
        s_value: &str,
        n_value: i32,
        n_data_type: i32,
    ) -> bool {
        match self.player.dyn_var_get(kind, name) {
            Some(DynVar::Integer(_)) if n_data_type == 1 => {
                self.player
                    .dyn_var_set(kind, name, DynVar::Integer(n_value))
            }
            Some(DynVar::Str(_)) => {
                self.player
                    .dyn_var_set(kind, name, DynVar::Str(s_value.to_string()))
            }
            _ => false,
        }
    }

    /// `ProcessingBase.GetMovDataType`（`MOV` 的 0..7 数据源判别）。
    pub(crate) fn get_mov_data_type(&self, info: &QuestActionInfo) -> i32 {
        let s_param1 = self.arrest_str_param(&info.s_param1);
        let s_param2 = self.arrest_str_param(&info.s_param2);
        let s_param3 = self.arrest_str_param(&info.s_param3);
        if Self::is_var_number(&s_param1) {
            if !s_param3.is_empty() && s_param3.starts_with('<') && s_param3.ends_with('>') {
                return 0;
            }
            if !s_param3.is_empty() && crate::engine::vars::get_val_name_no(&s_param3) >= 0 {
                return 1;
            }
            if !s_param3.is_empty() && mir2_shared::hutil32::is_string_number(&s_param3) {
                return 2;
            }
            return 3;
        }
        let n01 = crate::engine::vars::get_val_name_no(&s_param1);
        if n01 >= 0 {
            if !s_param2.is_empty() && s_param2.starts_with('<') && s_param2.ends_with('>') {
                return 4;
            }
            if !s_param2.is_empty() && crate::engine::vars::get_val_name_no(&s_param2) >= 0 {
                return 5;
            }
            if !s_param2.is_empty() && Self::is_var_number(&s_param2) {
                return 6;
            }
            return 7;
        }
        -1
    }

    /// `ProcessingBase.GetMovDataHumanInfoValue` 的引擎侧移植。
    ///
    /// 已覆盖语料用到的固定变量（`$HP`/`$MP`/`$MAXHP`/`$MAXMP`/`$LEVEL`/…）以及
    /// `$HUMAN(...)`/`$GLOBAL(...)`/`$ACCOUNT(...)` 三类动态变量；
    /// 其余固定变量（依赖世界未接入的 `WAbil.AC/DC/…`、在线人数、时间等）返回未命中
    /// —— 与 C# flow 夹具（DispatchProxy 回默认值）口径一致，接入世界适配层后再补齐。
    /// 注意：`$STR(...)`/`$H.HP` 在 C# 原文里也**不在**该 switch 内（见 ProcessingBase.cs:35-566），
    /// 故同样返回未命中。
    pub(crate) fn get_mov_data_human_info_value(&self, variable: &str) -> Option<VarVal> {
        if variable.is_empty() {
            return None;
        }
        let s10 = match mir2_shared::hutil32::arrest_string_ex_ref(variable, '<', '>').0 {
            mir2_shared::hutil32::ArrestWrite::Value(v) => v,
            mir2_shared::hutil32::ArrestWrite::Unchanged => return None,
        };
        if s10.is_empty() {
            return None;
        }
        let s_variable = s10.as_str();
        let fixed = match s_variable {
            "$USERNAME" => Some(VarVal::Str(self.player.chr_name())),
            "$X" => Some(VarVal::Int(self.player.curr_pos().0)),
            "$Y" => Some(VarVal::Int(self.player.curr_pos().1)),
            "$MAP" => Some(VarVal::Str(
                self.player.envir_map_name().unwrap_or_default(),
            )),
            "$GUILDNAME" => Some(VarVal::Str(
                self.player.guild_name().unwrap_or_else(|| "无".to_string()),
            )),
            "$RELEVEL" => Some(VarVal::Int(self.player.re_level())),
            "$LEVEL" => Some(VarVal::Int(self.player.level())),
            "$HP" => Some(VarVal::Int(self.player.wabil_hp())),
            "$MAXHP" => Some(VarVal::Int(self.player.wabil_max_hp())),
            "$MP" => Some(VarVal::Int(self.player.wabil_mp())),
            "$MAXMP" => Some(VarVal::Int(self.player.wabil_max_mp())),
            "$EXP" => Some(VarVal::Int(self.player.abil_exp())),
            "$PKPOINT" => Some(VarVal::Int(self.player.pk_point())),
            "$CREDITPOINT" => Some(VarVal::Int(self.player.credit_point())),
            "$GOLDCOUNT" => Some(VarVal::Int(self.player.gold())),
            "$GAMEGOLD" => Some(VarVal::Int(self.player.game_gold())),
            "$GAMEPOINT" => Some(VarVal::Int(self.player.game_point())),
            _ => None,
        };
        if fixed.is_some() {
            return fixed;
        }
        if mir2_shared::hutil32::compare_lstr_prefix(s_variable, "$GLOBAL", 6) {
            let name = match mir2_shared::hutil32::arrest_string_ex_ref(s_variable, '(', ')').0 {
                mir2_shared::hutil32::ArrestWrite::Value(v) => v,
                mir2_shared::hutil32::ArrestWrite::Unchanged => String::new(),
            };
            return self.get_mov_data_dynamic_var_value(DynVarKind::Global, &name);
        }
        if mir2_shared::hutil32::compare_lstr_prefix(s_variable, "$HUMAN", 6)
            || mir2_shared::hutil32::compare_lstr_prefix(s_variable, "$ACCOUNT", 8)
        {
            // 注意：C# 原文 `$ACCOUNT` 亦读 `playerActor.DynamicVarMap`（非 Account 表）
            let name = match mir2_shared::hutil32::arrest_string_ex_ref(s_variable, '(', ')').0 {
                mir2_shared::hutil32::ArrestWrite::Value(v) => v,
                mir2_shared::hutil32::ArrestWrite::Unchanged => String::new(),
            };
            return self.get_mov_data_dynamic_var_value(DynVarKind::Human, &name);
        }
        None
    }

    /// C# `ProcessingBase.GotoLableCheckStringList(sHumName, sListFileName)`：
    /// 按 `SystemShare.GetEnvirFilePath` 解析出绝对路径 → 逐行 `Trim()` 后忽略大小写比对。
    ///
    /// 文件不存在时 C# 记 `LogService.Error("file not found => " + path)`（进 `err` 流）；
    /// 无 Envir 根（host 未注入）时按同一口径报"文件找不到"。
    pub(crate) fn check_string_list(&mut self, text: &str, rel: &str) -> bool {
        // **I-1（review `51132242`）**：oracle `SystemShare.GetEnvirFilePath`
        // （`SystemShare.cs:1989-1992`）对以 `..` 开头的 filePath **丢弃前 3 个字符**
        // （两点 + 分隔符），再 `Path.Combine(BasePath, EnvirDir, rest)`；部署里
        // `CHECKNAMELIST` 站点 100% 是两点前缀形态 ⇒ 不剥离会把 `..` 当普通段 push 出
        // Envir 根、恒「文件不存在」。与 `envir_file_path` 的既有口径一致。
        // 复用 `envir_file_path`（单参口径），不再内联第二份剥离逻辑（review `ac78b56a` I-2(b)）。
        let abs = match self.envir_file_path(rel) {
            Some(p) => p,
            None => {
                let text = format!("file not found => {}", rel);
                self.errors.push(EngineError::ScriptError { text });
                return false;
            }
        };
        let bytes = match std::fs::read(&abs) {
            Ok(b) => b,
            Err(_) => {
                let text = format!("file not found => {}", abs.display());
                self.errors.push(EngineError::ScriptError { text });
                return false;
            }
        };
        let content = crate::textfile::decode_bytes(&bytes);
        for line in crate::textfile::split_lines(&content) {
            if line.trim().eq_ignore_ascii_case(text) {
                return true;
            }
        }
        false
    }

    /// `GotoLableQuestCheckCondition`：条件全真才为真。
    pub fn check_conditions(&mut self, list: &[QuestConditionInfo]) -> bool {
        let mut result = true;
        for info in list {
            let code = info.cmd_code;
            if let Some(implemented) = crate::engine::dispatch::condition_status(code) {
                if implemented {
                    // C# `ConditionScript.Execute(...)` 后**立即 return**（只评第一条注册条件）
                    let mut ok = result;
                    self.run_condition(code, info, &mut ok);
                    return ok;
                }
                // C# 有注册但 Rust 未实现：显式报错（验收③），不静默跳过
                self.errors.push(EngineError::NotImplemented {
                    kind: "condition",
                    code,
                    handler: crate::engine::dispatch::condition_handler(code)
                        .unwrap_or("(unregistered)"),
                });
                return result;
            }
            // 未注册：C# 落 ScriptEngine switch 的固定几条，其余静默无行为（1:1）
            if !self.run_unregistered_condition(code, info, &mut result) {
                break;
            }
        }
        result
    }

    /// `GotoLableQuestActionProcess`：返回 false 表示 break（终止本过程后续动作）。
    pub fn run_actions(&mut self, list: &[QuestActionInfo]) -> bool {
        let result = true;
        for info in list {
            let code = info.n_cmd_code;
            if crate::engine::dispatch::execution_implemented(code) {
                // C# `GotoLableQuestActionProcess`：`if (IsRegister) { Execute(...); return result; }`
                // —— 执行**第一个已注册动作**后立即返回（后续动作不再执行）
                let mut ok = result;
                self.run_action(code, info, &mut ok);
                if self.abort_goto {
                    // C# 异常从 GotoLable 逃出：本动作列表的后续动作也不再执行。
                    return false;
                }
                return ok;
            }
            if crate::engine::dispatch::execution_registered(code) {
                // C# 会执行该处理器；Rust 尚未实现 → 显式报错，并按 C# 的"执行后返回"语义停止
                self.errors.push(EngineError::NotImplemented {
                    kind: "action",
                    code,
                    handler: crate::engine::dispatch::execution_handler(code)
                        .unwrap_or("(unregistered)"),
                });
                return result;
            }
            // 未注册 → C# 的 ScriptEngine switch（含位移语义：case 常量是枚举值）
            if !self.run_switch_action(code, info) {
                return false;
            }
            // switch 分支里的 `Goto`/`GoQuest` 会递归进 `goto_label`：C# 的越界异常从
            // **内层** GotoLable 穿出后同样中止**外层** GotoLable（外层后续动作、后续
            // procedure、`sSendMsg` 说词都不执行）⇒ 与已注册动作分支一样见旗即停。
            if self.abort_goto {
                return false;
            }
        }
        result
    }
}

pub mod actions;
pub mod conditions;
pub mod dispatch;
pub mod quest_state;
pub mod vars;

pub use vars::VarLookup;
pub use vars::{DynVar, DynVarKind, VarVal};

#[cfg(test)]
mod default_hooks_tests {
    //! 新增世界面钩子的**默认实现**判据（默认 no-op / 世界缺省）。
    //!
    //! 真世界适配层（`bins/game-svr`）覆写这些钩子后才能观察寄售态；接线前缺省必须
    //! 与 C# flow 夹具（DispatchProxy 回默认值且不落日志）一致，故在此直接钉默认值。

    use super::*;

    struct NoopPlayer;

    impl ScriptPlayer for NoopPlayer {
        fn last_npc(&self) -> i32 {
            0
        }
        fn set_last_npc(&mut self, _actor_id: i32) {}
        fn script_index(&self) -> Option<usize> {
            None
        }
        fn set_script_index(&mut self, _idx: Option<usize>) {}
        fn script_goto_count(&self) -> i32 {
            0
        }
        fn set_script_goto_count(&mut self, _v: i32) {}
        fn quest_flag_status(&self, _flag: i16) -> u8 {
            0
        }
        fn gold(&self) -> i32 {
            0
        }
        fn dec_gold(&mut self, _n: i32) {}
        fn inc_gold(&mut self, _n: i32) {}
        fn actor_id(&self) -> i32 {
            0
        }
        fn level(&self) -> i32 {
            0
        }
        fn random(&mut self, _value: i32) -> i32 {
            0
        }
        fn send_msg(
            &mut self,
            _ident: i32,
            _w_param: i32,
            _n_param1: i32,
            _n_param2: i32,
            _n_param3: i32,
            _msg: Option<&str>,
        ) {
        }
        fn mn_val(&self, _n: usize) -> i32 {
            0
        }
        fn set_mn_val(&mut self, _n: usize, _v: i32) {}
        fn mdy_val(&self, _n: usize) -> i32 {
            0
        }
        fn mnmval(&self, _n: usize) -> i32 {
            0
        }
        fn mn_integer(&self, _n: usize) -> i32 {
            0
        }
        fn ms_string(&self, _n: usize) -> String {
            String::new()
        }
        fn set_quest_unit_status(&mut self, _index: i32, _value: i32) {}
        fn set_quest_flag_status(&mut self, _flag: i32, _value: i32) {}
        fn set_quest_unit_open_status(&mut self, _index: i32, _value: i32) {}
        fn item_count(&self, _name: &str) -> i32 {
            0
        }
        fn slave_count(&self) -> i32 {
            0
        }
        fn bag_count(&self) -> i32 {
            0
        }
        fn has_worn(&self, _location: &str) -> bool {
            false
        }
        fn give_item(&mut self, _name: &str, _count: i32) {}
        fn remove_item(&mut self, _name: &str, _count: i32) -> i32 {
            0
        }
    }

    #[test]
    fn open_yb_deal_and_play_dice_hooks_default_to_world_noop() {
        let mut p = NoopPlayer;
        // `SaleDeal` 默认 false；`set_sale_deal` 默认 no-op（不持有寄售态）。
        assert!(!p.sale_deal(), "SaleDeal 默认 false（未开通）");
        p.set_sale_deal(true);
        assert!(!p.sale_deal(), "set_sale_deal 默认 no-op");
        // `GameGoldName` 缺省 = 部署缺省 "元宝"（`GameSvrConf.cs:1320`）。
        assert_eq!(p.config_game_gold_name(), "元宝");
        // `PlayDiceLabel` 默认 `None`（C# 未初始化自动属性 = null）；setter 默认 no-op。
        assert_eq!(p.play_dice_label(), None);
        p.set_play_dice_label("@dice");
        assert_eq!(p.play_dice_label(), None, "set_play_dice_label 默认 no-op");
    }

    #[test]
    fn lable_is_can_jmp_none_dice_label_never_matches() {
        // C# `PlayDiceLabel` 未初始化 = null；`string.Compare("", null, OrdinalIgnoreCase)`
        // 返回 1（任何非 null 串都大于 null）⇒ 第三支**不**命中。
        // `None` 与 `Some("")` 不等价（后者见 `engine_tests` 的显式覆盖）。
        let mut none: Option<String> = None;
        assert!(!lable_is_can_jmp(&[], &mut none, ""));
    }
}

/// 动作/条件参数文本展开（`ProcessingBase.GetLineVariableText`）的循环判据。
///
/// 生产说词路径是 `NpcPlayer::line_variable_text`（不前进），其字节行为由
/// `bins/game-svr/src/npc.rs` 的 `line_variable_text_stops_at_first_non_variable_token` /
/// `say_variables_expand_through_merchant_goto_gbk_and_edcode` 钉住；本模块只钉
/// **动作侧循环**与说词循环在**同一文本**上看到的 token 序列不同。
#[cfg(test)]
mod action_line_variable_text_tests {
    use super::*;

    /// 说词循环（`NormNpc.cs:245-273`）的**测试用对照**：只记录「看到了哪些变量」，
    /// 不展开。用于证明两支扫描的差异来自循环而非展开器。
    fn say_scan(msg: &str) -> Vec<String> {
        let mut seen = Vec::new();
        let mut s = msg.to_string();
        let mut variable = String::new();
        let mut count = 0i32;
        loop {
            if s.find('>').is_none_or(|p| p < 1) {
                break;
            }
            match mir2_shared::hutil32::arrest_string_ex_ref(&s, '<', '>') {
                (mir2_shared::hutil32::ArrestWrite::Value(v), _) => variable = v,
                (mir2_shared::hutil32::ArrestWrite::Unchanged, _) => {}
            }
            if !variable.is_empty() && variable.starts_with('$') {
                seen.push(variable.clone());
                // 说词侧唯一的推进来源：`ReplaceVariableText` 把首个 token 顶掉（只换第一处）。
                let token = format!("<{variable}>");
                if let Some(pos) = s.find(&token) {
                    s.replace_range(pos..pos + token.len(), "*");
                }
            }
            count += 1;
            if count >= 101 {
                break;
            }
        }
        seen
    }

    fn action_scan(msg: &str) -> Vec<String> {
        let mut seen = Vec::new();
        let _ = expand_action_line_variable_text(msg, |v, _| seen.push(v.to_string()));
        seen
    }

    /// **前进 vs 不前进**：同一文本，动作侧看到全部 `$` token，说词侧卡在首个链接上。
    ///
    /// 牙：把 `expand_action_line_variable_text` 里的 `tempstr = rest;` 删掉（退回说词写法）
    /// ⇒ 本用例第一条断言红（`[]` ≠ `["$USERNAME", "$GAMEGOLD"]`）。
    #[test]
    fn action_scan_advances_past_link_while_say_scan_stalls() {
        let text = r"<进入/@main>\ \ 玩家:<$USERNAME> 元宝:<$GAMEGOLD>";
        assert_eq!(action_scan(text), vec!["$USERNAME", "$GAMEGOLD"]);
        assert!(
            say_scan(text).is_empty(),
            "说词循环卡在首 token（101 轮空转）"
        );
        // 变量开头的文本：两支都前进（说词侧靠「替换顶掉首 token」隐式前进）。
        let text2 = "<$USERNAME>|<$GAMEGOLD>";
        assert_eq!(action_scan(text2), vec!["$USERNAME", "$GAMEGOLD"]);
        assert_eq!(say_scan(text2), vec!["$USERNAME", "$GAMEGOLD"]);
    }

    /// 替换写 `sMsg`、**不写** `tempstr` ⇒ 后续 token 仍按原文定位；同一变量出现两次时
    /// 展开器（`ReplaceVariableText`/`CombineStr` 只换第一处）逐个命中。
    #[test]
    fn action_scan_replaces_into_s_msg_only() {
        let out = expand_action_line_variable_text("<$X>|<$X>", |_v, msg| {
            *msg = msg.replacen("<$X>", "7", 1);
        });
        assert_eq!(out, "7|7");
    }

    /// `ArrestStringEx` 的边界口径与说词版同形（`ArrestWrite` 三态），但**循环门等价**：
    /// `IndexOf('>') <= 0` ⇒ 无 `>` / `>` 在位置 0 立即中止。
    #[test]
    fn action_scan_edge_cases() {
        // `>` 在位置 0：即使后面有变量也不回调。
        assert!(action_scan(">a<$X>").is_empty());
        // 无 `>` / 未闭合：原样。
        assert_eq!(
            expand_action_line_variable_text("<$X", |_, _| panic!("不得回调")),
            "<$X"
        );
        // 非 `$` token 不回调，但**不阻挡**后续扫描（与说词版的关键差别）。
        assert_eq!(action_scan("<a><$X>"), vec!["$X"]);
        // 首 `<` 在 `>` 之后：本轮 `ArrestStringEx` 未命中闭合 ⇒ `tempstr` 缩短后继续。
        assert_eq!(action_scan("a>b<$X>"), vec!["$X"]);
        // 空串 / 无 token：恒等。
        assert_eq!(
            expand_action_line_variable_text("", |_, _| panic!("不得回调")),
            ""
        );
        assert_eq!(action_scan("纯文本"), Vec::<String>::new());
    }
}
