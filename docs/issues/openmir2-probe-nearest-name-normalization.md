# probe `kill.track: nearest:<名>` 名字匹配归一（delphi 展示名尾随反斜杠）

> 卡：`openmir2-probe-nearest-name-normalization`。分支 `card/probe-nearest-name-normalization`，
> base = master `407d1d885`。类型：工具（`tools/probe/mir2_probe.py`），不涉产品代码。

## 1. 现象与根因（2026-12-06 真机窗口实测）

`kill` 步的寻靶模式 `track: nearest:<名>` 用 **全名精确相等** 匹配可见对象的展示名：

```
_track_candidates(): elif r.get("name") != tr["name"]: continue
```

现网部署 `String.conf` 的 delphi 名字模板（栈启动行 `NAME_TEMPLATE_EFFECTIVE delphi`）：

```
[String] HumanShowName=%chrname\%guildname\%dearname
```

无行会 / 无配偶时两个空字段照样展开，`SM_TURN(10)` / `SM_USERNAME(42)` 名尾的 ShowName
带 **尾随反斜杠**（真机实测 `loadbot10` + 三个 `\`，即 `loadbot10\\`；帧里 EDCode 原文如此，
不是解码伪影——`frames.ndjson` 的 `body_hex` 为 `6c6f496c6c6e3f777061586778786c6c`）。
场景写 `nearest:loadbot10` ⇒ 候选恒 0 ⇒ kill 步 `fail-closed` 拒绝空打
（`目标已消失/死亡，拒绝空打…可见集：name=loadbot10\\`）。

窗口失败证据（不改期望、按实测记 BLOCKED）：
`E:/UserTemp/window-20261206/s4-blocked-200847/`（attacker/victim 帧 + 48 的 `RESULT-48.log`）。
该轮零消耗：无 `CM_HIT`、无 `PK_SETTLE`、`PkPoint=0/0`。

## 2. 修法（只动比较侧）

新增 `display_name_key(name) = (name or "").rstrip("\\")`，`_track_candidates` 的两侧
（帧里的 `r["name"]` 与选择器 `tr["name"]`）都过这个键再**全名相等**比较：

* **不做**前缀 / 子串 / 包含匹配（`loadbot1` 不得命中 `loadbot10`/`loadbot11`）；
* **不改写**帧里的原始名字（`frames.ndjson` 证据保持原文，`visible_actors` 报错也照旧显示原文）；
* 归一范围仅「尾部反斜杠」，与 delphi 模板后缀一一对应；不引入大小写/空白归一。

## 3. 自测牙（红→绿证据）

`_selftest_kill_track` 新增两牙（离线合成帧，<1s）：

* **牙 k**：帧名 `loadbot10\\`（三反斜杠）↔ 选择器 `nearest:loadbot10` 必须命中并出手；
  反向（帧干净、选择器带三反斜杠）同样命中 ⇒ 证明**两侧**归一。
* **牙 l**：帧 `loadbot10` + `loadbot11`，选择器 `nearest:loadbot1` 必须 **0 候选、不发 CM_HIT**。

红检（把 `display_name_key` 变异成恒等）：`mir2_probe.py --selftest` rc=2，
`dsl-kill-track` 报 `目标已消失/死亡…可见集：name=loadbot10\\` ⇒ 牙会咬。
恢复后 rc=0（`mir2_probe selftest: OK`）。

## 4. 交付与边界

* 改动文件：`tools/probe/mir2_probe.py`（`display_name_key` + `_track_candidates` 比较 + 牙 k/l + 牙清单文案）。
* 不改：场景 DSL schema、`actor:<id>` 选择器、`target_xy` 固定格模式、探针发送帧。
* 回归面：`tool_selftest_gate`（`mir2_probe --selftest` 在册）应保持全绿；`--check-scenario`
  对既有场景语义不变（选择器取值未被改写）。
