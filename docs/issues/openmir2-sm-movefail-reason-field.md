# SM_MOVEFAIL(28) 无原因字段：客户端只看到失败、看不到为什么（登记，不排期）

> 状态：**登记已交（docs-only）**，2026-12-07 openmir2-84（线程
> `openmir2-sm-movefail-reason-field`，claim ts=1796654967，ref `f55d4508…`）。
> 判据分级：**L**（协议事实登记；不改帧、不改发送路径、不排期）。
> 一句话：28 帧的 body 只有 `CharDesc{Feature,Status}`（oracle 8B / 冻结客户端按 12B 解），
> 没有原因字段；客户端无法区分「被挡 / 超速 / 目标不在自身格」。本卡只登记三个候选方案与
> 各自对冻结客户端的兼容性，**当前不实施**。

## 1. 协议事实

- **oracle 出站**（`src/M2Server/Player/PlayObject.Message.cs:1468-1474` 的 `RM_MOVEFAIL` 支）：
  `ClientMsg = MakeMessage(SM_MOVEFAIL, ActorId, CurrX, CurrY, Dir)`；尾
  `EDCode.EncodePacket(CharDesc{Feature=GetFeatureToLong(), Status=CharStatus})` ⇒ **8B 尾**，
  **没有任何原因/错误码字段**。
- **冻结客户端**（客户端源码不在本仓）：`SM_MOVEFAIL` 支只做 `ActionFailed` / `ActionLock := False` /
  `RecalcAutoMovePath`，再用帧头 `Recog/param/tag/series`（= ActorId / x / y / dir）发 `SM_TURN`；
  尾部按 `SizeOf(TCharDesc)`=12B 解（`Feature/Status/StatusEx`），其中 `StatusEx` 走 `IPInfo`→
  `Actor.m_nIPowerLvl`。oracle 只发 8B ⇒ 客户端越界读到的 `StatusEx` 是旧栈值；**功能面不要求
  12B**（`Feature/Status` 正是前 8B）。Rust 侧对应：`smframe::sm_movefail`（oracle 8B，默认）与
  `smframe::sm_movefail_client`（客户端 12B，仅 `MIR2_CLIENT_MOVEFAIL_LAYOUT` 显式打开），
  选路 `smframe::sm_movefail_frame`；偏离已登记 **D-10**（`mir2-rs/tests/parity/whitelist.md:34`）。
- **生产触发点**（Rust `lib.rs` 的 `send_movefail`，三处调用）：
  1. 走/跑请求被拒或完全没动（`!outcome.moved`）；
  2. 动了但没到请求格（骑乘跑被碰撞截断的典型）；
  3. 攻击目标不在自身格（`ClientHitXY` 失败且 `delayTime == 0`）。
  三者在 oracle 都是 `SendRefMsg(RM_MOVEFAIL, 0, 0, 0, 0, "")`，客户端收到的帧逐字节同形。
- **后果**：客户端/探针只能看到「失败 + 服务端认可的 x/y/dir」，不能区分失败原因；窗口与 bot
  侧只能从服务端日志推断。对玩家而言，表现为「按了没动」而无原因提示。

## 2. 三个候选方案（只登记，不选型）

### 方案 A：不改协议（维持现状；原因只进服务端侧）

- 帧逐字节不变；可在服务端日志/遥测里给原因分类（现状日志已有 `DBG` 行）。
- **冻结客户端兼容性：完全不变**（零风险、零收益——客户端仍不可见原因）。
- 代价：对玩家/客户端无改善；探针仍要靠日志。

### 方案 B：复用已有字段（`CharDesc.StatusEx` 或 `Feature/Status` 空位）

- `StatusEx` 只在冻结客户端 12B 布局下存在，且已被客户端消费为 `IPInfo`→`m_nIPowerLvl`；
  塞原因码会改变该属性的语义（显示/内部值），必须先打开 **D-10** 的 12B 布局。
- `Feature`/`Status` 是外观/状态位掩码，客户端实时使用；挑「空位」需要逐位证明冻结客户端
  不用，且 oracle 侧取值会偏离。
- **冻结客户端兼容性：需 D-10 开关 + 逐位/逐字节论证 + 真机真客户端验证；默认关闭时 oracle
  逐字节不变**。属行为面改动，若实施必须 D-* + Owner 授权。

### 方案 C：扩 body（在 CharDesc 后追加原因字段）

- 默认（oracle 8B）追加会改变线缆字节 ⇒ 与 oracle 不再逐字节一致；只能挂在**默认关闭**的
  `MIR2_*` 开关下（例如与 D-10 的 12B 布局同开，在 12B 之后追加 1B 原因码）。
- 冻结客户端 `DecodeBuffer` 按固定 12B 拷贝；**推断**尾部多出的字节不被消费（需真机真客户端
  验证，不能只靠读客户端源码下结论）。旧客户端若对多余字节做长度校验则不成立。
- **冻结客户端兼容性：默认（开关关）= oracle 逐字节；开关开 = 新字节，需真机证据**。
  实施必须 D-* + Owner 授权 + 默认关闭 + 逐字节回归。

## 3. 若将来实施的门槛（本卡不执行）

1. 选型须走 **D-* 偏离登记**并获 **Owner 授权**（改对外协议属契约变更）。
2. 必须走 `MIR2_*` 环境开关、**默认关闭**；开关关时 28 帧逐字节等于 oracle（现有帧对拍钉住）。
3. 需要真机真客户端验证「多余字节被忽略」与「原因码可读」，不能只靠源码推断。
4. 白名单、部署说明、探针/编排文档同步；新增行为有测试与回归。

## 4. 非目标

- 不改任何现有帧、不改 Rust/C# 现有发送路径、不改冻结客户端、不排期。
- 不把 28 并入 D-9 家族（D-10 已明确 28 独立开关）。

## 5. 证据锚

- oracle：`src/M2Server/Player/PlayObject.Message.cs:1468-1474`；触发点 `:850`、`:1018`、`:1038`、
  `:1069`、`:1089`、`:1099`、`:1128`、`:1148`、`:1176`、`:1196`、`:1202`、`:1239`（攻击目标不在位）。
- 尾结构：`src/OpenMir2/Packets/ClientPackets/CharDesc.cs`（`Feature`/`Status` i32）。
- Rust：`mir2-rs/bins/game-svr/src/smframe.rs` 的 `sm_movefail` / `sm_movefail_client` /
  `sm_movefail_frame` / `movefail_layout_flag`；`mir2-rs/bins/game-svr/src/lib.rs` 的 `send_movefail`。
- 偏离登记：`mir2-rs/tests/parity/whitelist.md:34`（D-10）。
