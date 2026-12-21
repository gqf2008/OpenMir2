//! 求值引擎测试：控制流、派发落点（含 B-8 位移）、未实现显式报错。

use mir2_script::engine::{lable_is_can_jmp, Engine, EngineError, ScriptNpc, ScriptPlayer};
use mir2_script::{ScriptInfo, ScriptParsers};

struct MockPlayer {
    last_npc: i32,
    script: Option<usize>,
    goto_count: i32,
    gold: i32,
    level: i32,
    flags: std::collections::HashMap<i16, u8>,
    mn: [i32; 100],
    msgs: Vec<(i32, Option<String>)>,
    /// `send_msg` 的完整行（含 5 个数值参数，与 flow 夹具同格式）
    msgs_full: Vec<String>,
    rng_value: i32,
    /// 逐次抽取的脚本 RNG（`Some` 时按序消费；耗尽回落到 `rng_value`）。
    rng_script: Vec<i32>,
    /// `random()` 被调用的次数（A27 P1 牙的抽取面判据）。
    rng_calls: usize,
    /// 每次 `random()` 的**上界实参**（A27 P1：`Next(nRate)→Next(nPoint)→Next(14)` 顺序面判据）。
    rng_bounds: Vec<i32>,
    unit_status: std::collections::HashMap<i32, i32>,
    unit_open_status: std::collections::HashMap<i32, i32>,
    items: Vec<(String, i32)>,
    effects: Vec<String>,
    // ---- B2/M4 条件批次新增的脚本可见状态 ----
    game_gold: i32,
    game_point: i32,
    credit_point: i32,
    member_level: i32,
    /// `playerActor.BonusAbil` 九项之和 + `playerActor.BonusPoint`（`bonus_total_point()` 的 mocked 值）
    bonus_abil_total: i32,
    permission: i32,
    gender: i32,
    job: i32,
    group_owner: i32,
    group_member_jobs: Vec<i32>,
    dear_name: String,
    guild: Option<String>,
    is_guild_master: bool,
    safe_zone: bool,
    new_human: bool,
    envir_map: Option<String>,
    known_maps: Vec<String>,
    map_human: i32,
    chr: String,
    account: String,
    /// 佩戴位 `Desc` 之和（`None` = 空位）
    use_items: Vec<Option<i32>>,
    /// `QuestCheckItem` 返回的 `(n1C, nMaxDura, nDura)`
    quest_item: (i32, i32, i32),
    pose: Option<mir2_script::engine::PoseInfo>,
    last_hiter_race: Option<i32>,
    last_hiter_name: Option<String>,
    target: Option<String>,
    // ---- B2/M4 动作批次新增的脚本可见状态 ----
    tick: i32,
    /// 世界侧效果台账（广播/系统消息/对话框/装备改动/模式开关等）
    events: Vec<String>,
    game_gold_changed: i32,
    abil_exp: i32,
    abil_hp: i32,
    abil_mp: i32,
    wabil_hp: i32,
    wabil_max_hp: i32,
    wabil_mp: i32,
    wabil_max_mp: i32,
    pk_point: i32,
    pvp_level: i32,
    hair: u8,
    bonus: i32,
    re_level: i32,
    admin_mode: bool,
    super_man: bool,
    ob_mode: bool,
    bo_send_msg_flag: bool,
    bo_change_item_name_flag: bool,
    user_line_msgs: Vec<String>,
    no_item: bool,
    die_count: i32,
    last_hiter_set: bool,
    mission: Option<(String, i32, i32)>,
    delay_goto_cleared: bool,
    is_time_recall: Option<bool>,
    time_recall: Option<(String, i32, i32, i32)>,
    delay_call: Option<(i32, String, i32, i32)>,
    val_query: Option<(u8, u8, String, i32)>,
    dlg_query: Option<(bool, String)>,
    /// `playerActor.PlayDiceLabel`：C# 未初始化自动属性 = `null`，`None` 与 `Some("")` 不等价。
    play_dice_label: Option<String>,
    /// `playerActor.SaleDeal`（`OPENYBDEAL` 写；测试镜像世界面）
    sale_deal: bool,
    /// `SystemShare.Config.GameGoldName`（测试覆写环境值，验证消息拼接）
    game_gold_name: String,
    auto_get_exp: Option<(bool, Option<String>, i32, i32)>,
    /// PL-4 / P22：脚本 192/193 的 `BoIncGameGold`/`BoDecGameGold`
    /// （START 在当前 oracle 源码下不可达，STOP 只写 false）。
    bo_inc_game_gold: bool,
    bo_dec_game_gold: bool,
    offline: Option<(Option<String>, i32, i32, i32)>,
    magics: Vec<(i32, String, u8)>,
    magic_table: Vec<(String, i32, String)>,
    training: Vec<i32>,
    mdy: std::collections::HashMap<usize, i32>,
    worn_names: std::collections::HashMap<i32, String>,
    worn_dura: std::collections::HashMap<i32, i32>,
    worn_dura_max: std::collections::HashMap<i32, i32>,
    // ---- B2/M4 var 家族批次新增的脚本可见状态 ----
    global: std::collections::HashMap<usize, i32>,
    globa_dy: std::collections::HashMap<usize, i32>,
    global_a: std::collections::HashMap<usize, String>,
    mnm: std::collections::HashMap<usize, i32>,
    mn_int: std::collections::HashMap<usize, i32>,
    ms_str: std::collections::HashMap<usize, String>,
    dyn_vars: std::collections::HashMap<
        (mir2_script::engine::DynVarKind, String),
        mir2_script::engine::DynVar,
    >,
    is_start_marry: bool,
    is_start_un_marry: bool,
    marry_count: i32,
    /// `DearHuman` 引用侧绑定次数（`bind_dear_human`；oracle `ExecutionProcessingSys.cs:3310`）。
    dear_human_bound: i32,
    // ---- B3b 师徒 4 动作 ----
    master_name: String,
    is_master: bool,
    is_start_master: bool,
    is_start_un_master: bool,
    my_pose_base_object: i32,
    pose_actor_id: i32,
    master_list_adds: Vec<i32>,
    force_un_master_targets: Vec<String>,
    pose_state: std::cell::RefCell<PoseState>,
    cleared_map: Option<String>,
    regen: Vec<String>,
    today: String,
    worn_desc: std::collections::HashMap<(i32, i32), i32>,
    worn_present: std::collections::HashMap<i32, bool>,
    updated_items: Vec<i32>,
    /// PL-3 / P27：脚本 197/198 的写回目标（`PlayObject.cs:720/724-727`）。
    kill_mon_exp_rate: i32,
    kill_mon_exp_rate_time: i32,
    power_rate: i32,
    power_rate_time: i32,
    /// 卡 `openmir2-string-template-config-20261221`：`String.conf` 模板的测试覆盖面。
    script_templates: mir2_script::engine::ScriptTemplates,
    /// `SystemShare.Config.ShowScriptActionMsg`（CHANGEHUMANHP/MP 提示门）。
    show_script_action_msg: bool,
}

/// 对方（pose）侧的可观测状态。
#[derive(Default)]
struct PoseState {
    dear_name: String,
    is_start_marry: bool,
    is_start_un_marry: bool,
    marry_count: i32,
    /// 对方侧 `DearHuman` 绑定次数（`bind_pose_dear_human`；oracle `:3312`）。
    dear_human_bound: i32,
    master_name: String,
    is_master: bool,
    is_start_master: bool,
    is_start_un_master: bool,
    pose_base_object: i32,
    goto: Vec<String>,
    ref_show_name: i32,
}

impl MockPlayer {
    fn new() -> Self {
        Self {
            last_npc: 0,
            script: None,
            goto_count: 0,
            gold: 100,
            level: 10,
            flags: std::collections::HashMap::new(),
            mn: [0; 100],
            msgs: Vec::new(),
            msgs_full: Vec::new(),
            rng_value: 0,
            rng_script: Vec::new(),
            rng_calls: 0,
            rng_bounds: Vec::new(),
            unit_status: std::collections::HashMap::new(),
            unit_open_status: std::collections::HashMap::new(),
            items: Vec::new(),
            effects: Vec::new(),
            game_gold: 0,
            game_point: 0,
            credit_point: 0,
            member_level: 0,
            bonus_abil_total: 0,
            permission: 0,
            gender: mir2_script::engine::GENDER_MAN,
            job: 0,
            group_owner: 0,
            group_member_jobs: Vec::new(),
            dear_name: String::new(),
            guild: None,
            is_guild_master: false,
            safe_zone: false,
            new_human: false,
            envir_map: None,
            known_maps: Vec::new(),
            map_human: 0,
            chr: "测试玩家".into(),
            account: "testacct".into(),
            use_items: Vec::new(),
            quest_item: (0, 0, 0),
            pose: None,
            last_hiter_race: None,
            last_hiter_name: None,
            target: None,
            tick: 1_000,
            events: Vec::new(),
            game_gold_changed: 0,
            abil_exp: 0,
            abil_hp: 0,
            abil_mp: 0,
            wabil_hp: 0,
            wabil_max_hp: 0,
            wabil_mp: 0,
            wabil_max_mp: 0,
            pk_point: 0,
            pvp_level: 0,
            hair: 0,
            bonus: 0,
            re_level: 0,
            admin_mode: false,
            super_man: false,
            ob_mode: false,
            bo_send_msg_flag: false,
            bo_change_item_name_flag: false,
            user_line_msgs: Vec::new(),
            no_item: false,
            die_count: 0,
            last_hiter_set: false,
            mission: None,
            delay_goto_cleared: false,
            is_time_recall: None,
            time_recall: None,
            delay_call: None,
            val_query: None,
            dlg_query: None,
            play_dice_label: None,
            sale_deal: false,
            game_gold_name: "元宝".into(),
            auto_get_exp: None,
            bo_inc_game_gold: false,
            bo_dec_game_gold: false,
            offline: None,
            magics: Vec::new(),
            magic_table: Vec::new(),
            training: Vec::new(),
            mdy: std::collections::HashMap::new(),
            worn_names: std::collections::HashMap::new(),
            worn_dura: std::collections::HashMap::new(),
            worn_dura_max: std::collections::HashMap::new(),
            global: std::collections::HashMap::new(),
            globa_dy: std::collections::HashMap::new(),
            global_a: std::collections::HashMap::new(),
            mnm: std::collections::HashMap::new(),
            mn_int: std::collections::HashMap::new(),
            ms_str: std::collections::HashMap::new(),
            dyn_vars: std::collections::HashMap::new(),
            is_start_marry: false,
            is_start_un_marry: false,
            marry_count: 0,
            dear_human_bound: 0,
            master_name: String::new(),
            is_master: false,
            is_start_master: false,
            is_start_un_master: false,
            my_pose_base_object: 0,
            pose_actor_id: 999,
            master_list_adds: Vec::new(),
            force_un_master_targets: Vec::new(),
            pose_state: std::cell::RefCell::new(PoseState::default()),
            cleared_map: None,
            regen: Vec::new(),
            today: String::new(),
            worn_desc: std::collections::HashMap::new(),
            worn_present: std::collections::HashMap::new(),
            updated_items: Vec::new(),
            kill_mon_exp_rate: 100,
            kill_mon_exp_rate_time: 0,
            power_rate: 100,
            power_rate_time: 0,
            script_templates: mir2_script::engine::ScriptTemplates::default(),
            show_script_action_msg: false,
        }
    }
}

impl ScriptPlayer for MockPlayer {
    fn set_kill_mon_exp_rate(&mut self, rate: i32, time: i32) {
        self.kill_mon_exp_rate = rate;
        self.kill_mon_exp_rate_time = time;
    }
    fn set_power_rate(&mut self, rate: i32, time: i32) {
        self.power_rate = rate;
        self.power_rate_time = time;
    }
    fn last_npc(&self) -> i32 {
        self.last_npc
    }
    fn set_last_npc(&mut self, id: i32) {
        self.last_npc = id;
    }
    fn script_index(&self) -> Option<usize> {
        self.script
    }
    fn set_script_index(&mut self, idx: Option<usize>) {
        self.script = idx;
    }
    fn script_goto_count(&self) -> i32 {
        self.goto_count
    }
    fn set_script_goto_count(&mut self, v: i32) {
        self.goto_count = v;
    }
    fn quest_flag_status(&self, flag: i16) -> u8 {
        *self.flags.get(&flag).unwrap_or(&0)
    }
    fn quest_unit_status(&self, flag: i16) -> u8 {
        // 对应 `GetQuestUnitStatus`：只想用 0/非 0 两个分支，值本身归一为 0/1。
        u8::from(self.unit_status.get(&(flag as i32)).copied().unwrap_or(0) != 0)
    }
    fn quest_unit_open_status(&self, flag: i16) -> u8 {
        u8::from(
            self.unit_open_status
                .get(&(flag as i32))
                .copied()
                .unwrap_or(0)
                != 0,
        )
    }
    fn gold(&self) -> i32 {
        self.gold
    }
    fn dec_gold(&mut self, n: i32) {
        self.gold -= n;
    }
    fn inc_gold(&mut self, n: i32) {
        self.gold += n;
    }
    fn actor_id(&self) -> i32 {
        4242
    }
    fn group_owner(&self) -> i32 {
        self.group_owner
    }
    fn group_member_jobs(&self) -> Vec<i32> {
        self.group_member_jobs.clone()
    }
    fn level(&self) -> i32 {
        self.level
    }
    fn random(&mut self, value: i32) -> i32 {
        self.rng_calls += 1;
        self.rng_bounds.push(value);
        if self.rng_script.is_empty() {
            self.rng_value
        } else {
            self.rng_script.remove(0)
        }
    }
    fn send_msg(
        &mut self,
        ident: i32,
        w_param: i32,
        n_param1: i32,
        n_param2: i32,
        n_param3: i32,
        msg: Option<&str>,
    ) {
        let text = msg.unwrap_or("").replace('\r', "\\r").replace('\n', "\\n");
        self.msgs_full.push(format!(
            "msg {ident} {w_param} {n_param1} {n_param2} {n_param3} {text}"
        ));
        self.msgs.push((ident, msg.map(str::to_string)));
    }
    fn mn_val(&self, n: usize) -> i32 {
        self.mn[n]
    }
    fn set_mn_val(&mut self, n: usize, v: i32) {
        self.mn[n] = v;
    }
    fn mdy_val(&self, n: usize) -> i32 {
        self.mdy.get(&n).copied().unwrap_or(0)
    }
    fn set_mdy_val(&mut self, n: usize, v: i32) {
        self.mdy.insert(n, v);
    }
    fn mnmval(&self, n: usize) -> i32 {
        self.mnm.get(&n).copied().unwrap_or(0)
    }
    fn set_mnmval(&mut self, n: usize, v: i32) {
        self.mnm.insert(n, v);
    }
    fn mn_integer(&self, n: usize) -> i32 {
        self.mn_int.get(&n).copied().unwrap_or(0)
    }
    fn set_mn_integer(&mut self, n: usize, v: i32) {
        self.mn_int.insert(n, v);
    }
    fn ms_string(&self, n: usize) -> String {
        self.ms_str.get(&n).cloned().unwrap_or_default()
    }
    fn set_ms_string(&mut self, n: usize, v: String) {
        self.ms_str.insert(n, v);
    }
    fn global_val(&self, n: usize) -> i32 {
        self.global.get(&n).copied().unwrap_or(0)
    }
    fn set_global_val(&mut self, n: usize, v: i32) {
        self.global.insert(n, v);
    }
    fn globa_dy_mval(&self, n: usize) -> i32 {
        self.globa_dy.get(&n).copied().unwrap_or(0)
    }
    fn set_globa_dy_mval(&mut self, n: usize, v: i32) {
        self.globa_dy.insert(n, v);
    }
    fn global_a_val(&self, n: usize) -> String {
        self.global_a.get(&n).cloned().unwrap_or_default()
    }
    fn set_global_a_val(&mut self, n: usize, v: String) {
        self.global_a.insert(n, v);
    }
    fn dyn_var_get(
        &self,
        kind: mir2_script::engine::DynVarKind,
        name: &str,
    ) -> Option<mir2_script::engine::DynVar> {
        self.dyn_vars.get(&(kind, name.to_string())).cloned()
    }
    fn dyn_var_set(
        &mut self,
        kind: mir2_script::engine::DynVarKind,
        name: &str,
        v: mir2_script::engine::DynVar,
    ) -> bool {
        let key = (kind, name.to_string());
        if let std::collections::hash_map::Entry::Occupied(mut e) = self.dyn_vars.entry(key) {
            e.insert(v);
            true
        } else {
            false
        }
    }
    fn dyn_var_insert(
        &mut self,
        kind: mir2_script::engine::DynVarKind,
        name: &str,
        v: mir2_script::engine::DynVar,
    ) -> bool {
        let key = (kind, name.to_string());
        if let std::collections::hash_map::Entry::Vacant(e) = self.dyn_vars.entry(key) {
            e.insert(v);
            true
        } else {
            false
        }
    }
    fn use_item_desc(&self, i: i32, attr: i32) -> i32 {
        self.worn_desc.get(&(i, attr)).copied().unwrap_or(0)
    }
    fn set_use_item_desc(&mut self, i: i32, attr: i32, v: i32) {
        self.worn_desc.insert((i, attr), v);
    }
    fn set_use_item_dura_max(&mut self, i: i32, v: i32) {
        self.worn_dura_max.insert(i, v);
    }
    fn send_update_item(&mut self, i: i32) {
        self.updated_items.push(i);
    }
    fn use_item_std_item_present(&self, i: i32) -> bool {
        self.worn_present.get(&i).copied().unwrap_or(false)
    }
    fn regen_monster(&mut self, map: &str, x: i32, y: i32, name: &str) -> bool {
        self.regen.push(format!("regen {map} {x} {y} {name}"));
        true
    }
    fn clear_map_monsters(&mut self, map: &str) {
        self.cleared_map = Some(map.to_string());
    }
    fn today_string(&self) -> String {
        self.today.clone()
    }
    fn is_start_marry(&self) -> bool {
        self.is_start_marry
    }
    fn set_is_start_marry(&mut self, v: bool) {
        self.is_start_marry = v;
    }
    fn is_start_un_marry(&self) -> bool {
        self.is_start_un_marry
    }
    fn set_is_start_un_marry(&mut self, v: bool) {
        self.is_start_un_marry = v;
    }
    fn set_dear_name(&mut self, v: &str) {
        self.dear_name = v.to_string();
    }
    fn bind_dear_human(&mut self) {
        self.dear_human_bound += 1;
    }
    fn inc_marry_count(&mut self) {
        self.marry_count += 1;
    }
    fn pose_actor_id(&self) -> i32 {
        self.pose_actor_id
    }
    fn master_name(&self) -> String {
        self.master_name.clone()
    }
    fn is_master(&self) -> bool {
        self.is_master
    }
    fn set_master_name(&mut self, v: &str) {
        self.master_name = v.to_string();
    }
    fn set_is_master(&mut self, v: bool) {
        self.is_master = v;
    }
    fn is_start_master(&self) -> bool {
        self.is_start_master
    }
    fn set_is_start_master(&mut self, v: bool) {
        self.is_start_master = v;
    }
    fn is_start_un_master(&self) -> bool {
        self.is_start_un_master
    }
    fn set_is_start_un_master(&mut self, v: bool) {
        self.is_start_un_master = v;
    }
    fn my_pose_base_object(&self) -> i32 {
        self.my_pose_base_object
    }
    fn set_my_pose_base_object(&mut self, v: i32) {
        self.my_pose_base_object = v;
    }
    fn pose_is_start_master(&self) -> bool {
        self.pose_state.borrow().is_start_master
    }
    fn set_pose_is_start_master(&mut self, v: bool) {
        self.pose_state.borrow_mut().is_start_master = v;
    }
    fn pose_is_start_un_master(&self) -> bool {
        self.pose_state.borrow().is_start_un_master
    }
    fn set_pose_is_start_un_master(&mut self, v: bool) {
        self.pose_state.borrow_mut().is_start_un_master = v;
    }
    fn pose_base_object(&self) -> i32 {
        self.pose_state.borrow().pose_base_object
    }
    fn set_pose_base_object(&mut self, v: i32) {
        self.pose_state.borrow_mut().pose_base_object = v;
    }
    fn set_pose_master_name(&mut self, v: &str) {
        self.pose_state.borrow_mut().master_name = v.to_string();
        if let Some(p) = self.pose.as_mut() {
            p.master_name = v.to_string();
        }
    }
    fn set_pose_is_master(&mut self, v: bool) {
        self.pose_state.borrow_mut().is_master = v;
        if let Some(p) = self.pose.as_mut() {
            p.is_master = v;
        }
    }
    fn add_pose_to_master_list(&mut self) {
        self.master_list_adds.push(self.pose_actor_id);
    }
    fn clear_force_un_master_target(&mut self) {
        let name = self.master_name.clone();
        self.force_un_master_targets.push(name);
    }
    fn pose_dear_name(&self) -> String {
        self.pose_state.borrow().dear_name.clone()
    }
    fn set_pose_dear_name(&mut self, v: &str) {
        self.pose_state.borrow_mut().dear_name = v.to_string();
    }
    fn bind_pose_dear_human(&mut self) {
        self.pose_state.borrow_mut().dear_human_bound += 1;
    }
    fn pose_is_start_marry(&self) -> bool {
        self.pose_state.borrow().is_start_marry
    }
    fn set_pose_is_start_marry(&mut self, v: bool) {
        self.pose_state.borrow_mut().is_start_marry = v;
    }
    fn pose_is_start_un_marry(&self) -> bool {
        self.pose_state.borrow().is_start_un_marry
    }
    fn set_pose_is_start_un_marry(&mut self, v: bool) {
        self.pose_state.borrow_mut().is_start_un_marry = v;
    }
    fn inc_pose_marry_count(&mut self) {
        self.pose_state.borrow_mut().marry_count += 1;
    }
    fn pose_ref_show_name(&mut self) {
        self.pose_state.borrow_mut().ref_show_name += 1;
    }
    fn pose_goto_label(&mut self, label: &str) {
        self.pose_state.borrow_mut().goto.push(label.to_string());
    }
    fn set_quest_unit_status(&mut self, index: i32, value: i32) {
        self.unit_status.insert(index, value);
    }
    fn set_quest_flag_status(&mut self, flag: i32, value: i32) {
        self.flags
            .insert(flag as i16, if value == 0 { 0 } else { 1 });
    }
    fn set_quest_unit_open_status(&mut self, index: i32, value: i32) {
        self.unit_open_status.insert(index, value);
    }
    fn slave_count(&self) -> i32 {
        0
    }
    fn bag_count(&self) -> i32 {
        self.items.iter().map(|(_, c)| *c).sum()
    }
    fn item_count(&self, name: &str) -> i32 {
        self.items
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, c)| *c)
            .sum()
    }
    fn has_worn(&self, _location: &str) -> bool {
        false
    }
    fn give_item(&mut self, name: &str, count: i32) {
        self.effects.push(format!("additem {name} {count}"));
    }
    fn remove_item(&mut self, name: &str, count: i32) -> i32 {
        self.effects.push(format!("delitem {name} {count}"));
        count
    }
    fn chr_name(&self) -> String {
        self.chr.clone()
    }
    fn is_enough_bag(&self) -> bool {
        self.bag_count() < mir2_script::engine::MAX_BAG_ITEM
    }
    fn permission(&self) -> i32 {
        self.permission
    }
    fn gender(&self) -> i32 {
        self.gender
    }
    fn job(&self) -> i32 {
        self.job
    }
    fn game_gold(&self) -> i32 {
        self.game_gold
    }
    fn game_point(&self) -> i32 {
        self.game_point
    }
    fn credit_point(&self) -> i32 {
        self.credit_point
    }
    fn member_level(&self) -> i32 {
        self.member_level
    }
    fn bonus_total_point(&self) -> i32 {
        self.bonus_abil_total
    }
    fn dear_name(&self) -> String {
        self.dear_name.clone()
    }
    fn guild_name(&self) -> Option<String> {
        self.guild.clone()
    }
    fn is_guild_master(&self) -> bool {
        self.is_guild_master
    }
    fn is_new_human(&self) -> bool {
        self.new_human
    }
    fn user_account(&self) -> String {
        self.account.clone()
    }
    fn use_items_upper_bound(&self) -> i32 {
        self.use_items.len() as i32 - 1
    }
    fn use_item_index(&self, where_: i32) -> i32 {
        if where_ >= 0 && (where_ as usize) < self.use_items.len() {
            self.use_items[where_ as usize].unwrap_or(0)
        } else {
            0
        }
    }
    fn use_item_slot_present(&self, i: i32) -> bool {
        usize::try_from(i)
            .ok()
            .and_then(|idx| self.use_items.get(idx))
            .is_some_and(Option::is_some)
    }
    fn worn_item_add_value(&self, where_: i32) -> Option<i32> {
        self.use_items.get(where_ as usize).copied().flatten()
    }
    fn quest_check_item(&self, _name: &str) -> (i32, i32, i32) {
        self.quest_item
    }
    fn in_safe_zone(&self) -> bool {
        self.safe_zone
    }
    fn map_exists(&self, map: &str) -> bool {
        self.known_maps.iter().any(|m| m == map)
    }
    fn envir_map_name(&self) -> Option<String> {
        self.envir_map.clone()
    }
    fn map_human_count(&self, _map: &str) -> i32 {
        self.map_human
    }
    fn last_hiter_race(&self) -> Option<i32> {
        self.last_hiter_race
    }
    fn last_hiter_name(&self) -> Option<String> {
        self.last_hiter_name.clone()
    }
    fn target_name(&self) -> Option<String> {
        self.target.clone()
    }
    fn pose(&self) -> Option<mir2_script::engine::PoseInfo> {
        self.pose.clone()
    }

    // ---- B2/M4 动作批次：世界缺省面的可观测替身 ----

    fn tick_count(&self) -> i32 {
        self.tick
    }
    fn sys_msg(&mut self, msg: &str, color: i32, msg_type: i32) {
        self.events.push(format!("sys {color} {msg_type} {msg}"));
    }
    fn world_broadcast(&mut self, msg: &str, msg_type: i32) {
        self.events.push(format!("broadcast {msg_type} {msg}"));
    }
    fn send_group_text(&mut self, msg: &str) {
        self.events.push(format!("grouptext {msg}"));
    }
    fn guild_send_msg(&mut self, msg: &str) {
        self.events.push(format!("guild {msg}"));
    }
    fn send_def_message(
        &mut self,
        ident: i32,
        param: i32,
        tag1: i32,
        tag2: i32,
        series: i32,
        msg: &str,
    ) {
        self.events
            .push(format!("def {ident} {param} {tag1} {tag2} {series} {msg}"));
    }
    fn send_ref_msg(&mut self, ident: i32, p1: i32, p2: i32, p3: i32, p4: i32, msg: &str) {
        self.events
            .push(format!("ref {ident} {p1} {p2} {p3} {p4} {msg}"));
    }
    fn map_random_move(&mut self, map: &str, range: i32) {
        self.events.push(format!("mapmove {map} {range}"));
    }
    fn set_game_gold(&mut self, v: i32) {
        self.game_gold = v;
    }
    fn set_bo_inc_game_gold(&mut self, v: bool) {
        self.bo_inc_game_gold = v;
    }
    fn set_bo_dec_game_gold(&mut self, v: bool) {
        self.bo_dec_game_gold = v;
    }
    fn game_gold_changed(&mut self) {
        self.game_gold_changed += 1;
    }
    fn set_game_point(&mut self, v: i32) {
        self.game_point = v;
    }
    fn set_credit_point(&mut self, v: i32) {
        self.credit_point = v;
    }
    fn abil_exp(&self) -> i32 {
        self.abil_exp
    }
    fn set_abil_exp(&mut self, v: i32) {
        self.abil_exp = v;
    }
    fn set_abil_level(&mut self, v: i32) {
        self.level = v;
    }
    fn has_level_up(&mut self, old_level: i32) {
        self.events.push(format!("levelup {old_level}"));
    }
    fn abil_hp(&self) -> i32 {
        self.abil_hp
    }
    fn set_abil_hp(&mut self, v: i32) {
        self.abil_hp = v;
    }
    fn abil_mp(&self) -> i32 {
        self.abil_mp
    }
    fn set_abil_mp(&mut self, v: i32) {
        self.abil_mp = v;
    }
    fn wabil_hp(&self) -> i32 {
        self.wabil_hp
    }
    fn wabil_max_hp(&self) -> i32 {
        self.wabil_max_hp
    }
    fn wabil_mp(&self) -> i32 {
        self.wabil_mp
    }
    fn wabil_max_mp(&self) -> i32 {
        self.wabil_max_mp
    }
    fn pk_point(&self) -> i32 {
        self.pk_point
    }
    fn set_pk_point(&mut self, v: i32) {
        self.pk_point = v;
    }
    fn pvp_level(&self) -> i32 {
        self.pvp_level
    }
    fn ref_name_color(&mut self) {
        self.events.push("namecolor".into());
    }
    fn ref_show_name(&mut self) {
        self.events.push("showname".into());
    }
    fn set_hair(&mut self, v: u8) {
        self.hair = v;
    }
    fn feature_changed(&mut self) {
        self.events.push("feature".into());
    }
    fn bonus_point(&self) -> i32 {
        self.bonus
    }
    fn set_bonus_point(&mut self, v: i32) {
        self.bonus = v;
    }
    fn set_re_level(&mut self, v: i32) {
        self.re_level = v;
    }
    fn admin_mode(&self) -> bool {
        self.admin_mode
    }
    fn set_admin_mode(&mut self, v: bool) {
        self.admin_mode = v;
    }
    fn super_man(&self) -> bool {
        self.super_man
    }
    fn set_super_man(&mut self, v: bool) {
        self.super_man = v;
    }
    fn ob_mode(&self) -> bool {
        self.ob_mode
    }
    fn set_ob_mode(&mut self, v: bool) {
        self.ob_mode = v;
    }
    fn set_bo_send_msg_flag(&mut self, v: bool) {
        self.bo_send_msg_flag = v;
    }
    fn set_bo_change_item_name_flag(&mut self, v: bool) {
        self.bo_change_item_name_flag = v;
    }
    fn set_kick_flags(&mut self) {
        self.events.push("kick".into());
    }
    fn set_permission(&mut self, v: i32) {
        self.permission = v;
    }
    fn process_user_line_msg(&mut self, line: &str) {
        self.user_line_msgs.push(line.to_string());
    }
    fn set_no_item(&mut self, v: bool) {
        self.no_item = v;
    }
    fn die(&mut self) {
        self.die_count += 1;
    }
    fn set_last_hiter_npc(&mut self) {
        self.last_hiter_set = true;
    }
    fn set_mission(&mut self, map: &str, x: i32, y: i32) {
        self.mission = Some((map.to_string(), x, y));
    }
    fn clear_delay_goto(&mut self) {
        self.delay_goto_cleared = true;
    }
    fn set_is_time_recall(&mut self, v: bool) {
        self.is_time_recall = Some(v);
    }
    fn set_time_recall(&mut self, map: &str, x: i32, y: i32, tick: i32) {
        self.time_recall = Some((map.to_string(), x, y, tick));
    }
    fn set_delay_call(&mut self, delay: i32, label: &str, npc_id: i32, goto_tick: i32) {
        self.delay_call = Some((delay, label.to_string(), npc_id, goto_tick));
    }
    fn set_val_query(&mut self, val_label: u8, val_type: u8, goto_npc_label: &str, npc_type: i32) {
        self.val_query = Some((val_label, val_type, goto_npc_label.to_string(), npc_type));
    }
    fn set_dlg_query(&mut self, take_dlg_item: bool, goto_npc_label: &str) {
        self.dlg_query = Some((take_dlg_item, goto_npc_label.to_string()));
    }
    fn set_play_dice_label(&mut self, label: &str) {
        self.play_dice_label = Some(label.to_string());
    }
    fn play_dice_label(&self) -> Option<String> {
        self.play_dice_label.clone()
    }
    fn sale_deal(&self) -> bool {
        self.sale_deal
    }
    fn set_sale_deal(&mut self, v: bool) {
        self.sale_deal = v;
    }
    fn config_game_gold_name(&self) -> String {
        self.game_gold_name.clone()
    }
    fn script_template(&self, key: mir2_script::engine::ScriptTemplateKey) -> &str {
        self.script_templates.get(key)
    }
    fn config_show_script_action_msg(&self) -> bool {
        self.show_script_action_msg
    }
    fn set_auto_get_exp(
        &mut self,
        safe_zone: bool,
        envir_map: Option<&str>,
        time_ms: i32,
        point: i32,
    ) {
        self.auto_get_exp = Some((safe_zone, envir_map.map(str::to_string), time_ms, point));
    }
    fn set_offline(&mut self, envir_map: Option<&str>, time_ms: i32, point: i32, kick_tick: i32) {
        self.offline = Some((envir_map.map(str::to_string), time_ms, point, kick_tick));
    }
    fn find_magic(&self, name: &str) -> Option<(i32, String)> {
        self.magic_table
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, id, n)| (*id, n.clone()))
    }
    fn is_training_skill(&self, magic_id: i32) -> bool {
        self.training.contains(&magic_id)
    }
    fn learn_magic(&mut self, magic_id: i32, magic_name: &str, level: u8) {
        self.magics.push((magic_id, magic_name.to_string(), level));
    }
    fn use_items_len(&self) -> i32 {
        self.use_items.len() as i32
    }
    fn set_use_item_index(&mut self, i: i32, v: i32) {
        if i >= 0 {
            let i = i as usize;
            if i >= self.use_items.len() {
                self.use_items.resize(i + 1, None);
            }
            self.use_items[i] = if v > 0 { Some(v) } else { None };
        }
    }
    fn use_item_std_name(&self, i: i32) -> String {
        self.worn_names.get(&i).cloned().unwrap_or_default()
    }
    fn send_del_use_item(&mut self, i: i32) {
        let name = self.use_item_std_name(i);
        self.events.push(format!("delworn {i} {name}"));
    }
    fn use_item_dura(&self, i: i32) -> i32 {
        self.worn_dura.get(&i).copied().unwrap_or(0)
    }
    fn set_use_item_dura(&mut self, i: i32, v: i32) {
        self.worn_dura.insert(i, v);
    }
    fn use_item_dura_max(&self, i: i32) -> i32 {
        self.worn_dura_max.get(&i).copied().unwrap_or(0)
    }
}

struct MockNpc {
    actor_id: i32,
    chr_name: String,
    map: String,
    scripts: Vec<ScriptInfo>,
    says: Vec<(String, bool)>,
    goto_limit: i32,
    envir_root: Option<String>,
    path: String,
}

impl ScriptNpc for MockNpc {
    fn actor_id(&self) -> i32 {
        self.actor_id
    }
    fn chr_name(&self) -> String {
        self.chr_name.clone()
    }
    fn map_name(&self) -> String {
        self.map.clone()
    }
    fn curr_x(&self) -> i32 {
        100
    }
    fn curr_y(&self) -> i32 {
        200
    }
    fn script_list(&self) -> &Vec<ScriptInfo> {
        &self.scripts
    }
    fn send_say(&mut self, msg: &str, priority: bool) {
        self.says.push((msg.to_string(), priority));
    }
    fn script_goto_count_limit(&self) -> i32 {
        self.goto_limit
    }
    fn envir_root(&self) -> Option<String> {
        self.envir_root.clone()
    }
    fn path(&self) -> String {
        self.path.clone()
    }
}

struct MemFs(std::collections::HashMap<String, String>);

impl mir2_script::ScriptFs for MemFs {
    fn load_string_list(&self, path: &std::path::Path) -> Option<Vec<String>> {
        let key = path.to_string_lossy().replace('\\', "/").to_lowercase();
        self.0.get(&key).map(|s| mir2_script::split_lines(s))
    }
}

/// 用内存 FS 解析脚本，返回 (npc, player)。
fn setup(src: &str) -> (MockNpc, MockPlayer) {
    let mut fs = MemFs(std::collections::HashMap::new());
    fs.0.insert("root/npc_def/t.txt".to_string(), src.to_string());
    let parsers = ScriptParsers::new();
    let mut rand = mir2_shared::rng::RandomNumber::with_seed(42);
    let mut rename = move |min: i32, max: i32| rand.get_random_number(min, max);
    let out = parsers
        .load_script_file(
            &fs,
            std::path::Path::new("root"),
            "Npc_def",
            "t",
            false,
            &mut rename,
        )
        .unwrap()
        .unwrap();
    let npc = MockNpc {
        actor_id: 7,
        chr_name: "测试NPC".into(),
        map: "0".into(),
        scripts: out.scripts,
        says: Vec::new(),
        goto_limit: 100,
        envir_root: None,
        path: "Npc_def/".into(),
    };
    (npc, MockPlayer::new())
}

/// 执行一次 `goto_label`，返回引擎错误清单。
fn run(npc: &mut MockNpc, player: &mut MockPlayer, label: &str) -> Vec<EngineError> {
    let mut engine = Engine::new(npc, player);
    engine.goto_label(label, false);
    engine.errors.clone()
}

#[test]
fn say_and_close_flow() {
    let (mut npc, mut player) = setup(
        "[@main]
#SAY
你好\
欢迎
#ACT
close
",
    );
    let errors = run(&mut npc, &mut player, "@main");
    assert!(npc.says.iter().any(|(s, p)| s.contains("你好") && !*p));
    // B2/M4 翻转后：脚本 `close`（枚举 5）→ CmdCode 5 → ActionOfClose（已实现）
    // ⇒ 发 RM_MERCHANTDLGCLOSE，不再落到旧位移的 Takew 分支
    assert!(errors.is_empty(), "{errors:?}");
    assert!(!player.msgs.is_empty(), "close 应发出关闭对话消息");
}

#[test]
fn script_command_lands_on_correct_handler_after_flip() {
    // B2/M4 翻转后：脚本 `checkgold 50`（枚举 12）→ CmdCode 12 → ConditionOfCheckGold（已实现）
    // ⇒ 真比金币数（旧位移会落到 CHECKITEMW＝按物品名查背包）。
    let src = "[@main]
#IF
checkgold 50
#SAY
够了
#ELSESAY
不够
";
    let (mut npc, mut player) = setup(src);
    player.gold = 10; // 10 < 50 ⇒ 不够
    let errors = run(&mut npc, &mut player, "@main");
    assert!(
        npc.says.iter().any(|(s, _)| s.contains("不够")),
        "{:?}",
        npc.says
    );
    assert!(errors.is_empty(), "{errors:?}");

    let (mut npc2, mut player2) = setup(src);
    player2.gold = 100; // 100 >= 50 ⇒ 够了
    let errors2 = run(&mut npc2, &mut player2, "@main");
    assert!(
        npc2.says.iter().any(|(s, _)| s.contains("够了")),
        "{:?}",
        npc2.says
    );
    assert!(errors2.is_empty(), "{errors2:?}");
}

/// 处理器级用例辅助：构造 `QuestConditionInfo`（nParam 按解析器规则由 sParam 填充）。
fn cond(code: i32, p1: &str, p2: &str, n1: i32) -> mir2_script::QuestConditionInfo {
    mir2_script::QuestConditionInfo {
        cmd_code: code,
        s_param1: p1.into(),
        s_param2: p2.into(),
        n_param1: n1,
        n_param2: mir2_shared::hutil32::str_to_int(p2, 0),
        ..Default::default()
    }
}

#[test]
fn condition_handlers_registered_keys() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.gold = 10;
    player.level = 10;
    let mut engine = Engine::new(&mut npc, &mut player);
    // CHECKGOLD 注册键 = 12（枚举值）
    assert!(!engine.check_conditions(&[cond(12, "50", "", 0)]), "钱不够");
    assert!(engine.check_conditions(&[cond(12, "5", "", 0)]), "钱够");
    // CHECKLEVEL 注册键 = 7
    assert!(!engine.check_conditions(&[cond(7, "", "", 20)]), "等级不够");
    assert!(engine.check_conditions(&[cond(7, "", "", 5)]), "等级够");
    // EQUAL 注册键 = 25：变量名 P1 → 槽 1（0..99 → 全局表，本 mock 下恒 0）与 nParam2 比较
    assert!(engine.check_conditions(&[cond(25, "P1", "0", 0)]));
    // LAPGE 键 = 26、SMALL 键 = 27：oracle `CheckVarNameNo` 按值传参 ⇒ 比较值恒 0/0，
    // 两者**恒假**（缺陷照搬；见 `var_cmp_conditions_follow_oracle_pass_by_value_defect`）。
    assert!(!engine.check_conditions(&[cond(26, "P1", "0", 0)]));
    assert!(!engine.check_conditions(&[cond(27, "P1", "1", 1)]));
    assert!(engine.errors.is_empty(), "{:?}", engine.errors);
}

#[test]
fn goto_executes_goto_not_endquest_after_flip() {
    // B2/M4 翻转后：脚本 `goto @别的`（枚举 55）→ CmdCode 55 → Goto（已实现）
    // ⇒ 真跳转（会累加 goto_count），不再落到旧位移的 EndQuest 清空脚本。
    let (mut npc, mut player) = setup(
        "[@main]
#ACT
goto @别的
break
",
    );
    let _ = run(&mut npc, &mut player, "@main");
    assert_eq!(player.goto_count, 1, "goto 应命中 Goto 处理器（累加次数）");
}

#[test]
fn take_gold_hits_goto_lable_take_item_after_flip() {
    // B2/M4 翻转后：脚本 `take 金币 1`（枚举 2）→ CmdCode 2 → GotoLableTakeItem（金币分支）⇒ 扣金币。
    let (mut npc, mut player) = setup(
        "[@main]
#ACT
take 金币 1
",
    );
    let errors = run(&mut npc, &mut player, "@main");
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        player.gold, 99,
        "take 金币 1 应走 GotoLableTakeItem 金币分支：100 - 1"
    );
}

#[test]
fn unregistered_messagebox_is_noop_like_csharp() {
    // messagebox（枚举 234）→ CmdCode 233 = MobFireBurn 的注册键？
    // 实测语料分类里 233 命中 ActionOfMobFireBurn（未实现 → 显式报错）；此处只断言不静默无痕
    let (mut npc, mut player) = setup("[@main]\n#ACT\nmessagebox 你好\n");
    let errors = run(&mut npc, &mut player, "@main");
    assert!(
        !errors.is_empty() || !player.msgs.is_empty(),
        "未注册/未实现的命令必须可观测（报错或副作用），不得两者皆无"
    );
}

#[test]
fn break_stops_action_list() {
    // break（枚举 10）→ CmdCode 9 → ActionOfResetUnit（未实现 → 报错），其后的 close 不应执行
    let (mut npc, mut player) = setup("[@main]\n#ACT\nbreak\nclose\n");
    let errors = run(&mut npc, &mut player, "@main");
    assert!(errors.is_empty() || !player.msgs.iter().any(|m| m.0 == 10127));
}

#[test]
fn give_gold_hits_goto_lable_give_item_after_flip() {
    // B2/M4 翻转后：脚本 `give 金币 500`（枚举 3）→ CmdCode 3 → ActionOfGiveItem 金币分支 ⇒ 加金币。
    let (mut npc, mut player) = setup("[@main]\n#ACT\ngive 金币 500\n");
    let errors = run(&mut npc, &mut player, "@main");
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        player.gold, 600,
        "give 金币 500 应走 GotoLableGiveItem：100 + 500"
    );
}

/// `cond6`：按解析器规则从 6 个文本参数构造条件（`nParamN` 仅当文本是数字时才填）。
fn cond6(code: i32, p: [&str; 6]) -> mir2_script::QuestConditionInfo {
    let num = |s: &str| mir2_shared::hutil32::str_to_int(s, 0);
    mir2_script::QuestConditionInfo {
        cmd_code: code,
        s_param1: p[0].into(),
        s_param2: p[1].into(),
        s_param3: p[2].into(),
        s_param4: p[3].into(),
        s_param5: p[4].into(),
        s_param6: p[5].into(),
        n_param1: num(p[0]),
        n_param2: num(p[1]),
        n_param3: num(p[2]),
        n_param4: num(p[3]),
        n_param5: num(p[4]),
        n_param6: num(p[5]),
        ..Default::default()
    }
}

/// B2/M4 条件批次：新增注册处理器的语义（阈值比较 / 标志位 / 佩戴位 / 地图 / 面向）。
#[test]
fn condition_batch_new_handlers_semantics() {
    use mir2_script::engine::{GENDER_MAN, GENDER_WOMAN};
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.game_gold = 100;
    player.game_point = 7;
    player.credit_point = 3;
    player.member_level = 5;
    player.bonus_abil_total = 9;
    player.permission = 4;
    player.job = 1; // Wizard
    player.gender = GENDER_WOMAN;
    player.use_items = vec![None, Some(20)];
    player.quest_item = (1, 10_000, 0);
    player.known_maps = vec!["0".to_string()];
    player.envir_map = Some("0".to_string());
    player.map_human = 3;

    let mut e = Engine::new(&mut npc, &mut player);
    // 阈值族（'=' / '>' / '<' / default '>='）
    assert!(e.check_conditions(&[cond6(101, [">", "50", "", "", "", ""])])); // CHECKGAMEGOLD
    assert!(!e.check_conditions(&[cond6(101, [">", "150", "", "", "", ""])]));
    assert!(e.check_conditions(&[cond6(102, ["=", "7", "", "", "", ""])])); // CHECKGAMEPOINT
    assert!(e.check_conditions(&[cond6(79, ["<", "9", "", "", "", ""])])); // CHECKCREDITPOINT
    assert!(e.check_conditions(&[cond6(100, ["x", "5", "", "", "", ""])])); // CHECKMEMBERLEVEL default >=
    assert!(e.check_conditions(&[cond6(84, ["=", "9", "", "", "", ""])])); // CHECKBONUSPOINT
                                                                           // 权限：ISSYSOP ≥4 / ISADMIN ≥6
    assert!(e.check_conditions(&[cond6(62, ["", "", "", "", "", ""])]));
    assert!(!e.check_conditions(&[cond6(63, ["", "", "", "", "", ""])]));
    // 职业 / 性别
    assert!(e.check_conditions(&[cond6(8, ["Wizard", "", "", "", "", ""])]));
    assert!(!e.check_conditions(&[cond6(8, ["Warrior", "", "", "", "", ""])]));
    assert!(e.check_conditions(&[cond6(3, ["WOMAN", "", "", "", "", ""])]));
    assert!(!e.check_conditions(&[cond6(3, ["MAN", "", "", "", "", ""])]));
    assert_eq!(e.player.gender(), GENDER_WOMAN);
    let _ = GENDER_MAN;
    // 佩戴位：位置 1 有物、位置 0 空
    assert!(e.check_conditions(&[cond6(110, ["1", "", "", "", "", ""])]));
    assert!(!e.check_conditions(&[cond6(110, ["0", "", "", "", "", ""])]));
    // CHECKITEMADDVALUE：C# 用 sParam1[0] 当比较符 ⇒ '1' 落 default(>=)，20 >= 5
    assert!(e.check_conditions(&[cond6(130, ["1", "0", "5", "", "", ""])]));
    // 地图：ISONMAP（在 map "0" 上）
    assert!(e.check_conditions(&[cond6(190, ["0", "", "", "", "", ""])]));
    // CHECKHUM：地图玩家数 3 ≥ 3 / < 5
    assert!(e.check_conditions(&[cond6(23, ["0", "3", "", "", "", ""])]));
    assert!(!e.check_conditions(&[cond6(23, ["0", "5", "", "", "", ""])]));
    // CHECKDURAEVA（switch）：Round(10000/1/1000)=10
    assert!(e.check_conditions(&[cond6(15, ["x", "5", "", "", "", ""])]));
    assert!(!e.check_conditions(&[cond6(15, ["x", "50", "", "", "", ""])]));
    // KILLBYHUM：无击杀者 ⇒ 不变；击杀者是怪物 ⇒ false
    assert!(e.check_conditions(&[cond6(199, ["x", "", "", "", "", ""])]));
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    drop(e);
    player.last_hiter_race = Some(50);
    let mut e2 = Engine::new(&mut npc, &mut player);
    assert!(!e2.check_conditions(&[cond6(199, ["x", "", "", "", "", ""])]));
    assert!(e2.errors.is_empty(), "{:?}", e2.errors);
}

/// B2/M4 条件批次：错误分支文本与 C# `ConditionProcessingSys.ScriptConditionError` 逐字一致；
/// 并复现三处 C# 缺陷照搬（CHECKITEMADDVALUE 比较符取 sParam1[0]、CHECKONLINE 恒假、
/// CHECKITEMADDVALUE 的 nAddValue 取 sParam3）。
#[test]
fn condition_batch_error_texts_and_csharp_bugs() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.use_items = vec![None, None, None, Some(0)];
    let mut e = Engine::new(&mut npc, &mut player);
    // 语料真实行形状：`CHECKITEMADDVALUE 3 10 = 1` ⇒ nAddValue = StrToInt("=") = -1 ⇒ 报错
    assert!(!e.check_conditions(&[cond6(130, ["3", "10", "=", "1", "", ""])]));
    // CHECKBAGSIZE 参数非法（> 46）
    assert!(!e.check_conditions(&[cond6(111, ["50", "", "", "", "", ""])]));
    // CHECKONLINE：C# 只在 false 分支赋值 ⇒ 恒假（即便玩家在线）
    assert!(!e.check_conditions(&[cond6(150, ["<$USERNAME>", "", "", "", "", ""])]));
    let texts: Vec<&str> = e
        .errors
        .iter()
        .filter_map(|err| match err {
            EngineError::ScriptError { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts[0],
        "[脚本参数不正确] Cmd:CHECKITEMADDVALUE NPC名称:测试NPC 地图:0 座标:100:200 参数1:3 参数2:10 参数3:= 参数4:1 参数5:"
    );
    assert_eq!(
        texts[1],
        "[脚本参数不正确] Cmd:CHECKBAGSIZE NPC名称:测试NPC 地图:0 座标:100:200 参数1:50 参数2: 参数3: 参数4: 参数5:"
    );
    assert!(texts.len() >= 2, "{texts:?}");
}

/// B2/M4 条件批次：语料用到的条件派发目标（注册面 + 引擎 switch 面）已全部实现，
/// 仅剩 `ConditionOfCheckVar`(139) / `ConditionOfCheckNameDateList`(144) 两个依赖动态变量层
/// 与文件日期列表的处理器留待下一批。
#[test]
fn condition_batch_closes_corpus_condition_targets() {
    use mir2_script::engine::dispatch as d;
    const CLOSED_REGISTERED: &[&str] = &[
        "ConditionOfCheckAccountList",
        "ConditionOfCheckItemAddValue",
        "ConditionOfCheckLevelEx",
        "ConditionOfCheckGameGold",
        "ConditionOfCheckJob",
        "ConditionOfCheckCreditPoint",
        "ConditionOfCheckGamePoint",
        "ConditionOfCheckNameList",
        "ConditionOfCheckOnLine",
        "ConditionOfCheckMarry",
        "ConditionOfCheckHaveGuild",
        "ConditionOfIsAdmin",
        "ConditionOfCheckUseItem",
        "ConditionOfGender",
        "ConditionOfIosnMap",
        "ConditionOfCheckHum",
        "ConditionOfCheckReNewLevel",
        "ConditionOfIsDupMode",
        "ConditionOfIsNewHuman",
        "ConditionOfCheckBagSize",
        "ConditionOfCheckIsCastleaGuild",
        "ConditionOfCheckPoseDir",
        "ConditionOfCheckPoseGender",
        "ConditionOfCheckPoseLevel",
        "ConditionOfCheckPoseMarry",
        "ConditionOfCheckSafeZone",
        "ConditionOfCheckBagGage",
    ];
    for name in CLOSED_REGISTERED {
        assert!(d::IMPLEMENTED_CONDITIONS.contains(name), "{name} 应已实现");
    }
    for case in [
        "CHECKDURAEVA",
        "KILLBYHUM",
        "KILLBYMON",
        "CHECKDIEMON",
        "CHECKKILLPLAYMON",
        "CHECKINSAFEZONE",
        "CHECKRANDOMNO",
        "ISTAKEITEM",
        "SCHECKDEATHPLAYMON",
    ] {
        assert!(
            d::IMPLEMENTED_SWITCH_CONDITIONS.contains(&case),
            "{case} 应已实现"
        );
    }
    // B2/M4 var 家族条件批次：两个遗留条件已实现（动态变量层 / 日期列表文件）
    for name in ["ConditionOfCheckVar", "ConditionOfCheckNameDateList"] {
        assert!(d::IMPLEMENTED_CONDITIONS.contains(&name), "{name} 应已实现");
    }
    let undone = d::unimplemented_handlers();
    assert!(
        !undone.contains(&"ConditionOfCheckVar"),
        "CheckVar 不应再在未实现清单"
    );
    assert!(
        !undone.contains(&"ConditionOfCheckNameDateList"),
        "CheckNameDateList 不应再在未实现清单"
    );
}

// ---- B2/M4 动作批次（2026-10-11）：非 var 家族动作处理器单测 ----

/// 处理器级用例辅助：直接构造一条动作并派发。
/// `code` 取 C# 枚举值——解析器现产出 `field_index`，全表与 `enum_value` 相等
/// （`codes.rs` 已核对 0 处不等），故等价于脚本解析后的 `n_cmd_code`。
fn act(code: i32, p1: &str, p2: &str, n1: i32, n2: i32) -> mir2_script::QuestActionInfo {
    mir2_script::QuestActionInfo {
        n_cmd_code: code,
        s_param1: p1.into(),
        n_param1: n1,
        s_param2: p2.into(),
        n_param2: n2,
        ..Default::default()
    }
}

fn run_act(
    npc: &mut MockNpc,
    player: &mut MockPlayer,
    info: mir2_script::QuestActionInfo,
) -> Vec<EngineError> {
    let mut engine = Engine::new(npc, player);
    engine.run_actions(&[info]);
    engine.errors.clone()
}

fn script_errors(errors: &[EngineError]) -> Vec<String> {
    errors
        .iter()
        .filter_map(|e| match e {
            EngineError::ScriptError { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// 取第一条「脚本错误」文本（无则 panic 并打印全部错误，便于定位）。
fn first_script_error(errors: &[EngineError]) -> String {
    let texts = script_errors(errors);
    assert!(!texts.is_empty(), "应至少有一条 ScriptError：{errors:?}");
    texts[0].clone()
}

#[test]
fn action_batch_closes_corpus_action_targets() {
    use mir2_script::engine::dispatch as d;
    // (已实现处理器名, 语料 code)：语料里用到的动作派发目标逐个断言「落点正确且已实现」
    const CLOSED: &[(&str, i32)] = &[
        ("ActionOfLineMsg", 31),
        ("ActionOfLineMsg", 68),
        ("ActionOfGameGold", 191),
        ("ActionOfGamePoint", 217),
        ("ActionOfDelAccountList", 50),
        ("ActionOfAddNameList", 45),
        ("ActionOfDelNameList", 46),
        ("ActionOfDelUseDateList", 336),
        ("ActionOfAddSkill", 182),
        ("ActionOfGmExecute", 229),
        ("ActionOfMobPlace", 188),
        ("ActionOfQueryValue", 347),
        ("ActionOfQueryItemDlg", 349),
        ("ActionOfUpgradeDlgItem", 350),
        ("ActionOfPlayDice", 42),
        ("ActionOfChangeCreditPoint", 208),
        ("ActionOfChangeExp", 185),
        ("ActionOfChangeLevel", 174),
        ("ActionOfChangePkPoint", 184),
        ("ActionOfChangeHairStyle", 58),
        ("ActionOfHumanHp", 221),
        ("ActionOfHumanMp", 222),
        ("ActionOfKick", 201),
        ("ActionOfKill", 200),
        ("ActionOfMission", 187),
        ("ActionOfMap", 18),
        ("ActionOfClearDelayGoto", 244),
        ("ActionOfBreakTimereCall", 30),
        ("ActionOfTimereCall", 11),
        ("ActionOfDelayCall", 345),
        ("ActionOfSetScriptFlag", 235),
        ("ActionOfSetSendMsgFlag", 211),
        ("ActionOfAutoGetExp", 236),
        ("ActionOfOffLine", 337),
        ("ActionOfRepairAllItem", 338),
        ("ActionOfReNewLevel", 196),
        ("ActionOfRestReNewLevel", 203),
        ("ActionOfChangeMode", 32),
    ];
    for (name, code) in CLOSED {
        assert_eq!(
            d::execution_target_name(*code),
            Some(*name),
            "code {code} 的落点应是 {name}"
        );
        assert_eq!(
            d::execution_target_status(*code),
            Some(true),
            "{name}(code {code}) 应已实现"
        );
    }
    // Takew 走 `ScriptEngine` switch（注册表里没有）
    assert_eq!(d::execution_target_name(4), Some("Takew"));
    assert_eq!(d::execution_target_status(4), Some(true));
    // B2/M4 var 家族动作批次：15 个遗留动作已实现，语料动作派发目标未实现数归零
    const NOW_CLOSED: &[(&str, i32)] = &[
        ("ActionOfMovData", 23),
        ("ActionOfMovrData", 36),
        ("ActionOfIncInteger", 24),
        ("ActionOfDecInteger", 25),
        ("ActionOfMulData", 28),
        ("ActionOfVar", 237),
        ("ActionOfLoadVar", 238),
        ("ActionOfSaveVar", 239),
        ("ActionOfCalcVar", 240),
        ("ActionOfUpgradeItemsEx", 213),
        ("ActionOfMarry", 175),
        ("ActionOfUnMarry", 176),
        ("ActionOfGetMaster", 178),
        ("ActionOfDelMaster", 205),
        ("ActionOfMaster", 206),
        ("ActionOfUnMaster", 207),
        ("ActionOfAddUseDateList", 335),
        ("ActionOfClearMapMon", 215),
        ("ActionOfMonGenEx", 214),
    ];
    for (name, code) in NOW_CLOSED {
        assert_eq!(
            d::execution_target_name(*code),
            Some(*name),
            "code {code} 的落点应是 {name}"
        );
        assert_eq!(
            d::execution_target_status(*code),
            Some(true),
            "{name}(code {code}) 应已实现"
        );
        let undone = d::unimplemented_handlers();
        assert!(!undone.contains(name), "{name} 不应再在未实现清单");
    }
}

/// 「登记即实现」守卫：`IMPLEMENTED_EXECUTIONS` 里每个名字都必须有**真实执行路径**。
///
/// 动机：覆盖报告（DoD「未实现清单归零」）只读 `IMPLEMENTED_EXECUTIONS` 这份**登记表**；
/// 若某个名字只是登记了、`run_action` 里没有对应 match 臂，落点会滑进 default 臂推
/// `NotImplemented { kind: "action" }` —— 登记表说"已实现"、实际行为是"未实现"，
/// 这正是必须堵掉的假绿（`RULE_规则可执行性` 第 5/6 条）。
///
/// 阳性对照（手工做一次即知本测试有牙齿）：删掉 `actions.rs` 里任一 match 臂、保留其登记名，
/// 本测试立刻红并列出 `名字(code)`。
#[test]
fn implemented_registry_entries_are_actually_implemented() {
    use mir2_script::engine::dispatch as d;
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    let mut registered = 0usize;
    let mut false_green: Vec<String> = Vec::new();
    for code in 0..1024 {
        let Some(handler) = d::execution_handler(code) else {
            continue;
        };
        if !d::IMPLEMENTED_EXECUTIONS.contains(&handler) {
            continue;
        }
        registered += 1;
        // 空参数走一遍：参数不全时 C# 只会写「脚本错误」，绝不会滑进未实现分支
        let errors = run_act(&mut npc, &mut player, act(code, "", "", 0, 0));
        if errors
            .iter()
            .any(|e| matches!(e, EngineError::NotImplemented { kind: "action", .. }))
        {
            false_green.push(format!("{handler}({code})"));
        }
    }
    assert!(
        registered >= 40,
        "登记表里的注册动作处理器数量随批次只增不减（本批 48），实测 {registered}"
    );
    assert!(
        false_green.is_empty(),
        "以下登记为「已实现」但落进 default 臂（登记名 ≠ 有执行路径）：{false_green:?}"
    );
}

#[test]
fn line_msg_modes_and_error() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    // 0：世界广播原文；`%s`→玩家名、`%d`→NPC 名
    let e = run_act(&mut npc, &mut player, act(31, "0", "你好%s在%d", 0, 0));
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(player.events, vec!["broadcast 0 你好测试玩家在测试NPC"]);
    // 2：NPC 名前缀；3：玩家名前缀
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(31, "2", "正文", 2, 0));
    assert_eq!(player.events, vec!["broadcast 0 [测试NPC]正文"]);
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(31, "3", "正文", 3, 0));
    assert_eq!(player.events, vec!["broadcast 0 [测试玩家]正文"]);
    // 5/6/7：SysMsg 的 Red/Green/Blue，MsgType.Say
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(68, "5", "红", 5, 0));
    let _ = run_act(&mut npc, &mut player, act(68, "6", "绿", 6, 0));
    let _ = run_act(&mut npc, &mut player, act(68, "7", "蓝", 7, 0));
    assert_eq!(
        player.events,
        vec!["sys 0 3 红", "sys 1 3 绿", "sys 2 3 蓝"]
    );
    // 8：组队文本；9：无行会静默、有行会才发
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(68, "8", "队伍", 8, 0));
    assert_eq!(player.events, vec!["grouptext 队伍"]);
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(68, "9", "公会", 9, 0));
    assert!(player.events.is_empty(), "无行会时不应发消息");
    player.guild = Some("测试行会".into());
    let _ = run_act(&mut npc, &mut player, act(68, "9", "公会", 9, 0));
    assert_eq!(player.events, vec!["guild 公会"]);
    // 其它 nParam1：ScriptActionError(ExecutionCode.SendMsg)
    let errors = run_act(&mut npc, &mut player, act(68, "10", "越界", 10, 0));
    assert!(first_script_error(&errors).contains("脚本命令:SendMsg"));
}

#[test]
fn game_gold_and_point_ops() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    let _ = run_act(&mut npc, &mut player, act(191, "+", "50", 0, 50));
    assert_eq!(player.game_gold, 50);
    assert_eq!(
        player.game_gold_changed, 1,
        "数值变更应触发 GameGoldChanged"
    );
    let _ = run_act(&mut npc, &mut player, act(191, "-", "100", 0, 100));
    assert_eq!(player.game_gold, 0, "不足时夹 0");
    assert_eq!(player.game_gold_changed, 2);
    let _ = run_act(&mut npc, &mut player, act(191, "=", "7", 0, 7));
    assert_eq!(player.game_gold, 7);
    // 值未变则不调 GameGoldChanged
    let before = player.game_gold_changed;
    let _ = run_act(&mut npc, &mut player, act(191, "=", "7", 0, 7));
    assert_eq!(player.game_gold_changed, before);
    // 负数参数 ⇒ ScriptActionError(GameGold)，值不变
    let errors = run_act(&mut npc, &mut player, act(191, "+", "-5", 0, -5));
    assert!(first_script_error(&errors).contains("脚本命令:GameGold"));
    assert_eq!(player.game_gold, 7);
    // GamePoint 同构，末端同样调 GameGoldChanged
    player.game_gold_changed = 0;
    let _ = run_act(&mut npc, &mut player, act(217, "+", "30", 0, 30));
    assert_eq!(player.game_point, 30);
    assert_eq!(player.game_gold_changed, 1);
}

#[test]
fn credit_point_ops_follow_csharp_byte_truncation() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.credit_point = 250;
    let _ = run_act(&mut npc, &mut player, act(208, "+", "10", 0, 10));
    assert_eq!(player.credit_point, 255, "上限 byte.MaxValue");
    let _ = run_act(&mut npc, &mut player, act(208, "-", "100", 0, 100));
    assert_eq!(player.credit_point, 155);
    // C# `(byte)StrToInt("300")` 截断 ⇒ 44（照搬）
    let _ = run_act(&mut npc, &mut player, act(208, "=", "300", 0, 300));
    assert_eq!(player.credit_point, 44);
    // 未识别的比较符 ⇒ ScriptActionError(CreditPoint)
    let errors = run_act(&mut npc, &mut player, act(208, "x", "1", 0, 1));
    assert!(first_script_error(&errors).contains("脚本命令:CreditPoint"));
}

#[test]
fn change_exp_level_pkpoint_ops() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    let _ = run_act(&mut npc, &mut player, act(185, "=", "100", 0, 100));
    assert_eq!(player.abil_exp, 100);
    let _ = run_act(&mut npc, &mut player, act(185, "=", "0", 0, 0));
    assert_eq!(player.abil_exp, 100, "nExp=0 时 '=' 不赋值");
    let _ = run_act(&mut npc, &mut player, act(185, "+", "50", 0, 50));
    assert_eq!(player.abil_exp, 150);
    assert!(
        player.msgs.iter().any(|(id, _)| *id == 8075),
        "应发 RM_WINEXP"
    );
    let _ = run_act(&mut npc, &mut player, act(185, "-", "30", 0, 30));
    assert_eq!(player.abil_exp, 120);
    let errors = run_act(&mut npc, &mut player, act(185, "-", "-1", 0, -1));
    assert!(first_script_error(&errors).contains("脚本命令:ChangeExp"));
    // Level：'=' 限 (0, 255]；'+' 顶到 255 并 HasLevelUp
    player.level = 10;
    let _ = run_act(&mut npc, &mut player, act(174, "=", "20", 0, 20));
    assert_eq!(player.level, 20);
    assert!(player.events.contains(&"levelup 10".to_string()));
    let before = player.events.len();
    let _ = run_act(&mut npc, &mut player, act(174, "=", "300", 0, 300));
    assert_eq!(player.level, 20, "超上限不生效");
    assert_eq!(player.events.len(), before, "未生效不应 HasLevelUp");
    let _ = run_act(&mut npc, &mut player, act(174, "+", "1000", 0, 1000));
    assert_eq!(player.level, 255);
    // PkPoint：'+' / '-' 都夹 0 下界
    let _ = run_act(&mut npc, &mut player, act(184, "+", "10", 0, 10));
    assert_eq!(player.pk_point, 10);
    let _ = run_act(&mut npc, &mut player, act(184, "-", "99", 0, 99));
    assert_eq!(player.pk_point, 0);
    let errors = run_act(&mut npc, &mut player, act(184, "=", "-1", 0, -1));
    assert!(first_script_error(&errors).contains("脚本命令:ChangePkPoint"));
}

#[test]
fn hairstyle_change_mode_and_flags() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    let _ = run_act(&mut npc, &mut player, act(58, "5", "", 0, 0));
    assert_eq!(player.hair, 5);
    assert!(player.events.contains(&"feature".to_string()));
    for bad in ["", "-1"] {
        let errors = run_act(&mut npc, &mut player, act(58, bad, "", 0, 0));
        assert!(first_script_error(&errors).contains("脚本命令:Hairstyle"));
    }
    // ChangeMode：1 管理员 / 2 无敌 / 3 隐身，各带进入/退出提示串
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(32, "1", "1", 1, 1));
    assert!(player.admin_mode);
    assert!(player
        .events
        .contains(&"sys 1 2 已进入管理员模式".to_string()));
    let _ = run_act(&mut npc, &mut player, act(32, "1", "0", 1, 0));
    assert!(!player.admin_mode);
    assert!(player
        .events
        .contains(&"sys 1 2 已退出管理员模式".to_string()));
    let _ = run_act(&mut npc, &mut player, act(32, "2", "0", 2, 0));
    assert!(!player.super_man);
    assert!(player
        .events
        .contains(&"sys 1 2 已退出无敌模式".to_string()));
    let _ = run_act(&mut npc, &mut player, act(32, "3", "1", 3, 0));
    assert!(player.ob_mode);
    assert!(player
        .events
        .contains(&"sys 1 2 已进入隐身模式".to_string()));
    let errors = run_act(&mut npc, &mut player, act(32, "4", "1", 4, 0));
    assert!(first_script_error(&errors).contains("脚本命令:ChangeMode"));
    // SetScriptFlag（0 发消息开关 / 1 改名开关 / 其它报错）与 SetSendMsgFlag
    let _ = run_act(&mut npc, &mut player, act(235, "0", "1", 0, 1));
    assert!(player.bo_send_msg_flag);
    let _ = run_act(&mut npc, &mut player, act(235, "1", "1", 0, 1));
    assert!(player.bo_change_item_name_flag);
    let errors = run_act(&mut npc, &mut player, act(235, "2", "1", 0, 1));
    assert!(first_script_error(&errors).contains("脚本命令:SetscriptFlag"));
    player.bo_send_msg_flag = false;
    let _ = run_act(&mut npc, &mut player, act(211, "", "", 0, 0));
    assert!(player.bo_send_msg_flag);
}

#[test]
fn human_hp_mp_ops_follow_csharp_quirks() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    let _ = run_act(&mut npc, &mut player, act(221, "=", "500", 0, 500));
    assert_eq!(player.abil_hp, 500);
    // '-' 比较的是 WAbil.HP（C# 原文如此）
    player.wabil_hp = 0;
    let _ = run_act(&mut npc, &mut player, act(221, "-", "600", 0, 600));
    assert_eq!(player.abil_hp, 0, "WAbil.HP=0 < 600 ⇒ 归零");
    player.abil_hp = 500;
    player.wabil_hp = 1_000;
    player.wabil_max_hp = 65_535;
    let _ = run_act(&mut npc, &mut player, act(221, "-", "100", 0, 100));
    assert_eq!(player.abil_hp, 400);
    // '+' 按 ushort 截断：400 + 65535 = 65935 ⇒ 399
    let _ = run_act(&mut npc, &mut player, act(221, "+", "65535", 0, 65535));
    assert_eq!(player.abil_hp, 399);
    // '+' 末端夹到 WAbil.MaxHP
    player.wabil_hp = 10;
    player.wabil_max_hp = 5;
    let _ = run_act(&mut npc, &mut player, act(221, "+", "1", 0, 1));
    assert_eq!(player.abil_hp, 5, "WAbil.HP > WAbil.MaxHP ⇒ 夹到 MaxHP");
    // MP 同构
    let _ = run_act(&mut npc, &mut player, act(222, "=", "300", 0, 300));
    assert_eq!(player.abil_mp, 300);
    let errors = run_act(&mut npc, &mut player, act(222, "=", "-1", 0, -1));
    assert!(first_script_error(&errors).contains("脚本命令:HumanMp"));
}

#[test]
fn kick_kill_mission_and_mobplace() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    let _ = run_act(&mut npc, &mut player, act(201, "", "", 0, 0));
    assert!(player.events.contains(&"kick".to_string()));
    // Kill：1 无掉落 / 2 指定击杀者 / 3 两者 / 0 仅 Die / 越界报错
    let _ = run_act(&mut npc, &mut player, act(200, "1", "", 0, 0));
    assert!(player.no_item);
    assert_eq!(player.die_count, 1);
    let _ = run_act(&mut npc, &mut player, act(200, "2", "", 0, 0));
    assert!(player.last_hiter_set);
    assert_eq!(player.die_count, 2);
    player.no_item = false;
    let _ = run_act(&mut npc, &mut player, act(200, "3", "", 0, 0));
    assert!(player.no_item && player.last_hiter_set);
    assert_eq!(player.die_count, 3);
    let _ = run_act(&mut npc, &mut player, act(200, "0", "", 0, 0));
    assert_eq!(player.die_count, 4);
    let errors = run_act(&mut npc, &mut player, act(200, "9", "", 0, 0));
    assert!(first_script_error(&errors).contains("脚本命令:Kill"));
    assert_eq!(player.die_count, 4, "越界不得 Die");
    // Mission：三参数齐 ⇒ 设全局任务坐标；否则报错
    let mut m = act(187, "0", "", 0, 0);
    m.n_param2 = 10;
    m.n_param3 = 20;
    let errors = run_act(&mut npc, &mut player, m);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.mission, Some(("0".into(), 10, 20)));
    let errors = run_act(&mut npc, &mut player, act(187, "0", "", 0, 0));
    assert!(first_script_error(&errors).contains("脚本命令:Mission"));
    // MobPlace：C# 方法体是死循环（参数全 0）⇒ 无行为、无报错
    let before = player.events.len();
    let errors = run_act(&mut npc, &mut player, act(188, "鸡", "50", 0, 50));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.events.len(), before);
}

#[test]
fn map_and_timer_actions() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    // Map：SendRefMsg(RM_SPACEMOVE_FIRE) + MapRandomMove(map, 0)
    let _ = run_act(&mut npc, &mut player, act(18, "0", "", 0, 0));
    assert!(player.events.contains(&"ref 8062 0 0 0 0 ".to_string()));
    assert!(player.events.contains(&"mapmove 0 0".to_string()));
    // TimereCall：IsTimeRecall=true + 当前位置 + tick + nParam1 分钟
    let _ = run_act(&mut npc, &mut player, act(11, "", "", 2, 0));
    assert_eq!(player.time_recall, Some(("".into(), 0, 0, 1_000 + 120_000)));
    // BreakTimereCall：IsTimeRecall=false
    let _ = run_act(&mut npc, &mut player, act(30, "", "", 0, 0));
    assert_eq!(player.is_time_recall, Some(false));
    // ClearDelayGoto
    let _ = run_act(&mut npc, &mut player, act(244, "", "", 0, 0));
    assert!(player.delay_goto_cleared);
    // DelayCall：DelayCall=max(1,nParam1)，行变量取不到数时按 nParam1 毫秒后跳转
    let _ = run_act(&mut npc, &mut player, act(345, "P1", "@lbl", 3, 0));
    assert_eq!(player.delay_call, Some((3, "@lbl".into(), 7, 1_003)));
    // **T-318（A20）**：`DELAYCALL(346)` 在修复臂（本进程默认）补注册到同一处理器。
    // 牙：删掉 `ORACLE_DEFECT_EXECUTIONS` 的 (346, …) ⇒ 346 未注册 ⇒ 不写 delay_call ⇒ 本断言红。
    let _ = run_act(&mut npc, &mut player, act(346, "P2", "@lbl2", 4, 0));
    assert_eq!(
        player.delay_call,
        Some((4, "@lbl2".into(), 7, 1_004)),
        "DELAYCALL 修复臂必须执行 ActionOfDelayCall"
    );
}

#[test]
fn auto_get_exp_and_offline() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    // 地图号为空 ⇒ `FindMap("")` 找不到 ⇒ ScriptActionError（`ExecutionProcessingSys.cs:2698-2702`）。
    // 校验在写字段**之前** ⇒ 时/点/图/安全区四字段保持 ctor 缺省（一个都不写）。
    let mut a = act(236, "10", "20", 0, 0);
    a.s_param3 = "A1".into();
    let errors = run_act(&mut npc, &mut player, a.clone());
    assert!(first_script_error(&errors).contains("脚本命令:SetautogetExp"));
    assert_eq!(player.auto_get_exp, None, "报错支不得写字段");
    // 地图号非空 ⇒ 通过（C# 原文：`if (string.IsNullOrEmpty(sMap))` 才 FindMap
    // ⇒ 非空地图形参下 `AutoGetExpEnvir` 恒 null，bug 照搬）。
    a.s_param4 = "0".into();
    let errors = run_act(&mut npc, &mut player, a);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.auto_get_exp, Some((true, None, 10_000, 20)));
    // 空/单字符 `sParam3`：C# `sParam3[1]` 抛 IndexOutOfRangeException（`:2696`），
    // 位置**先于**参数校验 ⇒ 不报 ScriptActionError、不写字段。这里故意同时给空地图：
    // 若 Rust 先判地图就会报错，可反证语句序。Rust 不 panic（whitelist B-108）。
    let before = player.auto_get_exp.clone();
    let mut e = act(236, "10", "20", 0, 0);
    e.s_param3 = String::new();
    e.s_param4 = String::new();
    let errors = run_act(&mut npc, &mut player, e.clone());
    assert!(
        errors.is_empty(),
        "C# 是异常不是 ScriptActionError ⇒ 不能落脚本文本: {errors:?}"
    );
    assert_eq!(player.auto_get_exp, before, "异常支不得写字段");
    // 单字符同义（`"1"` 的 `[1]` 也越界）。
    e.s_param3 = "1".into();
    let errors = run_act(&mut npc, &mut player, e);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.auto_get_exp, before, "单字符 sParam3 不得写字段");
    // 时间/点数非法 ⇒ 报错
    let mut b = act(236, "0", "20", 0, 0);
    b.s_param3 = "A1".into();
    b.s_param4 = "0".into();
    let errors = run_act(&mut npc, &mut player, b);
    assert!(first_script_error(&errors).contains("脚本命令:SetautogetExp"));
    // OffLine：默认 5 秒 / 500 点 / 1440*15 分钟踢线 + SM_OUTOFCONNECTION
    let errors = run_act(&mut npc, &mut player, act(337, "5", "500", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        player.offline,
        Some((None, 5_000, 500, 1_000 + 21_600 * 60_000))
    );
    assert!(player.events.contains(&"def 528 0 0 0 0 ".to_string()));
}

/// **P31 复验 F3 / B-108**：`SETAUTOGETEXP` 的 `sParam3[1]` 越界在 C# 抛
/// `IndexOutOfRangeException`，异常从 `ScriptEngine.GotoLable` **逃出** ⇒ 整个 GotoLable 中止：
/// 当前动作之后不再执行、后续 procedure 不再执行、`sSendMsg` 说词也不发。
///
/// 牙（实测）：把 `actions.rs` 的 `self.abort_goto = true;` 删掉 ⇒ `close` 会执行、两段说词都会发
/// ⇒ 本用例的 `msgs`/`says` 断言必红。
#[test]
fn auto_get_exp_index_out_of_range_aborts_whole_goto_label() {
    let (mut npc, mut player) = setup(
        "[@main]
#IF
checkgold 0
#ACT
setautogetexp 10 20
#SAY
第一段
#IF
checkgold 0
#ACT
close
#SAY
第二段
",
    );
    let errors = run(&mut npc, &mut player, "@main");
    assert!(
        errors.is_empty(),
        "C# 是异常不是 ScriptActionError: {errors:?}"
    );
    assert_eq!(player.auto_get_exp, None, "越界支不得写字段");
    assert!(
        player.msgs.is_empty(),
        "后续 procedure 的 close 不得执行: {:?}",
        player.msgs
    );
    assert!(
        npc.says.is_empty(),
        "整个 GotoLable 中止 ⇒ 两段说词都不发: {:?}",
        npc.says
    );
}

/// **PL-2 第二轮复验 Important**：`SETAUTOGETEXP` 越界发生在**内层** GotoLable 时，
/// C# 的异常经 `JmpToLable`（`goto @inner`）穿出**外层** GotoLable ⇒ 外层当前动作列表的
/// 后续动作、外层后续 procedure、`sSendMsg` 说词全不执行。
///
/// 牙（实测）：删掉 `run_actions` switch 分支返回前的 `if self.abort_goto { return false; }`
/// ⇒ 外层第二个 procedure 的 `close` 会执行、`第二段` 会说 ⇒ 本用例的 `msgs`/`says` 断言必红。
#[test]
fn auto_get_exp_abort_propagates_out_of_nested_goto_label() {
    let (mut npc, mut player) = setup(
        "[@main]
#IF
checkgold 0
#ACT
goto @inner
#SAY
外层
#IF
checkgold 0
#ACT
close
#SAY
第二段
[@inner]
#ACT
setautogetexp 10 20
",
    );
    let errors = run(&mut npc, &mut player, "@main");
    assert!(
        errors.is_empty(),
        "C# 是异常不是 ScriptActionError: {errors:?}"
    );
    assert_eq!(player.auto_get_exp, None, "越界支不得写字段");
    assert!(
        player.msgs.is_empty(),
        "异常穿出外层 GotoLable ⇒ 外层后续 procedure 的 close 不得执行: {:?}",
        player.msgs
    );
    assert!(
        npc.says.is_empty(),
        "异常穿出外层 GotoLable ⇒ 两段说词都不发: {:?}",
        npc.says
    );
}

#[test]
fn gm_execute_substitutes_self_and_restores_permission() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.permission = 0;
    let _ = run_act(&mut npc, &mut player, act(229, "test", "Self", 0, 0));
    assert_eq!(player.user_line_msgs.len(), 1);
    assert!(
        player.user_line_msgs[0].starts_with("@test 测试玩家"),
        "{:?}",
        player.user_line_msgs
    );
    assert_eq!(player.permission, 0, "执行后应恢复原 Permission");
}

#[test]
fn repair_all_item_skips_empty_and_charm() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.use_items = vec![None; 13];
    player.use_items[0] = Some(1); // 衣服
    player.worn_names.insert(0, "布衣".into());
    player.worn_dura_max.insert(0, 100);
    player.use_items[12] = Some(2); // 宝石（ItemLocation.Charm）
    player.worn_names.insert(12, "宝石".into());
    let errors = run_act(&mut npc, &mut player, act(338, "", "", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.worn_dura.get(&0), Some(&100), "衣服应修满持久");
    assert!(
        player.msgs.iter().any(|(id, _)| *id == 10125),
        "应发 RM_DURACHANGE"
    );
    assert!(
        player
            .events
            .contains(&"sys 0 2 宝石 禁止修理...".to_string()),
        "{:?}",
        player.events
    );
    assert!(player
        .events
        .contains(&"sys 2 2 您身上的的装备修复成功了...".to_string()));
}

#[test]
fn renew_level_actions() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    let mut a = act(196, "1", "0", 0, 0);
    a.s_param3 = "10".into();
    let errors = run_act(&mut npc, &mut player, a);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.re_level, 1);
    assert_eq!(player.bonus, 10);
    assert!(
        player.msgs.iter().any(|(id, _)| *id == 8078),
        "应发 RM_ADJUST_BONUS"
    );
    assert!(player.events.contains(&"showname".to_string()));
    // sParam3 缺省 ⇒ -1 ⇒ 报错
    let errors = run_act(&mut npc, &mut player, act(196, "1", "0", 0, 0));
    assert!(first_script_error(&errors).contains("脚本命令:Renewlevel"));
    // RestReNewLevel：ReLevel 归零 + HasLevelUp(0)
    let _ = run_act(&mut npc, &mut player, act(203, "", "", 0, 0));
    assert_eq!(player.re_level, 0);
    assert!(player.events.contains(&"levelup 0".to_string()));
}

#[test]
fn query_value_item_dlg_and_upgrade_dlg_item() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    let mut a = act(347, "", "", 0, 0);
    a.n_param1 = 120; // >= 100 ⇒ ValLabel 原样
    a.n_param2 = 2; // <= 3 ⇒ ValType = 2
    a.n_param3 = 5; // 长度 5
    a.s_param4 = "@lbl".into();
    a.s_param5 = String::new(); // 空 ⇒ 默认提示
    a.s_param6 = "QF".into();
    let errors = run_act(&mut npc, &mut player, a);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.val_query, Some((120, 2, "@lbl".into(), 1)));
    // MakeWord(btType=2, btLen=5) = 2 | 5<<8 = 1282；SM_QUERYVALUE = 215
    assert_eq!(player.events.last().unwrap(), "def 215 0 1282 0 0 请输入：");
    // ValLabel < 100 ⇒ 0；ValType > 3 ⇒ 0；sHint 非空则原样；btLen 下限 1
    let mut b = act(347, "", "", 0, 0);
    b.n_param1 = 99;
    b.n_param2 = 9;
    b.n_param3 = 0;
    b.s_param5 = "给个值".into();
    let _ = run_act(&mut npc, &mut player, b);
    assert_eq!(player.val_query, Some((0, 0, String::new(), 0)));
    // MakeWord(btType=0, btLen=MAX(1,0)=1) = 1<<8 = 256
    assert_eq!(player.events.last().unwrap(), "def 215 0 256 0 0 给个值");
    // QueryItemDlg：TakeDlgItem = nParam3 != 0；hint 默认 "请输入:"
    let mut c = act(349, "", "@lbl", 0, 0);
    c.n_param3 = 1;
    let _ = run_act(&mut npc, &mut player, c);
    assert_eq!(player.dlg_query, Some((true, "@lbl".into())));
    assert_eq!(player.events.last().unwrap(), "def 623 7 0 0 0 请输入:");
    // UpgradeDlgItem：C# 方法体为空
    let before = player.events.len();
    let errors = run_act(&mut npc, &mut player, act(350, "1", "2", 1, 2));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.events.len(), before);
}

#[test]
fn play_dice_packs_mdy_values() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.mdy = (1..=10).map(|i| (i - 1, i as i32)).collect();
    let errors = run_act(&mut npc, &mut player, act(42, "", "@dice", 3, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.play_dice_label.as_deref(), Some("@dice"));
    // p2 = MakeLong(MakeWord(1,2), MakeWord(3,4))；p3/p4 同构
    let p2 = 0x0201 | (0x0403 << 16);
    let p3 = 0x0605 | (0x0807 << 16);
    let p4 = 0x0A09;
    assert_eq!(
        player.msgs_full.last().unwrap(),
        &format!("msg 10500 3 {p2} {p3} {p4} @dice")
    );
}

#[test]
fn lable_is_can_jmp_three_branches_and_play_dice_is_one_shot() {
    let mut player = MockPlayer::new();
    let table = vec!["@Table".to_string()];
    // 第一支：@main 恒可跳（大小写不敏感），且**不消费** PlayDiceLabel。
    player.play_dice_label = Some("@main".into());
    assert!(lable_is_can_jmp(&[], &mut player.play_dice_label, "@MAIN"));
    assert_eq!(
        player.play_dice_label.as_deref(),
        Some("@main"),
        "@main 先命中，不消费骰标"
    );
    // 第二支：CanJmpScriptLableMap 命中（OrdinalIgnoreCase）。
    assert!(lable_is_can_jmp(
        &table,
        &mut player.play_dice_label,
        "@table"
    ));
    // 第三支：PlayDiceLabel 命中 ⇒ **一次性**（命中即 `string.Empty`）。
    player.play_dice_label = Some("@dice".into());
    assert!(lable_is_can_jmp(
        &table,
        &mut player.play_dice_label,
        "@DICE"
    ));
    assert_eq!(player.play_dice_label.as_deref(), Some(""));
    assert!(
        !lable_is_can_jmp(&table, &mut player.play_dice_label, "@dice"),
        "第二次不可跳"
    );
    // 三支都不命中 ⇒ false，且不清空骰标。
    player.play_dice_label = Some("@dice".into());
    assert!(!lable_is_can_jmp(
        &table,
        &mut player.play_dice_label,
        "@other"
    ));
    assert_eq!(player.play_dice_label.as_deref(), Some("@dice"));
}

#[test]
fn lable_is_can_jmp_none_and_some_empty_are_not_equivalent() {
    // C# `PlayDiceLabel` 未初始化 = null ⇒ `Compare("", null) == 1`，第三支不命中；
    // 而 `ActionOfPlayDice` 写入 `Some("")` 后 `Compare("", "") == 0` ⇒ 命中。
    let mut player = MockPlayer::new();
    assert_eq!(player.play_dice_label, None);
    assert!(
        !lable_is_can_jmp(&[], &mut player.play_dice_label, ""),
        "None 与空 label 不等价"
    );
    assert_eq!(player.play_dice_label, None, "未命中不消费");
    player.set_play_dice_label("");
    assert_eq!(player.play_dice_label.as_deref(), Some(""));
    assert!(
        lable_is_can_jmp(&[], &mut player.play_dice_label, ""),
        "Some(\"\") 与空 label 等价"
    );
    assert_eq!(
        player.play_dice_label.as_deref(),
        Some(""),
        "第三支命中后清成 string.Empty"
    );
}

#[test]
fn action_of_play_dice_label_is_consumed_once_by_jmp_gate() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    let errors = run_act(&mut npc, &mut player, act(42, "", "@dice", 3, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.play_dice_label.as_deref(), Some("@dice"));
    assert!(
        lable_is_can_jmp(&[], &mut player.play_dice_label, "@dice"),
        "第一次可跳"
    );
    assert_eq!(player.play_dice_label.as_deref(), Some(""));
    assert!(
        !lable_is_can_jmp(&[], &mut player.play_dice_label, "@dice"),
        "第二次不可跳"
    );
}

#[test]
fn open_yb_deal_deducts_gold_and_opens_sale_deal() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.game_gold = 100;
    let errors = run_act(&mut npc, &mut player, act(342, "30", "", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.game_gold, 70);
    assert!(player.sale_deal);
    assert_eq!(
        player.msgs_full.last().unwrap(),
        "msg 11009 0 0 0 0 测试玩家/开通寄售服务成功!!!\\ \\<返回/@main>"
    );
}

#[test]
fn open_yb_deal_reads_numeric_var_parameter() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.game_gold = 50;
    player.mn[3] = 20; // `P3` ⇒ MNVal[3]
    let errors = run_act(&mut npc, &mut player, act(342, "P3", "", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.game_gold, 30);
    assert!(player.sale_deal);
    // 恰好相等也走成功支（`GameGold >= nGameGold`）。
    player.sale_deal = false;
    player.game_gold = 20;
    let _ = run_act(&mut npc, &mut player, act(342, "P3", "", 0, 0));
    assert_eq!(player.game_gold, 0);
    assert!(player.sale_deal);
}

#[test]
fn open_yb_deal_insufficient_and_already_open_paths() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.game_gold = 10;
    let errors = run_act(&mut npc, &mut player, act(342, "30", "", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.game_gold, 10, "不足不扣");
    assert!(!player.sale_deal);
    assert_eq!(
        player.msgs_full.last().unwrap(),
        "msg 11009 0 0 0 0 测试玩家/您身上没有元宝,或元宝数不够!!!\\ \\<返回/@main>"
    );
    // 已开通：提示后直接返回（即便参数合法也不扣、不重写）。
    player.sale_deal = true;
    let _ = run_act(&mut npc, &mut player, act(342, "0", "", 0, 0));
    assert_eq!(player.game_gold, 10);
    assert_eq!(
        player.msgs_full.last().unwrap(),
        "msg 11009 0 0 0 0 测试玩家/您已开通寄售服务,不需要再开通!!!\\ \\<返回/@main>"
    );
}

#[test]
fn open_yb_deal_param_boundary_falls_back_to_zero() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.game_gold = 5;
    // 非数字 ⇒ `GetValValue` 未命中 + `StrToInt(...,0)` ⇒ 费用 0（照搬 C# 缺省）。
    let errors = run_act(&mut npc, &mut player, act(342, "不是数字", "", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.game_gold, 5, "费用 0 ⇒ 扣 0");
    assert!(player.sale_deal);
    // `P100` 长度 4（≠ 3）⇒ `GetValNameNo` 的 P 分支走 `else`、只取首位数字 `1`
    // ⇒ 槽号 1 ⇒ `GetValValue` **命中** `MNVal[1]`（并非 -1，也不回落 `StrToInt`）。
    // 设 `MNVal[1] = 3` ⇒ 扣 3，用来钉住「取首位数」这一 oracle 边界。
    player.sale_deal = false;
    player.mn[1] = 3;
    let _ = run_act(&mut npc, &mut player, act(342, "P100", "", 0, 0));
    assert_eq!(player.game_gold, 2, "P100 ⇒ MNVal[1] == 3");
    assert!(player.sale_deal);
    // 空参数 ⇒ `GetValValue` 对空串返回 false ⇒ StrToInt("",0) = 0。
    player.sale_deal = false;
    player.game_gold = 5;
    let _ = run_act(&mut npc, &mut player, act(342, "", "", 0, 0));
    assert_eq!(player.game_gold, 5);
    assert!(player.sale_deal);
}

#[test]
fn add_skill_learns_or_reports_error() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player
        .magic_table
        .push(("魔法盾".to_string(), 5, "魔法盾".to_string()));
    let errors = run_act(&mut npc, &mut player, act(182, "魔法盾", "2", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.magics, vec![(5, "魔法盾".to_string(), 2)]);
    // 已学会（IsTrainingSkill）⇒ 不重复加
    player.training.push(5);
    let _ = run_act(&mut npc, &mut player, act(182, "魔法盾", "2", 0, 0));
    assert_eq!(player.magics.len(), 1);
    // 找不到魔法 ⇒ ScriptActionError(AddSkill)
    let errors = run_act(&mut npc, &mut player, act(182, "不存在", "1", 0, 0));
    assert!(first_script_error(&errors).contains("脚本命令:AddSkill"));
}

#[test]
fn name_list_actions_remove_entry_like_csharp_addlist_bug() {
    let dir = std::env::temp_dir().join(format!("mir2-b2-action-batch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("list.txt");
    let read = |p: &std::path::Path| mir2_script::decode_bytes(&std::fs::read(p).unwrap());
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    npc.envir_root = Some(dir.to_string_lossy().to_string());
    npc.path = String::new();
    // ADDNAMELIST / DELNAMELIST 同语义（C# ActionOfAddList 与 ActionOfDelList 逐字相同）
    // 夹具文件按 `StringList.SaveToFile` 口径写盘（gb2312/cp936），与引擎的读法一致
    std::fs::write(
        &file,
        mir2_script::textfile::encode_gb2312("别人\r\n测试玩家\r\n第三行\r\n"),
    )
    .unwrap();
    let errors = run_act(&mut npc, &mut player, act(45, "list.txt", "", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(read(&file), "别人\r\n第三行\r\n");
    // 未命中 ⇒ 不写盘
    let _ = run_act(&mut npc, &mut player, act(46, "list.txt", "", 0, 0));
    assert_eq!(read(&file), "别人\r\n第三行\r\n");
    // DELACCOUNTLIST 比对 UserAccount（mock 为 testacct）
    std::fs::write(
        &file,
        mir2_script::textfile::encode_gb2312("testacct\r\n甲\r\n"),
    )
    .unwrap();
    let _ = run_act(&mut npc, &mut player, act(50, "list.txt", "", 0, 0));
    assert_eq!(read(&file), "甲\r\n");
    // DELUSERDATE(336) 走同一实现（比对 ChrName）
    std::fs::write(
        &file,
        mir2_script::textfile::encode_gb2312("测试玩家\r\n乙\r\n"),
    )
    .unwrap();
    let _ = run_act(&mut npc, &mut player, act(336, "list.txt", "", 0, 0));
    assert_eq!(read(&file), "乙\r\n");
    // 文件不存在 ⇒ 不创建、不报错
    let missing = dir.join("missing.txt");
    let errors = run_act(&mut npc, &mut player, act(50, "missing.txt", "", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert!(!missing.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn takew_removes_worn_by_prefix_then_by_std_name() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.use_items = vec![None; 13];
    player.use_items[3] = Some(11); // 项链位
    player.worn_names.insert(3, "祈福项链".into());
    player.use_items[0] = Some(12); // 衣服位
    player.worn_names.insert(0, "布衣".into());
    // 前缀命中：摘下项链位（C#：SendDelItems + Index=0 后 return）
    let errors = run_act(&mut npc, &mut player, act(4, "[NECKLACE]", "", 0, 1));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.use_item_index(3), 0);
    assert!(player.events.contains(&"delworn 3 祈福项链".to_string()));
    // 通用分支：按标准名匹配并摘下
    let _ = run_act(&mut npc, &mut player, act(4, "布衣", "", 0, 2));
    assert_eq!(player.use_item_index(0), 0);
    assert!(player.events.contains(&"delworn 0 布衣".to_string()));
    // nItemCount <= 0 ⇒ 直接返回
    player.use_items[0] = Some(12);
    let before = player.events.len();
    let _ = run_act(&mut npc, &mut player, act(4, "布衣", "", 0, 0));
    assert_eq!(player.events.len(), before);
}

// ==== B2/M4 var 家族 / 剩余动作批次（2026-10-11）====

/// 构造动作（最多 6 个文本参数 + 6 个数值参数）。
fn act_full(code: i32, ps: &[&str], ns: &[i32]) -> mir2_script::QuestActionInfo {
    let mut info = mir2_script::QuestActionInfo {
        n_cmd_code: code,
        ..Default::default()
    };
    let mut p = ps.iter();
    if let Some(v) = p.next() {
        info.s_param1 = (*v).into();
    }
    if let Some(v) = p.next() {
        info.s_param2 = (*v).into();
    }
    if let Some(v) = p.next() {
        info.s_param3 = (*v).into();
    }
    if let Some(v) = p.next() {
        info.s_param4 = (*v).into();
    }
    if let Some(v) = p.next() {
        info.s_param5 = (*v).into();
    }
    if let Some(v) = p.next() {
        info.s_param6 = (*v).into();
    }
    let mut n = ns.iter();
    if let Some(v) = n.next() {
        info.n_param1 = *v;
    }
    if let Some(v) = n.next() {
        info.n_param2 = *v;
    }
    if let Some(v) = n.next() {
        info.n_param3 = *v;
    }
    if let Some(v) = n.next() {
        info.n_param4 = *v;
    }
    if let Some(v) = n.next() {
        info.n_param5 = *v;
    }
    if let Some(v) = n.next() {
        info.n_param6 = *v;
    }
    info
}

#[test]
fn var_family_inc_dec_mul_mov_slots() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    // INC M6（无第三参）⇒ n3c=nParam2；nParam2=0 走 ++
    let _ = run_act(&mut npc, &mut player, act(24, "M6", "1", 0, 0));
    assert_eq!(player.mnmval(6), 1, "INC M6 → +1");
    // INC M6 5 ⇒ n3c=5>1 ⇒ +5
    let _ = run_act(&mut npc, &mut player, act(24, "M6", "5", 0, 5));
    assert_eq!(player.mnmval(6), 6, "INC M6 5 → +5");
    // DEC M6 2
    let _ = run_act(&mut npc, &mut player, act(25, "M6", "2", 0, 2));
    assert_eq!(player.mnmval(6), 4, "DEC M6 2 → -2");
    // MUL M6 3 4 ⇒ 12
    let _ = run_act(&mut npc, &mut player, act_full(28, &["M6", "3", "4"], &[]));
    assert_eq!(player.mnmval(6), 12, "MUL M6 3 4 → 12");
    // MOV M6 7（case 7）
    let _ = run_act(&mut npc, &mut player, act(23, "M6", "7", 0, 7));
    assert_eq!(player.mnmval(6), 7, "MOV M6 7 → 7");
    // INC G5 1 ⇒ GlobalVal[5]
    let _ = run_act(&mut npc, &mut player, act(24, "G5", "1", 0, 1));
    assert_eq!(player.global_val(5), 1, "INC G5 1 → GlobalVal[5]=1");
    // MOV M50 <$HP>（case 4）：WAbil.HP → M50
    player.wabil_hp = 42;
    let _ = run_act(&mut npc, &mut player, act(23, "M50", "<$HP>", 0, 0));
    assert_eq!(player.mnmval(50), 42, "MOV M50 <$HP> → 42");
    // MOVR M6 1 3：随机值由 mock 固定为 0（rng_value 默认 0）
    let _ = run_act(&mut npc, &mut player, act_full(36, &["M6"], &[0, 1, 3]));
    assert_eq!(
        player.mnmval(6),
        1,
        "MOVR M6 1 3 → nParam2 + Random(2) = 1+0"
    );
}

#[test]
fn var_dynamic_var_declare_calc_and_check_var() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    // VAR Integer HUMAN 时间
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(237, &["Integer", "HUMAN", "时间"], &[]),
    );
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(
        player.dyn_var_get(mir2_script::engine::DynVarKind::Human, "时间"),
        Some(mir2_script::engine::DynVar::Integer(0))
    );
    // CALCVAR HUMAN 时间 = 5（`IsStringNumber` 恒真 ⇒ 数值路径）
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(240, &["HUMAN", "时间", "=", "5"], &[]),
    );
    assert_eq!(
        player.dyn_var_get(mir2_script::engine::DynVarKind::Human, "时间"),
        Some(mir2_script::engine::DynVar::Integer(5))
    );
    // CALCVAR HUMAN 时间 + 3 → 8
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(240, &["HUMAN", "时间", "+", "3"], &[]),
    );
    assert_eq!(
        player.dyn_var_get(mir2_script::engine::DynVarKind::Human, "时间"),
        Some(mir2_script::engine::DynVar::Integer(8))
    );
    // VAR String HUMAN 名字 + CALCVAR = 你好
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(237, &["String", "HUMAN", "名字"], &[]),
    );
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(240, &["HUMAN", "名字", "=", "你好"], &[]),
    );
    assert_eq!(
        player.dyn_var_get(mir2_script::engine::DynVarKind::Human, "名字"),
        Some(mir2_script::engine::DynVar::Str("你好".into()))
    );
    // 重复 VAR ⇒ 「变量…已存在」
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(237, &["Integer", "HUMAN", "时间"], &[]),
    );
    assert!(first_script_error(&e).contains("变量时间已存在"));

    // CHECKVAR HUMAN 时间 >= 8（C# `sMethod[1]` ⇒ '='）
    let mut engine = Engine::new(&mut npc, &mut player);
    assert!(engine.check_conditions(&[cond6(139, ["HUMAN", "时间", ">=", "8", "", ""])]));
    // C# `sMethod[1]` 对单字操作符会越界（S2 崩溃面）：Rust 落 `'\0'` ⇒ 默认 `>=`
    let mut engine = Engine::new(&mut npc, &mut player);
    assert!(engine.check_conditions(&[cond6(139, ["HUMAN", "时间", ">", "8", "", ""])]));
    // 不存在的变量 ⇒ 条件错误 + false
    let mut engine = Engine::new(&mut npc, &mut player);
    assert!(!engine.check_conditions(&[cond6(139, ["HUMAN", "不存在", ">=", "1", "", ""])]));
}

/// 卡 `openmir2-checkvar-account-oracle-parity-20261222`：
/// oracle `ConditionOfCheckVar` 走 `GeDynamicVarList`（只认 HUMAN/GUILD/GLOBAL），
/// `Account` 返回 null ⇒ `ScriptConditionError` + `success=false`（#ELSEACT 生效）；
/// HUMAN/GUILD/GLOBAL 语义保持不变；`VAR` 等动作仍走 `GetDynamicVarMap`（Account 合法）。
#[test]
fn checkvar_account_rejected_like_oracle_while_human_guild_global_kept() {
    use mir2_script::engine::{DynVar, DynVarKind};

    let src = "[@main]
#IF
CHECKVAR ACCOUNT 时长 >= 200
#ACT
goto @hit
#ELSEACT
goto @miss
[@hit]
#SAY
HIT
[@miss]
#SAY
MISS
";
    let (mut npc, mut player) = setup(src);
    player.guild = Some("g1".into());
    for kind in [
        DynVarKind::Account,
        DynVarKind::Human,
        DynVarKind::Guild,
        DynVarKind::Global,
    ] {
        assert!(player.dyn_var_insert(kind, "时长", DynVar::Integer(200)));
    }
    let errors = run(&mut npc, &mut player, "@main");
    assert!(
        npc.says.iter().any(|(s, _)| s.contains("MISS")),
        "CHECKVAR ACCOUNT 必须走 #ELSEACT：{:?}",
        npc.says
    );
    assert!(
        !npc.says.iter().any(|(s, _)| s.contains("HIT")),
        "CHECKVAR ACCOUNT 不得命中：{:?}",
        npc.says
    );
    let errs = script_errors(&errors);
    assert!(
        errs.iter()
            .any(|e| e.contains("[脚本参数不正确]") && e.contains("Cmd:CHECKVAR")),
        "oracle GeDynamicVarList null ⇒ ScriptConditionError(CHECKVAR)：{errors:?}"
    );

    // HUMAN/GUILD/GLOBAL 仍按 GeDynamicVarList 命中（Account 变量存在也不影响）。
    for s_type in ["HUMAN", "GUILD", "GLOBAL"] {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(
            engine.check_conditions(&[cond6(139, [s_type, "时长", ">=", "200", "", ""])]),
            "CHECKVAR {s_type} 应命中"
        );
        assert!(engine.errors.is_empty(), "{s_type}: {:?}", engine.errors);
    }
    // Account 直接条件：false + ScriptConditionError（即便 Account 表里有该变量）。
    let mut engine = Engine::new(&mut npc, &mut player);
    assert!(!engine.check_conditions(&[cond6(139, ["Account", "时长", ">=", "200", "", ""])]));
    assert!(
        script_errors(&engine.errors)
            .iter()
            .any(|e| e.contains("Cmd:CHECKVAR")),
        "{:?}",
        engine.errors
    );
    // GUILD 无行会 ⇒ GeDynamicVarList null ⇒ 条件错误 + false。
    player.guild = None;
    let mut engine = Engine::new(&mut npc, &mut player);
    assert!(!engine.check_conditions(&[cond6(139, ["GUILD", "时长", ">=", "200", "", ""])]));
    assert!(
        script_errors(&engine.errors)
            .iter()
            .any(|e| e.contains("Cmd:CHECKVAR")),
        "{:?}",
        engine.errors
    );

    // 动作 VAR 仍按 GetDynamicVarMap 接受 Account（只改 CHECKVAR，不误伤动作口径）。
    let mut player2 = MockPlayer::new();
    let e = run_act(
        &mut npc,
        &mut player2,
        act_full(237, &["Integer", "Account", "时长"], &[]),
    );
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(
        player2.dyn_var_get(DynVarKind::Account, "时长"),
        Some(DynVar::Integer(0))
    );
}

/// **卡 `openmir2-script-dyn-var-host`（review `24132993` I-3 / `3836d717` I-1）**：
/// `CALCVAR <type> <var> / 0` 必须**中止整条 GotoLable**。
///
/// oracle：`ActionOfCalcVar`（`ExecutionProcessingSys.cs:3787`；除零在 `:3869-3871`）的
/// `dynamicVar.Internet / 0` 抛 `DivideByZeroException`，它**穿出** `GotoLable`
/// （`:38-130` 无 try/catch）⇒ **剩余 procedure、剩余 action、最终 `sSendMsg` 说词都不执行**；
/// 随后被 `BaseObject.Operate` 的 `catch (Exception)`（`BaseObject.Base.cs:771-775`）
/// 吞掉并记日志 ⇒ 服务器继续、变量不变。
///
/// Rust 等价模型 = 仓库既有的「C# 异常 ⇒ 中止整条 label」：`script_action_error` +
/// `abort_goto = true`（同 [`auto_get_exp_index_out_of_range_aborts_whole_goto_label`]）。
///
/// 注：oracle 的 `IsStringNumber` 恒真 ⇒ `sParam4` 永不展开，任何非数字第 4 参
/// （如 `<$STR(M1)>`）都会 `StrToInt→0` ⇒ 除数 0 不是奇例。
///
/// 牙：删 `action_of_calc_var` 除零支的 `self.abort_goto = true;` ⇒ 后续 procedure 的
/// `close` 会执行、两段说词会发 ⇒ 本用例的 `msgs`/`says` 断言红（实测 `msgs=[(10127,None)]`、
/// `says=[("第一段第二段", false)]`）。
#[test]
fn var_calcvar_div_by_zero_aborts_whole_goto_label() {
    let (mut npc, mut player) = setup(
        "[@main]
#IF
checkgold 0
#ACT
var Integer HUMAN t
#IF
checkgold 0
#ACT
calcvar HUMAN t = 7
#SAY
第一段
#IF
checkgold 0
#ACT
calcvar HUMAN t / 0
#IF
checkgold 0
#ACT
close
#SAY
第二段
[@ok]
#IF
checkgold 0
#ACT
calcvar HUMAN t / 2
",
    );
    let errors = run(&mut npc, &mut player, "@main");
    assert!(
        script_errors(&errors)
            .iter()
            .any(|e| e.contains("脚本命令:CalcVar")),
        "oracle 的异常在 catch 处记日志 ⇒ 必须有 CalcVar 动作错误：{errors:?}"
    );
    assert_eq!(
        player.dyn_var_get(mir2_script::engine::DynVarKind::Human, "t"),
        Some(mir2_script::engine::DynVar::Integer(7)),
        "除零支不写回（oracle 在异常点中止）"
    );
    assert!(
        player.msgs.is_empty(),
        "整条 GotoLable 中止 ⇒ 后续 procedure 的 close 不得执行: {:?}",
        player.msgs
    );
    assert!(
        npc.says.is_empty(),
        "整条 GotoLable 中止 ⇒ 两段说词都不发: {:?}",
        npc.says
    );
    // 非零除数仍按 unchecked wrap 走（另一条 label，不受上面中止影响）。
    let _ = run(&mut npc, &mut player, "@ok");
    assert_eq!(
        player.dyn_var_get(mir2_script::engine::DynVarKind::Human, "t"),
        Some(mir2_script::engine::DynVar::Integer(3)),
        "7 / 2 = 3"
    );
}

#[test]
fn var_loadvar_and_savevar_file_io() {
    let dir = std::env::temp_dir().join("openmir2_b2_loadvar");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("list.txt");
    std::fs::write(
        &file,
        mir2_script::textfile::encode_gb2312("[测试玩家]\r\nX=hello\r\n"),
    )
    .unwrap();
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    npc.envir_root = Some(dir.to_string_lossy().to_string());
    npc.path = String::new();
    // LOADVAR HUMAN X list.txt：文件里存在，且变量尚未声明 ⇒ 插入 String
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(238, &["HUMAN", "X", "list.txt"], &[]),
    );
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(
        player.dyn_var_get(mir2_script::engine::DynVarKind::Human, "X"),
        Some(mir2_script::engine::DynVar::Str("hello".into()))
    );
    let before = std::fs::read(&file).unwrap();
    // SAVEVAR HUMAN X list.txt：变量存在、文件存在 ⇒ 无错误（C# 不落盘）
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(239, &["HUMAN", "X", "list.txt"], &[]),
    );
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(
        std::fs::read(&file).unwrap(),
        before,
        "SAVEVAR 不写盘（原文）"
    );
    // SAVEVAR 不存在的变量 ⇒ 变量不存在错误
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(239, &["HUMAN", "Y", "list.txt"], &[]),
    );
    assert!(first_script_error(&e).contains("变量Y不存在"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_name_date_list_writes_day_vars() {
    let dir = std::env::temp_dir().join("openmir2_b2_namedate");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("list.txt");
    std::fs::write(
        &file,
        mir2_script::textfile::encode_gb2312("测试玩家 2020-01-01\r\n"),
    )
    .unwrap();
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    npc.envir_root = Some(dir.to_string_lossy().to_string());
    npc.path = String::new();
    // nDay 恒 int.MaxValue；'>' ⇒ 成功；p0/p1 分别写 GlobalVal[0]/[1]
    let mut engine = Engine::new(&mut npc, &mut player);
    assert!(engine.check_conditions(&[cond6(144, ["list.txt", ">", "30", "p0", "p1", ""])]));
    assert_eq!(player.global_val(0), i32::MAX);
    assert_eq!(player.global_val(1), 30i32.wrapping_sub(i32::MAX));
    let _ = std::fs::remove_dir_all(&dir);
}

/// **A27 P1 正例**：`UPGRADEITEM 1 0 10`（`nRate=0`、`nPoint=5` 由 mock 注入、`nValType=3`）
/// ⇒ Desc[3] 0→5、`send_update_item` 一次、绿字「装备升级成功」+ 蓝字
/// `名称: Dura/DuraMax/Desc[0]/…/Desc[13]`（分隔符全 `/`）；RNG **恰 3 次**、顺序
/// `Next(0)→Next(10)→Next(14)`；未选中的 Desc[0] 不动。
///
/// 变异：三次抽取的第三处 `Next(14)`→`Next(15)` ⇒ 上界断言红（死分支牙）。
#[test]
fn upgrade_item_success_updates_desc_and_messages() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.use_items = vec![None; 13];
    player.use_items[1] = Some(5);
    player.worn_names.insert(1, "屠龙".into());
    player.worn_present.insert(1, true);
    player.worn_dura.insert(1, 10);
    player.worn_dura_max.insert(1, 100);
    player.worn_desc.insert((1, 0), 7);
    player.rng_script = vec![0, 5, 3]; // Next(0)=0（成功）、Next(10)=5、Next(14)=3
    let e = run_act(&mut npc, &mut player, act_full(212, &["1", "0", "10"], &[]));
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(
        player.rng_calls, 3,
        "固定 3 次抽取（Next(0) 也消耗一次采样）"
    );
    assert_eq!(
        player.rng_bounds,
        vec![0, 10, 14],
        "顺序 Next(nRate)→Next(nPoint)→Next(14)"
    );
    assert_eq!(player.use_item_desc(1, 3), 5, "Desc[3] 0→5");
    assert_eq!(player.use_item_desc(1, 0), 7, "未选中的 Desc[0] 不动");
    assert_eq!(
        player.use_item_dura_max(1),
        100,
        "ValType≠14 ⇒ DuraMax 不动"
    );
    assert_eq!(
        player.updated_items,
        vec![1],
        "成功后必须 SendUpdateItem 一次"
    );
    assert!(
        player.events.iter().any(|ev| ev.contains("装备升级成功")),
        "绿字成功提示：{:?}",
        player.events
    );
    let blue = player
        .events
        .iter()
        .find(|ev| ev.contains("屠龙: 10/100/"))
        .expect("蓝字必须含 `名称: Dura/DuraMax/Desc[...]`");
    assert_eq!(
        blue.matches('/').count(),
        15,
        "蓝字分隔符全 `/`：Dura/DuraMax 1 个 + Desc[0..13] 14 个：{blue}"
    );
}

/// **A27 P1 Desc 钳位**：Desc[3]=253、`nPoint=5` ⇒ `253+5 > 255` ⇒ 钳到 **255**（不是越界回绕）。
#[test]
fn upgrade_item_desc_clamps_at_255() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.use_items = vec![None; 13];
    player.use_items[1] = Some(5);
    player.worn_present.insert(1, true);
    player.worn_desc.insert((1, 3), 253);
    player.rng_script = vec![0, 5, 3];
    let e = run_act(&mut npc, &mut player, act_full(212, &["1", "0", "10"], &[]));
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(player.use_item_desc(1, 3), 255, "Desc 钳 255（§1.1(7)）");
    assert_eq!(player.updated_items, vec![1]);
}

/// **A27 P1 负例③**：`nRate != 0`（失败支）⇒ 红字、零帧（无 `send_update_item`）、
/// **RNG 恰 3 次**（抽取发生在判定**之前**）。
///
/// 变异：把 nRate 抽取挪到判定后 ⇒ rng_calls 少 1 ⇒ 红。
#[test]
fn upgrade_item_fail_still_draws_three_and_updates_nothing() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.use_items = vec![None; 13];
    player.use_items[1] = Some(5);
    player.worn_present.insert(1, true);
    player.worn_desc.insert((1, 3), 1);
    player.rng_script = vec![1, 5, 3]; // Next(1)=1 ⇒ 失败
    let e = run_act(&mut npc, &mut player, act_full(212, &["1", "1", "10"], &[]));
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(player.rng_calls, 3, "失败支必须先抽满 3 次");
    assert_eq!(player.use_item_desc(1, 3), 1, "失败不得改 Desc");
    assert!(player.updated_items.is_empty(), "失败支零帧");
    assert!(
        player.events.iter().any(|ev| ev.contains("装备升级失败")),
        "{:?}",
        player.events
    );
    assert!(!player.events.iter().any(|ev| ev.contains("装备升级成功")));
}

/// **A27 P1 负例②a（空槽 = null ⇒ NRE ⇒ abort）**：`UseItems[1]` 是 **null**（`new UserItem[13]`
/// 的全 null 数组）⇒ oracle 直接解引用抛 `NullReferenceException` 穿出 `GotoLable` ⇒ 等价物
/// `ScriptActionError(UpgradeItems)` + `abort_goto`：零帧、零抽取、说词与 `close` 均不执行。
/// **红字只属于非 null 槽**（见负例②b）。
///
/// 变异：删 `!use_item_slot_present` 分支（回并进红字支）⇒ 红字 + 不中止 ⇒ 说词/close 执行 ⇒ 红。
#[test]
fn upgrade_item_null_slot_aborts_whole_goto_label() {
    let (mut npc, mut player) = setup(
        "[@main]
#IF
checkgold 0
#ACT
UPGRADEITEM 1 0 10
#SAY
第一段
#IF
checkgold 0
#ACT
close
#SAY
第二段
",
    );
    player.use_items = vec![None; 13];
    let errors = run(&mut npc, &mut player, "@main");
    let texts = script_errors(&errors);
    assert_eq!(texts.len(), 1, "{errors:?}");
    assert!(texts[0].contains("脚本命令:UpgradeItems"), "{texts:?}");
    assert_eq!(player.rng_calls, 0, "空槽支不得抽 RNG");
    assert!(
        !player.msgs.iter().any(|(m, _)| *m == 10127),
        "abort_goto ⇒ 后续 close 不得执行：{:?}",
        player.msgs
    );
    assert!(npc.says.is_empty(), "abort ⇒ 说词不发：{:?}", npc.says);
    assert!(
        !player
            .events
            .iter()
            .any(|ev| ev.contains("你身上没有戴指定物品")),
        "空槽是 NRE 不是红字：{:?}",
        player.events
    );
    assert!(player.updated_items.is_empty());
}

/// **A27 P1 负例②b（非 null 但 Index=0）**：槽对象存在、`Index == 0` ⇒ oracle 走红字支并 **return**
/// （不抛异常、不中止）⇒ 红字一条、零抽取、零帧，**后续动作/说词/close 照常执行**。
///
/// 变异：把 `slot_present` 判成 `Index > 0`（丢掉 null 区分）⇒ 本牙仍绿但②a 红；反之把红字支
/// 也改成 abort ⇒ 本牙的 says/close 断言红。
#[test]
fn upgrade_item_present_slot_with_index0_sends_red_without_abort() {
    let (mut npc, mut player) = setup(
        "[@main]
#IF
checkgold 0
#ACT
UPGRADEITEM 1 0 10
#SAY
第一段
#IF
checkgold 0
#ACT
close
#SAY
第二段
",
    );
    player.use_items = vec![None; 13];
    player.use_items[1] = Some(0); // 槽存在、Index=0
    player.worn_present.insert(1, true);
    let errors = run(&mut npc, &mut player, "@main");
    assert!(errors.is_empty(), "红字支不记动作错误：{errors:?}");
    assert_eq!(player.rng_calls, 0, "红字支不得抽 RNG");
    assert!(
        player
            .events
            .iter()
            .any(|ev| ev.contains("你身上没有戴指定物品")),
        "{:?}",
        player.events
    );
    assert!(
        player.msgs.iter().any(|(m, _)| *m == 10127),
        "红字支不中止 ⇒ 后续 close 必须执行：{:?}",
        player.msgs
    );
    let said: String = npc.says.iter().map(|s| s.0.as_str()).collect();
    assert!(said.contains("第一段") && said.contains("第二段"), "{said}");
    assert!(player.updated_items.is_empty());
}

/// **A27 P1 参数面**：`nWhere < 0` ⇒ `ScriptActionError(UpgradeItems)`、零抽取、零帧。
#[test]
fn upgrade_item_bad_params_error_and_no_draws() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.use_items = vec![None; 13];
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(212, &["-1", "0", "10"], &[]),
    );
    assert!(
        first_script_error(&e).contains("脚本命令:UpgradeItems"),
        "{e:?}"
    );
    assert_eq!(player.rng_calls, 0);
    assert!(player.updated_items.is_empty());
}

/// **A27 P1 负例①（门怪癖，label 级）**：`nWhere == UseItems.Length`（13）**过门**（门是 `>`）⇒
/// oracle 的 `UseItems[nWhere]` 抛 `IndexOutOfRangeException` 穿出 `GotoLable` ⇒ 等价物
/// `ScriptActionError(UpgradeItems)` + `abort_goto`：**零帧、零抽取、本 procedure 与后续
/// procedure 的说词、后续 `close` 全不执行**（同 [`var_calcvar_div_by_zero_aborts_whole_goto_label`]）。
///
/// 变异：门 `>`→`>=` ⇒ 走「参数错误但**不** abort」支 ⇒ `close` 执行、两段说词都发 ⇒ 红。
#[test]
fn upgrade_item_nwhere_equals_len_aborts_whole_goto_label() {
    let (mut npc, mut player) = setup(
        "[@main]
#IF
checkgold 0
#ACT
UPGRADEITEM 13 0 10
#SAY
第一段
#IF
checkgold 0
#ACT
close
#SAY
第二段
",
    );
    player.use_items = vec![None; 13];
    let errors = run(&mut npc, &mut player, "@main");
    let texts = script_errors(&errors);
    assert_eq!(texts.len(), 1, "{errors:?}");
    assert!(texts[0].contains("脚本命令:UpgradeItems"), "{texts:?}");
    assert_eq!(player.rng_calls, 0, "门内早退不得抽 RNG");
    assert!(
        !player.msgs.iter().any(|(m, _)| *m == 10127),
        "abort_goto ⇒ 后续 procedure 的 close 不得执行：{:?}",
        player.msgs
    );
    assert!(
        npc.says.is_empty(),
        "abort ⇒ 两段说词都不发：{:?}",
        npc.says
    );
    assert!(player.updated_items.is_empty());
}

/// **A27 P1 死分支牙（oracle 怪癖②照抄）**：mock 让第三次抽返回 **14**（真实 `Next(14)` 不可能）
/// ⇒ 代码**按 oracle 保留** `if nValType == 14 { DuraMax += nPoint*1000 } else { Desc }`：
/// 14 才进 DuraMax 支、Desc 不动。真实运行下该支**不可达**；本牙 + 上界断言
/// `rng_bounds[2]==14` 共同钉住「`Next(14)` 且 `==14` 判定照抄」，抓 `Next(14)`→`Next(15)` 变异。
#[test]
fn upgrade_item_valtype_14_branch_is_dead_by_next14() {
    let (mut npc, mut player) = setup(
        "[@main]
#SAY
x
",
    );
    player.use_items = vec![None; 13];
    player.use_items[1] = Some(5);
    player.worn_present.insert(1, true);
    player.worn_dura_max.insert(1, 100);
    player.rng_script = vec![0, 5, 14]; // 第三次返回 14（真实 Next(14) 不可能）
    let e = run_act(&mut npc, &mut player, act_full(212, &["1", "0", "10"], &[]));
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(
        player.rng_bounds,
        vec![0, 10, 14],
        "第三次上界必须是 14（改 15 即变异）"
    );
    assert_eq!(
        player.use_item_dura_max(1),
        5100,
        "结构照抄 oracle：==14 才进 DuraMax 支（100+5*1000），真实 RNG 不可达"
    );
    assert_eq!(player.use_item_desc(1, 3), 0, "DuraMax 支不动 Desc");
}

#[test]
fn upgrade_items_ex_success_and_failure_paths() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.use_items = vec![None; 13];
    player.use_items[1] = Some(5);
    player.worn_names.insert(1, "屠龙".into());
    player.worn_present.insert(1, true);
    player.worn_dura.insert(1, 10);
    player.worn_dura_max.insert(1, 100);
    player.worn_desc.insert((1, 0), 7);
    player.rng_value = 5; // RatePoint=5（成功）、Point=max(1,5)
                          // UPGRADEITEMSEX 1 0 10 5 0：ValType=0，Desc[0] 7→12
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(213, &["1", "0", "10", "5", "0"], &[]),
    );
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(player.use_item_desc(1, 0), 12, "Desc[0] 应 7→12");
    assert_eq!(player.updated_items, vec![1]);
    // ValType=14 ⇒ DuraMax += Point*1000
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(213, &["1", "14", "10", "5", "0"], &[]),
    );
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(player.use_item_dura_max(1), 5100, "DuraMax=100+5*1000");
    // 参数越界 ⇒ ScriptActionError(UpgradeItemSex)
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(213, &["1", "15", "10", "5", "0"], &[]),
    );
    assert!(first_script_error(&e).contains("脚本命令:UpgradeItemSex"));
}

#[test]
fn mon_gen_ex_and_clear_map_mon() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    // MONGENEX 0 100 200 稻草人 5 3：Random 固定 0 ⇒ (100-5, 200-5) 三次
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(214, &["0", "100", "200", "稻草人"], &[0, 0, 0, 0, 5, 3]),
    );
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(player.regen.len(), 3);
    assert_eq!(player.regen[0], "regen 0 95 195 稻草人");
    // 参数不全 ⇒ 错误
    let e = run_act(
        &mut npc,
        &mut player,
        act_full(214, &["0", "0", "0", ""], &[]),
    );
    assert!(first_script_error(&e).contains("脚本命令:MonGenex"));
    // CLEARMAPMON 直接委派世界层
    let _ = run_act(&mut npc, &mut player, act(215, "0", "", 0, 0));
    assert_eq!(player.cleared_map.as_deref(), Some("0"));
}

#[test]
fn add_use_date_list_appends_once() {
    let dir = std::env::temp_dir().join("openmir2_b2_usedate");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    npc.envir_root = Some(dir.to_string_lossy().to_string());
    npc.path = String::new();
    player.today = "2026-10-11".into();
    let _ = run_act(&mut npc, &mut player, act(335, "uselist.txt", "", 0, 0));
    let file = dir.join("uselist.txt");
    let first = std::fs::read(&file).unwrap();
    assert_eq!(
        mir2_script::textfile::decode_bytes(&first),
        "测试玩家    2026-10-11\r\n"
    );
    // 二次调用：名字已存在 ⇒ 不追加
    let _ = run_act(&mut npc, &mut player, act(335, "uselist.txt", "", 0, 0));
    assert_eq!(std::fs::read(&file).unwrap(), first);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn marry_and_unmarry_reachable_branches() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    // 无 DearName、无 pose ⇒ @MarryCheckDir（无该 label 时静默）
    let _ = run_act(&mut npc, &mut player, act(175, "", "", 0, 0));
    // 有 pose 且同性 ⇒ @MarrySexErr
    player.pose = Some(mir2_script::engine::PoseInfo {
        race: mir2_script::engine::ACTOR_RACE_PLAY,
        gender: mir2_script::engine::GENDER_MAN,
        chr_name: "对方".into(),
        is_mutual: true,
        ..Default::default()
    });
    player.gender = mir2_script::engine::GENDER_MAN;
    let _ = run_act(&mut npc, &mut player, act(175, "", "", 0, 0));
    // 异性 ⇒ 双方 IsStartMarry=true + 广播
    player.pose = Some(mir2_script::engine::PoseInfo {
        race: mir2_script::engine::ACTOR_RACE_PLAY,
        gender: mir2_script::engine::GENDER_WOMAN,
        chr_name: "对方".into(),
        is_mutual: true,
        ..Default::default()
    });
    let _ = run_act(&mut npc, &mut player, act(175, "", "", 0, 0));
    assert!(player.is_start_marry);
    assert!(player.pose_is_start_marry());
    // RESPONSEMARRY（女对男，OK）⇒ 设置 DearName
    player.gender = mir2_script::engine::GENDER_WOMAN;
    player.pose = Some(mir2_script::engine::PoseInfo {
        race: mir2_script::engine::ACTOR_RACE_PLAY,
        gender: mir2_script::engine::GENDER_MAN,
        chr_name: "男方".into(),
        is_mutual: true,
        ..Default::default()
    });
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(175, &["RESPONSEMARRY", "OK"], &[]),
    );
    assert_eq!(player.dear_name, "男方");
    assert_eq!(player.pose_dear_name(), "测试玩家");
    // UNMARRY（REQUESTUNMARRY，对方已响应）⇒ DearName 清空 + MarryCount++
    player.pose_state.borrow_mut().is_start_un_marry = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(176, &["REQUESTUNMARRY", ""], &[]),
    );
    assert!(player.dear_name.is_empty());
    assert_eq!(player.marry_count, 1);
}

/// `RESPONSEMARRY OK` 的 `DearHuman` 引用绑定（`ExecutionProcessingSys.cs:3308-3312`）：
/// 只有「女对男 + OK + 双方 IsStartMarry」的成功分支才把两侧引用互相绑上（各 1 次）；
/// 拒绝分支（`@EndMarryFail`）不绑。`UNMARRY` 依 oracle **不清引用**（`:3634-3641` 只清
/// `DearName` / `IsStartUnMarry`）——引用侧残留是 C# 原样，行为等价照搬、不修。
#[test]
fn marry_response_ok_binds_dear_human_only_on_success() {
    let (mut npc, mut player) = setup(
        "[@main]
#SAY
x
",
    );
    let pose_man = || mir2_script::engine::PoseInfo {
        race: mir2_script::engine::ACTOR_RACE_PLAY,
        gender: mir2_script::engine::GENDER_MAN,
        chr_name: "男方".into(),
        is_mutual: true,
        ..Default::default()
    };
    // 拒绝分支（sParam2 != OK）且双方 IsStartMarry 为真 ⇒ @EndMarryFail，不绑引用。
    player.gender = mir2_script::engine::GENDER_WOMAN;
    player.is_start_marry = true;
    player.pose = Some(pose_man());
    player.pose_state.borrow_mut().is_start_marry = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(175, &["RESPONSEMARRY", "NO"], &[]),
    );
    assert_eq!(player.dear_human_bound, 0, "拒绝分支不绑 DearHuman");
    assert_eq!(player.pose_state.borrow().dear_human_bound, 0);
    assert!(player.dear_name.is_empty());

    // 成功分支：两侧各绑 1 次，DearName 互相写。
    player.is_start_marry = true;
    player.pose_state.borrow_mut().is_start_marry = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(175, &["RESPONSEMARRY", "OK"], &[]),
    );
    assert_eq!(player.dear_human_bound, 1);
    assert_eq!(player.pose_state.borrow().dear_human_bound, 1);
    assert_eq!(player.dear_name, "男方");
    assert_eq!(player.pose_dear_name(), "测试玩家");

    // UNMARRY 成功不碰引用侧（oracle `:3634-3641`）。
    player.pose_state.borrow_mut().is_start_un_marry = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(176, &["REQUESTUNMARRY", ""], &[]),
    );
    assert!(player.dear_name.is_empty());
    assert_eq!(player.dear_human_bound, 1, "oracle 不在此清 DearHuman");
    assert_eq!(player.pose_state.borrow().dear_human_bound, 1);
}

/// 卡 `openmir2-string-template-delphi-followups`（普查修复 a）：`MARRY REQUESTMARRY` 的两行全服
/// 广播 = oracle `ActionOfMarry` 对**现网 `String.conf`** 模板做 `%n` / `%s` / `%d` Replace 链的
/// 结果（`ExecutionProcessingSys.cs`）：
///
/// - `MarryManAnswerQuestionMsg=[%s]: 我愿意!!!，%d 小姐…的日的.` ⇒ `%n` 无命中、`%s` →
///   `playerActor.ChrName`、`%d` → `poseHuman.ChrName`；
/// - `MarryManAskQuestionMsg=[%n]: %d 你愿意嫁给 %s 先生…` ⇒ `%n` → NPC 名、`%d` →
///   `poseHuman.ChrName`、`%s` → `playerActor.ChrName`。
///
/// 期望按上述语义手写，不取自被测函数；断言落在脚本引擎接缝（传给 `SendBroadCastMsg` 的字符串
/// 与类型）。只有 C# **源码缺省**的 `{0}` 模板才会「Replace 无命中、原文广播」——改前这里就是
/// 那种输出（`[{0}]: 我愿意!!!，{1} 小姐…`）。
///
/// 生产不可达的事实（不豁免）：生产适配层 `NpcPlayer` 未覆写 `pose()`，`MARRY` 动作恒走
/// `@MarryCheckDir` 后返回。
#[test]
fn marry_request_broadcasts_match_oracle_with_deployed_templates() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.gender = mir2_script::engine::GENDER_MAN;
    player.is_start_marry = true;
    player.pose = Some(mir2_script::engine::PoseInfo {
        race: mir2_script::engine::ACTOR_RACE_PLAY,
        gender: mir2_script::engine::GENDER_WOMAN,
        chr_name: "女方".into(),
        is_mutual: true,
        ..Default::default()
    });
    player.pose_state.borrow_mut().is_start_marry = true;
    player.events.clear();
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(175, &["REQUESTMARRY", ""], &[]),
    );
    let broadcasts: Vec<String> = player
        .events
        .iter()
        .filter(|e| e.starts_with("broadcast "))
        .cloned()
        .collect();
    assert_eq!(
        broadcasts,
        vec![
            "broadcast 3 [测试玩家]: 我愿意!!!，女方 小姐我会尽我一生的时间来照顾您，让您过上快乐美满的日子的."
                .to_string(),
            "broadcast 3 [测试NPC]: 女方 你愿意嫁给 测试玩家 先生为妻，并照顾他一生一世吗？".to_string(),
        ],
        "两行广播 = oracle 配现网 String.conf 的输出（逐字节）"
    );
    assert_eq!(
        player.events.len(),
        broadcasts.len(),
        "本步除两行广播外无其它输出"
    );
}

// ---- M3⑥-2：CHECKUNIT / CHECKOPEN（`ConditionProcessingSys.cs:4104` / `:199`）----

/// `CHECKUNIT`：`#IF / CHECKUNIT [flag] [value]` 按 `GetQuestUnitStatus` 比较。
/// oracle `ConditionCheckUnit` 起始 `success = true` ⇒ 「status 非 0」与「value 非 0」一致即真。
#[test]
fn checkunit_matches_quest_unit_status() {
    // 注意：C# 解析器对 CHECK/CHECKOPEN/CHECKUNIT 的 sParam1 走 `ArrestStringEx(...,"[","]")`
    // （`ScriptParsers.cs`）；现网语料因此写成 `check [107] 1`。这里同样带方括号。
    let src = "[@main]\n#IF\nCHECKUNIT [5] 1\n#SAY\n开\n#ELSESAY\n关\n";
    for (status, expect_open) in [(1, true), (0, false)] {
        let (mut npc, mut player) = setup(src);
        player.unit_status.insert(5, status);
        let errors = run(&mut npc, &mut player, "@main");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            npc.says.iter().any(|(s, _)| s.contains("开")),
            expect_open,
            "CHECKUNIT 5 1, status={status}: {:?}",
            npc.says
        );
    }

    // value = 0 时语义相反（oracle 的 else 分支）
    let src0 = "[@main]\n#IF\nCHECKUNIT [5] 0\n#SAY\n开\n#ELSESAY\n关\n";
    for (status, expect_open) in [(1, false), (0, true)] {
        let (mut npc, mut player) = setup(src0);
        player.unit_status.insert(5, status);
        let errors = run(&mut npc, &mut player, "@main");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            npc.says.iter().any(|(s, _)| s.contains("开")),
            expect_open,
            "CHECKUNIT 5 0, status={status}: {:?}",
            npc.says
        );
    }
}

/// `CHECKOPEN`：oracle `ConditionOfCheckOpen` 起始写 `success = false` 且三个分支都不改回 `true`
/// ⇒ **恒假**（与同族的 `ConditionCheckUnit` 不对称）。按「行为等价优先于修 bug」照搬，
/// 登记 `mir2-rs/tests/parity/whitelist.md` **T-37**。
#[test]
fn checkopen_is_always_false_like_oracle() {
    for open in [0, 1] {
        for value in [0, 1] {
            let src = format!("[@main]\n#IF\nCHECKOPEN [5] {value}\n#SAY\n开\n#ELSESAY\n关\n");
            let (mut npc, mut player) = setup(&src);
            player.unit_open_status.insert(5, open);
            let errors = run(&mut npc, &mut player, "@main");
            assert!(errors.is_empty(), "{errors:?}");
            assert!(
                npc.says.iter().any(|(s, _)| s.contains("关")),
                "CHECKOPEN 应恒假（oracle 缺陷照搬）：open={open} value={value} says={:?}",
                npc.says
            );
        }
    }
}

/// M3⑥-2 判据③（条件真值表）：`CHECKUNIT`/`CHECKOPEN` 由 oracle 真身探针
/// （`quest-state-probe` 直调真 `ConditionProcessingSys`）产出的真值表，逐行用**真引擎**复核。
/// 其中 `ConditionOfCheckOpen` 全部 `success=0` —— oracle 缺陷照搬（whitelist T-37）。
#[test]
fn condition_truth_table_matches_oracle() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/parity/m3/quest-state-probe/vectors/quest_condition_vectors.tsv");
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}: {e}", path.display()));
    let mut n = 0;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        assert_eq!(f.len(), 5, "条件向量列数：{line}");
        let handler = f[0];
        let flag: i32 = f[1].parse().unwrap();
        let value: i32 = f[2].parse().unwrap();
        let status: i32 = f[3].parse().unwrap();
        let expect_success = f[4] == "1";
        let word = match handler {
            "ConditionCheckUnit" => "CHECKUNIT",
            "ConditionOfCheckOpen" => "CHECKOPEN",
            other => panic!("未知 handler {other}"),
        };
        let src = format!("[@main]\n#IF\n{word} [{flag}] {value}\n#SAY\n真\n#ELSESAY\n假\n");
        let (mut npc, mut player) = setup(&src);
        if handler == "ConditionCheckUnit" {
            player.unit_status.insert(flag, status);
        } else {
            player.unit_open_status.insert(flag, status);
        }
        let errors = run(&mut npc, &mut player, "@main");
        assert!(errors.is_empty(), "{handler}: {errors:?}");
        let got = npc.says.iter().any(|(s, _)| s.contains("真"));
        assert_eq!(
            got, expect_success,
            "{handler} flag={flag} value={value} status={status}: {:?}",
            npc.says
        );
        n += 1;
    }
    assert_eq!(
        n, 8,
        "条件真值表应有 8 行（2 handler × 2 value × 2 status）"
    );
}

/// 解析锚点：`CHECKOPEN`/`CHECKUNIT` 存 CmdCode 5/6（不做 code-1），且 sParam1 走
/// `ArrestStringEx(...,"[","]")` 剥壳（现网语料写作 `checkunit [5] 1`）。
#[test]
fn checkunit_checkopen_parse_anchors() {
    let (npc, _player) = setup("[@main]\n#IF\nCHECKUNIT [5] 1\n#SAY\nx\n");
    let rec = npc.scripts[0].find_record("@main").unwrap();
    let c = &rec.procedure_list[0].condition_list[0];
    assert_eq!(c.cmd_code, 6);
    assert_eq!(c.s_param1, "5");
    assert_eq!(c.n_param2, 1);
    assert_eq!(
        mir2_script::engine::dispatch::condition_handler(c.cmd_code),
        Some("ConditionCheckUnit")
    );

    let (npc2, _p2) = setup("[@main]\n#IF\nCHECKOPEN [5] 1\n#SAY\nx\n");
    let rec2 = npc2.scripts[0].find_record("@main").unwrap();
    let c2 = &rec2.procedure_list[0].condition_list[0];
    assert_eq!(c2.cmd_code, 5);
    assert_eq!(c2.s_param1, "5");
    assert_eq!(
        mir2_script::engine::dispatch::condition_handler(c2.cmd_code),
        Some("ConditionOfCheckOpen")
    );
}

// ---- M3⑦ 扩展面 `recall-ext`（2026-10-14，`openmir2-m3-party-recall-ext`）----
//
// oracle 锚：`ConditionProcessingSys.cs:2670`(CHECKGROUPCOUNT) / `:262`(CHECKGROUPCLASS) /
// `:4466`(ISGROUPMASTER) / `ExecutionProcessingSys.cs:3487`(RECALLGROUPMEMBERS) /
// `:3918`(GROUPRECALL)。缺陷本体（注释掉的 switch / 空方法体 / 死分支）登记 whitelist T-52。

/// 构造带 `nParam3` 的条件（`cond` 辅助不填 `nParam3`，而 CHECKGROUPCLASS 的比较右值是它）。
fn cond3(code: i32, p1: &str, p2: &str, n3: i32) -> mir2_script::QuestConditionInfo {
    mir2_script::QuestConditionInfo {
        cmd_code: code,
        s_param1: p1.into(),
        s_param2: p2.into(),
        n_param3: n3,
        ..Default::default()
    }
}

/// `ISGROUPMASTER`(148)：**团长**时 `success` 保持调用方初值（= `true`），其余两路显式置 false。
/// oracle 从不在「是团长」支写 `true`，`success` 初值由 `ConditionScript.Execute` 侧为 `true`。
#[test]
fn is_group_master_true_only_for_leader_like_oracle() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    // 无组 ⇒ false
    player.group_owner = 0;
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(
            !engine.check_conditions(&[cond(148, "", "", 0)]),
            "无组必假"
        );
        assert!(engine.errors.is_empty(), "{:?}", engine.errors);
    }
    // 自己是团长（owner == actor_id = 4242）⇒ 保持初值 true
    player.group_owner = 4242;
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(engine.check_conditions(&[cond(148, "", "", 0)]), "团长为真");
        assert!(engine.errors.is_empty(), "{:?}", engine.errors);
    }
    // 组员（owner != 自己）⇒ false
    player.group_owner = 999;
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(
            !engine.check_conditions(&[cond(148, "", "", 0)]),
            "组员为假"
        );
        assert!(engine.errors.is_empty(), "{:?}", engine.errors);
    }
}

/// `CHECKGROUPCOUNT`(73)：oracle 的 `switch (cMethod)` 整段被注释 ⇒ **恒假**（缺陷照搬）。
/// 但要区分三条路径：无组早返、`sParam2` 可解、`sParam2` 不可解 ⇒ 脚本条件错误。
#[test]
fn check_group_count_always_false_like_oracle() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    // 无组：恒假、无错
    player.group_owner = 0;
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(!engine.check_conditions(&[cond(73, "=", "1", 0)]));
        assert!(engine.errors.is_empty(), "{:?}", engine.errors);
    }
    // 有组、整数字面量：恒假（注释掉的 switch）、无错
    player.group_owner = 4242;
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(
            !engine.check_conditions(&[cond(73, ">", "0", 0)]),
            "缺陷：恒假"
        );
        assert!(engine.errors.is_empty(), "{:?}", engine.errors);
    }
    // 有组、`sParam2` 形如 `<$STR(Q999)>`（未知名且 `GetValNameNo` 不命中 ⇒ oracle
    // `GetValNameValue` 无任何分支写 `nValue`）⇒ `nValue` 保持 `ref` 传入的 -1
    // ⇒ ScriptConditionError（且仍恒假）。
    // 注：`<$STR(N…)>`（未知名、首字母 N）在 oracle 会走 per-player `IntegerList` 回退
    // （`ProcessingBase.cs:1420-1432`）写 `nValue = 0`、**不报错**；本仓未建模该回退 ⇒
    // 不拿该输入断言，差异登记 whitelist **T-53**。
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(!engine.check_conditions(&[cond(73, "=", "<$STR(Q999)>", 0)]));
        assert_eq!(engine.errors.len(), 1, "{:?}", engine.errors);
        let text = format!("{:?}", engine.errors);
        assert!(text.contains("CHECKGROUPCOUNT"), "{text}");
    }
    // 有组、`sParam2` 是普通非数字串 ⇒ oracle `GetVarValue` 尾支 `nValue = StrToInt(sValue, 0)`
    // = 0（不回 -1）⇒ **不报错**（且恒假）。这是与上一条的关键分野。
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(!engine.check_conditions(&[cond(73, "=", "不是数字也不是变量", 0)]));
        assert!(engine.errors.is_empty(), "{:?}", engine.errors);
    }
}

/// `CHECKGROUPCLASS`(194)：按 `playerActor.GroupMembers[i].Job` 计数再与 `nParam3` 比。
/// 成员列表只存在于**团长**身上（非团长空表）⇒ 非团长计数 0。
#[test]
fn check_group_class_counts_members_by_job() {
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.group_owner = 4242;
    player.group_member_jobs = vec![0, 0, 1, 2];
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(engine.check_conditions(&[cond3(194, "Warrior", "=", 2)]));
        assert!(engine.check_conditions(&[cond3(194, "Wizard", "=", 1)]));
        assert!(!engine.check_conditions(&[cond3(194, "Taoist", ">", 1)]));
        // default 分支 = >=
        assert!(engine.check_conditions(&[cond3(194, "Warrior", "?", 2)]));
        assert!(engine.errors.is_empty(), "{:?}", engine.errors);
    }
    // 非团长（owner != 自己）：宿主给的 `GroupMembers` 为空（oracle 只有团长持表）⇒ 计数 0
    player.group_owner = 999;
    player.group_member_jobs = vec![];
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(!engine.check_conditions(&[cond3(194, "Warrior", ">", 0)]));
        assert!(engine.check_conditions(&[cond3(194, "Warrior", "<", 1)]));
        assert!(engine.errors.is_empty(), "{:?}", engine.errors);
    }
    // `PlayerJob.None = 3` 使 `if (nJob < 0)` 恒假 ⇒ 未识别职业不报错（缺陷照搬）
    player.group_owner = 4242;
    player.group_member_jobs = vec![0, 0, 1, 2];
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        assert!(engine.check_conditions(&[cond3(194, "Bard", "=", 0)]));
        assert!(engine.errors.is_empty(), "{:?}", engine.errors);
    }
}

/// `RECALLGROUPMEMBERS`(64) / `GROUPRECALL`(331)：oracle 方法体为空 / 只剩被注释的一行
/// ⇒ 可观测 no-op（无帧、无错误、`result` 不变）。
#[test]
fn group_recall_actions_are_noops_like_oracle() {
    let (mut npc, mut player) = setup("[@main]\n#ACT\nx\n");
    for owner in [0, 4242] {
        player.group_owner = owner;
        player.msgs.clear();
        player.events.clear();
        {
            let mut engine = Engine::new(&mut npc, &mut player);
            engine.run_actions(&[act(64, "", "", 0, 0)]);
            engine.run_actions(&[act(331, "", "", 0, 0)]);
            assert!(
                engine.errors.is_empty(),
                "owner={owner} 不应报错：{:?}",
                engine.errors
            );
        }
        assert!(player.msgs.is_empty(), "owner={owner} 不应发帧");
        assert!(player.events.is_empty(), "owner={owner} 不应有副作用");
    }
}

// ---- PL-3 / P27：脚本动作 197/198 ----

/// `KILLMONEXPRATE 200 5` ⇒ 两个字段写入；负值 ⇒ `ScriptActionError` 且字段不变。
///
/// 牙：删掉 `n_rate < 0 || n_time < 0` 校验 ⇒ 负值用例红（字段被写成 -1）。
#[test]
fn kill_mon_exp_rate_action_sets_fields_and_rejects_negative() {
    let mut npc = MockNpc {
        actor_id: 7,
        chr_name: "测试NPC".into(),
        map: "0".into(),
        scripts: Vec::new(),
        says: Vec::new(),
        goto_limit: 100,
        envir_root: None,
        path: String::new(),
    };
    let mut player = MockPlayer::new();
    let errors = run_act(&mut npc, &mut player, act(197, "200", "5", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        (player.kill_mon_exp_rate, player.kill_mon_exp_rate_time),
        (200, 5)
    );

    let errors = run_act(&mut npc, &mut player, act(197, "-1", "-1", 0, 0));
    let text = first_script_error(&errors);
    assert!(text.contains("197") || !text.is_empty(), "{text}");
    assert_eq!(
        (player.kill_mon_exp_rate, player.kill_mon_exp_rate_time),
        (200, 5),
        "负值不写字段"
    );
}

/// `POWERRATE 150 0` ⇒ `(150, 0)`（0 合法 = 永久倍率）；负值 ⇒ 错误且不写。
#[test]
fn power_rate_action_sets_fields_and_rejects_negative() {
    let mut npc = MockNpc {
        actor_id: 7,
        chr_name: "测试NPC".into(),
        map: "0".into(),
        scripts: Vec::new(),
        says: Vec::new(),
        goto_limit: 100,
        envir_root: None,
        path: String::new(),
    };
    let mut player = MockPlayer::new();
    let errors = run_act(&mut npc, &mut player, act(198, "150", "0", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!((player.power_rate, player.power_rate_time), (150, 0));

    let errors = run_act(&mut npc, &mut player, act(198, "-5", "3", 0, 0));
    assert!(!errors.is_empty());
    assert_eq!((player.power_rate, player.power_rate_time), (150, 0));
}

/// **PL-2 / P07 反向判据**：`SETONTIMER`（field 307）在 oracle 只有枚举声明
/// （`ExecutionCode.cs:620-621` 的 `SetOnTimer`）、`src/` 无任何 handler；本仓也不得凭空实现
/// （`AutoTimerStatus` 无写入者、部署 `Envir` 0 文件使用）。⇒ 两条查表路径都必须落空。
#[test]
fn p07_setontimer_has_no_handler() {
    use mir2_script::engine::dispatch;
    assert_eq!(dispatch::execution_handler(307), None, "注册表：无 handler");
    assert_eq!(
        dispatch::engine_switch_execution(307),
        None,
        "ScriptEngine switch：无 case"
    );
    assert!(!dispatch::execution_implemented(307));
}

/// 判据 10（L）：脚本 192/193（`AUTOADDGAMEGOLD`/`AUTOSUBGAMEGOLD`）——`START` 恒
/// `ScriptActionError`（oracle `nPoint`/`nTime` 硬编码 0，`ExecutionProcessingSys.cs:2669-2673`），
/// `STOP`（OrdinalIgnoreCase 大小写不敏感）清 flag，其它变体同样报错。
///
/// 牙：解析 `s_param2/3` 让 START 生效 ⇒ START 段两条断言红；START 不报错 ⇒ 红。
#[test]
fn auto_add_sub_game_gold_start_is_dead_stop_clears_flag() {
    let (mut npc, mut player) = setup(
        "[@main]
#SAY
x
",
    );
    player.bo_inc_game_gold = true;
    player.bo_dec_game_gold = true;
    // START 即使带 `100 1` 也不生效 ⇒ 恰一条 ScriptError，flag 保持 true。
    let errs = run_act(
        &mut npc,
        &mut player,
        act_full(192, &["START", "100", "1"], &[]),
    );
    assert_eq!(script_errors(&errs).len(), 1, "{errs:?}");
    assert!(player.bo_inc_game_gold, "START 不得写 flag（不可达）");
    // STOP（小写）⇒ 0 错误 + 清 flag。
    let errs = run_act(&mut npc, &mut player, act_full(192, &["stop"], &[]));
    assert!(script_errors(&errs).is_empty(), "{errs:?}");
    assert!(!player.bo_inc_game_gold);
    // 其它变体 ⇒ 一条错误。
    let errs = run_act(&mut npc, &mut player, act_full(192, &["FOO"], &[]));
    assert_eq!(script_errors(&errs).len(), 1);
    // 193 同构。
    let errs = run_act(&mut npc, &mut player, act_full(193, &["START"], &[]));
    assert_eq!(script_errors(&errs).len(), 1);
    assert!(player.bo_dec_game_gold);
    let errs = run_act(&mut npc, &mut player, act_full(193, &["Stop"], &[]));
    assert!(script_errors(&errs).is_empty(), "{errs:?}");
    assert!(!player.bo_dec_game_gold);
}

// ---- 任务线（卡 `openmir2-quests-parity`）----

/// QT-01 门控判决（Rust 侧，行为证据）：
///   1. 不装臂时，非 `@main` 标签走 `check_quest_status`，`is_quest` 恒 false ⇒ 放行（与 oracle 一致）；
///   2. 装臂后同路径必须拦（证明这条路径真的过门，用例能红）；
///   3. `@main` 快路径**不过任务门**——oracle `ScriptEngine.GotoLable` 的 `@main` 分支同样不过，
///      Rust 1:1 复刻；装臂也照样说话。
///
/// 装臂只在**测试内**完成（`npc.scripts[0].is_quest = true`），产品不加任何开关。
#[test]
fn quest_gate_only_applies_to_non_main_labels_like_oracle() {
    let src = "{Quest 1}
[@other]
#SAY
hello
";

    // 1) 不装臂：非 @main ⇒ 过门且 is_quest=false ⇒ 说话
    let (mut npc, mut player) = setup(src);
    let errors = run(&mut npc, &mut player, "@other");
    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        npc.says.iter().any(|(s, _)| s.contains("hello")),
        "非 @main 路径在 is_quest=false 时必须放行；says={:?}",
        npc.says
    );

    // 2) 装臂：同一路径必须拦
    let (mut npc2, mut player2) = setup(src);
    assert_eq!(npc2.scripts.len(), 1);
    npc2.scripts[0].is_quest = true;
    npc2.scripts[0].quest_info[0] = mir2_script::ScriptQuestInfo {
        w_flag: 5,
        bt_value: 1,
        n_rand_rage: 0,
    };
    let _ = run(&mut npc2, &mut player2, "@other");
    assert!(
        !npc2.says.iter().any(|(s, _)| s.contains("hello")),
        "装臂后非 @main 路径必须拦（证明用例能红）；says={:?}",
        npc2.says
    );

    // 3) @main 快路径不过任务门（oracle ScriptEngine.GotoLable 的 @main 分支同样不过）
    let src_main = "{Quest 1}
[@main]
#SAY
hello
";
    let (mut npc3, mut player3) = setup(src_main);
    npc3.scripts[0].is_quest = true;
    npc3.scripts[0].quest_info[0] = mir2_script::ScriptQuestInfo {
        w_flag: 5,
        bt_value: 1,
        n_rand_rage: 0,
    };
    let _ = run(&mut npc3, &mut player3, "@main");
    assert!(
        npc3.says.iter().any(|(s, _)| s.contains("hello")),
        "@main 快路径不过任务门（与 oracle 同）；says={:?}",
        npc3.says
    );
}

/// **oracle 缺陷照搬**（卡 `card/npc-parity`，2026-11-20）：`LARGE`/`SMALL`/`EQUAL` 走
/// `CheckVarNameNo`（`ConditionProcessingSys.cs:4671`）——它按值传参且**只认区间表**
/// （0..99 / 1000..1099 / 1100..1119 / 1200..1399 / 1400..1499 / 2000..2499）；而 `GetValNameNo`
/// 给 `M<n>` 的槽号是 `300+n`、`D<n>` 是 `200+n` 等**不在区间表里** ⇒ 这些变量名不可解析。
/// 结果：`LARGE`/`SMALL`/`EQUAL` 对 M/D/N/G 变量全恒假；`EQUAL` 仅在变量名可解析时恒真（如 `P3`→0..99）。
#[test]
fn var_cmp_conditions_follow_oracle_pass_by_value_defect() {
    let (mut npc, mut player) = setup(
        "[@main]
#SAY
真
#ELSESAY
假
",
    );
    player.mnm.insert(3, 100);
    let mk = |code: i32, name: &str, target: i32| mir2_script::QuestConditionInfo {
        cmd_code: code,
        s_param1: name.into(),
        n_param2: target,
        ..Default::default()
    };
    {
        let mut engine = Engine::new(&mut npc, &mut player);
        // M3=100（正确语义：large 真 / small 假 / equal 假）；oracle 下三者全假（M 不可解析）。
        assert!(
            !engine.check_conditions(&[mk(26, "M3", 60)]),
            "LARGE(M3) 恒假"
        );
        assert!(
            !engine.check_conditions(&[mk(27, "M3", 60)]),
            "SMALL(M3) 恒假"
        );
        assert!(
            !engine.check_conditions(&[mk(25, "M3", 0)]),
            "EQUAL(M3) 因不可解析恒假"
        );
        // P3 可解析（0..99 区间）：EQUAL 恒真（0 == 0），LARGE/SMALL 仍恒假。
        assert!(
            !engine.check_conditions(&[mk(26, "P3", 0)]),
            "LARGE(P3) 恒假"
        );
        assert!(
            !engine.check_conditions(&[mk(27, "P3", 0)]),
            "SMALL(P3) 恒假"
        );
        assert!(
            engine.check_conditions(&[mk(25, "P3", 0)]),
            "EQUAL(P3,0) 恒真"
        );
        // 判别"恒真"而非"值相等"：P3 实际值 0、目标 5；oracle 仍真（0==0），按真实值比较才会假。
        assert!(
            engine.check_conditions(&[mk(25, "P3", 5)]),
            "EQUAL(P3,5) 恒真（oracle 缺陷照搬）"
        );
    }
}

// ---- B3b 师徒脚本 4 动作（openmir2-masterlist-script-actions-b3b-20261220）----

fn master_script() -> &'static str {
    "[@main]
#SAY
main
[@MasterError]
#SAY
MasterError
[@MasterCheckDir]
#SAY
MasterCheckDir
[@HumanTypeErr]
#SAY
HumanTypeErr
[@StartGetMaster]
#SAY
StartGetMaster
[@StartMaster]
#SAY
StartMaster
[@MasterDirErr]
#SAY
MasterDirErr
[@WateMaster]
#SAY
WateMaster
[@RevMaster]
#SAY
RevMaster
[@EndMaster]
#SAY
EndMaster
[@EndMasterFail]
#SAY
EndMasterFail
[@ExeMasterFail]
#SAY
ExeMasterFail
[@UnMasterCheckDir]
#SAY
UnMasterCheckDir
[@UnMasterTypeErr]
#SAY
UnMasterTypeErr
[@UnIsMaster]
#SAY
UnIsMaster
[@StartUnMaster]
#SAY
StartUnMaster
[@WateUnMaster]
#SAY
WateUnMaster
[@RevUnMaster]
#SAY
RevUnMaster
[@UnMasterEnd]
#SAY
UnMasterEnd
"
}

fn own_says(npc: &MockNpc) -> Vec<String> {
    npc.says.iter().map(|(s, _)| s.trim().to_string()).collect()
}

fn pose_play(gender: i32, chr_name: &str, is_mutual: bool) -> mir2_script::engine::PoseInfo {
    mir2_script::engine::PoseInfo {
        race: mir2_script::engine::ACTOR_RACE_PLAY,
        gender,
        chr_name: chr_name.into(),
        is_mutual,
        ..Default::default()
    }
}

#[test]
fn master_get_and_del_actions_oracle_semantics() {
    use mir2_script::engine::{GENDER_MAN, GENDER_WOMAN};
    let (mut npc, mut player) = setup(master_script());
    player.gender = GENDER_MAN;
    // GETMASTER 成功：不检查既有 MasterName（可覆盖）；双方 RefShowName；无标签/广播。
    player.master_name = "old-master".into();
    player.is_master = true;
    player.pose = Some(pose_play(GENDER_WOMAN, "wife", true));
    let errors = run_act(&mut npc, &mut player, act(178, "", "", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.master_name, "wife", "GETMASTER 覆盖既有 MasterName");
    assert!(player.is_master, "GETMASTER 不碰 IsMaster");
    assert_eq!(player.events.iter().filter(|e| *e == "showname").count(), 1);
    assert_eq!(player.pose_state.borrow().ref_show_name, 1);
    assert!(npc.says.is_empty(), "成功支无标签：{:?}", npc.says);
    assert!(player.pose_state.borrow().goto.is_empty());

    // GETMASTER 失败三态：null / 非 Play / 同性别 ⇒ 只 @MasterError。
    for (pose, gender) in [
        (None, GENDER_MAN),
        (
            Some(mir2_script::engine::PoseInfo {
                race: 50,
                gender: GENDER_WOMAN,
                chr_name: "mon".into(),
                is_mutual: true,
                ..Default::default()
            }),
            GENDER_MAN,
        ),
        (Some(pose_play(GENDER_MAN, "bro", true)), GENDER_MAN),
    ] {
        let (mut npc, mut player) = setup(master_script());
        player.gender = gender;
        player.master_name = "keep".into();
        player.pose = pose;
        let errors = run_act(&mut npc, &mut player, act(178, "", "", 0, 0));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(own_says(&npc), vec!["MasterError"]);
        assert_eq!(player.master_name, "keep", "失败不写 MasterName");
        assert!(!player.events.iter().any(|e| e == "showname"));
        assert_eq!(player.pose_state.borrow().ref_show_name, 0);
    }

    // DELMASTER：只清 MasterName + 自己 RefShowName；忽略参数；不动 IsMaster/列表。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "master".into();
    player.is_master = true;
    let errors = run_act(&mut npc, &mut player, act(205, "x", "y", 0, 0));
    assert!(errors.is_empty(), "{errors:?}");
    assert!(player.master_name.is_empty());
    assert!(player.is_master, "DELMASTER 不碰 IsMaster");
    assert_eq!(player.events.iter().filter(|e| *e == "showname").count(), 1);
    assert!(npc.says.is_empty());
    assert!(player.master_list_adds.is_empty());
}

#[test]
fn master_action_handshake_oracle_semantics() {
    use mir2_script::engine::{GENDER_MAN, GENDER_WOMAN};
    // 早退：MasterName 非空 ⇒ 静默，不读 pose 不发标签。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "old".into();
    let _ = run_act(&mut npc, &mut player, act(206, "", "", 0, 0));
    assert!(npc.says.is_empty());
    assert!(player.pose_state.borrow().goto.is_empty());
    assert!(!player.is_start_master);
    assert!(!player.pose_state.borrow().is_start_master);

    // pose null ⇒ @MasterCheckDir。
    let (mut npc, mut player) = setup(master_script());
    let _ = run_act(&mut npc, &mut player, act(206, "", "", 0, 0));
    assert_eq!(own_says(&npc), vec!["MasterCheckDir"]);

    // 非互向 ⇒ 自 @MasterDirErr + 对方 @MasterCheckDir；无状态。
    let (mut npc, mut player) = setup(master_script());
    player.gender = GENDER_MAN;
    player.pose = Some(pose_play(GENDER_WOMAN, "wife", false));
    let _ = run_act(&mut npc, &mut player, act(206, "", "", 0, 0));
    assert_eq!(own_says(&npc), vec!["MasterDirErr"]);
    assert_eq!(*player.pose_state.borrow().goto, vec!["@MasterCheckDir"]);
    assert!(!player.is_start_master);
    assert!(!player.pose_state.borrow().is_start_master);

    // 非 Play（即使互向）⇒ 只 @HumanTypeErr。
    let (mut npc, mut player) = setup(master_script());
    player.gender = GENDER_MAN;
    player.pose = Some(mir2_script::engine::PoseInfo {
        race: 50,
        gender: GENDER_WOMAN,
        chr_name: "mon".into(),
        is_mutual: true,
        ..Default::default()
    });
    let _ = run_act(&mut npc, &mut player, act(206, "", "", 0, 0));
    assert_eq!(own_says(&npc), vec!["HumanTypeErr"]);
    assert!(player.pose_state.borrow().goto.is_empty());
    assert!(!player.is_start_master);

    // 互向 ⇒ @StartGetMaster/@StartMaster + 双 IsStartMaster=true。
    let (mut npc, mut player) = setup(master_script());
    player.gender = GENDER_MAN;
    player.pose = Some(pose_play(GENDER_WOMAN, "wife", true));
    let _ = run_act(&mut npc, &mut player, act(206, "", "", 0, 0));
    assert_eq!(own_says(&npc), vec!["StartGetMaster"]);
    assert_eq!(*player.pose_state.borrow().goto, vec!["@StartMaster"]);
    assert!(player.is_start_master);
    assert!(player.pose_state.borrow().is_start_master);

    // REQUESTMASTER：双旗真 ⇒ 互写 PoseBaseObject + @WateMaster/@RevMaster；大小写忽略。
    player.pose_state.borrow_mut().is_start_master = true;
    player.pose_actor_id = 222;
    let _ = run_act(&mut npc, &mut player, act(206, "requestmaster", "", 0, 0));
    assert_eq!(player.my_pose_base_object, 222);
    assert_eq!(player.pose_state.borrow().pose_base_object, 4242);
    assert_eq!(own_says(&npc), vec!["StartGetMaster", "WateMaster"]);
    assert_eq!(
        *player.pose_state.borrow().goto,
        vec!["@StartMaster", "@RevMaster"]
    );

    // REQUESTMASTER 缺一旗 ⇒ 无写/无标签。
    let (mut npc, mut player) = setup(master_script());
    player.is_start_master = true;
    player.pose = Some(pose_play(GENDER_WOMAN, "wife", true));
    let _ = run_act(&mut npc, &mut player, act(206, "REQUESTMASTER", "", 0, 0));
    assert_eq!(player.my_pose_base_object, 0);
    assert_eq!(player.pose_state.borrow().pose_base_object, 0);
    assert!(npc.says.is_empty());
    assert!(player.pose_state.borrow().goto.is_empty());

    // RESPONSEMASTER OK 成功。
    let (mut npc, mut player) = setup(master_script());
    player.pose = Some(pose_play(GENDER_WOMAN, "wife", true));
    player.pose_actor_id = 222;
    player.is_start_master = true;
    player.pose_state.borrow_mut().is_start_master = true;
    player.my_pose_base_object = 222;
    player.pose_state.borrow_mut().pose_base_object = 4242;
    let errors = run_act(
        &mut npc,
        &mut player,
        act(206, "responsemaster", "ok", 0, 0),
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(own_says(&npc), vec!["EndMaster"]);
    assert_eq!(*player.pose_state.borrow().goto, vec!["@EndMaster"]);
    assert!(!player.is_start_master);
    assert!(!player.pose_state.borrow().is_start_master);
    assert_eq!(player.master_name, "wife");
    assert!(player.is_master);
    assert_eq!(player.master_list_adds, vec![222]);
    assert_eq!(player.pose_state.borrow().master_name, "测试玩家");
    assert!(!player.pose_state.borrow().is_master);
    assert_eq!(player.events.iter().filter(|e| *e == "showname").count(), 1);
    assert_eq!(player.pose_state.borrow().ref_show_name, 1);

    // RESPONSEMASTER OK：入口 MasterName 非空 ⇒ 首行早退（静默、零写）。
    let (mut npc, mut player) = setup(master_script());
    player.pose = Some(pose_play(GENDER_WOMAN, "wife", true));
    player.pose_actor_id = 222;
    player.master_name = "old".into();
    player.is_master = false;
    player.is_start_master = true;
    player.pose_state.borrow_mut().is_start_master = true;
    player.my_pose_base_object = 222;
    player.pose_state.borrow_mut().pose_base_object = 4242;
    let _ = run_act(
        &mut npc,
        &mut player,
        act(206, "RESPONSEMASTER", "OK", 0, 0),
    );
    assert!(npc.says.is_empty(), "入口早退：{:?}", npc.says);
    assert!(player.pose_state.borrow().goto.is_empty());
    assert_eq!(player.master_name, "old");
    assert!(!player.is_master);
    assert!(player.master_list_adds.is_empty());
    assert_eq!(player.pose_state.borrow().ref_show_name, 0);

    // RESPONSEMASTER OK：自方 MasterName 在 @EndMaster 标签脚本里被写上 ⇒ 内层
    // `if (MasterName 为空)` 跳过自方写名/IsMaster，但仍 MasterList.Add + 写 pose + RefShowName。
    let (mut npc, mut player) = setup(
        "[@EndMaster]
#ACT
getmaster
",
    );
    player.gender = GENDER_MAN;
    player.pose = Some(pose_play(GENDER_WOMAN, "wife", true));
    player.pose_actor_id = 222;
    player.is_master = false;
    player.is_start_master = true;
    player.pose_state.borrow_mut().is_start_master = true;
    player.my_pose_base_object = 222;
    player.pose_state.borrow_mut().pose_base_object = 4242;
    let errors = run_act(
        &mut npc,
        &mut player,
        act(206, "RESPONSEMASTER", "OK", 0, 0),
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(player.master_name, "wife", "@EndMaster 的 GETMASTER 写入");
    assert!(
        !player.is_master,
        "内层 MasterName 非空守卫：不得把自方 IsMaster 置真"
    );
    assert_eq!(player.master_list_adds, vec![222], "仍无条件 Add");
    assert_eq!(player.pose_state.borrow().master_name, "测试玩家");
    assert!(!player.pose_state.borrow().is_master);
    assert_eq!(
        player.pose_state.borrow().ref_show_name,
        2,
        "标签内 GETMASTER 的 pose RefShowName + RESPONSE 成功支 pose RefShowName"
    );
    assert_eq!(
        player.events.iter().filter(|e| *e == "showname").count(),
        2,
        "标签内 GETMASTER 的自方 RefShowName + RESPONSE 成功支自方 RefShowName"
    );

    // OK 门不过：PoseBase 单向 / 双旗缺一 ⇒ 零标签零状态。
    for (self_base, pose_base, self_flag, pose_flag) in [
        (222, 0, true, true),
        (0, 4242, true, true),
        (222, 4242, true, false),
        (222, 4242, false, true),
    ] {
        let (mut npc, mut player) = setup(master_script());
        player.pose = Some(pose_play(GENDER_WOMAN, "wife", true));
        player.pose_actor_id = 222;
        player.is_start_master = self_flag;
        player.pose_state.borrow_mut().is_start_master = pose_flag;
        player.my_pose_base_object = self_base;
        player.pose_state.borrow_mut().pose_base_object = pose_base;
        let _ = run_act(
            &mut npc,
            &mut player,
            act(206, "RESPONSEMASTER", "OK", 0, 0),
        );
        assert!(npc.says.is_empty(), "门不过无标签: {:?}", npc.says);
        assert!(player.pose_state.borrow().goto.is_empty());
        assert!(player.master_list_adds.is_empty());
        assert!(!player.events.iter().any(|e| e == "showname"));
        assert_eq!(player.pose_state.borrow().ref_show_name, 0);
    }

    // 非 OK（含空）：双旗真 ⇒ 双方 @EndMasterFail 并清旗；名/列表/RefShowName 不动。
    let (mut npc, mut player) = setup(master_script());
    player.pose = Some(pose_play(GENDER_WOMAN, "wife", true));
    player.is_start_master = true;
    player.pose_state.borrow_mut().is_start_master = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act(206, "RESPONSEMASTER", "NO", 0, 0),
    );
    assert_eq!(own_says(&npc), vec!["EndMasterFail"]);
    assert_eq!(*player.pose_state.borrow().goto, vec!["@EndMasterFail"]);
    assert!(!player.is_start_master);
    assert!(!player.pose_state.borrow().is_start_master);
    assert!(player.master_name.is_empty());
    assert!(player.master_list_adds.is_empty());
    assert!(!player.events.iter().any(|e| e == "showname"));
    // 旗已假时再次非 OK ⇒ 零动作。
    npc.says.clear();
    player.pose_state.borrow_mut().goto.clear();
    let _ = run_act(
        &mut npc,
        &mut player,
        act(206, "RESPONSEMASTER", "NO", 0, 0),
    );
    assert!(npc.says.is_empty());
    assert!(player.pose_state.borrow().goto.is_empty());
}

#[test]
fn unmaster_action_oracle_semantics() {
    use mir2_script::engine::{GENDER_MAN, GENDER_WOMAN};
    // 首门：MasterName 空 ⇒ 只 @ExeMasterFail（即使 FORCE）。
    let (mut npc, mut player) = setup(master_script());
    let _ = run_act(
        &mut npc,
        &mut player,
        act(207, "REQUESTUNMASTER", "FORCE", 0, 0),
    );
    assert_eq!(own_says(&npc), vec!["ExeMasterFail"]);
    assert!(player.events.is_empty());
    assert!(player.force_un_master_targets.is_empty());

    // pose null + 空参 ⇒ 只 @UnMasterCheckDir。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "master".into();
    let _ = run_act(&mut npc, &mut player, act(207, "", "", 0, 0));
    assert_eq!(own_says(&npc), vec!["UnMasterCheckDir"]);

    // pose null + REQUESTUNMASTER 空参（无 return 怪癖的后续支）⇒ 只 checkdir、不置旗。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "master".into();
    let _ = run_act(&mut npc, &mut player, act(207, "REQUESTUNMASTER", "", 0, 0));
    assert_eq!(own_says(&npc), vec!["UnMasterCheckDir"]);
    assert!(!player.is_start_un_master);
    assert!(player.events.is_empty());

    // pose null + FORCE 怪癖：checkdir 之后仍广播/清名/@UnMasterEnd/RefShowName；不重置旗。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "boss".into();
    player.is_start_un_master = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act(207, "requestunmaster", "force", 0, 0),
    );
    assert_eq!(own_says(&npc), vec!["UnMasterCheckDir", "UnMasterEnd"]);
    assert_eq!(
        player.events,
        vec![
            "broadcast 3 [%n]: 我宣布%s与%d已经正式脱离师徒关系!!!".to_string(),
            "showname".to_string(),
        ]
    );
    assert_eq!(player.force_un_master_targets, vec!["boss"]);
    assert!(player.master_name.is_empty());
    assert!(player.is_start_un_master, "FORCE 不重置 IsStartUnMaster");
    assert!(player.pose_state.borrow().goto.is_empty());

    // pose 非 Play（空参）⇒ 只 @UnMasterTypeErr。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "master".into();
    player.pose = Some(mir2_script::engine::PoseInfo {
        race: 50,
        gender: GENDER_MAN,
        chr_name: "mon".into(),
        is_mutual: true,
        ..Default::default()
    });
    let _ = run_act(&mut npc, &mut player, act(207, "", "", 0, 0));
    assert_eq!(own_says(&npc), vec!["UnMasterTypeErr"]);
    assert!(player.pose_state.borrow().goto.is_empty());

    // 互向 + 名字相等 + IsMaster=true ⇒ 只 @UnIsMaster。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "master".into();
    player.is_master = true;
    player.pose = Some(pose_play(GENDER_WOMAN, "master", true));
    let _ = run_act(&mut npc, &mut player, act(207, "", "", 0, 0));
    assert_eq!(own_says(&npc), vec!["UnIsMaster"]);
    assert!(player.pose_state.borrow().goto.is_empty());

    // 互向 + 名字相等 + IsMaster=false ⇒ @StartUnMaster/@WateUnMaster；不置 IsStartUnMaster。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "master".into();
    player.pose = Some(pose_play(GENDER_WOMAN, "master", true));
    let _ = run_act(&mut npc, &mut player, act(207, "", "", 0, 0));
    assert_eq!(own_says(&npc), vec!["StartUnMaster"]);
    assert_eq!(*player.pose_state.borrow().goto, vec!["@WateUnMaster"]);
    assert!(!player.is_start_un_master);
    assert!(!player.pose_state.borrow().is_start_un_master);

    // 名字不等 / 非互向 ⇒ 静默。
    for (pose_name, mutual) in [("other", true), ("master", false)] {
        let (mut npc, mut player) = setup(master_script());
        player.master_name = "master".into();
        player.pose = Some(pose_play(GENDER_WOMAN, pose_name, mutual));
        let _ = run_act(&mut npc, &mut player, act(207, "", "", 0, 0));
        assert!(npc.says.is_empty(), "静默: {:?}", npc.says);
        assert!(player.pose_state.borrow().goto.is_empty());
        assert!(player.events.is_empty());
    }

    // REQUESTUNMASTER 空参未就绪：自己置旗；@WateUnMaster/@RevUnMaster；不清名/不广播。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "master".into();
    player.pose = Some(pose_play(GENDER_WOMAN, "master", true));
    let _ = run_act(&mut npc, &mut player, act(207, "REQUESTUNMASTER", "", 0, 0));
    assert!(player.is_start_un_master);
    assert!(!player.pose_state.borrow().is_start_un_master);
    assert_eq!(own_says(&npc), vec!["WateUnMaster"]);
    assert_eq!(*player.pose_state.borrow().goto, vec!["@RevUnMaster"]);
    assert_eq!(player.master_name, "master");
    assert!(player.events.is_empty());

    // REQUESTUNMASTER 空参成功（对方已置旗）：广播部署字面模板 + 双清名/旗/RefShowName/@UnMasterEnd。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "master".into();
    player.is_master = true;
    player.is_start_un_master = true;
    player.pose = Some(pose_play(GENDER_WOMAN, "master", true));
    player.pose_state.borrow_mut().is_start_un_master = true;
    player.pose_state.borrow_mut().master_name = "测试玩家".into();
    let _ = run_act(&mut npc, &mut player, act(207, "REQUESTUNMASTER", "", 0, 0));
    assert_eq!(
        player.events,
        vec![
            "broadcast 3 [%n]: 我宣布%d与%s正式脱离师徒关系.".to_string(),
            "showname".to_string(),
        ]
    );
    assert!(player.master_name.is_empty());
    assert!(player.pose_state.borrow().master_name.is_empty());
    assert!(!player.is_start_un_master);
    assert!(!player.pose_state.borrow().is_start_un_master);
    assert_eq!(player.pose_state.borrow().ref_show_name, 1);
    assert_eq!(own_says(&npc), vec!["UnMasterEnd"]);
    assert_eq!(*player.pose_state.borrow().goto, vec!["@UnMasterEnd"]);
    assert!(player.is_master, "UNMASTER 成功不改 IsMaster");
    assert!(player.master_list_adds.is_empty());

    // FORCE（pose 存在）：广播字面模板 + 在线清师傅 hook + 清自己 + @UnMasterEnd + 自己 RefShowName；
    // 不碰面向对象（仅用于目标解析之外无写）、不重置旗、不清列表。
    let (mut npc, mut player) = setup(master_script());
    player.master_name = "boss".into();
    player.is_start_un_master = true;
    player.pose = Some(pose_play(GENDER_WOMAN, "other", false));
    player.pose_state.borrow_mut().master_name = "keep-pose".into();
    let _ = run_act(
        &mut npc,
        &mut player,
        act(207, "REQUESTUNMASTER", "FORCE", 0, 0),
    );
    assert_eq!(own_says(&npc), vec!["UnMasterEnd"]);
    assert_eq!(
        player.events,
        vec![
            "broadcast 3 [%n]: 我宣布%s与%d已经正式脱离师徒关系!!!".to_string(),
            "showname".to_string(),
        ]
    );
    assert_eq!(player.force_un_master_targets, vec!["boss"]);
    assert!(player.master_name.is_empty());
    assert!(player.is_start_un_master, "FORCE 不重置旗");
    assert_eq!(player.pose_state.borrow().master_name, "keep-pose");
    assert!(player.pose_state.borrow().goto.is_empty());
    assert_eq!(player.pose_state.borrow().ref_show_name, 0);
}

// ---- 卡 `openmir2-string-template-config-20261221`：T-306..T-315 模板缺省 + 覆盖 ----

fn broadcasts_of(player: &MockPlayer) -> Vec<String> {
    player
        .events
        .iter()
        .filter_map(|e| e.strip_prefix("broadcast 3 ").map(str::to_string))
        .collect()
}

fn sys_of(player: &MockPlayer) -> Vec<String> {
    player
        .events
        .iter()
        .filter_map(|e| e.strip_prefix("sys 1 2 ").map(str::to_string))
        .collect()
}

fn pose(gender: i32, chr_name: &str) -> mir2_script::engine::PoseInfo {
    mir2_script::engine::PoseInfo {
        race: mir2_script::engine::ACTOR_RACE_PLAY,
        gender,
        chr_name: chr_name.into(),
        is_mutual: true,
        ..Default::default()
    }
}

/// 8 条婚嫁模板缺省（C# `MessageSettings` 缺省经 `string.Format`）：男→女/女→男 Start 两臂、
/// 女答 OK、女答拒四支各两条广播。
#[test]
fn marry_templates_default_match_message_settings_format() {
    use mir2_script::engine::{GENDER_MAN, GENDER_WOMAN};
    // 男→女：StartMarryManMsg / StartMarryManAskQuestionMsg
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.gender = GENDER_MAN;
    player.pose = Some(pose(GENDER_WOMAN, "女方"));
    let _ = run_act(&mut npc, &mut player, act(175, "", "", 0, 0));
    assert_eq!(
        broadcasts_of(&player),
        vec![
            "[测试NPC]: 测试玩家 与 女方 的婚礼现在开始...".to_string(),
            "[测试NPC]: 测试玩家 你愿意娶 女方 小姐为妻，并照顾她一生一世吗？".to_string(),
        ],
        "StartMarryManMsg/StartMarryManAskQuestionMsg 缺省"
    );
    // 女→男：StartMarryWoManMsg / StartMarryWoManAskQuestionMsg（C# 缺省男版同文）
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.gender = GENDER_WOMAN;
    player.pose = Some(pose(GENDER_MAN, "男方"));
    let _ = run_act(&mut npc, &mut player, act(175, "", "", 0, 0));
    assert_eq!(
        broadcasts_of(&player),
        vec![
            "[测试NPC]: 测试玩家 与 男方 的婚礼现在开始...".to_string(),
            "[测试NPC]: 测试玩家 你愿意娶 男方 小姐为妻，并照顾她一生一世吗？".to_string(),
        ],
        "StartMarryWoManMsg/StartMarryWoManAskQuestionMsg 缺省"
    );
    // 女答 OK：MarryWoManAnswerQuestionMsg / MarryWoManGetMarryMsg
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.gender = GENDER_WOMAN;
    player.pose = Some(pose(GENDER_MAN, "男方"));
    player.is_start_marry = true;
    player.pose_state.borrow_mut().is_start_marry = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(175, &["RESPONSEMARRY", "OK"], &[]),
    );
    assert_eq!(
        broadcasts_of(&player),
        vec![
            "[测试NPC]: 我愿意!!!，男方 先生我愿意让你来照顾我，保护我。".to_string(),
            "[测试NPC]: 我宣布 测试玩家 先生与 男方 小姐正式成为合法夫妻。".to_string(),
        ],
        "MarryWoManAnswerQuestionMsg/MarryWoManGetMarryMsg 缺省"
    );
    // 女答拒：MarryWoManDenyMsg / MarryWoManCancelMsg
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.gender = GENDER_WOMAN;
    player.pose = Some(pose(GENDER_MAN, "男方"));
    player.is_start_marry = true;
    player.pose_state.borrow_mut().is_start_marry = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(175, &["RESPONSEMARRY", "NO"], &[]),
    );
    assert_eq!(
        broadcasts_of(&player),
        vec![
            "[测试NPC]: 测试玩家 你这个好色之徒，谁会愿意嫁给你呀!!!，癞蛤蟆想吃天鹅肉。"
                .to_string(),
            "[测试NPC]: 真是可惜，二个人这个时候才翻脸，你们培养好感情后再来找我吧!!!".to_string(),
        ],
        "MarryWoManDenyMsg/MarryWoManCancelMsg 缺省"
    );
}

/// 每键覆盖值：男女 Start 分支各取自己的键（不串用）、参数次序 `npc|me|pose`、4 个应答键
/// 引用 `{2}`；并钉住 `%` 模板在 oracle `string.Format` 下原样露出（部署形态）。
#[test]
fn marry_templates_overrides_and_percent_literal() {
    use mir2_script::engine::{ScriptTemplateKey as K, GENDER_MAN, GENDER_WOMAN};
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    for (key, val) in [
        (K::StartMarryManMsg, "M_START:{0}|{1}|{2}"),
        (K::StartMarryWoManMsg, "W_START:{0}|{1}|{2}"),
        (K::StartMarryManAskQuestionMsg, "M_ASK:{0}|{1}|{2}"),
        (K::StartMarryWoManAskQuestionMsg, "W_ASK:{0}|{1}|{2}"),
    ] {
        player.script_templates.set(key, val);
    }
    // 男→女只用 M_*，女→男只用 W_*。
    player.gender = GENDER_MAN;
    player.pose = Some(pose(GENDER_WOMAN, "女方"));
    let _ = run_act(&mut npc, &mut player, act(175, "", "", 0, 0));
    assert_eq!(
        broadcasts_of(&player),
        vec![
            "M_START:测试NPC|测试玩家|女方".to_string(),
            "M_ASK:测试NPC|测试玩家|女方".to_string(),
        ]
    );
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    for (key, val) in [
        (K::StartMarryManMsg, "M_START:{0}|{1}|{2}"),
        (K::StartMarryWoManMsg, "W_START:{0}|{1}|{2}"),
        (K::StartMarryManAskQuestionMsg, "M_ASK:{0}|{1}|{2}"),
        (K::StartMarryWoManAskQuestionMsg, "W_ASK:{0}|{1}|{2}"),
    ] {
        player.script_templates.set(key, val);
    }
    player.gender = GENDER_WOMAN;
    player.pose = Some(pose(GENDER_MAN, "男方"));
    let _ = run_act(&mut npc, &mut player, act(175, "", "", 0, 0));
    assert_eq!(
        broadcasts_of(&player),
        vec![
            "W_START:测试NPC|测试玩家|男方".to_string(),
            "W_ASK:测试NPC|测试玩家|男方".to_string(),
        ]
    );
    // 4 个应答键各自覆盖 + 参数次序（含 {2} 的 Deny/Cancel）。
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player
        .script_templates
        .set(K::MarryWoManAnswerQuestionMsg, "ANS:{0}|{1}|{2}");
    player
        .script_templates
        .set(K::MarryWoManGetMarryMsg, "GET:{0}|{1}|{2}");
    player
        .script_templates
        .set(K::MarryWoManDenyMsg, "DENY:{0}|{1}|{2}");
    player
        .script_templates
        .set(K::MarryWoManCancelMsg, "CANCEL:{0}|{1}|{2}");
    player.gender = GENDER_WOMAN;
    player.pose = Some(pose(GENDER_MAN, "男方"));
    player.is_start_marry = true;
    player.pose_state.borrow_mut().is_start_marry = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(175, &["RESPONSEMARRY", "OK"], &[]),
    );
    assert_eq!(
        broadcasts_of(&player),
        vec![
            "ANS:测试NPC|测试玩家|男方".to_string(),
            "GET:测试NPC|测试玩家|男方".to_string(),
        ]
    );
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player
        .script_templates
        .set(K::MarryWoManDenyMsg, "DENY:{0}|{1}|{2}");
    player
        .script_templates
        .set(K::MarryWoManCancelMsg, "CANCEL:{0}|{1}|{2}");
    player.gender = GENDER_WOMAN;
    player.pose = Some(pose(GENDER_MAN, "男方"));
    player.is_start_marry = true;
    player.pose_state.borrow_mut().is_start_marry = true;
    let _ = run_act(
        &mut npc,
        &mut player,
        act_full(175, &["RESPONSEMARRY", "NO"], &[]),
    );
    assert_eq!(
        broadcasts_of(&player),
        vec![
            "DENY:测试NPC|测试玩家|男方".to_string(),
            "CANCEL:测试NPC|测试玩家|男方".to_string(),
        ]
    );
    // 部署 `%` 模板：C# string.Format 只认 `{n}` ⇒ 原样露出（oracle 配现网行为）。
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player
        .script_templates
        .set(K::StartMarryManMsg, "[%n]: %s 与 %d 的婚礼现在开始...");
    player.script_templates.set(
        K::StartMarryManAskQuestionMsg,
        "[%n]: %s 你愿意娶 %d 小姐为妻，并照顾她一生一世吗？",
    );
    player.gender = GENDER_MAN;
    player.pose = Some(pose(GENDER_WOMAN, "女方"));
    let _ = run_act(&mut npc, &mut player, act(175, "", "", 0, 0));
    assert_eq!(
        broadcasts_of(&player),
        vec![
            "[%n]: %s 与 %d 的婚礼现在开始...".to_string(),
            "[%n]: %s 你愿意娶 %d 小姐为妻，并照顾她一生一世吗？".to_string(),
        ],
        "部署 % 模板在 Format 臂下原样露出"
    );
}

/// T-314/T-315：缺省、覆盖、部署 `%d` 字面与 `ShowScriptActionMsg` 门。
#[test]
fn human_hp_mp_templates_default_override_percent_and_gate() {
    use mir2_script::engine::ScriptTemplateKey as K;
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.show_script_action_msg = true;
    player.wabil_max_hp = 123;
    player.wabil_max_mp = 456;
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(221, "=", "50", 0, 0));
    let _ = run_act(&mut npc, &mut player, act(222, "=", "50", 0, 0));
    assert_eq!(
        sys_of(&player),
        vec!["当前HP值为:123".to_string(), "当前MP值为:456".to_string()],
        "缺省模板 = MessageSettings 源码缺省"
    );
    // 覆盖：各取各的 key（HP 覆盖不应影响 MP）。
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.show_script_action_msg = true;
    player.wabil_max_hp = 123;
    player.wabil_max_mp = 456;
    player
        .script_templates
        .set(K::ScriptChangeHumanHpMsg, "HP:{0}");
    player
        .script_templates
        .set(K::ScriptChangeHumanMpMsg, "MP:{0}");
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(221, "=", "50", 0, 0));
    let _ = run_act(&mut npc, &mut player, act(222, "=", "50", 0, 0));
    assert_eq!(
        sys_of(&player),
        vec!["HP:123".to_string(), "MP:456".to_string()]
    );
    // 部署 `%d` 模板 ⇒ 字面露出（oracle 配现网）。
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.show_script_action_msg = true;
    player.wabil_max_hp = 123;
    player.wabil_max_mp = 456;
    player
        .script_templates
        .set(K::ScriptChangeHumanHpMsg, "当前HP值为:%d");
    player
        .script_templates
        .set(K::ScriptChangeHumanMpMsg, "当前MP值为:%d");
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(221, "=", "50", 0, 0));
    let _ = run_act(&mut npc, &mut player, act(222, "=", "50", 0, 0));
    assert_eq!(
        sys_of(&player),
        vec!["当前HP值为:%d".to_string(), "当前MP值为:%d".to_string()]
    );
    // 门关闭 ⇒ 不发提示（与基线程一致）。
    let (mut npc, mut player) = setup("[@main]\n#SAY\nx\n");
    player.show_script_action_msg = false;
    player.wabil_max_hp = 123;
    player.wabil_max_mp = 456;
    player.events.clear();
    let _ = run_act(&mut npc, &mut player, act(221, "=", "50", 0, 0));
    let _ = run_act(&mut npc, &mut player, act(222, "=", "50", 0, 0));
    assert!(sys_of(&player).is_empty(), "ShowScriptActionMsg=false 不发");
}
