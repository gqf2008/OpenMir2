//! **卡 `openmir2-host-dump-seam`（tier L）**：默认关闭的宿主诊断导出（NDJSON）。
//!
//! 背景：死亡支真机 A/B（卡 `openmir2-monai-deathbranch-count`）里，RNG 面因没有「流位置」
//! 读数判「不可比」、`ProcessRunCount` 判「未采集」——活体窗口缺一条 dump 接缝。本模块提供
//! **默认关闭**、每 tick 一行的导出，让下一轮窗口不再写「未采集」。
//!
//! ## 开关与产物
//!
//! - 环境变量 [`ENV`]（`MIR2_HOST_DUMP`）= 输出文件路径；**未设/空串 ⇒ 关闭**（默认）。
//! - 多区窗口：路径含 `{zone}` ⇒ 替换为区号（例：`dump/z{zone}.ndjson`）；不含且区号 ≠ 0
//!   ⇒ 追加 `.zone<k>` 后缀（避免多区互相截断）。
//! - 文件以 `File::create` 打开（截断）；打不开 ⇒ 点名 `WRN` 后关闭（旁路仪器不杀进程）。
//! - 每 tick 一行 JSON（行尾 `\n`；`LineWriter` 逐行 flush ⇒ 强杀不丢已写行），字段：
//!   - `tick`：宿主的 tick 序号（`HostLoop.ticks`，`u64`）；
//!   - `zone`：区号（区 0 = 宿主区）；
//!   - `rng.draws`：`world.rng` 自 World 构造以来的累计取数次数（`RandomNumber::draws`）；
//!   - `rng.cursor`：`(inext, inextp)` 内部游标（`RandomNumber::cursor`，只读）；
//!   - `rng_attack`：仅在 `MIR2_RNG_ISOLATE_ATTACK` 开启时出现，口径同 `rng`；
//!   - `process_run_counts`：非零条目快照 `[[id, count], …]`，**id 升序**（跨 dense/sparse）。
//!
//! 样例行：
//! `{"tick":123,"zone":0,"rng":{"draws":4567,"cursor":[12,34]},"process_run_counts":[[7,2],[9,1]]}`
//!
//! ## 默认关闭 ⇒ 零开销（代码级）
//!
//! 关闭态：`HostDump` 只持 `enabled=false` + `None` sink + 空 `String`（无缓冲分配）；
//! [`HostDump::write_tick`] 首行一次 `bool` 判别即返回——**不取时钟、不分配、不碰世界**。
//! 牙：`disabled_gate_short_circuits_before_sink`（把门改恒真 ⇒ 计数 sink 收到字节 ⇒ 红）。
//!
//! ## 行为中性
//!
//! 开启态只读 [`mir2_world_bevy::World`] 的三项状态（`rng.draws()` / `rng.cursor()` /
//! `process_run_counts`），**不抽 RNG、不写实体、不改帧面/存档**。牙：
//! `dump_is_read_only_and_behavior_neutral`（同种子两世界逐次取数比对，导出不改变序列）。
//!
//! 与 `MIR2_RNG_LOG`（逐次 TSV trace）互不依赖：本导出在 trace 关闭时同样可用（`draws`
//! 计数器常驻于 `RandomNumber`，非 trace 专用）。

use std::fmt::Write as _;
use std::io::Write as _;

/// 开启本导出的环境变量名（值为输出文件路径；未设/空串 ⇒ 关闭）。
pub const ENV: &str = "MIR2_HOST_DUMP";

/// 每 tick 一行的宿主诊断导出（默认关闭）。
pub struct HostDump {
    enabled: bool,
    zone: u32,
    sink: Option<Box<dyn std::io::Write + Send>>,
    /// 组装一行的复用缓冲（仅开启态分配；关闭态恒空 → capacity 0）。
    buf: String,
    /// 已成功写出的行数（诊断/测试读数）。
    lines: u64,
}

impl HostDump {
    /// 从 [`ENV`] 构造；未设/空串 ⇒ 关闭。进程生命周期内只调用一次（每个 sim 线程一次）。
    #[must_use]
    pub fn from_env(zone: u32) -> Self {
        Self::from_spec(std::env::var(ENV).ok().as_deref(), zone)
    }

    /// [`Self::from_env`] 的纯函数形态（测试用；不读进程环境）。
    fn from_spec(raw: Option<&str>, zone: u32) -> Self {
        let Some(raw) = raw else {
            return Self::disabled(zone);
        };
        if raw.trim().is_empty() {
            return Self::disabled(zone);
        }
        let path = dump_path(raw, zone);
        match std::fs::File::create(&path) {
            Ok(file) => {
                crate::glog!(
                    "INF",
                    "HOST_DUMP 开启：{path}（每 tick 一行 NDJSON；zone={zone}）"
                );
                Self {
                    enabled: true,
                    zone,
                    sink: Some(Box::new(std::io::LineWriter::new(file))),
                    buf: String::new(),
                    lines: 0,
                }
            }
            Err(e) => {
                crate::glog!(
                    "WRN",
                    "HOST_DUMP 打不开 {path}: {e}（导出关闭，游戏逻辑不受影响）"
                );
                Self::disabled(zone)
            }
        }
    }

    fn disabled(zone: u32) -> Self {
        Self {
            enabled: false,
            zone,
            sink: None,
            buf: String::new(),
            lines: 0,
        }
    }

    /// 本实例是否开启（诊断读数；生产路径不消费 ⇒ 只在测试期编译）。
    #[cfg(test)]
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 已写出的行数（开启态每 tick 一条；关闭态恒 0；同样只在测试期编译）。
    #[cfg(test)]
    #[must_use]
    pub const fn lines_written(&self) -> u64 {
        self.lines
    }

    /// 写本 tick 的一行。**关闭态首行判门即返回**（不取时钟、不分配、不碰世界）。
    pub fn write_tick(&mut self, tick: u64, world: &mir2_world_bevy::World) {
        if !self.enabled {
            return;
        }
        let Some(sink) = self.sink.as_mut() else {
            return;
        };
        self.buf.clear();
        let (draws, cursor) = (world.rng.draws(), world.rng.cursor());
        let _ = write!(
            self.buf,
            "{{\"tick\":{tick},\"zone\":{},\"rng\":{{\"draws\":{draws},\"cursor\":[{},{}]}}",
            self.zone, cursor.0, cursor.1
        );
        if world.attack_isolation_enabled() {
            let (adraws, acursor) = (world.rng_attack.draws(), world.rng_attack.cursor());
            let _ = write!(
                self.buf,
                ",\"rng_attack\":{{\"draws\":{adraws},\"cursor\":[{},{}]}}",
                acursor.0, acursor.1
            );
        }
        self.buf.push_str(",\"process_run_counts\":[");
        for (i, (id, n)) in world.process_run_counts.nonzero_sorted().iter().enumerate() {
            if i > 0 {
                self.buf.push(',');
            }
            let _ = write!(self.buf, "[{id},{n}]");
        }
        self.buf.push_str("]}\n");
        if sink.write_all(self.buf.as_bytes()).is_ok() {
            self.lines += 1;
        }
        let _ = sink.flush();
    }
}

/// 多区产物路径：含 `{zone}` ⇒ 替换区号；不含且区号 ≠ 0 ⇒ 追加 `.zone<k>` 后缀。
fn dump_path(raw: &str, zone: u32) -> String {
    if raw.contains("{zone}") {
        raw.replace("{zone}", &zone.to_string())
    } else if zone == 0 {
        raw.to_string()
    } else {
        format!("{raw}.zone{zone}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_world_bevy::World;
    use std::sync::{Arc, Mutex};

    /// 计数 sink：接收的字节全文可读回（测「关闭态零写入」与「开启态逐行」）。
    struct CountingSink(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for CountingSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("sink lock").extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn dump_with_sink(enabled: bool, zone: u32) -> (HostDump, Arc<Mutex<Vec<u8>>>) {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let sink = Box::new(CountingSink(Arc::clone(&bytes)));
        let d = HostDump {
            enabled,
            zone,
            sink: Some(sink),
            buf: String::new(),
            lines: 0,
        };
        (d, bytes)
    }

    /// **A1 牙**：关闭态**一个字节都不写**——`write_tick` 的 `if !self.enabled { return; }`
    /// 是唯一的门；把门改恒真（删除/短路成 `true`）⇒ 本用例红。
    #[test]
    fn disabled_gate_short_circuits_before_sink() {
        let (mut dump, bytes) = dump_with_sink(false, 0);
        let mut world = World::new(16, 16);
        world.rng.random_below(10);
        for tick in 0..3 {
            dump.write_tick(tick, &world);
        }
        assert!(!dump.is_enabled());
        assert_eq!(dump.lines_written(), 0, "关闭态不得记行");
        assert!(
            bytes.lock().expect("bytes lock").is_empty(),
            "关闭态不得向 sink 写任何字节"
        );
    }

    /// 关闭态（生产形态）：不分配缓冲、不持有 sink。
    #[test]
    fn disabled_instance_allocates_nothing() {
        let d = HostDump::from_spec(None, 0);
        assert!(!d.is_enabled());
        assert!(d.sink.is_none());
        assert_eq!(d.buf.capacity(), 0, "关闭态缓冲必须零容量（未分配）");
        let d = HostDump::from_spec(Some("   "), 3);
        assert!(!d.is_enabled(), "空白路径等同未设");
    }

    /// **A2**：开启态每 tick 一行 NDJSON，字段齐全、计数表按 id 升序、draws/cursor 可读。
    #[test]
    fn enabled_emits_one_ndjson_line_per_tick() {
        let mut world = World::new(16, 16);
        world.rng.random_below(100);
        world.rng.random_below(100);
        world.rng.random_below(100);
        assert_eq!(world.rng.draws(), 3);
        world.set_process_run_count(7, 2);
        world.set_process_run_count(2, 1);
        let (mut dump, bytes) = dump_with_sink(true, 0);
        dump.write_tick(11, &world);
        dump.write_tick(12, &world);
        let text = String::from_utf8(bytes.lock().expect("bytes lock").clone()).expect("utf8");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "每 tick 恰一行");
        let v: serde_json::Value = serde_json::from_str(lines[0]).expect("NDJSON");
        assert_eq!(v["tick"], 11);
        assert_eq!(v["zone"], 0);
        assert_eq!(v["rng"]["draws"], 3);
        assert_eq!(v["rng"]["cursor"].as_array().expect("cursor 数组").len(), 2);
        assert_eq!(
            v["process_run_counts"],
            serde_json::json!([[2, 1], [7, 2]]),
            "非零条目按 id 升序"
        );
        assert_eq!(dump.lines_written(), 2);
        // 第二行 tick 前进、draws 不变（导出自身不抽数）。
        let v2: serde_json::Value = serde_json::from_str(lines[1]).expect("NDJSON");
        assert_eq!(v2["tick"], 12);
        assert_eq!(v2["rng"]["draws"], 3);
    }

    /// 攻击路径专用流开启时才出现 `rng_attack` 读数（关闭时不出现）。
    #[test]
    fn attack_stream_reported_only_when_isolation_enabled() {
        let mut world = World::new(16, 16);
        let (mut dump, bytes) = dump_with_sink(true, 0);
        dump.write_tick(0, &world);
        world.enable_attack_isolation(123);
        world.rng_attack.random_below(10);
        dump.write_tick(1, &world);
        let text = String::from_utf8(bytes.lock().expect("bytes lock").clone()).expect("utf8");
        let lines: Vec<&str> = text.lines().collect();
        let v0: serde_json::Value = serde_json::from_str(lines[0]).expect("NDJSON");
        assert!(v0.get("rng_attack").is_none(), "未隔离时不得报专用流");
        let v1: serde_json::Value = serde_json::from_str(lines[1]).expect("NDJSON");
        assert_eq!(v1["rng_attack"]["draws"], 1);
    }

    /// **A3 牙**：导出只读——同种子两世界逐次取数必须逐值相同，且导出不动 draws/cursor。
    /// 牙：在 `write_tick` 里顺手抽一次数（或推进游标）⇒ 红。
    #[test]
    fn dump_is_read_only_and_behavior_neutral() {
        let mut dumped = World::new(16, 16);
        let mut control = World::new(16, 16);
        dumped.rng = mir2_shared::rng::RandomNumber::with_seed(99);
        control.rng = mir2_shared::rng::RandomNumber::with_seed(99);
        let (mut dump, _bytes) = dump_with_sink(true, 0);
        for tick in 0..5u64 {
            dump.write_tick(tick, &dumped);
            let a = dumped.rng.random_below(1_000);
            let b = control.rng.random_below(1_000);
            assert_eq!(a, b, "导出不得改变 RNG 抽数序列（tick {tick}）");
        }
        assert_eq!(dumped.rng.draws(), control.rng.draws());
        assert_eq!(dumped.rng.cursor(), control.rng.cursor());
        assert_eq!(dumped.rng.draws(), 5);
    }

    /// 多区路径规则：`{zone}` 替换 / 非 0 区加后缀（多区不得互相截断）。
    #[test]
    fn dump_path_zone_rules() {
        assert_eq!(dump_path("out/nd.json", 0), "out/nd.json");
        assert_eq!(dump_path("out/nd.json", 3), "out/nd.json.zone3");
        assert_eq!(dump_path("out/z{zone}.json", 0), "out/z0.json");
        assert_eq!(dump_path("out/z{zone}.json", 3), "out/z3.json");
    }
}
