//! 条件处理器（`ConditionProcessingSys`）——按语料使用频次优先移植。

use crate::engine::{Engine, EngineError, VarLookup};
use crate::model::QuestConditionInfo;

/// `HUtil32.Round`：`(int)Math.Round(r, MidpointRounding.AwayFromZero)`。
pub(crate) fn round_away(r: f64) -> i32 {
    if r >= 0.0 {
        (r + 0.5).floor() as i32
    } else {
        (r - 0.5).ceil() as i32
    }
}

/// `s[0]`（C# 空串会抛 `IndexOutOfRangeException`；此处落 `'\0'` 走 default 分支，绝不 panic）。
fn first_char(s: &str) -> char {
    s.chars().next().unwrap_or('\0')
}

/// `switch (cMethod) { '=' … '>' … '<' … default(>=) }`（C# 各 `ConditionOfCheckXxx` 共用）。
fn method_cmp(method: char, lhs: i32, rhs: i32) -> bool {
    match method {
        '=' => lhs == rhs,
        '>' => lhs > rhs,
        '<' => lhs < rhs,
        _ => lhs >= rhs,
    }
}

/// 条件处理器实现体。
impl Engine<'_, '_> {
    /// 已注册条件的派发（C# `ConditionScript.Execute`）。
    pub(crate) fn run_condition(
        &mut self,
        code: i32,
        info: &QuestConditionInfo,
        result: &mut bool,
    ) {
        let handler = crate::engine::dispatch::condition_handler(code).unwrap_or("");
        match handler {
            "ConditionOfCheck" => self.cond_check(info, result),
            "ConditionOfCheckOpen" => self.cond_check_open(info, result),
            "ConditionCheckUnit" => self.cond_check_unit(info, result),
            "ConditionOfCheckGold" => self.cond_check_gold(info, result),
            "ConditionOfCheckLevel" => self.cond_check_level(info, result),
            // oracle 缺陷照搬（按值传参 ⇒ 比较值恒 0）：见 cond_oracle_broken_cmp 的注释与符号锚。
            "ConditionOfEqual" => {
                self.cond_oracle_broken_cmp(info, result, std::cmp::Ordering::Equal)
            }
            "ConditionOfLapge" => {
                self.cond_oracle_broken_cmp(info, result, std::cmp::Ordering::Greater)
            }
            "ConditionOfSmall" => {
                self.cond_oracle_broken_cmp(info, result, std::cmp::Ordering::Less)
            }
            "ConditionOfRandom" => self.cond_random(info, result),
            "ConditionOfCheckSlaveListCount" => self.cond_slave_list_count(info, result),
            "ConditionOfCheckItem" => self.cond_check_item(info, result),
            "ConditionOfCheckBagGage" => self.cond_check_bag_gage(info, result),
            "ConditionOfCheckGameGold" => {
                self.cond_method_threshold(info, result, "CHECKGAMEGOLD", |p| p.game_gold())
            }
            "ConditionOfCheckCreditPoint" => {
                self.cond_method_threshold(info, result, "CHECKCREDITPOINT", |p| p.credit_point())
            }
            "ConditionOfCheckGamePoint" => {
                self.cond_method_threshold(info, result, "CHECKGAMEPOINT", |p| p.game_point())
            }
            "ConditionOfCheckLevelEx" => {
                self.cond_method_threshold(info, result, "CHECKLEVELEX", |p| p.level())
            }
            // C# `ConditionOfCheckReNewLevel` 的错误码写的是 `CHECKLEVELEX`（原文如此，照搬）
            "ConditionOfCheckReNewLevel" => {
                self.cond_method_threshold(info, result, "CHECKLEVELEX", |p| p.re_level())
            }
            "ConditionOfCheckMemBerLevel" => {
                self.cond_method_threshold(info, result, "CHECKMEMBERLEVEL", |p| p.member_level())
            }
            "ConditionOfCheckBonusPoint" => self.cond_check_bonus_point(info, result),
            "ConditionOfIssysop" => {
                *result = self.player.permission() >= 4;
            }
            "ConditionOfIsAdmin" => {
                *result = self.player.permission() >= 6;
            }
            "ConditionOfCheckMarry" => {
                *result = !self.player.dear_name().is_empty();
            }
            "ConditionOfCheckHaveGuild" => {
                *result = self.player.guild_name().is_some();
            }
            // C# 方法体整段被注释 ⇒ 恒假（`success = false;` 后无任何赋值）
            "ConditionOfCheckIsCastleaGuild" | "ConditionOfCheckIsCastleMaster" => {
                *result = false;
            }
            "ConditionOfCheckIsGuildMaster" => {
                *result = self.player.is_guild_master();
            }
            "ConditionOfCheckSafeZone" => {
                *result = self.player.in_safe_zone();
            }
            "ConditionOfCheckUseItem" => self.cond_check_use_item(info, result),
            "ConditionOfCheckJob" => self.cond_check_job(info, result),
            "ConditionOfCheckGroupCount" => self.cond_check_group_count(info, result),
            "ConditionOfCheckGroupClass" => self.cond_check_group_class(info, result),
            "ConditionOfIsGroupMaster" => self.cond_is_group_master(info, result),
            "ConditionOfGender" => self.cond_gender(info, result),
            "ConditionOfCheckItemAddValue" => self.cond_check_item_add_value(info, result),
            "ConditionOfCheckBagSize" => self.cond_check_bag_size(info, result),
            "ConditionOfCheckHum" => self.cond_check_hum(info, result),
            // C# 缺陷照搬：`success = false;` 之后只会写 false（从不置 true）⇒ 恒假
            "ConditionOfCheckOnLine" => {
                // `if ((s01 != "") && (s01[0] == '<') && (s01[1] == '$')) GetLineVariableText(…)
                //  else GetValValue(…, ref s01);`（C# 在长度 1 时会越界；此处按不命中处理）
                let mut s01 = info.s_param1.clone();
                if s01.starts_with("<$") {
                    s01 = self.player.action_line_variable_text(&info.s_param1);
                } else if let Some(v) = self.get_val_value_string(&info.s_param1) {
                    s01 = v;
                }
                if !s01.is_empty() {
                    let _ = self.player.is_player_online(&s01);
                }
                *result = false;
            }
            "ConditionOfIsDupMode" => {
                *result = matches!(self.player.xy_obj_count(), Some(n) if n > 1);
            }
            "ConditionOfCheckNameList" => {
                let name = self.player.chr_name();
                *result = self.check_string_list(&name, &info.s_param1);
            }
            "ConditionOfCheckAccountList" => {
                let acct = self.player.user_account();
                let rel = format!("{}{}", self.npc.path(), info.s_param1);
                *result = self.check_string_list(&acct, &rel);
            }
            "ConditionOfIosnMap" => self.cond_is_on_map(info, result),
            "ConditionOfCheckPoseGender" => self.cond_pose_gender(info, result),
            "ConditionOfCheckPoseDir" => self.cond_pose_dir(info, result),
            "ConditionOfCheckPoseLevel" => self.cond_pose_level(info, result),
            "ConditionOfCheckPoseMarry" => {
                *result = self.player.pose().is_some_and(|p| {
                    p.race == crate::engine::ACTOR_RACE_PLAY && !p.dear_name.is_empty()
                });
            }
            "ConditionOfIsNewHuman" => {
                *result = self.player.is_new_human();
            }
            "ConditionOfCheckVar" => self.cond_check_var(info, result),
            "ConditionOfCheckNameDateList" => self.cond_check_name_date_list(info, result),
            other => {
                // 不应发生：dispatch 表判定为已实现却没有分支
                self.errors.push(EngineError::NotImplemented {
                    kind: "condition",
                    code,
                    handler: leak_name(other),
                });
            }
        }
    }

    /// `ConditionOfCheckGameGold` / `CheckCreditPoint` / `CheckGamePoint` / `CheckLevelEx` /
    /// `CheckReNewLevel` / `CheckMemBerLevel` 的统一形状：
    ///
    /// ```text
    /// success = false;
    /// n = StrToInt(sParam2, -1);
    /// if (n < 0) { GetVarValue(player, sParam2, ref n); if (n < 0) { ScriptConditionError(sCmd); return; } }
    /// if (method(sParam1[0], playerField, n)) success = true;
    /// ```
    fn cond_method_threshold(
        &mut self,
        info: &QuestConditionInfo,
        result: &mut bool,
        cmd_member: &str,
        field: impl Fn(&dyn crate::engine::ScriptPlayer) -> i32,
    ) {
        *result = false;
        let mut n = mir2_shared::hutil32::str_to_int(&info.s_param2, -1);
        if n < 0 {
            if let Some(v) = self.get_val_value_int(&info.s_param2) {
                n = v;
            }
            if n < 0 {
                self.script_condition_error(cmd_member, info);
                return;
            }
        }
        let value = field(&*self.player);
        if method_cmp(first_char(&info.s_param1), value, n) {
            *result = true;
        }
    }

    /// `ConditionOfCheckBagGage`（code 24）：权重分支在 C# 里被注释掉 ⇒
    /// `success = IsEnoughBag() && sParam1 == ""`。
    fn cond_check_bag_gage(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        if !self.player.is_enough_bag() || !info.s_param1.is_empty() {
            *result = false;
        }
    }

    /// `ConditionOfCheckBonusPoint`：`BonusAbil` 九项和 + `BonusPoint` 与 `nParam2` 比较。
    /// 注意 C# **没有**错误分支：`sParam2` 解析失败时 `nCount = -1`（不报错、不查变量）。
    fn cond_check_bonus_point(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let total = self.player.bonus_total_point();
        let mut n = mir2_shared::hutil32::str_to_int(&info.s_param2, -1);
        if n < 0 {
            if let Some(v) = self.get_val_value_int(&info.s_param2) {
                n = v;
            }
        }
        if method_cmp(first_char(&info.s_param1), total, n) {
            *result = true;
        }
    }

    /// `ConditionOfCheckUseItem`：`sParam1` 是佩戴位下标（`0..=UseItems.GetUpperBound(0)`）。
    fn cond_check_use_item(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let mut n_where = mir2_shared::hutil32::str_to_int(&info.s_param1, -1);
        if n_where < 0 {
            if let Some(v) = self.get_val_value_int(&info.s_param1) {
                n_where = v;
            }
        }
        if n_where < 0 || n_where > self.player.use_items_upper_bound() {
            self.script_condition_error("CHECKUSEITEM", info);
            return;
        }
        if self.player.use_item_index(n_where) > 0 {
            *result = true;
        }
    }

    /// `ConditionOfCheckJob`（code 8）：`CompareLStr(sParam1, "Warrior"/"Wizard"/"Taoist")`。
    fn cond_check_job(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = true;
        let job = self.player.job();
        let p1 = info.s_param1.as_str();
        if mir2_shared::hutil32::compare_lstr(p1, "Warrior") && job != 0 {
            *result = false;
        }
        if mir2_shared::hutil32::compare_lstr(p1, "Wizard") && job != 1 {
            *result = false;
        }
        if mir2_shared::hutil32::compare_lstr(p1, "Taoist") && job != 2 {
            *result = false;
        }
    }

    /// `ConditionOfCheckGroupCount`（code 73，`ConditionProcessingSys.cs:2670`）。
    ///
    /// oracle 结构：无组 ⇒ 提前返回（恒假）；`sParam2` 非整数字面量时走
    /// `GetVarValue(playerActor, sParam2, ref nCount)`，仍 <0 ⇒ 脚本条件错误。
    /// **`switch (cMethod)` 整段被注释掉（原文如此，`:2692-2726`）⇒ `success` 恒 `false`**
    /// —— `nCount` 参与不了任何判定，缺陷 1:1 照搬（whitelist **T-52**）。
    fn cond_check_group_count(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        if self.player.group_owner() == 0 {
            return;
        }
        // C# `HUtil32.StrToInt(sParam2, -1)`：解析失败给 -1。
        let mut n_count = mir2_shared::hutil32::str_to_int(&info.s_param2, -1);
        if n_count < 0 {
            // `GetVarValue(playerActor, sParam2, ref nCount)` —— `ref` 传入值 = -1。
            n_count = self.var_info_of_in(&info.s_param2, n_count).n;
            if n_count < 0 {
                self.script_condition_error("CHECKGROUPCOUNT", info);
                return;
            }
        }
        // 缺陷照搬：oracle 的 `switch (cMethod)` 整段被注释 ⇒ 此处仅保留读 `cMethod` 的
        // 结构位（`sParam1[0]`），不产生任何判定（`success` 保持 false）。
        let _c_method = first_char(&info.s_param1);
    }

    /// `ConditionOfCheckGroupClass`（code 194，`ConditionProcessingSys.cs:262`）。
    ///
    /// 逐 `playerActor.GroupMembers` 按 `Job` 计数，再按 `sParam2[0]` 的 `=/ >/ </ default(>=)`
    /// 同 `nParam3` 比较。oracle 的 `if (nJob < 0)` 是**死分支**（`PlayerJob.None = 3`，
    /// byte 枚举无负值，`PlayerJob.cs:3-21` 的 `PlayerJob` 枚举）⇒ 未识别的 `sParam1` 不会报错（缺陷照搬，
    /// whitelist **T-52**）。
    fn cond_check_group_class(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let mut n_count = 0;
        // `PlayerJob nJob = PlayerJob.None;`（None = 3）。
        let mut n_job: i32 = 3;
        let p1 = info.s_param1.as_str();
        if mir2_shared::hutil32::compare_lstr(p1, "Warrior") {
            n_job = 0;
        }
        if mir2_shared::hutil32::compare_lstr(p1, "Wizard") {
            n_job = 1;
        }
        if mir2_shared::hutil32::compare_lstr(p1, "Taoist") {
            n_job = 2;
        }
        // oracle 此处为 `if (nJob < 0) { ScriptConditionError(…ChangeJob…); return; }`；
        // 因 `None = 3` 恒假，不报错也不返回（死代码，照搬其「不存在」）。
        if self.player.group_owner() != 0 {
            for job in self.player.group_member_jobs() {
                if job == n_job {
                    n_count += 1;
                }
            }
        }
        let c_method = first_char(&info.s_param2);
        *result = method_cmp(c_method, n_count, info.n_param3);
    }

    /// `ConditionOfIsGroupMaster`（code 148，`ConditionProcessingSys.cs:4466`）。
    ///
    /// oracle 两个分支**都只写 `success = false`**，从不置 `true` ⇒ 恒假（缺陷照搬，
    /// whitelist **T-52**）。保留读 `GroupOwner`/`ActorId` 的结构位。
    fn cond_is_group_master(&mut self, _info: &QuestConditionInfo, result: &mut bool) {
        let group_owner = self.player.group_owner();
        if group_owner != 0 {
            if group_owner != self.player.actor_id() {
                *result = false;
            }
        } else {
            *result = false;
        }
    }

    /// `ConditionOfGender`（code 3）：`MAN`（忽略大小写）→ Man=0，其余 → WoMan=1。
    fn cond_gender(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = true;
        let want = if info.s_param1.eq_ignore_ascii_case("MAN") {
            crate::engine::GENDER_MAN
        } else {
            crate::engine::GENDER_WOMAN
        };
        if self.player.gender() != want {
            *result = false;
        }
    }

    /// `ConditionOfCheckItemAddValue`（code 130）：佩戴位 `Desc` 之和与 `sParam3` 比较。
    ///
    /// **C# 缺陷照搬**：比较方法字符取的是 `sParam1[0]`（佩戴位下标）而**不是** `sParam2[0]`；
    /// 且范围校验写的是 `nWhere <= UseItems.Length`（上界多 1，越界由 C# 抛异常）。
    fn cond_check_item_add_value(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let n_where = mir2_shared::hutil32::str_to_int(&info.s_param1, -1);
        let n_add_value = mir2_shared::hutil32::str_to_int(&info.s_param3, -1);
        if !(n_where >= 0 && n_where <= self.player.use_items_upper_bound() + 1) || n_add_value < 0
        {
            self.script_condition_error("CHECKITEMADDVALUE", info);
            return;
        }
        let Some(total) = self.player.worn_item_add_value(n_where) else {
            return;
        };
        if method_cmp(first_char(&info.s_param1), total, n_add_value) {
            *result = true;
        }
    }

    /// `ConditionOfCheckBagSize`（code 111）：`ItemList.Count + nSize <= MaxBagItem(46)`。
    fn cond_check_bag_size(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let mut n_size = mir2_shared::hutil32::str_to_int(&info.s_param1, -1);
        if n_size < 0 {
            if let Some(v) = self.get_val_value_int(&info.s_param1) {
                n_size = v;
            }
        }
        if n_size <= 0 || n_size > crate::engine::MAX_BAG_ITEM {
            self.script_condition_error("CHECKBAGSIZE", info);
            return;
        }
        if self.player.bag_count() + n_size <= crate::engine::MAX_BAG_ITEM {
            *result = true;
        }
    }

    /// `ConditionOfCheckHum`（code 23）：`WorldEngine.GetMapHuman(sParam1) >= sParam2`（`sParam2`
    /// 先试变量取值，未命中用 `nParam2`）。
    fn cond_check_hum(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = true;
        let n14 = self
            .get_val_value_int(&info.s_param2)
            .unwrap_or(info.n_param2);
        if self.player.map_human_count(&info.s_param1) < n14 {
            *result = false;
        }
    }

    /// `ConditionOfIosnMap`（code 190，`ISONMAP`）：地图名支持变量展开；地图不存在则报错。
    fn cond_is_on_map(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let name = self.player.action_line_variable_text(&info.s_param1);
        if !self.player.map_exists(&name) {
            self.script_condition_error("ISONMAP", info);
        }
        if self.player.envir_map_name().as_deref() == Some(name.as_str()) {
            *result = true;
        }
    }

    /// `ConditionOfCheckPoseGender`（code 82）：`MAN`/`男` → 0，`WOMAN`/`女` → 1，其余 → 0。
    fn cond_pose_gender(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let sex = match info.s_param1.as_str() {
            "WOMAN" | "女" => crate::engine::GENDER_WOMAN,
            _ => crate::engine::GENDER_MAN,
        };
        if let Some(p) = self.player.pose() {
            if p.gender == sex {
                *result = true;
            }
        }
    }

    /// `ConditionOfCheckPoseDir`（code 80）：要求面向对象也面向自己（`is_mutual`）；
    /// `nParam1 == 1` 要求同性、`== 2` 要求异性、其余不判性别。
    fn cond_pose_dir(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let Some(p) = self.player.pose() else { return };
        if !p.is_mutual {
            return;
        }
        match info.n_param1 {
            1 => {
                if p.gender == self.player.gender() {
                    *result = true;
                }
            }
            2 => {
                if p.gender != self.player.gender() {
                    *result = true;
                }
            }
            _ => *result = true,
        }
    }

    /// `ConditionOfCheckPoseLevel`（code 81）：面向对象等级比较。
    fn cond_pose_level(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let mut n_level = mir2_shared::hutil32::str_to_int(&info.s_param2, -1);
        if n_level < 0 {
            if let Some(v) = self.get_val_value_int(&info.s_param2) {
                n_level = v;
            }
            if n_level < 0 {
                self.script_condition_error("CHECKPOSELEVEL", info);
                return;
            }
        }
        if let Some(p) = self.player.pose() {
            if method_cmp(first_char(&info.s_param1), p.level, n_level) {
                *result = true;
            }
        }
    }

    /// `ConditionOfCheck`：任务标记状态比较。
    fn cond_check(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = true;
        let n14 = mir2_shared::hutil32::str_to_int(&info.s_param1, 0);
        let n18 = mir2_shared::hutil32::str_to_int(&info.s_param2, 0);
        let status = self.player.quest_flag_status(n14 as i16);
        if status == 0 {
            if n18 != 0 {
                *result = false;
            }
        } else if n18 == 0 {
            *result = false;
        }
    }

    /// `ConditionOfCheckOpen`（`ConditionProcessingSys.cs:199`）：开图标记（`QuestUnitOpen`）比较。
    ///
    /// **oracle 缺陷照搬**：函数起始写的是 `success = false`（同族的 `ConditionOfCheck` /
    /// `ConditionCheckUnit` 都写 `true`），且三个分支都不改回 `true` ⇒ **CHECKOPEN 恒假**。
    /// 现网语料用量 0（盘点 §1.D），本批按「行为等价优先于修 bug」保留；登记 `whitelist.md` **T-37**。
    fn cond_check_open(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        // C#: success = false;  ← 与 ConditionCheckUnit 的 success = true 不对称
        *result = false;
        let n14 = mir2_shared::hutil32::str_to_int(&info.s_param1, 0);
        let n18 = mir2_shared::hutil32::str_to_int(&info.s_param2, 0);
        let n10 = self.player.quest_unit_open_status(n14 as i16);
        if n10 == 0 {
            if n18 != 0 {
                *result = false;
            }
        } else if n18 == 0 {
            *result = false;
        }
    }

    /// `ConditionCheckUnit`（`ConditionProcessingSys.cs:4104`）：任务单元（`QuestUnit`）比较。
    ///
    /// 与 `cond_check` 同形，只是取数口换成 `GetQuestUnitStatus`。
    fn cond_check_unit(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = true;
        let n14 = mir2_shared::hutil32::str_to_int(&info.s_param1, 0);
        let n18 = mir2_shared::hutil32::str_to_int(&info.s_param2, 0);
        let n10 = self.player.quest_unit_status(n14 as i16);
        if n10 == 0 {
            if n18 != 0 {
                *result = false;
            }
        } else if n18 == 0 {
            *result = false;
        }
    }

    /// `ConditionOfCheckGold`。
    fn cond_check_gold(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = true;
        let mut n14 = mir2_shared::hutil32::str_to_int(&info.s_param1, -1);
        if n14 < 0 {
            // C#: GetVarValue(playerActor, sParam1, ref n14) —— 变量取值层
            match self.lookup_var_number(&info.s_param1, &info.s_param2) {
                Some(v) => n14 = v,
                None => {
                    self.errors.push(EngineError::UnsupportedVariable {
                        text: info.s_param1.clone(),
                    });
                }
            }
        }
        if self.player.gold() < n14 {
            *result = false;
        }
    }

    /// `ConditionOfCheckLevel`。
    fn cond_check_level(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        if self.player.level() < info.n_param1 {
            *result = false;
        }
    }

    /// `ConditionOfEqual` / `ConditionOfLapge` / `ConditionOfSmall`：**oracle 缺陷照搬**（卡 `card/npc-parity`，2026-11-20）。
    ///
    /// oracle `CheckVarNameNo`（`src/Modules/ScriptEngine/Processings/ConditionProcessingSys.cs:4671`）的形参是
    /// `int n140, int n180`（**按值**），函数内赋 `n140 = 变量值` / `n180 = nParam2` 只改局部；三个调用方
    /// （`ConditionOfLapge` `:3857-3862`、`ConditionOfSmall` `:3874-3879`、`ConditionOfEqual` `:4660-4665`）
    /// 返回后仍按 `n14 = 0`、`n18 = 0` 比较 ⇒ **LARGE 恒假、SMALL 恒假、EQUAL 恒真**（仅当变量名解析成功）。
    ///
    /// 本实现**显式对齐该缺陷**（行为等价优先于修 bug）。Rust 此前按真实变量值比较，属正确实现但与 oracle 不同；
    /// 若日后要修正，是产品取舍，须 Owner 决定并保留改前/改后读数。
    /// （其余条件不经过 `CheckVarNameNo` 的这条按值路径，未受影响。）
    fn cond_oracle_broken_cmp(
        &mut self,
        info: &QuestConditionInfo,
        result: &mut bool,
        want: std::cmp::Ordering,
    ) {
        let resolved = self
            .lookup_var_number(&info.s_param1, &info.s_param2)
            .is_some();
        *result = match want {
            std::cmp::Ordering::Greater | std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => resolved,
        };
    }

    /// `ConditionOfCheckItem`：`success = true;` 变量替换后
    /// `playerActor.QuestCheckItem(s01, ref n1C, ...)`，`n1C < nParam2 → false`。
    ///
    /// 核定（A30）：C# `PlayObject.QuestCheckItem`（`PlayObject.Base.cs:2600`）只扫**背包
    /// `ItemList`**（不扫佩戴位）⇒ 本实现按背包件数（`item_count`）计与 oracle 同表；
    /// `CHECKITEMW` 的名字型兜底才是佩戴位面（`CheckItemCount`，见
    /// `ScriptPlayer::use_item_name_count`）。
    fn cond_check_item(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = true;
        // C#: GetVarValue(playerActor, sParam1, ref s01)（变量替换；无变量层时原样）
        let name = &info.s_param1;
        let count = self.player.item_count(name);
        if count < info.n_param2 {
            *result = false;
        }
    }

    /// `ConditionOfCheckSlaveListCount`（C# 缺陷照搬）：
    /// `success = false; if (SlaveList.Count < nParam1) success = false;` ——
    /// 初始即 false 且**从不置 true** ⇒ 该条件恒为假（宝宝数量只被读取、不影响结果）。
    fn cond_slave_list_count(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        let _ = self.player.slave_count();
        *result = false;
        let _ = info;
    }

    /// `ConditionOfRandom`：`RandomNumber.Random(nParam1) != 0 → false`。
    fn cond_random(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = true;
        if self.player.random(info.n_param1) != 0 {
            *result = false;
        }
    }

    /// `CheckVarNameNo`：按变量名取数值（字符串型变量命中时按 C# 返回 0）。
    fn lookup_var_number(&mut self, name: &str, target_text: &str) -> Option<i32> {
        let player = &*self.player;
        let out = crate::engine::vars::check_var_name_no(
            name,
            target_text,
            &|_| 0,
            &|_| 0,
            &|_| String::new(),
            &|n| player.mn_val(n),
            &|n| player.mdy_val(n),
            &|n| player.mnmval(n),
            &|n| player.mn_integer(n),
            &|n| player.ms_string(n),
        );
        match out {
            Some(VarLookup::Number(v, _)) => Some(v),
            Some(VarLookup::StringHit) => Some(0),
            None => None,
        }
    }

    // ==== B2/M4 var 家族批次（2026-10-11）：CHECKVAR / CHECKNAMEDATELIST ====

    /// `ConditionOfCheckVar`（`CHECKVAR 类型 变量名 方法 值`）。
    ///
    /// oracle `ConditionProcessingSys.cs:1536` 调 `ProcessingBase.GeDynamicVarList`（只认
    /// `HUMAN`/`GUILD`/`GLOBAL`）：`Account` 返回 null ⇒ `ScriptConditionError(CHECKVAR)` +
    /// `success = false`；不能用 `GetDynamicVarMap` 口径的 `dyn_var_resolve`（后者给 VAR/CALCVAR 等
    /// 动作接受 Account）。卡 `openmir2-checkvar-account-oracle-parity-20261222`。
    fn cond_check_var(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let s_type = info.s_param1.clone();
        let s_var_name = info.s_param2.clone();
        let s_method = info.s_param3.clone();
        let n_var_value = mir2_shared::hutil32::str_to_int(&info.s_param4, 0) as i64;
        let s_var_value = info.s_param4.clone();
        if s_type.is_empty() || s_var_name.is_empty() || s_method.is_empty() {
            self.script_condition_error("CHECKVAR", info);
            return;
        }
        let c_method = s_method.chars().nth(1).unwrap_or('\0');
        let Some((kind, _)) = self.checkvar_dyn_var_resolve(&s_type) else {
            self.script_condition_error("CHECKVAR", info);
            return;
        };
        let existing = self.player.dyn_var_get(kind, &s_var_name);
        let mut found = false;
        match existing {
            Some(crate::engine::DynVar::Integer(x)) => {
                let x = x as i64;
                let ok = match c_method {
                    '=' => x == n_var_value,
                    '>' => x > n_var_value,
                    '<' => x < n_var_value,
                    _ => x >= n_var_value,
                };
                if ok {
                    *result = true;
                }
                found = true;
            }
            Some(crate::engine::DynVar::Str(s)) => {
                if c_method == '=' && s == s_var_value {
                    *result = true;
                }
                found = true;
            }
            None => {}
        }
        if !found {
            self.script_condition_error("CHECKVAR", info);
        }
    }

    /// `ConditionOfCheckNameDateList`（`CHECKNAMEDATELIST` / `CHECKUSERDATE`）。
    ///
    /// C# 日期解析整段被注释 ⇒ `nDay` 恒为 `int.MaxValue`；故 `>` / `>=` 对任意
    /// `nDayCount >= 0` 均成功（照搬）。匹配行会写回 `sParam4` / `sParam5` 指定的变量，
    /// 成功后 `break`（只处理首个匹配行）。
    fn cond_check_name_date_list(&mut self, info: &QuestConditionInfo, result: &mut bool) {
        *result = false;
        let n_day_count = mir2_shared::hutil32::str_to_int(&info.s_param3, -1);
        let bo_delete_exprie = info.s_param6 == "清理";
        let bo_no_compare_human_name = info.s_param6 == "1";
        let c_method = first_char(&info.s_param2);
        if n_day_count < 0 {
            self.script_condition_error("CHECKNAMEDATELIST", info);
            return;
        }
        // oracle `ConditionProcessingSys.cs:642`：`GetEnvirFilePath(normNpc.Path, sParam1)` 是
        // **两参**口径——`sParam1` 以 `..` 开头时忽略 NPC 路径、剥离前 3 字符后拼 Envir 根
        // （`M2Share.cs:1979-1982`）。先拼再单参（旧写法）会让 `MapQuest_def..\QuestDiary\…`
        // 不以 `..` 开头 ⇒ 不剥离 ⇒ 指向不存在的路径。
        let dir = self.npc.path().to_string();
        let Some(path) = self.envir_file_path_with_dir(&dir, &info.s_param1) else {
            let text = format!("file not found => {}", info.s_param1);
            self.errors.push(EngineError::ScriptError { text });
            return;
        };
        if !path.is_file() {
            let text = format!("file not found => {}", path.display());
            self.errors.push(EngineError::ScriptError { text });
            return;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let lines = crate::textfile::split_lines(&crate::textfile::decode_bytes(&bytes));
        let chr_name = self.player.chr_name();
        let mut delete_index: Option<usize> = None;
        for (i, line) in lines.iter().enumerate() {
            let (hum_name, rest) = mir2_shared::hutil32::get_valid_str3(line.trim(), &[' ', '\t']);
            let _ = mir2_shared::hutil32::get_valid_str3(&rest, &[' ', '\t']);
            if hum_name == chr_name || bo_no_compare_human_name {
                let n_day = i32::MAX;
                let ok = match c_method {
                    '=' => n_day == n_day_count,
                    '>' => n_day > n_day_count,
                    '<' => n_day < n_day_count,
                    _ => n_day >= n_day_count,
                };
                if ok {
                    *result = true;
                }
                let vi4 = self.var_info_of(&info.s_param4);
                match vi4.attr {
                    VarAttr::None | VarAttr::Const => {
                        self.script_condition_error("CHECKNAMEDATELIST", info);
                    }
                    VarAttr::FixStr => self.set_val_name_value_var(&vi4.var, &vi4.value, n_day),
                    VarAttr::Dynamic => self.set_dynamic_value_var(&vi4.var, &vi4.value, n_day),
                }
                let vi5 = self.var_info_of(&info.s_param5);
                match vi5.attr {
                    VarAttr::None | VarAttr::Const => {
                        self.script_condition_error("CHECKNAMEDATELIST", info);
                    }
                    VarAttr::FixStr => self.set_val_name_value_var(
                        &vi5.var,
                        &vi5.value,
                        n_day_count.wrapping_sub(n_day),
                    ),
                    VarAttr::Dynamic => self.set_dynamic_value_var(
                        &vi5.var,
                        &vi5.value,
                        n_day_count.wrapping_sub(n_day),
                    ),
                }
                if !*result && bo_delete_exprie {
                    delete_index = Some(i);
                }
                break;
            }
        }
        if let Some(idx) = delete_index {
            let mut out = String::new();
            for (i, line) in lines.iter().enumerate() {
                if i == idx {
                    continue;
                }
                out.push_str(line);
                out.push_str("\r\n");
            }
            let _ = std::fs::write(&path, crate::textfile::encode_gb2312(&out));
        }
    }

    /// `ProcessingBase.GetVarValue(player, sData, ref sVar, ref sValue, ref nValue)`。
    ///
    /// `nValue` 是 `ref` 实参：C# 大重载**不初始化**它，未命中任何分支时保留**调用方传入值**
    /// （`ProcessingBase.cs:1184-1268`；`GetValNameValue`/`GetDynamicValue` 也只在命中时写）。
    /// 本仓 `n_in` 即该传入值；`var_info_of` 传 0，`ConditionOfCheckGroupCount` 传 `-1`
    /// （见 `cond_check_group_count`）。
    fn var_info_of(&mut self, s_data: &str) -> VarInfoRes {
        self.var_info_of_in(s_data, 0)
    }

    /// 带 `ref nValue` 初值的 `GetVarValue`（见 [`Self::var_info_of`]）。
    fn var_info_of_in(&mut self, s_data: &str, n_in: i32) -> VarInfoRes {
        let s_var_name = s_data.to_string();
        let mut s_var = s_data.to_string();
        let mut s_value = s_data.to_string();
        let mut n_value = n_in;
        if s_data.is_empty() {
            return VarInfoRes {
                var: s_var,
                value: s_value,
                n: n_value,
                attr: VarAttr::None,
            };
        }
        let mut s_name = s_data.to_string();
        if s_data.starts_with('<') && s_data.ends_with('>') {
            if let mir2_shared::hutil32::ArrestWrite::Value(v) =
                mir2_shared::hutil32::arrest_string_ex_ref(s_data, '<', '>').0
            {
                s_name = v;
            }
        }
        use mir2_shared::hutil32::compare_lstr_prefix as p;
        if p(&s_name, "$STR(", 5) {
            s_var = format!("<{}>", s_name);
            let (sv, nv, is_str, ok) = self.get_val_name_value_var(&s_var);
            if ok {
                s_value = if is_str { sv } else { nv.to_string() };
                n_value = nv;
            }
            return VarInfoRes {
                var: s_var,
                value: s_value,
                n: n_value,
                attr: VarAttr::FixStr,
            };
        }
        if p(&s_name, "$HUMAN(", 7) || p(&s_name, "$GUILD(", 7) || p(&s_name, "$GLOBAL(", 8) {
            s_var = format!("<{}>", s_name);
            let (sv, nv, ok) = self.get_dynamic_value_var(&s_var);
            if ok {
                s_value = sv;
                n_value = nv;
            }
            return VarInfoRes {
                var: s_var,
                value: s_value,
                n: n_value,
                attr: VarAttr::Dynamic,
            };
        }
        if let Some(rest) = s_name.strip_prefix('$') {
            let trimmed = rest.to_string();
            let n10 = crate::engine::vars::get_val_name_no(&trimmed);
            if n10 >= 0 {
                s_var = format!("<$STR({})>", trimmed);
                let (sv, nv, is_str, ok) = self.get_val_name_value_var(&s_var);
                if ok {
                    s_value = if is_str { sv } else { nv.to_string() };
                    n_value = nv;
                }
                return VarInfoRes {
                    var: s_var,
                    value: s_value,
                    n: n_value,
                    attr: VarAttr::FixStr,
                };
            }
            s_var = format!("<${}>", trimmed);
            s_value = self.player.action_line_variable_text(&s_var);
            if s_value == s_var {
                s_value = s_var_name.clone();
                n_value = mir2_shared::hutil32::str_to_int(&s_var_name, 0);
            } else {
                n_value = mir2_shared::hutil32::str_to_int(&s_value, 0);
            }
            return VarInfoRes {
                var: s_var,
                value: s_value,
                n: n_value,
                attr: VarAttr::Const,
            };
        }
        let n10 = crate::engine::vars::get_val_name_no(&s_name);
        if n10 >= 0 {
            s_var = format!("<$STR({})>", s_name);
            let (sv, nv, is_str, ok) = self.get_val_name_value_var(&s_var);
            if ok {
                s_value = if is_str { sv } else { nv.to_string() };
                n_value = nv;
            }
            return VarInfoRes {
                var: s_var,
                value: s_value,
                n: n_value,
                attr: VarAttr::FixStr,
            };
        }
        n_value = mir2_shared::hutil32::str_to_int(&s_value, 0);
        VarInfoRes {
            var: s_var,
            value: s_value,
            n: n_value,
            attr: VarAttr::Const,
        }
    }

    /// `ProcessingBase.GetValNameValue`：`(sValue, nValue, isString, found)`。
    /// 注意：其槽号区间与 `GetValNameNo` 的偏移**不一致**（C# 遗留，照搬）。
    #[allow(clippy::type_complexity)]
    fn get_val_name_value_var(&self, s_var: &str) -> (String, i32, bool, bool) {
        if s_var.is_empty() {
            return (String::new(), 0, false, false);
        }
        let mut s_name = String::new();
        if s_var.starts_with('<') && s_var.ends_with('>') {
            if let mir2_shared::hutil32::ArrestWrite::Value(v) =
                mir2_shared::hutil32::arrest_string_ex_ref(s_var, '<', '>').0
            {
                s_name = v;
            }
        }
        if mir2_shared::hutil32::compare_lstr_prefix(&s_name, "$STR(", 5) {
            if let mir2_shared::hutil32::ArrestWrite::Value(v) =
                mir2_shared::hutil32::arrest_string_ex_ref(&s_name, '(', ')').0
            {
                s_name = v;
            }
        }
        if let Some(rest) = s_name.strip_prefix('$') {
            s_name = rest.to_string();
        }
        let n01 = crate::engine::vars::get_val_name_no(&s_name);
        if n01 < 0 {
            return (String::new(), 0, false, false);
        }
        match n01 {
            0..=99 => {
                let n = self.player.global_val(n01 as usize);
                (n.to_string(), n, false, true)
            }
            1000..=1099 => {
                let n = self.player.globa_dy_mval((n01 - 1000) as usize);
                (n.to_string(), n, false, true)
            }
            1100..=1109 => {
                let n = self.player.mn_val((n01 - 1100) as usize);
                (n.to_string(), n, false, true)
            }
            1110..=1119 => {
                let n = self.player.mdy_val((n01 - 1110) as usize);
                (n.to_string(), n, false, true)
            }
            1200..=1299 => {
                let n = self.player.mnmval((n01 - 1200) as usize);
                (n.to_string(), n, false, true)
            }
            1300..=1399 => {
                let n = self.player.mn_integer((n01 - 1300) as usize);
                (n.to_string(), n, false, true)
            }
            2000..=2499 => {
                let s = self.player.global_a_val((n01 - 2000) as usize);
                let n = mir2_shared::hutil32::str_to_int(&s, 0);
                (s, n, true, true)
            }
            1400..=1499 => {
                let s = self.player.ms_string((n01 - 1400) as usize);
                let n = mir2_shared::hutil32::str_to_int(&s, 0);
                (s, n, true, true)
            }
            _ => (String::new(), 0, false, false),
        }
    }

    /// `ProcessingBase.GetDynamicValue`：`(sValue, nValue, found)`。
    fn get_dynamic_value_var(&self, s_var: &str) -> (String, i32, bool) {
        let (kind, name) = match self.dyn_var_parts(s_var) {
            Some(v) => v,
            None => return (String::new(), 0, false),
        };
        match self.player.dyn_var_get(kind, &name) {
            Some(crate::engine::DynVar::Integer(n)) => (n.to_string(), n, true),
            Some(crate::engine::DynVar::Str(s)) => {
                let n = mir2_shared::hutil32::str_to_int(&s, 0);
                (s, n, true)
            }
            None => (String::new(), 0, false),
        }
    }

    /// `ProcessingBase.SetValNameValue`（槽号区间同 `GetValNameValue`，照搬）。
    fn set_val_name_value_var(&mut self, s_var: &str, s_value: &str, n_value: i32) {
        if s_var.is_empty() {
            return;
        }
        let mut s_name = String::new();
        if s_var.starts_with('<') && s_var.ends_with('>') {
            if let mir2_shared::hutil32::ArrestWrite::Value(v) =
                mir2_shared::hutil32::arrest_string_ex_ref(s_var, '<', '>').0
            {
                s_name = v;
            }
        }
        if mir2_shared::hutil32::compare_lstr_prefix(&s_name, "$STR(", 5) {
            if let mir2_shared::hutil32::ArrestWrite::Value(v) =
                mir2_shared::hutil32::arrest_string_ex_ref(&s_name, '(', ')').0
            {
                s_name = v;
            }
        }
        if let Some(rest) = s_name.strip_prefix('$') {
            s_name = rest.to_string();
        }
        let n01 = crate::engine::vars::get_val_name_no(&s_name);
        if n01 < 0 {
            return;
        }
        match n01 {
            0..=499 => self.player.set_global_val(n01 as usize, n_value),
            1000..=1099 => self
                .player
                .set_globa_dy_mval((n01 - 1000) as usize, n_value),
            1100..=1109 => self.player.set_mn_val((n01 - 1100) as usize, n_value),
            1110..=1119 => self.player.set_mdy_val((n01 - 1110) as usize, n_value),
            1200..=1299 => self.player.set_mnmval((n01 - 1200) as usize, n_value),
            1300..=1399 => self.player.set_mn_integer((n01 - 1300) as usize, n_value),
            2000..=2499 => self
                .player
                .set_global_a_val((n01 - 2000) as usize, s_value.to_string()),
            1400..=1499 => self
                .player
                .set_ms_string((n01 - 1400) as usize, s_value.to_string()),
            _ => {}
        }
    }

    /// `ProcessingBase.SetDynamicValue`（类型匹配才写回）。
    fn set_dynamic_value_var(&mut self, s_var: &str, s_value: &str, n_value: i32) {
        let (kind, name) = match self.dyn_var_parts(s_var) {
            Some(v) => v,
            None => return,
        };
        match self.player.dyn_var_get(kind, &name) {
            Some(crate::engine::DynVar::Integer(_)) => {
                self.player
                    .dyn_var_set(kind, &name, crate::engine::DynVar::Integer(n_value));
            }
            Some(crate::engine::DynVar::Str(_)) => {
                self.player.dyn_var_set(
                    kind,
                    &name,
                    crate::engine::DynVar::Str(s_value.to_string()),
                );
            }
            None => {}
        }
    }

    /// `GetDynamicValue`/`SetDynamicValue` 共用的 `<$TYPE(name)>` 解析。
    fn dyn_var_parts(&self, s_var: &str) -> Option<(crate::engine::DynVarKind, String)> {
        let mut s_name = String::new();
        if s_var.starts_with('<') && s_var.ends_with('>') {
            if let mir2_shared::hutil32::ArrestWrite::Value(v) =
                mir2_shared::hutil32::arrest_string_ex_ref(s_var, '<', '>').0
            {
                s_name = v;
            }
        }
        let s_type = if mir2_shared::hutil32::compare_lstr_prefix(&s_name, "$HUMAN(", 7) {
            "HUMAN"
        } else if mir2_shared::hutil32::compare_lstr_prefix(&s_name, "$GUILD(", 7) {
            "GUILD"
        } else if mir2_shared::hutil32::compare_lstr_prefix(&s_name, "$GLOBAL(", 8) {
            "GLOBAL"
        } else {
            return None;
        };
        let name = match mir2_shared::hutil32::arrest_string_ex_ref(&s_name, '(', ')').0 {
            mir2_shared::hutil32::ArrestWrite::Value(v) => v,
            mir2_shared::hutil32::ArrestWrite::Unchanged => String::new(),
        };
        if name.is_empty() {
            return None;
        }
        let (kind, _) = self.dyn_var_resolve(s_type)?;
        Some((kind, name))
    }
}

/// `ProcessingBase.GetVarValue` 的返回（`sVar` / `sValue` / `nValue` + 属性分类）。
#[allow(dead_code)] // `n` 保留 C# `ref nValue` 出参语义（当前调用方只用 `var`/`value`/`attr`）
struct VarInfoRes {
    var: String,
    value: String,
    n: i32,
    attr: VarAttr,
}

/// `OpenMir2.Enums.VarAttr`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VarAttr {
    None,
    Const,
    FixStr,
    Dynamic,
}

/// 把 `&str` 提升为 `&'static str`（错误清单里用；名称来自生成表，生命周期本就是静态）。
fn leak_name(name: &str) -> &'static str {
    crate::handlers::CONDITION_HANDLERS
        .iter()
        .chain(crate::handlers::EXECUTION_HANDLERS.iter())
        .find(|(_, h)| *h == name)
        .map(|(_, h)| *h)
        .unwrap_or("(unknown)")
}
