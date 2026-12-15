using System;
using System.IO;
using System.Reflection;
using System.Threading;
using BotSrv.Maps;
using BotSrv.Player;

namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-mem-gauge`：Phase0 内存仪表离线牙（不启动服务/不连端口）。
    ///
    /// 覆盖：
    ///   G1 off（默认/override off）：钩子不计数、不建文件、快照全 0；
    ///   G2 on：queue enq/deq/depth/peak 守恒；socket loop/buffer enter/exit 守恒；
    ///      TMap constructed/loadmap/loaded enter-exit/loadarr cells/btUnknown 计数；
    ///   G3 ActorCountLocked 的 null 防御 + ClientManager 只读采样（总/最大/样本 bots）；
    ///   G4 FlushSnapshot 写 `<outDir>/mem_gauge.ndjson` 一行 JSON，字段齐；
    ///   G5 selftest 结束恢复 override/清理临时文件。
    ///
    /// 入口：`BotSrv.exe --selftest-mem-gauge`（PASS ⇒ exit 0）。
    /// </summary>
    internal static class MemGaugeSelfCheck
    {
        public static int Run()
        {
            int failed = 0;
            void Check(string name, bool ok, string detail = "")
            {
                if (!ok) failed++;
                Console.WriteLine($"MEMGAUGE {(ok ? "PASS" : "FAIL")} {name}{(detail.Length > 0 ? " " + detail : "")}");
            }

            string dir = Path.Combine(Path.GetTempPath(), "botsrv-memgauge-selftest-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(dir);
            string gaugePath = Path.Combine(dir, "mem_gauge.ndjson");
            var savedMgr = BotShare.ClientMgr;
            try
            {
                // G1: off = zero hooks/file/fields
                MemGauge.SelfCheckSetEnabledOverride(false);
                MemGauge.SelfCheckResetForTest();
                MemGauge.Init(dir);
                MemGauge.QueueEnqueued();
                MemGauge.SocketRecvLoopEnter(65536);
                MemGauge.TMapConstructed();
                MemGauge.TMapLoadArr(10, 4);
                MemGauge.FlushSnapshot();
                string offJson = MemGauge.SelfCheckSnapshotJson();
                Check("G1-off-disabled", !MemGauge.Enabled, "enabled=" + MemGauge.Enabled);
                Check("G1-off-no-file", !File.Exists(gaugePath), gaugePath);
                Check("G1-off-counters-zero",
                    GetInt(offJson, "queue_enqueued") == 0 && GetInt(offJson, "recv_loops_active") == 0
                    && GetInt(offJson, "tmap_constructed") == 0 && GetInt(offJson, "tmap_loadarr_cells") == 0,
                    offJson);

                // G2: on counters
                MemGauge.SelfCheckSetEnabledOverride(true);
                MemGauge.SelfCheckResetForTest();
                MemGauge.Init(dir);
                Check("G2-on-enabled-file", MemGauge.Enabled && File.Exists(gaugePath), "enabled=" + MemGauge.Enabled);
                MemGauge.QueueEnqueued();
                MemGauge.QueueEnqueued();
                MemGauge.QueueEnqueued();
                MemGauge.QueueDequeued();
                MemGauge.QueueDequeued();
                string qJson = MemGauge.SelfCheckSnapshotJson();
                Check("G2-queue-conservation",
                    GetInt(qJson, "queue_enqueued") == 3 && GetInt(qJson, "queue_dequeued") == 2
                    && GetInt(qJson, "queue_depth") == 1 && GetInt(qJson, "queue_peak") == 3, qJson);

                MemGauge.SocketRecvLoopEnter(65536);
                MemGauge.SocketRecvLoopEnter(65536);
                MemGauge.SocketRecvLoopExit(65536);
                string sJson = MemGauge.SelfCheckSnapshotJson();
                Check("G2-socket-conservation",
                    GetInt(sJson, "recv_loops_active") == 1 && GetInt(sJson, "recv_loops_peak") == 2
                    && GetInt(sJson, "recv_buf_bytes_active") == 65536 && GetInt(sJson, "recv_buf_bytes_peak") == 131072,
                    sJson);
                MemGauge.SocketRecvLoopExit(65536);
                string s2Json = MemGauge.SelfCheckSnapshotJson();
                Check("G2-socket-exit-zero",
                    GetInt(s2Json, "recv_loops_active") == 0 && GetInt(s2Json, "recv_buf_bytes_active") == 0, s2Json);

                MemGauge.TMapConstructed();
                MemGauge.TMapConstructed();
                MemGauge.TMapLoadMapCall();
                MemGauge.TMapLoadedEnter();
                MemGauge.TMapLoadArr(10, 4);
                MemGauge.TMapLoadArr(5, 0);
                string tJson = MemGauge.SelfCheckSnapshotJson();
                Check("G2-tmap-counters",
                    GetInt(tJson, "tmap_constructed") == 2 && GetInt(tJson, "tmap_loaded_current") == 1
                    && GetInt(tJson, "tmap_loadmap_calls") == 1 && GetInt(tJson, "tmap_loadmap_ok_total") == 1
                    && GetInt(tJson, "tmap_loadarr_calls") == 2 && GetInt(tJson, "tmap_loadarr_cells") == 15
                    && GetInt(tJson, "tmap_btunknown_cells") == 4, tJson);
                MemGauge.TMapLoadedExit();
                string t2Json = MemGauge.SelfCheckSnapshotJson();
                Check("G2-tmap-loaded-exit", GetInt(t2Json, "tmap_loaded_current") == 0, t2Json);

                // G2b: real TMap.LoadMap/LoadMapArr wiring (temp 60x60 old-format map)
                var baseField = typeof(PathMap).GetField("MAP_BASEPATH", BindingFlags.NonPublic | BindingFlags.Static);
                string savedBase = baseField != null ? (string)baseField.GetValue(null) : string.Empty;
                string mapPath = Path.Combine(dir, "9.map");
                try
                {
                    if (baseField != null) baseField.SetValue(null, dir + Path.DirectorySeparatorChar);
                    WriteOldMap(mapPath, 60, 60);
                    var tm = new TMap(null);
                    tm.LoadMap("9", 30, 30);
                    string realJson = MemGauge.SelfCheckSnapshotJson();
                    Check("G2b-tmap-real-loadmap",
                        GetInt(realJson, "tmap_constructed") == 3 && GetInt(realJson, "tmap_loaded_current") == 1
                        && GetInt(realJson, "tmap_loadmap_calls") == 2 && GetInt(realJson, "tmap_loadmap_ok_total") == 2
                        && GetInt(realJson, "tmap_loadarr_calls") == 3 && GetInt(realJson, "tmap_loadarr_cells") == 3615
                        && GetInt(realJson, "tmap_btunknown_cells") == 4, realJson);
                    tm.m_nCurrentMap?.Dispose();
                    tm.m_nCurrentMap = null;
                    MemGauge.TMapLoadedExit();
                }
                finally
                {
                    if (baseField != null) baseField.SetValue(null, savedBase);
                }

                // G3: ActorCountLocked null defense + ClientManager sample
                var nullScene = new BotSrv.Scenes.Scene.PlayScene(null);
                nullScene.ActorList = null;
                Check("G3-actor-null-defense", nullScene.ActorCountLocked() == 0, "count=" + nullScene.ActorCountLocked());
                var bot = new RobotPlayer();
                bot.PlayScene.ActorList.Add(null);
                var cm = new ClientManager();
                cm.AddClient("memgauge-s0", bot);
                BotShare.ClientMgr = cm;
                string aJson = MemGauge.SelfCheckSnapshotJson();
                Check("G3-actor-sample",
                    GetInt(aJson, "actor_bots_sampled") == 1 && GetInt(aJson, "actors_total") == 1
                    && GetInt(aJson, "actors_max") == 1, aJson);

                // G4: FlushSnapshot writes one line to <outDir>/mem_gauge.ndjson
                MemGauge.FlushSnapshot();
                bool exists = File.Exists(gaugePath);
                string firstLine = string.Empty;
                if (exists)
                {
                    using (var fs = new FileStream(gaugePath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
                    using (var sr = new StreamReader(fs))
                    {
                        firstLine = sr.ReadToEnd().Trim();
                    }
                }
                Check("G4-gauge-file-line",
                    exists && firstLine.Length > 0 && firstLine.StartsWith("{") && firstLine.EndsWith("}")
                    && firstLine.Contains("\"queue_peak\":3") && firstLine.Contains("\"actor_bots_sampled\":1")
                    && firstLine.Contains("\"tmap_loadarr_cells\":3615"), firstLine);

                // G2c: concurrent queue enq/deq conservation (100k each; race must not drift depth)
                {
                    string before = MemGauge.SelfCheckSnapshotJson();
                    long baseEnq = GetInt(before, "queue_enqueued");
                    long baseDeq = GetInt(before, "queue_dequeued");
                    const int N = 100000;
                    var startGate = new ManualResetEventSlim(false);
                    var producer = new Thread(() =>
                    {
                        startGate.Wait();
                        for (int i = 0; i < N; i++) MemGauge.QueueEnqueued();
                    });
                    var consumer = new Thread(() =>
                    {
                        startGate.Wait();
                        for (int i = 0; i < N; i++) MemGauge.QueueDequeued();
                    });
                    producer.IsBackground = true;
                    consumer.IsBackground = true;
                    producer.Start();
                    consumer.Start();
                    startGate.Set();
                    producer.Join();
                    consumer.Join();
                    string after = MemGauge.SelfCheckSnapshotJson();
                    Check("G2c-concurrent-queue-conservation",
                        GetInt(after, "queue_enqueued") == baseEnq + N && GetInt(after, "queue_dequeued") == baseDeq + N
                        && GetInt(after, "queue_depth") == (baseEnq - baseDeq)
                        && GetInt(after, "queue_peak") >= 3, after);
                }
            }
            finally
            {
                MemGauge.SelfCheckSetEnabledOverride(null);
                MemGauge.SelfCheckResetForTest();
                BotShare.ClientMgr = savedMgr;
                try { if (Directory.Exists(dir)) Directory.Delete(dir, true); } catch { }
            }

            Console.WriteLine(failed == 0
                ? "MEMGAUGE SELFTEST PASS: G1 off 零行为 / G2 队列+socket+TMap 计数守恒 / G3 Actor 采样 / G4 mem_gauge.ndjson 落盘"
                : $"MEMGAUGE SELFTEST FAIL: {failed} 项不符（见上方 FAIL 行）");
            return failed == 0 ? 0 : 1;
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
                for (int i = 0; i < width * height; i++)
                {
                    fs.Write(cell, 0, cell.Length);
                }
            }
        }

        private static long GetInt(string json, string key)
        {
            string token = "\"" + key + "\":";
            int i = json.IndexOf(token, StringComparison.Ordinal);
            if (i < 0) return long.MinValue;
            int start = i + token.Length;
            int end = start;
            while (end < json.Length && (json[end] == '-' || (json[end] >= '0' && json[end] <= '9'))) end++;
            if (end <= start) return long.MinValue;
            return long.TryParse(json.Substring(start, end - start), out long v) ? v : long.MinValue;
        }
    }
}
