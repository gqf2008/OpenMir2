// M2 世界/AOI 金标准：桩类型 + **逐字拷贝**的 oracle 函数体。
// 拷贝来源与行号标注在各函数上方；函数体一行未改（只把成员外壳换成桩）。

using System;
using System.Collections.Generic;

namespace WorldGolden
{
    /// <summary>虚拟时钟：C# 侧读 HUtil32.GetTickCount()，这里桩成由驱动推进的毫秒时钟。</summary>
    public static class VirtualClock
    {
        public static long Now;

        public static void Advance(long ms) => Now += ms;
    }

    /// <summary>桩：HUtil32.GetTickCount()（oracle 里返回墙钟毫秒）。</summary>
    public static class HUtil32
    {
        public static int GetTickCount() => (int)VirtualClock.Now;
    }

    public static class LogService
    {
        public static void Error(string s) { /* 桩：对拍不需要日志 */ }
        public static void Warn(string s) { }
    }

    /// <summary>src/Modules/SystemModule/Data/CellType.cs（逐字拷贝）。</summary>
    public enum CellType : byte
    {
        Event = 1,
        Play = 2,
        Item = 3,
        MapRoute = 4,
        MapEvent = 5,
        Door = 6,
        Roon = 7,
        Merchant = 8,
        Monster = 9,
        SavleMonster = 10,
        CastleDoor = 11
    }

    /// <summary>src/Modules/SystemModule/Data/CellObject.cs（逐字拷贝，去掉属性包装）。</summary>
    public struct CellObject
    {
        public int CellObjId;
        public CellType CellType;
        public bool ActorObject;
        public int AddTime;
    }

    public enum CellAttribute : byte
    {
        Walk = 0,
        HighWall = 1,
        LowWall = 2
    }

    /// <summary>src/Modules/SystemModule/Data/MapCellInfo.cs（逐字拷贝；ObjList 用 List 替 NativeList）。</summary>
    public class MapCellInfo
    {
        public List<CellObject> ObjList = new List<CellObject>();
        public CellAttribute Attribute = CellAttribute.Walk;

        public int Count => ObjList == null ? 0 : ObjList.Count;
        public bool Valid => Attribute == CellAttribute.Walk;
        public bool IsAvailable => ObjList?.Count > 0;

        public void Add(CellObject cell) => ObjList.Add(cell);
        public void Remove(int index) => ObjList.RemoveAt(index);
        public void Clear() => ObjList.Clear();
        public void SetAttribute(CellAttribute a) => Attribute = a;
    }

    /// <summary>src/Modules/SystemModule/Enums/VisibleFlag.cs。</summary>
    public enum VisibleFlag : byte
    {
        Hidden = 0,
        Invisible = 1,
        Show = 2
    }

    public class VisibleBaseObject
    {
        public ActorStub BaseObject;
        public VisibleFlag VisibleFlag;
    }

    /// <summary>ActorMgr 等价物：按 id 查对象（C# 侧是字典）。</summary>
    public static class ActorMgr
    {
        public static readonly Dictionary<int, ActorStub> Map = new Dictionary<int, ActorStub>();

        public static ActorStub Get(int id) => Map.TryGetValue(id, out ActorStub a) ? a : null;
        public static void Add(int id, ActorStub a) => Map[id] = a;
        public static void Clear() => Map.Clear();
    }

    /// <summary>
    /// BaseObject 的桩：字段名与 oracle 一致，函数体照抄。
    /// </summary>
    public partial class ActorStub
    {
        public int ActorId;
        public string ChrName = "";
        public int CurrX;
        public int CurrY;
        public byte ViewRange = 5; // BaseObject.cs:383
        public byte Race = 0;      // ActorRace.Play
        // `BaseObject.CellType`（`BaseObject.cs:97`；PlayObject.cs:1034 = Play、
        // AnimalObject.cs:86 = Monster、NormNpc.cs:50 = Merchant）。只在
        // `MoveToMovingObject` 的 `moveObject.CellObjId == 0` 支被读。
        public CellType CellType;
        // `BaseObject.SearchTime/SearchTick`（`BaseObject.cs:271/275`；ctor `:441-442`）。
        // 玩家 `PlayObject` ctor 覆盖为常量 `SearchTime = 1000`、`SearchTick = GetTickCount()`
        // （`PlayObject.cs:899-901`）；世界循环按 `(now - SearchTick) > SearchTime` 节流
        // （`WorldServer.cs:663`）。本夹具只对 **Race==Play** 建模该节拍（怪/卫士/NPC/商人的
        // 扫描节拍在 Rust 侧本片不动，故夹具保持每 tick 扫描）。
        public int SearchTime;
        public int SearchTick;
        public ActorStub Master;   // C# 里是 IActor
        public bool Death;
        public bool Invisible;
        public bool Ghost;
        public bool FixedHideMode;
        public bool ObMode;
        public bool NastyMode;
        public bool WantRefMsg;
        /// <summary>`AnimalObject.IsSlave`（`AnimalObject.cs:54`）。</summary>
        public bool IsSlave;
        /// <summary>
        /// `RM_UPDATEVIEWRANGE` 消息队列（`PlayObject.cs:3136` 入队、`MonsterObject.cs:177-185` 出队）。
        /// 本夹具与世界侧 parity 驱动一样**不启用怪物 AI / 不消费**消息；队列保留为语义证据。
        /// </summary>
        public List<int> PendingViewUpdates = new List<int>();
        public bool AddToMaped;
        public bool IsVisibleActive;
        public List<VisibleBaseObject> VisibleActors = new List<VisibleBaseObject>();
        // ---------- `BaseObject.TargetCret` / `TargetFocusTick`（`BaseObject.cs:286/290`，T-355 R2 补齐） ----------
        // 默认 `null` / `0`（与 C# 字段初值一致）；只经 `SetTargetCreat` 写入、`ClearTargetCreat` 清除。
        public ActorStub TargetCret;
        public int TargetFocusTick;
        public EnvirnomentStub Envir;

        // ---------- 卡 openmir2-window-samecell-fixture：dup 推挤状态/方向（PlayObject.cs:94/98/258/913；BaseObject.cs:856） ----------
        public byte Dir;
        public int CheckDupObjTick;   // ctor `PlayObject.cs:913` = GetTickCount()（静态实体构造于 clock 0）
        public bool BoDuplication;    // `PlayObject.cs:94`
        public int DupStartTick;      // `PlayObject.cs:98`
        public int WalkTick;          // `BaseObject.cs:874-877`（Race>=Animal 的推挤加时；玩家不走）

        public string MapName = "0";

        // ---------- 卡 openmir2-p7-push-butch-golden：butch/butcheffect 生成期字段 ----------
        //
        // `BaseObject.BodyLeathery`（`BaseObject.cs:186`，byte，ctor 缺省 50）、
        // `AnimalObject.MeatQuality`（ushort，ctor 缺省 0）、`BaseObject.Skeleton`/`Animal`
        // （`BaseObject.cs:161` / `:??`）、`DeathTick`（`PlayObject.Operate.cs:744` 屠宰者写）。
        public byte BodyLeathery = 50;
        public ushort MeatQuality;
        public bool Skeleton;
        public bool Animal;
        public int DeathTick;

        /// <summary>
        /// **作用域记录器**（卡 openmir2-p7-push-butch-golden）：非 null 时 `SendRefMsg` 把
        /// `(actor, param1, param2, param3)` 记入本表。只在驱动显式执行 `push` 命令期间挂上，
        /// 保证 dup 推挤段（`Program.cs` 3.5 的 `CharPushed`）不污染 golden。
        /// </summary>
        public List<(int actor, byte param1, int param2, int param3)> RefMsgSink;

        public string Format(string s, params object[] args) => string.Format(s, args);
        public void KickException() { /* 桩 */ }
        public void Dispose(VisibleBaseObject v) { /* 桩 */ }

        // ---------- 卡 openmir2-window-samecell-fixture：dup 推挤（函数体逐字拷贝；SendRefMsg 桩化） ----------

        /// <summary>`Messages.RM_PUSH`（`src/OpenMir2/Messages.cs:694`；本夹具只用于 SendRefMsg 桩参数）。</summary>
        public const int RM_PUSH = 8092;

        // ---------- src/M2Server/Actor/BaseObject.cs:820-852 逐字拷贝 ----------
        public byte GetBackDir(byte nDir)
        {
            byte result = 0;
            switch (nDir)
            {
                case 0:  // Direction.Up
                    result = 4;  // Down
                    break;
                case 4:  // Down
                    result = 0;  // Up
                    break;
                case 6:  // Left
                    result = 2;  // Right
                    break;
                case 2:  // Right
                    result = 6;  // Left
                    break;
                case 7:  // UpLeft
                    result = 3;  // DownRight
                    break;
                case 1:  // UpRight
                    result = 5;  // DownLeft
                    break;
                case 5:  // DownLeft
                    result = 1;  // UpRight
                    break;
                case 3:  // DownRight
                    result = 7;  // UpLeft
                    break;
            }
            return result;
        }

        // ---------- src/M2Server/Actor/BaseObject.cs:977-1040 逐字拷贝（clamp 语义：越界原样返回 true） ----------
        public bool GetFrontPosition(ref short nX, ref short nY)
        {
            EnvirnomentStub envir = Envir;
            nX = (short)CurrX;
            nY = (short)CurrY;
            switch (Dir)
            {
                case 0:  // Up
                    if (nY > 0) { nY -= 1; }
                    break;
                case 1:  // UpRight
                    if ((nX < (envir.Width - 1)) && (nY > 0)) { nX++; nY -= 1; }
                    break;
                case 2:  // Right
                    if (nX < (envir.Width - 1)) { nX++; }
                    break;
                case 3:  // DownRight
                    if ((nX < (envir.Width - 1)) && (nY < (envir.Height - 1))) { nX++; nY++; }
                    break;
                case 4:  // Down
                    if (nY < (envir.Height - 1)) { nY++; }
                    break;
                case 5:  // DownLeft
                    if ((nX > 0) && (nY < (envir.Height - 1))) { nX -= 1; nY++; }
                    break;
                case 6:  // Left
                    if (nX > 0) { nX -= 1; }
                    break;
                case 7:  // UpLeft
                    if ((nX > 0) && (nY > 0)) { nX -= 1; nY -= 1; }
                    break;
            }
            return true;
        }

        // ---------- src/M2Server/Actor/BaseObject.cs:854-898 逐字拷贝 ----------
        public int CharPushed(byte nDir, byte nPushCount)
        {
            short nx = 0;
            short ny = 0;
            int result = 0;
            byte olddir = Dir;
            Dir = nDir;
            byte nBackDir = GetBackDir(nDir);
            for (int i = 0; i < nPushCount; i++)
            {
                GetFrontPosition(ref nx, ref ny);
                if (Envir.CanWalk(nx, ny, false))
                {
                    if (Envir.MoveToMovingObject(CurrX, CurrY, this, nx, ny, false))
                    {
                        CurrX = nx;
                        CurrY = ny;
                        SendRefMsg(RM_PUSH, nBackDir, CurrX, CurrY, 0, "");
                        result++;
                        if (Race >= 50)  // ActorRace.Animal（`Race.cs:24`）
                        {
                            WalkTick = WalkTick + 800;
                        }
                    }
                    else
                    {
                        break;
                    }
                }
                else
                {
                    break;
                }
            }
            Dir = nBackDir;
            if (result == 0)
            {
                Dir = olddir;
            }
            return result;
        }

        /// <summary>
        /// 桩：`BaseObject.SendRefMsg`（`BaseObject.Message.cs:385`）。
        /// 本夹具的 golden 判据是位置/可见集；`RM_PUSH` 的收件人解析与 SM 编码在主栈宿主，不入 golden。
        /// </summary>
        public void SendRefMsg(int wIdent, byte nParam1, int nParam2, int nParam3, int nParam4, string sMsg)
        {
            // 卡 openmir2-p7-push-butch-golden：作用域记录器（golden 输出行，不是协议帧）。
            RefMsgSink?.Add((ActorId, nParam1, nParam2, nParam3));
        }

        // ---------- src/M2Server/Actor/BaseObject.ViewRange.cs:12 逐字拷贝 ----------
        // ---------- src/M2Server/Actor/BaseObject.Base.cs:557-586 逐字语义（外壳参数 IActor→ActorStub） ----------
        public virtual void SetTargetCreat(ActorStub baseObject)
        {
            TargetCret = baseObject;
            TargetFocusTick = HUtil32.GetTickCount();
        }

        protected virtual void DelTargetCreat()
        {
            // 注：真实 `BaseObject.DelTargetCreat`（`BaseObject.Base.cs:563-566`）只清 `TargetCret`；
            // `AnimalObject` override（`AnimalObject.cs:151-156`）追加 `TargetX/TargetY = -1`，
            // 本桩无 `TargetX/TargetY` 字段亦无玩家消费者，故与 Rust `clear_target_creature_impl`
            // 的玩家可见结果等价（生产 `clear_target_creature_impl` 另写 `target_x/y = -1`）。
            TargetCret = null;
        }

        protected void ClearTargetCreat(ActorStub baseObject)
        {
            if (VisibleActors.Count > 0)
            {
                for (int i = 0; i < VisibleActors.Count; i++)
                {
                    if (VisibleActors[i] == null)
                    {
                        continue;
                    }
                    if (VisibleActors[i].BaseObject == baseObject)
                    {
                        VisibleActors.RemoveAt(i);
                        break;
                    }
                }
            }
            DelTargetCreat();
        }

        /// <summary>
        /// `MonsterTickGate.TargetFocusExpired`（`MonsterTickGate.cs:46-49`）→
        /// `TickGate.ElapsedBeyond`（`src/OpenMir2/TickGate.cs:21-24`）逐字语义：
        /// `last == 0 || unchecked(now - last) > interval`（墙钟由虚拟时钟 `HUtil32.GetTickCount()` 提供）。
        /// </summary>
        public bool TargetFocusExpired(int focusTick, int interval)
        {
            return focusTick == 0 || unchecked(HUtil32.GetTickCount() - focusTick) > interval;
        }

        /// <summary>
        /// `BaseObject.Run` 的 `TargetCret` 清理段（`src/M2Server/Actor/BaseObject.Base.cs:112-117`）逐字逻辑，
        /// 由外层按 `race == Play &amp;&amp; !Ghost` 驱动调用（与 Rust `cleanup_players_target_cret_post_aoi` 同口径）。
        /// </summary>
        public void BaseRunTargetCretCleanup()
        {
            // 清理目标对象
            if (TargetCret != null)
            {
                if (TargetFocusExpired(TargetFocusTick, 30000) || TargetCret.Death || TargetCret.Ghost || (TargetCret.Envir != Envir) || (Math.Abs(TargetCret.CurrX - CurrX) > 15) || (Math.Abs(TargetCret.CurrY - CurrY) > 15))
                {
                    ClearTargetCreat(TargetCret);
                }
            }
        }

        public virtual void UpdateVisibleGay(ActorStub baseObject)
        {
            bool boIsVisible = false;
            VisibleBaseObject visibleBaseObject;
            if ((baseObject.Race == 0) || (baseObject.Master != null))// 如果是人物或宝宝则置TRUE
            {
                IsVisibleActive = true;
            }
            for (int i = 0; i < VisibleActors.Count; i++)
            {
                visibleBaseObject = VisibleActors[i];
                if (visibleBaseObject.BaseObject == baseObject)
                {
                    visibleBaseObject.VisibleFlag = VisibleFlag.Invisible;
                    boIsVisible = true;
                    break;
                }
            }
            if (boIsVisible)
            {
                return;
            }
            visibleBaseObject = new VisibleBaseObject
            {
                VisibleFlag = VisibleFlag.Show,
                BaseObject = baseObject
            };
            VisibleActors.Add(visibleBaseObject);
        }

        // ---------- src/M2Server/Actor/BaseObject.ViewRange.cs:57 逐字拷贝 ----------
        public virtual void SearchViewRange()
        {
            // `PlayObject` 覆写 `SearchViewRange`（`PlayObject.cs:3073`），与基类不同；
            // 夹具按 `Race == Play(0)` 分派（C# 里是虚函数覆写，这里用同一桩按类分派）。
            if (Race == 0)
            {
                SearchViewRangePlay();
                return;
            }
            SearchViewRangeBase();
        }

        private void SearchViewRangeBase()
        {
            const string sExceptionMsg = "[Exception] TBaseObject::SearchViewRange {0} {1} {2} {3} {4}";
            if (Envir == null)
            {
                LogService.Error("SearchViewRange nil PEnvir");
                return;
            }
            int n24 = 0;
            IsVisibleActive = false;// 先置为FALSE
            for (int i = 0; i < VisibleActors.Count; i++)
            {
                VisibleActors[i].VisibleFlag = VisibleFlag.Hidden;
            }
            short nStartX = (short)(CurrX - ViewRange);
            short nEndX = (short)(CurrX + ViewRange);
            short nStartY = (short)(CurrY - ViewRange);
            short nEndY = (short)(CurrY + ViewRange);
            try
            {
                for (short nX = nStartX; nX <= nEndX; nX++)
                {
                    for (short nY = nStartY; nY <= nEndY; nY++)
                    {
                        MapCellInfo cellInfo = Envir.GetCellInfo(nX, nY, out bool cellSuccess);
                        if (cellSuccess && cellInfo.IsAvailable)
                        {
                            n24 = 1;
                            int nIdx = 0;
                            while (true)
                            {
                                if (cellInfo.Count <= nIdx)
                                {
                                    break;
                                }
                                CellObject cellObject = cellInfo.ObjList[nIdx];
                                if (cellObject.ActorObject)
                                {
                                    if ((HUtil32.GetTickCount() - cellObject.AddTime) >= 60 * 1000)
                                    {
                                        cellInfo.Remove(nIdx);
                                        if (cellInfo.Count > 0)
                                        {
                                            continue;
                                        }
                                        cellInfo.Clear();
                                        break;
                                    }
                                    ActorStub baseObject = ActorMgr.Get(cellObject.CellObjId);
                                    if (baseObject != null)
                                    {
                                        if (!baseObject.Death && !baseObject.Invisible)
                                        {
                                            if (!baseObject.Ghost && !baseObject.FixedHideMode && !baseObject.ObMode)
                                            {
                                                if ((Master != null) || NastyMode || WantRefMsg || ((baseObject.Master != null) && (Math.Abs(baseObject.CurrX - CurrX) <= 3) && (Math.Abs(baseObject.CurrY - CurrY) <= 3)) || (baseObject.Race == 0))
                                                {
                                                    UpdateVisibleGay(baseObject);
                                                }
                                            }
                                        }
                                    }
                                }
                                nIdx++;
                            }
                        }
                    }
                }
            }
            catch (Exception e)
            {
                LogService.Error(Format(sExceptionMsg, n24, ChrName, MapName, CurrX, CurrY));
                LogService.Error(e.Message);
                KickException();
            }
            n24 = 2;
            try
            {
                int n18 = 0;
                while (true)
                {
                    if (VisibleActors.Count <= n18)
                    {
                        break;
                    }
                    VisibleBaseObject visibleBaseObject = VisibleActors[n18];
                    if (visibleBaseObject.VisibleFlag == VisibleFlag.Hidden)
                    {
                        VisibleActors.RemoveAt(n18);
                        Dispose(visibleBaseObject);
                        continue;
                    }
                    n18++;
                }
            }
            catch
            {
                LogService.Error(Format(sExceptionMsg, n24, ChrName, MapName, CurrX, CurrY));
                KickException();
            }
        }

        // ---------- src/M2Server/Player/PlayObject.cs:3073-3160 逐字拷贝（扫描段） ----------
        //
        // 与基类的差异（oracle 实读）：
        // 1. `CellType.Play/Monster/Merchant` 的 60s 过期块**整段注释掉**（`:3114-3123`）
        //    ⇒ 玩家扫描**不删格子项**；
        // 2. 过滤器**没有 `!baseObject.Death`**（`:3125-3129`）⇒ 尸体仍可见；
        // 3. 左项是 `Race < ActorRace.Animal`（玩家恒真），不是基类的
        //    `Master != null || NastyMode || WantRefMsg`；
        // 4. 命中 `CellType.Monster` 且两轴 `|Δ| <= ViewRange - target.ViewRange` ⇒
        //    `SendMessage(target.ActorId, RM_UPDATEVIEWRANGE, this.ActorId, …)`（`:3130-3139`）。
        private void SearchViewRangePlay()
        {
            IsVisibleActive = false;
            for (int i = 0; i < VisibleActors.Count; i++)
            {
                VisibleActors[i].VisibleFlag = VisibleFlag.Hidden;
            }
            short nStartX = (short)(CurrX - ViewRange);
            short nEndX = (short)(CurrX + ViewRange);
            short nStartY = (short)(CurrY - ViewRange);
            short nEndY = (short)(CurrY + ViewRange);
            for (short nX = nStartX; nX <= nEndX; nX++)
            {
                for (short nY = nStartY; nY <= nEndY; nY++)
                {
                    MapCellInfo cellInfo = Envir.GetCellInfo(nX, nY, out bool cellSuccess);
                    if (!cellSuccess || !cellInfo.IsAvailable)
                    {
                        continue;
                    }
                    int nIdx = 0;
                    while (true)
                    {
                        if (cellInfo.Count <= nIdx)
                        {
                            break;
                        }
                        CellObject cellObject = cellInfo.ObjList[nIdx];
                        switch (cellObject.CellType)
                        {
                            case CellType.Play:
                            case CellType.Monster:
                            case CellType.Merchant:
                                // 过期块在 PlayObject 里被注释掉（`:3114-3123`）。
                                ActorStub baseObject = ActorMgr.Get(cellObject.CellObjId);
                                if (baseObject != null && !baseObject.Invisible)
                                {
                                    if (!baseObject.Ghost && !baseObject.FixedHideMode && !baseObject.ObMode)
                                    {
                                        if (Race < 50 || Master != null || WantRefMsg ||
                                            (baseObject.Master != null &&
                                             Math.Abs(baseObject.CurrX - CurrX) <= 3 &&
                                             Math.Abs(baseObject.CurrY - CurrY) <= 3) ||
                                            baseObject.Race == 0)
                                        {
                                            UpdateVisibleGay(baseObject);
                                            if (baseObject.CellType == CellType.Monster)
                                            {
                                                if (Math.Abs(baseObject.CurrX - CurrX) <= (ViewRange - baseObject.ViewRange) &&
                                                    Math.Abs(baseObject.CurrY - CurrY) <= (ViewRange - baseObject.ViewRange))
                                                {
                                                    baseObject.PendingViewUpdates.Add(ActorId);
                                                }
                                            }
                                        }
                                    }
                                }
                                break;
                        }
                        nIdx++;
                    }
                }
            }
            int n18 = 0;
            while (true)
            {
                if (VisibleActors.Count <= n18)
                {
                    break;
                }
                VisibleBaseObject visibleBaseObject = VisibleActors[n18];
                if (visibleBaseObject.VisibleFlag == VisibleFlag.Hidden)
                {
                    VisibleActors.RemoveAt(n18);
                    Dispose(visibleBaseObject);
                    continue;
                }
                n18++;
            }
        }

        // ---------- src/M2Server/Actor/BaseObject.ViewRange.cs:159 逐字拷贝 ----------
        public void SearchViewRangeDeath()
        {
            if (Envir == null)
            {
                return;
            }
            if (VisibleActors.Count <= 0)
            {
                return;
            }
            IsVisibleActive = false;
            for (int i = 0; i < VisibleActors.Count; i++)
            {
                if (VisibleActors[i] == null)
                {
                    continue;
                }
                VisibleActors[i].VisibleFlag = VisibleFlag.Hidden;
            }
            short nStartX = (short)(CurrX - ViewRange);
            short nEndX = (short)(CurrX + ViewRange);
            short nStartY = (short)(CurrY - ViewRange);
            short nEndY = (short)(CurrY + ViewRange);
            for (short nX = nStartX; nX <= nEndX; nX++)
            {
                for (short nY = nStartY; nY <= nEndY; nY++)
                {
                    MapCellInfo cellInfo = Envir.GetCellInfo(nX, nY, out bool cellSuccess);
                    if (cellSuccess && cellInfo.IsAvailable)
                    {
                        for (int i = 0; i < cellInfo.ObjList.Count; i++)
                        {
                            CellObject cellObject = cellInfo.ObjList[i];
                            if (cellObject.ActorObject)
                            {
                                if ((HUtil32.GetTickCount() - cellObject.AddTime) >= 60 * 1000)
                                {
                                    cellInfo.Remove(i);
                                    if (cellInfo.Count > 0)
                                    {
                                        continue;
                                    }
                                    cellInfo.Clear();
                                    break;
                                }
                            }
                            if ((cellObject.CellType == CellType.Item) && !Death && (Race > 80))
                            {
                                if ((HUtil32.GetTickCount() - cellObject.AddTime) > 5 * 60 * 1000)
                                {
                                    cellInfo.Remove(i);
                                    if (cellInfo.Count > 0)
                                    {
                                        continue;
                                    }
                                    cellInfo.Clear();
                                }
                            }
                        }
                    }
                }
            }
            VisibleActors.Clear();
        }
    }

    /// <summary>
    /// Envirnoment 的桩：CellArray / Width / Height 与 GetCellInfo / AddMapObject / MoveToMovingObject
    /// 的**格子簿记部分**照抄 `src/M2Server/Maps/Envirnoment.cs`（行号见注释）。
    /// </summary>
    public class EnvirnomentStub
    {
        public int Width;
        public int Height;
        public MapCellInfo[] CellArray;

        public EnvirnomentStub(int width, int height)
        {
            Width = width;
            Height = height;
            CellArray = new MapCellInfo[width * height];
            for (int i = 0; i < CellArray.Length; i++)
            {
                CellArray[i] = new MapCellInfo();
            }
        }

        // Envirnoment.cs:305 逐字拷贝
        public bool CellMatch(int nX, int nY)
        {
            return nX >= 0 && nX < Width && nY >= 0 && nY < Height;
        }

        // Envirnoment.cs:322 逐字拷贝（列主序 x * Height + y；失败返回 CellArray[0]）
        public MapCellInfo GetCellInfo(int nX, int nY, out bool success)
        {
            if (nX >= 0 && nX < Width && nY >= 0 && nY < Height)
            {
                MapCellInfo cellInfo = CellArray[nX * Height + nY];
                if (cellInfo.Valid)
                {
                    success = true;
                    return cellInfo;
                }
            }
            success = false;
            return CellArray[0];
        }

        // ---------- 卡 openmir2-window-samecell-fixture：dup 推挤所需的格子查询（逐字拷贝） ----------

        // ---------- src/M2Server/Maps/Envirnoment.cs:442-485 逐字拷贝 ----------
        public bool CanWalk(int nX, int nY, bool boFlag)
        {
            bool result = false;
            MapCellInfo cellInfo = GetCellInfo(nX, nY, out bool cellSuccess);
            if (cellSuccess && cellInfo.Valid)
            {
                if (boFlag)
                {
                    return true;
                }
                result = true;
                if (cellInfo.IsAvailable)
                {
                    for (int i = 0; i < cellInfo.ObjList.Count; i++)
                    {
                        CellObject cellObject = cellInfo.ObjList[i];
                        if (cellObject.ActorObject)
                        {
                            ActorStub baseObject = ActorMgr.Get(cellObject.CellObjId);
                            if (baseObject != null)
                            {
                                // oracle 另有 `CellType == CastleDoor && HoldPlace` 分支（:457-463）；
                                // 本骨架地图无门 ⇒ 分支不可达，省略并登记。
                                if (!baseObject.Ghost && !baseObject.Death && !baseObject.FixedHideMode && !baseObject.ObMode)
                                {
                                    result = false;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            return result;
        }

        // ---------- src/M2Server/Maps/Envirnoment.cs:487 逐字拷贝 ----------
        public bool CanWalk(int nX, int nY)
        {
            return CanWalk(nX, nY, false);
        }

        // ---------- src/M2Server/Maps/Envirnoment.cs:1062-1105 逐字拷贝 ----------
        public int GetXYObjCount(int nX, int nY)
        {
            int result = 0;
            MapCellInfo cellInfo = GetCellInfo(nX, nY, out bool cellSuccess);
            if (cellSuccess && cellInfo.IsAvailable)
            {
                for (int i = 0; i < cellInfo.ObjList.Count; i++)
                {
                    CellObject cellObject = cellInfo.ObjList[i];
                    if (cellObject.ActorObject)
                    {
                        ActorStub baseObject = ActorMgr.Get(cellObject.CellObjId);
                        if (baseObject != null)
                        {
                            // CastleDoor 分支同 `CanWalk`：本骨架无门，不可达。
                            if (!baseObject.Ghost && !baseObject.Death && !baseObject.FixedHideMode && !baseObject.ObMode)
                            {
                                result++;
                            }
                        }
                    }
                }
            }
            return result;
        }

        // Envirnoment.cs:252 逐字拷贝（去掉 AddObject/M2Share 簿记，仅保留格子追加）
        public bool AddMapObject(int nX, int nY, CellType cellType, int cellId, ActorStub mapObject)
        {
            if (mapObject == null)
            {
                return false;
            }
            if (!CellMatch(nX, nY))
            {
                return false;
            }
            bool result = false;
            MapCellInfo cellInfo = GetCellInfo(nX, nY, out bool cellSuccess);
            if (cellSuccess && cellInfo.Valid)
            {
                CellObject cellObject = new CellObject
                {
                    CellType = cellType,
                    CellObjId = cellId,
                    AddTime = HUtil32.GetTickCount()
                };
                if (!mapObject.AddToMaped)
                {
                    mapObject.AddToMaped = true;
                }
                cellObject.ActorObject = true;
                cellInfo.Add(cellObject);
                result = true;
            }
            return result;
        }

        // Envirnoment.cs:333 逐字拷贝（格子簿记部分；门对象分支本骨架不含）
        public bool MoveToMovingObject(int nCx, int nCy, ActorStub cert, int nX, int nY, bool boFlag)
        {
            if (!CellMatch(nX, nY))
            {
                return false;
            }
            bool canMove = true;
            bool result = false;
            MapCellInfo cellInfo = GetCellInfo(nX, nY, out bool cellSuccess);
            if (!boFlag && cellSuccess)
            {
                if (cellInfo.Valid && cellInfo.IsAvailable)
                {
                    for (int i = 0; i < cellInfo.ObjList.Count; i++)
                    {
                        CellObject cellObject = cellInfo.ObjList[i];
                        if (cellObject.ActorObject)
                        {
                            ActorStub baseObject = ActorMgr.Get(cellObject.CellObjId);
                            if (baseObject != null)
                            {
                                if (!baseObject.Ghost && !baseObject.Death && !baseObject.FixedHideMode && !baseObject.ObMode)
                                {
                                    canMove = false;
                                    break;
                                }
                            }
                        }
                    }
                }
                else
                {
                    canMove = true;
                }
            }
            if (canMove && cellInfo.Valid)
            {
                // **oracle 怪癖照抄（Envirnoment.cs:383-424）**：`moveObject` 是源格 `for`
                // 循环的**循环变量**（不是"被移动的 cert"）。命中 cert 并 `RemoveAt(i)` 后，
                // `Count > 0` 时的 `continue` 走 `for` 的 `i++`，跳过前移进 `i` 的元素；
                // 循环结束时目标格追加的是"最后一次赋值"的那个 CellObject（同一 id 可能
                // 仍在源格）。勿"修正"为 AddMapObject(cert)。
                CellObject moveObject = default;
                MapCellInfo oldCellInfo = GetCellInfo(nCx, nCy, out bool oldSuccess);
                if (oldSuccess && oldCellInfo.IsAvailable)
                {
                    for (int i = 0; i < oldCellInfo.ObjList.Count; i++)
                    {
                        moveObject = oldCellInfo.ObjList[i];
                        if (moveObject.CellObjId == cert.ActorId && moveObject.ActorObject)
                        {
                            oldCellInfo.Remove(i);
                            if (oldCellInfo.Count > 0)
                            {
                                continue;
                            }
                            oldCellInfo.Clear();
                            break;
                        }
                    }
                }
                if (cellSuccess)
                {
                    if (moveObject.CellObjId == 0)
                    {
                        moveObject.CellType = cert.CellType;
                        moveObject.CellObjId = cert.ActorId;
                        switch (cert.CellType)
                        {
                            case CellType.Play:
                            case CellType.Monster:
                            case CellType.Merchant:
                                moveObject.ActorObject = true;
                                break;
                            default:
                                moveObject.ActorObject = false;
                                break;
                        }
                    }
                    moveObject.AddTime = HUtil32.GetTickCount();
                    cellInfo.Add(moveObject);
                    result = true;
                }
            }
            return result;
        }
    }
}
