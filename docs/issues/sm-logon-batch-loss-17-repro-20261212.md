# B7 · SM_LOGON 非撞号整批丢失（17 条）· 旧树重建复跑（2026-12-12）

- 窗口：11:58–12:30（放行单 master rev `cd356ec6d96aac4a70e4a3a1e3facd780b704744` 实测；硬收 12:35）
- 旧件：**b47d005a5 的原始字节未冻结**（旧 stack `E:\...\worker-83\...\mir2-server.exe` sha256 `bc9857bc…` 已不存在；旧 BotSrv 构建全盘未找到）。经 opc-b9「放行 A」：**从 b47d 树重建**，标注「重建件（源树 b47d005a5，非原始字节）」。
- 重建：
  - **构建用 1.99.0（stable-x86_64-pc-windows-msvc，证据：`E:/target-b7-b47d/.rustc_info.json` 11:59:49 记录 `host: x86_64-pc-windows-msvc` + sysroot `E:\caches\.rustup	oolchains\stable-x86_64-pc-windows-msvc`，二进制内嵌 sysroot 同路径）；环境默认 rustc 1.98.1（gnu，preflight/rebuilt-artifacts 的事后读数；rustc-used.txt 为 12:09 事后读数，不代表构建时选择）**；cargo 1.99.0；debug profile（复刻旧 `SERVER_EXE_BUILD Debug-Fallback`）
  - mir2-server.exe sha256 `9e6c44e4b56a8679ff9431f9b21f6adee37a1287e96616c1c960561e4317cf54`（E:/target-b7-b47d/debug/）
  - dotnet 9.0.313；BotSrv.exe sha256 `b34aab43…`、BotSrv.dll sha256 `af1524b8…`，DLL 版本 `1.0.0+b47d005a59d03a1fd4ca6cded2509ec4f519cfd8`
  - 源树 worktree：E:/UserFleet/b7-b47d-build（b47d005a5，detached）
- 端口档（栈 pid.json 实采）：game-svr 15000、db-srv 16000/15100/15700、login-srv 15500/15600、login-gate 17000、sel-gate 17100、game-gate 17600。mysql 3306 为外部依赖（既有）。
- 预检：起栈前 cargo/rustc/dotnet/zig 进程数=0；15xxx/17xxx 无监听；起栈后上述端口起监听，收窗已 STOP（全端口 DOWN）。

## 判据（原样，不调）

F3 复核口径（`smlogon-misdelivery-20261115/align.py` join：gate「开始连接」↔ server「新用户链接/会话验证通过/进世界 entity」↔ bot「SM_LOGON actor」）：
自身帧（bot 收到的 SM_LOGON actor == 服务端该 chr 的 entity）×200；无自身帧；其中 **sid 唯一**者为 batch-loss 候选；重复 sid 组的先建连者/接收者单列；错投 = bot 收到他人的 actor。

**判据自检（同一脚本跑旧归档 rust200-final，原文）**：
```
连接(本运行)=200 distinct_sid=195 重复sid组=5
服务端进世界=200 bot收到SM_LOGON=181
自身帧 180/200；无自身帧 20；错投事件 3
== batch-loss 候选（无自身帧且 sid 唯一）: 16 ==
```
⇒ 与 F3 的 180/20/3/5 组/195 完全一致；唯「sid 唯一」计数本脚本得 **16**（20 − 4：49/55/98 三个先建连者 + 接收者 192 的 sid=101 也非唯一），F3 文字写 17（20 − 3，只扣先建连者）。**口径歧义原样上报，未改脚本凑数。**

## 三次复跑（200 档 / hold 60s / stagger 20ms / 同一重建栈）

RUN 1：`连接=225 distinct_sid=223 重复组=2；进世界=200；自身帧 199/200；无自身帧 1（loadbot79）；错投 0；sid 唯一候选=1`
RUN 2：`连接=228 distinct_sid=226 重复组=2；进世界=200；自身帧 199/200；无自身帧 1（loadbot124）；错投 0；sid 唯一候选=1`
RUN 3：`连接=200 distinct_sid=199 重复组=1；进世界=200；自身帧 200/200；无自身帧 0；错投 0；sid 唯一候选=0`

（原文见 criteria-run1/2/3.txt；load_gate report 的 world_ok=199/199/200。三份 load_gate verdict=RED，唯一 fails 均为「缺 tick 样本 tick_p99_ms=None」——与旧归档 F5 同因同口径，非 batch-loss 红。）

## A1 结论（按卡面）

- **整批丢失 0/3 复现**（旧归档基线 20 无自身帧含 3 错投；重建件三次分别 1/1/0 单例无自身帧、错投 0）。
- 单例 loadbot79/loadbot124 未归层（本轮无 MISDELIVER 插桩日志），属非整批单点，不构成 17 条现象的复现。
- 条件差异：①重建件非原始字节、构建工具链 1.99.0 stable-msvc（旧构建工具链未记录）；②run1/run2 连接数 225/228 > 200、run3 恰为 200——多出的 25/28 条连接均**未进入世界**（「进世界」恰 200 行），是同一批 bot 的登录重试/重连，按 chr 逐个 join 的自身帧判定不受影响，**不改变 0/3 结论**；③旧轮 probe_sent=9923，本三轮 probe_sent=0（动作探针未发，不影响 SM_LOGON 自身帧判据）。

## 产物 sha256

清单 `artifacts.sha256.txt` **于收栈落盘之后重新生成**（生成时点见文件首行 `# generated_at`；此前 12:09:35 版早于 db-srv/game-svr/login-srv `.out.log` 落盘 12:09:36–37，三件不符，已作废）。`sha256sum -c artifacts.sha256.txt` 全量通过（原文见 `artifacts-check.txt`）。覆盖：report.json×3、bots.log×3、6 个 stack 日志、analyze_b7.py。report.json：
`run-1 dfd3f5d5…`、`run-2 e6f552c7…`、`run-3 0dbedc1d…`。

## 残留物

- E:/UserFleet/b7-b47d-build（b47d 重建 worktree）、E:/target-b7-b47d（debug target）、E:/UserFleet/evidence-windowB7-sm-logon-20261212（证据）。均保留，等你处理指示（删除需授权）。
