using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading;
using BotSrv.Maps;
using BotSrv.Objects;
using BotSrv.Player;
using OpenMir2;
using OpenMir2.Packets.ClientPackets;

namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-inworld-mem` Design R2 离线牙（不启动服务/不连端口/不写 DB）。
    /// 覆盖 M1–M8 实现红牙与 M10 静态访问/写点门（M9 既有回归由外部跑 25/25）。
    /// P3 IW-5/IW-11：M9 变异（SlaveObject getter 返回 null）的击杀形态是 crash-kill——
    /// 触发未处理 NRE、进程以 0xE0434352 非零退出，而非 selftest FAIL 行（结果仍为 KILLED）。
    /// </summary>
    internal static class InWorldMemSelfCheck
    {
        public static int Run()
        {
            int failed = 0;
            void Check(string name, bool ok, string detail = "")
            {
                if (!ok) failed++;
                Console.WriteLine($"INWORLDMEM {(ok ? "PASS" : "FAIL")} {name}{(detail.Length > 0 ? " " + detail : "")}");
            }

            string root = Path.Combine(Path.GetTempPath(), "botsrv-inworldmem-selftest-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(root);
            string savedOut = Environment.GetEnvironmentVariable("MIR2_BOT_OUT");
            string savedCap = Environment.GetEnvironmentVariable("MIR2_BOT_RECV_QUEUE_CAP");
            bool savedServerConnected = MShare.ServerConnected;
            bool savedSoftClosed = MShare.g_SoftClosed;
            var savedMgr = BotShare.ClientMgr;
            try
            {
                MemGauge.SelfCheckSetEnabledOverride(true);
                MemGauge.SelfCheckResetForTest();

                RunMapChecks(Check, root);
                RunSocketChecks(Check);
                RunQueueChecks(Check, root);
                RunLazyChecks(Check);
                RunMsgTrimChecks(Check);
                RunMsgConcurrencyChecks(Check);
                RunStaticChecks(Check);
            }
            finally
            {
                ProcessedPacketHookReset();
                MemGauge.SelfCheckSetEnabledOverride(null);
                MemGauge.SelfCheckResetForTest();
                BotShare.ClientMgr = savedMgr;
                MShare.ServerConnected = savedServerConnected;
                MShare.g_SoftClosed = savedSoftClosed;
                Environment.SetEnvironmentVariable("MIR2_BOT_OUT", savedOut);
                Environment.SetEnvironmentVariable("MIR2_BOT_RECV_QUEUE_CAP", savedCap);
                try { if (Directory.Exists(root)) Directory.Delete(root, true); } catch { }
            }

            Console.WriteLine(failed == 0
                ? "INWORLDMEM SELFTEST PASS: M1–M8 红牙 + M10 静态门全过（TMap 共享/COW、SelectChr 抑制回调、queue 有界、Actor 惰性、TChrMsg 大数组 trim、锁并发、源码访问收口）"
                : $"INWORLDMEM SELFTEST FAIL: {failed} 项不符（见上方 FAIL 行）");
            return failed == 0 ? 0 : 1;
        }

        private static void ProcessedPacketHookReset()
        {
            ClientManager.ProcessedPacketHookForTest = null;
        }

        private static long JsonLong(string json, string key)
        {
            using (var doc = JsonDocument.Parse(json))
            {
                if (doc.RootElement.TryGetProperty(key, out JsonElement v) && v.ValueKind == JsonValueKind.Number)
                {
                    return v.GetInt64();
                }
            }
            return long.MinValue;
        }

        private static bool IsAllZero(MapInfo[,] arr)
        {
            if (arr == null) return false;
            int dx = arr.GetLength(0), dy = arr.GetLength(1);
            for (int i = 0; i < dx; i++)
            {
                for (int j = 0; j < dy; j++)
                {
                    MapInfo c = arr[i, j];
                    if (c.wBkImg != 0 || c.wMidImg != 0 || c.wFrImg != 0 || c.btDoorIndex != 0 || c.btDoorOffset != 0 || c.btUnknown != null)
                    {
                        return false;
                    }
                }
            }
            return true;
        }

        private static void RunMapChecks(Action<string, bool, string> check, string root)
        {
            MemGauge.SelfCheckResetForTest();
            var botA = new RobotPlayer();
            var botB = new RobotPlayer();
            string j1 = MemGauge.SelfCheckSnapshotJson();
            check("M1-map-shared-zero",
                ReferenceEquals(botA.Map.m_MArr, TMap.SharedEmptyMArrForTest)
                && ReferenceEquals(botB.Map.m_MArr, TMap.SharedEmptyMArrForTest)
                && ReferenceEquals(botA.Map.m_MArr, botB.Map.m_MArr)
                && IsAllZero(TMap.SharedEmptyMArrForTest)
                && JsonLong(j1, "tmap_marr_allocations") == 0
                && JsonLong(j1, "tmap_constructed") >= 2,
                $"alloc={JsonLong(j1, "tmap_marr_allocations")} constructed={JsonLong(j1, "tmap_constructed")}");
            // read methods on shared zero == private zero results
            bool readsOk = botA.Map.CanMove(0, 0) && botA.Map.CanFly(0, 0) && botA.Map.GetDoor(0, 0) == 0 && !botA.Map.IsDoorOpen(0, 0);
            check("M1-shared-read-equivalence", readsOk, "CanMove/CanFly/GetDoor/IsDoorOpen");
            botA.Map.OpenDoor(0, 0);
            botA.Map.CloseDoor(0, 0);
            string j1b = MemGauge.SelfCheckSnapshotJson();
            check("M1-shared-no-write-no-alloc",
                ReferenceEquals(botA.Map.m_MArr, TMap.SharedEmptyMArrForTest)
                && IsAllZero(TMap.SharedEmptyMArrForTest)
                && JsonLong(j1b, "tmap_marr_allocations") == 0, "OpenDoor/CloseDoor no branch");

            // M2 COW target = robotClient.Map when this != robotClient.Map
            var botC = new RobotPlayer();
            var botD = new RobotPlayer();
            var mapC = new TMap(botC); // this != botC.Map
            mapC.m_nBlockLeft = -1;
            var sharedRef = TMap.SharedEmptyMArrForTest;
            mapC.MarkCanWalk(0, 0, false); // cx=1, cy=1 on botC.Map
            string j2 = MemGauge.SelfCheckSnapshotJson();
            bool targetPrivate = !ReferenceEquals(botC.Map.m_MArr, sharedRef);
            bool cellSet = (botC.Map.m_MArr[1, 1].wFrImg & 0x8000) != 0;
            bool thisStillShared = ReferenceEquals(mapC.m_MArr, sharedRef);
            bool otherSharedZero = ReferenceEquals(botD.Map.m_MArr, sharedRef) && IsAllZero(sharedRef);
            check("M2-cow-target-robotClientMap-and-isolation",
                targetPrivate && cellSet && thisStillShared && otherSharedZero
                && JsonLong(j2, "tmap_marr_allocations") == 1,
                $"targetPrivate={targetPrivate} cellSet={cellSet} thisShared={thisStillShared} sharedZero={otherSharedZero} alloc={JsonLong(j2, "tmap_marr_allocations")}");
            mapC.m_nBlockLeft = -1;
            mapC.MarkCanWalk(0, 0, true);
            check("M2-markcanwalk-clear-restores", (botC.Map.m_MArr[1, 1].wFrImg & 0x8000) == 0, "clear bit");
            // shared zero UpdateMapPos_Unmark is identity/no alloc
            string j2b = MemGauge.SelfCheckSnapshotJson();
            int ucx = 0, ucy = 0;
            botD.Map.m_nBlockLeft = -1;
            botD.Map.m_nBlockTop = -1;
            botD.Map.UpdateMapPos_Unmark(0, 0, ref ucx, ref ucy);
            string j2c = MemGauge.SelfCheckSnapshotJson();
            check("M2-updateunmark-shared-noalloc",
                ReferenceEquals(botD.Map.m_MArr, sharedRef) && JsonLong(j2c, "tmap_marr_allocations") == JsonLong(j2b, "tmap_marr_allocations")
                && IsAllZero(sharedRef), "shared zero early return");
            // OpenDoor/CloseDoor write target when robotClient.Map private + door bits
            botC.Map.m_MArr[1, 1].btDoorIndex = 0x81;
            var mapC2 = new TMap(botC);
            mapC2.m_nBlockLeft = -1;
            mapC2.m_nBlockTop = -1;
            mapC2.OpenDoor(0, 0);
            bool opened = (botC.Map.m_MArr[1, 1].btDoorOffset & 0x80) != 0;
            bool mapC2Shared = ReferenceEquals(mapC2.m_MArr, sharedRef) && IsAllZero(sharedRef);
            mapC2.CloseDoor(0, 0);
            bool closed = (botC.Map.m_MArr[1, 1].btDoorOffset & 0x80) == 0;
            check("M2-door-cow-target-and-isolation", opened && closed && mapC2Shared, $"opened={opened} closed={closed} mapC2Shared={mapC2Shared}");

            // M3 LoadMap/LoadMapArr allocates private on this and matches known 3615 cells
            var baseField = typeof(PathMap).GetField("MAP_BASEPATH", BindingFlags.NonPublic | BindingFlags.Static);
            string savedBase = baseField != null ? (string)baseField.GetValue(null) : string.Empty;
            string mapDir = Path.Combine(root, "map9");
            Directory.CreateDirectory(mapDir);
            string mapPath = Path.Combine(mapDir, "9.map");
            try
            {
                if (baseField != null) baseField.SetValue(null, mapDir + Path.DirectorySeparatorChar);
                WriteOldMap(mapPath, 60, 60);
                var botM = new RobotPlayer();
                var botN = new RobotPlayer();
                var shared2 = TMap.SharedEmptyMArrForTest;
                string j3a = MemGauge.SelfCheckSnapshotJson();
                long allocBefore = JsonLong(j3a, "tmap_marr_allocations");
                botM.Map.LoadMap("9", 30, 30);
                string j3b = MemGauge.SelfCheckSnapshotJson();
                bool privateLoaded = !ReferenceEquals(botM.Map.m_MArr, shared2);
                bool otherStillShared = ReferenceEquals(botN.Map.m_MArr, shared2) && IsAllZero(shared2);
                long cells = JsonLong(j3b, "tmap_loadarr_cells") - JsonLong(j3a, "tmap_loadarr_cells");
                check("M3-loadmap-private-cow-and-cells",
                    privateLoaded && otherStillShared && cells == 3600
                    && JsonLong(j3b, "tmap_marr_allocations") == allocBefore + 1,
                    $"private={privateLoaded} otherShared={otherStillShared} cells={cells} alloc={JsonLong(j3b, "tmap_marr_allocations")}");
                botM.Map.m_nCurrentMap?.Dispose();
                botM.Map.m_nCurrentMap = null;
                MemGauge.TMapLoadedExit();
            }
            finally
            {
                if (baseField != null) baseField.SetValue(null, savedBase);
            }
        }

        private static void RunSocketChecks(Action<string, bool, string> check)
        {
            bool savedServer = MShare.ServerConnected;
            bool savedSoft = MShare.g_SoftClosed;
            try
            {
                var bot = new RobotPlayer();
                var scene = bot.SelectChrScene;
                var client = scene.ClientSocketForTest;
                int gen0 = client.CurrentRecvGenForTest;
                MShare.ServerConnected = true;
                MShare.g_SoftClosed = true;
                scene.CloseScene();
                client.SelfCheckNotifyDisconnectedIfNeededForTest(gen0);
                check("M4-close-scene-suppresses-onDisconnected-and-globals",
                    client.DisconnectCountForTest == 1 && !scene.HasPendingNotifyForTest()
                    && client.IsSuppressedForTest
                    && MShare.ServerConnected && MShare.g_SoftClosed,
                    $"cnt={client.DisconnectCountForTest} pending={scene.HasPendingNotifyForTest()} supp={client.IsSuppressedForTest} sc={MShare.ServerConnected} soft={MShare.g_SoftClosed}");
                scene.CloseScene();
                check("M4-close-scene-idempotent",
                    client.DisconnectCountForTest == 2 && !scene.HasPendingNotifyForTest() && MShare.g_SoftClosed,
                    $"cnt={client.DisconnectCountForTest}");

                // positive control: fresh client default Disconnect notifies
                int fired = 0;
                var ctl = new ScoketClient(ScoketClient.TagOther);
                ctl.OnDisconnected += (s, e) => Interlocked.Increment(ref fired);
                int gCtl = ctl.CurrentRecvGenForTest;
                ctl.Disconnect();
                ctl.SelfCheckNotifyDisconnectedIfNeededForTest(gCtl);
                check("M4-default-disconnect-positive-control", fired == 1, "fired=" + fired);

                // Connect reset + generation: old gen must not notify after new connect; new gen does
                client.SelfCheckBeginConnectionStateForTest();
                int genNew = client.CurrentRecvGenForTest;
                MShare.ServerConnected = true;
                MShare.g_SoftClosed = true;
                client.SelfCheckNotifyDisconnectedIfNeededForTest(gen0);
                bool untouchedByOld = MShare.ServerConnected && MShare.g_SoftClosed;
                bool reset = !client.IsSuppressedForTest && genNew != gen0;
                client.SelfCheckNotifyDisconnectedIfNeededForTest(genNew);
                bool callbackByNew = !MShare.ServerConnected && !MShare.g_SoftClosed;
                check("M4-connect-resets-suppress-and-generation",
                    reset && untouchedByOld && callbackByNew,
                    $"reset={reset} oldUntouched={untouchedByOld} newCb={callbackByNew} gen0={gen0} genNew={genNew}");

                // ResetForChurn keeps default notify=true semantics (not suppressed)
                var bot2 = new RobotPlayer();
                var scene2 = bot2.SelectChrScene;
                var client2 = scene2.ClientSocketForTest;
                int c0 = client2.DisconnectCountForTest;
                scene2.ResetForChurn();
                check("M4-reset-for-churn-default-notify-semantics",
                    client2.DisconnectCountForTest == c0 + 1 && !client2.IsSuppressedForTest,
                    $"cnt={client2.DisconnectCountForTest} supp={client2.IsSuppressedForTest}");

                // P3 IW-1: notifyClosed=true clears a prior notifyClosed=false suppression
                var cSup = new ScoketClient(ScoketClient.TagOther);
                cSup.Disconnect(notifyClosed: false);
                bool supSet = cSup.IsSuppressedForTest;
                cSup.Disconnect(); // notifyClosed=true
                check("M4-disconnect-notifytrue-clears-suppress",
                    supSet && !cSup.IsSuppressedForTest,
                    $"supSet={supSet} afterTrue={cSup.IsSuppressedForTest}");

                // P3 IW-2: old recv generation ending must not clear new connection's _connected
                var cGen = new ScoketClient(ScoketClient.TagOther);
                cGen.SelfCheckBeginConnectionStateForTest();
                int gCur = cGen.CurrentRecvGenForTest;
                int genFired = 0;
                cGen.OnDisconnected += (s, e) => Interlocked.Increment(ref genFired);
                cGen.IsConnected = true;
                cGen.SelfCheckRecvLoopEndForTest(gCur - 1);
                bool staleKept = cGen.IsConnected && genFired == 0;
                cGen.SelfCheckRecvLoopEndForTest(gCur);
                check("M4-recv-loop-end-generation-guard",
                    staleKept && !cGen.IsConnected && genFired == 1,
                    $"staleKept={staleKept} connected={cGen.IsConnected} fired={genFired} gen={gCur}");
            }
            finally
            {
                MShare.ServerConnected = savedServer;
                MShare.g_SoftClosed = savedSoft;
            }
        }

        private static void WaitUntil(Func<bool> cond, int timeoutMs)
        {
            var sw = System.Diagnostics.Stopwatch.StartNew();
            while (!cond() && sw.ElapsedMilliseconds < timeoutMs)
            {
                Thread.Sleep(5);
            }
        }

        private static void RunQueueChecks(Action<string, bool, string> check, string root)
        {
            Environment.SetEnvironmentVariable("MIR2_BOT_RECV_QUEUE_CAP", null);
            MemGauge.SelfCheckResetForTest();
            var cmDef = new ClientManager();
            check("M5-default-cap-32768",
                cmDef.QueueCapacityForTest == 32768 && ClientManager.DefaultRecvQueueCapacity == 32768,
                "cap=" + cmDef.QueueCapacityForTest);

            Environment.SetEnvironmentVariable("MIR2_BOT_RECV_QUEUE_CAP", "not-a-number");
            var cmBad = new ClientManager();
            check("M5-invalid-env-falls-back-default", cmBad.QueueCapacityForTest == 32768, "cap=" + cmBad.QueueCapacityForTest);

            Environment.SetEnvironmentVariable("MIR2_BOT_RECV_QUEUE_CAP", "2");
            MemGauge.SelfCheckResetForTest();
            var cm = new ClientManager();
            var records = new List<string>();
            object recLock = new object();
            ClientManager.ProcessedPacketHookForTest = p =>
            {
                lock (recLock) records.Add(p.ReviceData);
            };
            cm.AddPacket("s", "p00");
            cm.AddPacket("s", "p01");
            Exception prodEx = null;
            var prod = new Thread(() =>
            {
                try { cm.AddPacket("s", "p02"); }
                catch (Exception ex) { prodEx = ex; }
            }) { IsBackground = true };
            prod.Start();
            WaitUntil(() => JsonLong(MemGauge.SelfCheckSnapshotJson(), "queue_wait_count") > 0, 2000);
            string jWait = MemGauge.SelfCheckSnapshotJson();
            bool waited = JsonLong(jWait, "queue_wait_count") > 0 && JsonLong(jWait, "queue_capacity") == 2;
            var consumer = cm.Start(CancellationToken.None);
            prod.Join(3000);
            for (int i = 3; i < 100; i++)
            {
                cm.AddPacket("s", "p" + i.ToString("00"));
            }
            WaitUntil(() =>
            {
                lock (recLock) return records.Count >= 100;
            }, 5000);
            cm.Stop(CancellationToken.None);
            try { consumer.Wait(3000); } catch { }
            bool order = records.Count == 100;
            if (order)
            {
                for (int i = 0; i < 100; i++)
                {
                    if (records[i] != "p" + i.ToString("00")) { order = false; break; }
                }
            }
            check("M5-bounded-wait-fifo-no-drop",
                waited && prodEx == null && order && !prod.IsAlive,
                $"waited={waited} prodEx={prodEx} records={records.Count} order={order}");
            // P3 IW-3：慢路径在 WriteAsync 返回后才 QueueEnqueued，reader 极快时瞬时可能
            // enq<deq（快照 depth 已 clamp 0；仅影响瞬时 depth/peak ±1，计数单调）。
            // 收尾（consumer 已 drain/退出）守恒：enqueued == dequeued + depth。
            string jCons = MemGauge.SelfCheckSnapshotJson();
            long enqN = JsonLong(jCons, "queue_enqueued");
            long deqN = JsonLong(jCons, "queue_dequeued");
            long depN = JsonLong(jCons, "queue_depth");
            check("M5-queue-conservation-enq-eq-deq-plus-depth",
                enqN == deqN + depN && depN == 0 && enqN >= 100,
                $"enq={enqN} deq={deqN} depth={depN}");
            ProcessedPacketHookReset();

            // Stop completes pending writer and counts closed drop, no exception escapes, gauge count set
            Environment.SetEnvironmentVariable("MIR2_BOT_RECV_QUEUE_CAP", "2");
            MemGauge.SelfCheckResetForTest();
            var cm2 = new ClientManager();
            cm2.AddPacket("s", "a0");
            cm2.AddPacket("s", "a1");
            Exception ex2 = null;
            var blocked = new Thread(() =>
            {
                try { cm2.AddPacket("s", "a2"); }
                catch (Exception ex) { ex2 = ex; }
            }) { IsBackground = true };
            blocked.Start();
            WaitUntil(() => JsonLong(MemGauge.SelfCheckSnapshotJson(), "queue_wait_count") > 0, 2000);
            cm2.Stop(CancellationToken.None);
            blocked.Join(3000);
            string jStop = MemGauge.SelfCheckSnapshotJson();
            check("M5-stop-trycomplete-releases-waiter-counts-closed-drop",
                !blocked.IsAlive && ex2 == null && JsonLong(jStop, "queue_closed_drops") >= 1,
                $"alive={blocked.IsAlive} ex={ex2} closed={JsonLong(jStop, "queue_closed_drops")}");
            ProcessedPacketHookReset();

            // P3 IW-8: hook exception path resets static hook via finally
            var cmHook = new ClientManager();
            Exception hookEx = null;
            ClientManager.ProcessedPacketHookForTest = p => { throw new InvalidOperationException("hook-boom"); };
            try
            {
                cmHook.ProcessOnePacket(new RecvicePacket { SessionId = "s", ReviceData = "x" });
            }
            catch (Exception ex)
            {
                hookEx = ex;
            }
            check("M5-processed-hook-exception-resets-hook",
                hookEx is InvalidOperationException && ClientManager.ProcessedPacketHookForTest == null,
                $"ex={(hookEx == null ? "none" : hookEx.GetType().Name)} hook={(ClientManager.ProcessedPacketHookForTest == null ? "null" : "set")}");
            ProcessedPacketHookReset();
        }

        private static void RunLazyChecks(Action<string, bool, string> check)
        {
            var bot = new RobotPlayer();
            var hum = new THumActor(bot);
            var raw = new Actor(bot);
            bool initialNull = hum.SelfCheckStallMgrFieldForTest == null
                && hum.SelfCheckSlaveObjectFieldForTest == null
                && raw.SelfCheckStruckDamageFieldForTest == null
                && raw.SelfCheckMoveHpListFieldForTest == null;
            var sm1 = hum.StallMgr;
            var sm2 = hum.StallMgr;
            var blk = sm1.mBlock;
            var items1 = blk.Items;
            var items2 = blk.Items;
            sm1.OnSale = true;
            var sl1 = hum.SlaveObject;
            sl1.Add(raw);
            var sl2 = hum.SlaveObject;
            var sd1 = raw.m_StruckDamage;
            sd1.Add("x");
            var sd2 = raw.m_StruckDamage;
            var mh1 = raw.m_nMoveHpList;
            mh1.Add("y");
            var mh2 = raw.m_nMoveHpList;
            check("M6-lazy-null-then-stable-instance",
                initialNull && ReferenceEquals(sm1, sm2) && sm1.OnSale
                && items1 != null && items1.Length == 10 && ReferenceEquals(items1, items2)
                && ReferenceEquals(sl1, sl2) && sl2.Count == 1
                && ReferenceEquals(sd1, sd2) && sd1.Count == 1
                && ReferenceEquals(mh1, mh2) && mh1.Count == 1,
                $"initNull={initialNull} items={(items1 != null ? items1.Length : -1)}");

            // concurrent first access: 8 threads must observe same instance
            var hum2 = new THumActor(bot);
            var ci = new TClientStallInfo();
            const int T = 8;
            var barrier = new Barrier(T);
            var st = new TStallMgr[T];
            var sr = new IList<Actor>[T];
            var it = new ClientItem[T][];
            var ths = new Thread[T];
            for (int i = 0; i < T; i++)
            {
                int idx = i;
                ths[i] = new Thread(() =>
                {
                    barrier.SignalAndWait();
                    st[idx] = hum2.StallMgr;
                    sr[idx] = hum2.SlaveObject;
                    it[idx] = ci.Items;
                }) { IsBackground = true };
                ths[i].Start();
            }
            foreach (var t in ths) t.Join();
            bool same = true;
            for (int i = 1; i < T; i++)
            {
                if (!ReferenceEquals(st[0], st[i]) || !ReferenceEquals(sr[0], sr[i]) || !ReferenceEquals(it[0], it[i])) same = false;
            }
            check("M6-concurrent-first-access-singleton", same && st[0] != null && it[0] != null && it[0].Length == 10, "same=" + same);
        }

        private static void RunMsgTrimChecks(Action<string, bool, string> check)
        {
            var bot = new RobotPlayer();
            var a = new Actor(bot);
            for (int i = 0; i < 20000; i++)
            {
                a.SendMsg(999, 0, 0, 0, i, 0, "", 0);
            }
            bool beforeOk = a.MsgListCount == 20000 && a.MsgListCapacityForTest > 256
                && a.MsgListAt(0).Feature == 0 && a.MsgListAt(19999).Feature == 19999;
            a.ProcMsg();
            check("M7-large-trim-on-drain-and-order",
                beforeOk && a.MsgListCount == 0 && a.MsgListCapacityForTest == 0,
                $"count={a.MsgListCount} cap={a.MsgListCapacityForTest} beforeOk={beforeOk}");

            // sparse non-empty trim
            var b = new Actor(bot);
            for (int i = 0; i < 4080; i++) b.SendMsg(3000, 0, 0, 0, i, 0, "", 0);
            for (int i = 0; i < 16; i++) b.SendMsg(999, 0, 0, 0, i, 0, "", 0);
            int capBeforeSparse = b.MsgListCapacityForTest;
            b.CleanUserMsgs();
            bool sparseOk = b.MsgListCount == 16 && b.MsgListCapacityForTest >= 16 && b.MsgListCapacityForTest <= 16
                && b.MsgListAt(0).Feature == 0 && b.MsgListAt(15).Feature == 15;
            check("M7-sparse-nonempty-trim-keeps-content",
                capBeforeSparse > 256 && sparseOk,
                $"capBefore={capBeforeSparse} count={b.MsgListCount} cap={b.MsgListCapacityForTest}");

            // ProcMsg with m_nCurrentAction != 0 still trims at end (no drain)
            var c = new Actor(bot);
            for (int i = 0; i < 4096; i++) c.SendMsg(999, 0, 0, 0, i, 0, "", 0);
            TChrMsg tmp = default;
            for (int i = 0; i < 4080; i++) c.TryGetMessageForTest(ref tmp);
            int capBeforeNonDrain = c.MsgListCapacityForTest;
            c.m_nCurrentAction = Messages.SM_TURN;
            c.ProcMsg();
            bool nonDrainOk = c.MsgListCount == 16 && c.MsgListCapacityForTest <= 16 && c.MsgListAt(0).Feature == 4080;
            c.m_nCurrentAction = 0;
            check("M7-procmsg-nondrain-still-trims",
                capBeforeNonDrain > 256 && nonDrainOk,
                $"capBefore={capBeforeNonDrain} count={c.MsgListCount} cap={c.MsgListCapacityForTest}");

            // small arrays <=256 are not trimmed (R1 boundary)
            var d = new Actor(bot);
            for (int i = 0; i < 100; i++) d.SendMsg(999, 0, 0, 0, i, 0, "", 0);
            int capSmall = d.MsgListCapacityForTest;
            d.ProcMsg();
            check("M7-small-capacity-not-trimmed-boundary",
                capSmall <= 256 && capSmall > 0 && d.MsgListCount == 0 && d.MsgListCapacityForTest == capSmall,
                $"capSmall={capSmall} after={d.MsgListCapacityForTest}");

            // rebound: after large trim to 0, one SendMsg must not reallocate large capacity
            var e = new Actor(bot);
            for (int i = 0; i < 20000; i++) e.SendMsg(999, 0, 0, 0, i, 0, "", 0);
            e.ProcMsg();
            e.SendMsg(999, 0, 0, 0, 1, 0, "", 0);
            check("M7-trim-rebound-small", e.MsgListCapacityForTest <= 4 && e.MsgListCount == 1,
                $"cap={e.MsgListCapacityForTest} count={e.MsgListCount}");
        }

        private static void RunMsgConcurrencyChecks(Action<string, bool, string> check)
        {
            const int N = 200000;
            const int Reps = 5;
            bool allOk = true;
            string detail = "";
            for (int rep = 0; rep < Reps && allOk; rep++)
            {
                var bot = new RobotPlayer();
                var actor = new Actor(bot);
                var exs = new List<Exception>();
                object exLock = new object();
                int done = 0;
                var barrier = new Barrier(2);
                var tA = new Thread(() =>
                {
                    try
                    {
                        barrier.SignalAndWait();
                        for (int i = 0; i < N; i++)
                        {
                            actor.SendMsg(999, 0, 0, 0, i, 0, "", 0);
                        }
                    }
                    catch (Exception ex) { lock (exLock) exs.Add(ex); }
                    finally { Interlocked.Exchange(ref done, 1); }
                }) { IsBackground = true };
                var tB = new Thread(() =>
                {
                    try
                    {
                        barrier.SignalAndWait();
                        int consumed = 0;
                        TChrMsg msg = default;
                        while (true)
                        {
                            if (actor.TryGetMessageForTest(ref msg))
                            {
                                if (msg.Feature != consumed)
                                {
                                    allOk = false;
                                    detail = $"order mismatch rep={rep} consumed={consumed} got={msg.Feature}";
                                    break;
                                }
                                consumed++;
                                if ((consumed & 32767) == 0)
                                {
                                    actor.CleanUserMsgs();
                                }
                            }
                            else
                            {
                                if (Volatile.Read(ref done) == 1 && actor.MsgListCount == 0) break;
                                Thread.Yield();
                            }
                        }
                        if (consumed != N)
                        {
                            allOk = false;
                            detail = $"consumed={consumed} want={N} rep={rep}";
                        }
                        actor.ProcMsg();
                    }
                    catch (Exception ex) { lock (exLock) exs.Add(ex); }
                }) { IsBackground = true };
                tA.Start();
                tB.Start();
                tA.Join(30000);
                tB.Join(30000);
                if (exs.Count > 0)
                {
                    allOk = false;
                    detail = "exception rep=" + rep + " " + exs[0].GetType().Name + ": " + exs[0].Message;
                }
                if (actor.MsgListCount != 0 || actor.MsgListCapacityForTest > 256)
                {
                    allOk = false;
                    detail = $"tail rep={rep} count={actor.MsgListCount} cap={actor.MsgListCapacityForTest}";
                }
            }
            // second arm: ProcMsg concurrent with SendMsg while m_nCurrentAction != 0 (no drain; trim runs)
            if (allOk)
            {
                var bot2 = new RobotPlayer();
                var actor2 = new Actor(bot2) { m_nCurrentAction = Messages.SM_TURN };
                const int N2 = 50000;
                int done2 = 0;
                var exs2 = new List<Exception>();
                object exLock2 = new object();
                var barrier2 = new Barrier(2);
                var tA2 = new Thread(() =>
                {
                    try
                    {
                        barrier2.SignalAndWait();
                        for (int i = 0; i < N2; i++) actor2.SendMsg(999, 0, 0, 0, i, 0, "", 0);
                    }
                    catch (Exception ex) { lock (exLock2) exs2.Add(ex); }
                    finally { Interlocked.Exchange(ref done2, 1); }
                }) { IsBackground = true };
                var tB2 = new Thread(() =>
                {
                    try
                    {
                        barrier2.SignalAndWait();
                        while (Volatile.Read(ref done2) == 0)
                        {
                            actor2.ProcMsg();
                            Thread.Yield();
                        }
                        actor2.ProcMsg();
                    }
                    catch (Exception ex) { lock (exLock2) exs2.Add(ex); }
                }) { IsBackground = true };
                tA2.Start(); tB2.Start();
                tA2.Join(30000); tB2.Join(30000);
                actor2.m_nCurrentAction = 0;
                bool order2 = true;
                TChrMsg m2 = default;
                int got2 = 0;
                while (actor2.TryGetMessageForTest(ref m2))
                {
                    if (m2.Feature != got2) { order2 = false; break; }
                    got2++;
                }
                if (exs2.Count > 0 || got2 != N2 || !order2 || actor2.MsgListCount != 0)
                {
                    allOk = false;
                    detail = $"procm sg arm ex={exs2.Count} got={got2} order={order2} count={actor2.MsgListCount}";
                }
            }
            check("M8-concurrent-sendmsg-getmessage-clean-trim-order-conservation", allOk, detail);
        }

        private static void RunStaticChecks(Action<string, bool, string> check)
        {
            string repoRoot = FindRepoRoot();
            if (repoRoot == null)
            {
                check("M10-static-source-scan-root", false, "repo root not found from " + AppContext.BaseDirectory);
                return;
            }
            string botDir = Path.Combine(repoRoot, "src", "BotSrv");
            string selfName = "InWorldMemSelfCheck.cs";
            string mapToken = "m_" + "MArr";
            string oldMsgToken = "m_" + "Msg" + "List";
            string newMsgToken = "_msg" + "List";
            bool mapGate = true;
            bool msgGate = true;
            bool sockGate = true;
            string mapDetail = "";
            string msgDetail = "";
            string sockDetail = "";
            try
            {
                var csFiles = Directory.GetFiles(botDir, "*.cs", SearchOption.AllDirectories);
                // m_MsgList token must be 0 outside selftest self; _msgList only TActor.cs
                foreach (string f in csFiles)
                {
                    string rel = Path.GetRelativePath(botDir, f).Replace('\\', '/');
                    if (rel == selfName) continue;
                    string text = File.ReadAllText(f);
                    if (text.Contains(oldMsgToken))
                    {
                        msgGate = false; msgDetail = oldMsgToken + " in " + rel;
                    }
                    if (rel != "Objects/TActor.cs" && text.Contains(newMsgToken))
                    {
                        msgGate = false; msgDetail = newMsgToken + " outside TActor in " + rel;
                    }
                }
                string tmapPath = Path.Combine(botDir, "Maps", "TMap.cs");
                string tmapText = File.ReadAllText(tmapPath);
                foreach (string f in csFiles)
                {
                    string rel = Path.GetRelativePath(botDir, f).Replace('\\', '/');
                    if (rel == "Maps/TMap.cs" || rel == selfName) continue;
                    if (File.ReadAllText(f).Contains(mapToken))
                    {
                        mapGate = false; mapDetail = mapToken + " outside TMap.cs in " + rel;
                    }
                }
                var allowed = new[] { "LoadMapArr", "UpdateMapPos_Unmark", "MarkCanWalk", "OpenDoor", "CloseDoor" };
                var writeRe = new Regex("(" + mapToken + "|arr)\\s*\\[[^\\]]+\\]\\s*(\\.(wFrImg|wBkImg|btDoorOffset)\\s*)?=", RegexOptions.Compiled);
                int matchedWrites = 0;
                foreach (string method in allowed)
                {
                    string body = ExtractMethodBody(tmapText, method);
                    if (body == null) { mapGate = false; mapDetail = "method missing " + method; continue; }
                    var ms = writeRe.Matches(body);
                    if (ms.Count == 0) { mapGate = false; mapDetail = "no writes found in " + method; continue; }
                    int ensure = body.IndexOf("EnsurePrivateMArr()", StringComparison.Ordinal);
                    if (ensure < 0 || ensure > ms[0].Index)
                    {
                        mapGate = false; mapDetail = "COW missing/after write in " + method;
                    }
                    matchedWrites += ms.Count;
                }
                int totalWrites = writeRe.Matches(tmapText).Count;
                if (totalWrites != matchedWrites)
                {
                    mapGate = false; mapDetail = $"unclassified m_MArr/arr writes total={totalWrites} matched={matchedWrites}";
                }
                // SocketShim: OnDisconnected?.Invoke only inside NotifyDisconnectedIfNeeded
                string sockPath = Path.Combine(botDir, "SocketShim.cs");
                string sockText = File.ReadAllText(sockPath);
                int inv = Regex.Matches(sockText, @"OnDisconnected\?\.Invoke").Count;
                string helperBody = ExtractMethodBody(sockText, "NotifyDisconnectedIfNeeded");
                bool inHelper = helperBody != null && helperBody.Contains("OnDisconnected?.Invoke");
                sockGate = inv == 1 && inHelper;
                sockDetail = $"inv={inv} inHelper={inHelper}";
            }
            catch (Exception ex)
            {
                mapGate = false; msgGate = false; sockGate = false;
                mapDetail = ex.Message;
            }
            check("M10-static-marr-write-gate", mapGate, mapDetail);
            check("M10-static-msglist-access-gate", msgGate, msgDetail);
            check("M10-static-on-disconnected-helper-gate", sockGate, sockDetail);
        }

        private static string FindRepoRoot()
        {
            string cur = AppContext.BaseDirectory;
            for (int i = 0; i < 10 && !string.IsNullOrEmpty(cur); i++)
            {
                if (File.Exists(Path.Combine(cur, "src", "BotSrv", "Maps", "TMap.cs")))
                {
                    return cur;
                }
                var parent = Directory.GetParent(cur);
                if (parent == null) break;
                cur = parent.FullName;
            }
            return null;
        }

        private static string ExtractMethodBody(string text, string methodName)
        {
            var re = new Regex(@"\b" + Regex.Escape(methodName) + @"\s*\(", RegexOptions.Compiled);
            int search = 0;
            while (true)
            {
                Match m = re.Match(text, search);
                if (!m.Success) return null;
                search = m.Index + 1;
                int open = text.IndexOf('{', m.Index);
                if (open < 0) return null;
                int semi = text.IndexOf(';', m.Index);
                if (semi >= 0 && semi < open) continue;
                int depth = 0;
                for (int i = open; i < text.Length; i++)
                {
                    if (text[i] == '{') depth++;
                    else if (text[i] == '}')
                    {
                        depth--;
                        if (depth == 0) return text.Substring(open, i - open + 1);
                    }
                }
                return null;
            }
        }

        private static void WriteOldMap(string path, ushort width, ushort height)
        {
            byte[] header = new byte[52];
            header[0] = (byte)(width & 0xFF);
            header[1] = (byte)(width >> 8);
            header[2] = (byte)(height & 0xFF);
            header[3] = (byte)(height >> 8);
            using (var fs = new FileStream(path, FileMode.Create, FileAccess.Write, FileShare.Read))
            {
                fs.Write(header, 0, header.Length);
                byte[] cell = new byte[12];
                for (int i = 0; i < width * height; i++) fs.Write(cell, 0, cell.Length);
            }
        }
    }
}
