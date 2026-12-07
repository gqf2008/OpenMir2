//! 卡 `openmir2-oracle-defect-gm-script`（T-317/T-318）：`MIR2_ORACLE_DEFECTS=literal`
//! **字面臂**的进程级接线。
//!
//! 为什么放在独立集成测试里：开关是**进程内一次性**（`OnceLock`）——只有独立进程才能既验证
//! 「默认 = 修复臂」又验证「literal = oracle 字面臂」。单元测试直接构造 `OracleDefects`
//! 枚举走纯函数（`dispatch::execution_handler_for`），不依赖环境变量。

use mir2_shared::oracle_defects::{self, OracleDefects};

#[test]
fn literal_env_arm_disables_oracle_defect_fixes() {
    // ① 未安装前默认 = 修复臂（生产默认）。
    assert_eq!(oracle_defects::current(), OracleDefects::Fixed);

    // ② 经生产入口（`var_os` + `to_str`）安装 `literal` ⇒ 字面臂。
    std::env::set_var("MIR2_ORACLE_DEFECTS", "literal");
    let mode = oracle_defects::install_from_env().expect("literal 合法");
    assert_eq!(mode, OracleDefects::Literal);
    assert_eq!(oracle_defects::current(), OracleDefects::Literal);

    // ③ A20 字面臂：`DELAYCALL(346)` 回到 oracle 未注册（脚本静默跳过）。
    assert_eq!(
        mir2_script::engine::dispatch::execution_handler(346),
        None,
        "字面臂：DELAYCALL 未注册（oracle 字面）"
    );
    assert!(!mir2_script::engine::dispatch::execution_registered(346));
    // `DelayGoto(345)` 两臂都走机械表。
    assert_eq!(
        mir2_script::engine::dispatch::execution_handler(345),
        Some("ActionOfDelayCall")
    );

    // ④ 重复安装 ⇒ 拒绝（运行中不可改）。
    assert!(oracle_defects::install_from_env().is_err(), "只能安装一次");
    assert_eq!(oracle_defects::current(), OracleDefects::Literal);
}
