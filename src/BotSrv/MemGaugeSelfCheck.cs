// AOI-1 记录项（维持现状）：本文件与 MemGauge.cs 沿用 UTF-8 BOM；BOM 无功能影响，
// 后续避免无意义编码变更（不要为“统一编码”重写首行/BOM）。
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text.Json;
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
                Check("G1-off-aoi-zero-noalloc",
                    !MemGauge.AoiBuffersAllocatedForTest && GetInt(offJson, "actors_min") == 0
                    && offJson.Contains("\"aoi_maps\":[]"),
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

                // G2d: per-scene socket tag counters (total == sum of tags; active & buffer conservation)
                MemGauge.SelfCheckResetForTest();
                MemGauge.Init(dir);
                MemGauge.SocketRecvLoopEnter("login", 65536);
                MemGauge.SocketRecvLoopEnter("game", 8192);
                string tagJson = MemGauge.SelfCheckSnapshotJson();
                Check("G2d-per-tag-active-conservation",
                    GetInt(tagJson, "recv_loops_active") == 2
                    && GetInt(tagJson, "recv_loops_active_login") == 1
                    && GetInt(tagJson, "recv_loops_active_game") == 1
                    && GetInt(tagJson, "recv_loops_active_select") == 0
                    && GetInt(tagJson, "recv_loops_active_other") == 0
                    && GetInt(tagJson, "recv_loops_active_tag_sum") == 2
                    && GetInt(tagJson, "recv_buf_bytes_active") == 65536 + 8192
                    && GetInt(tagJson, "recv_buf_bytes_active_tag_sum") == 65536 + 8192
                    && GetInt(tagJson, "recv_loops_peak_login") == 1
                    && GetInt(tagJson, "recv_loops_peak_game") == 1
                    && GetInt(tagJson, "recv_buf_bytes_peak_game") == 8192, tagJson);
                MemGauge.SocketRecvLoopExit("login", 65536);
                MemGauge.SocketRecvLoopExit("game", 8192);
                string tagZero = MemGauge.SelfCheckSnapshotJson();
                Check("G2d-per-tag-exit-conservation",
                    GetInt(tagZero, "recv_loops_active") == 0 && GetInt(tagZero, "recv_buf_bytes_active") == 0
                    && GetInt(tagZero, "recv_loops_active_tag_sum") == 0
                    && GetInt(tagZero, "recv_buf_bytes_active_tag_sum") == 0, tagZero);

                // G2e: socket tag seam (no real port) + production RecvLoop tag enter/finally exception path
                MemGauge.SelfCheckResetForTest();
                MemGauge.Init(dir);
                var gameClient = RobotPlayer.CreateGameClientForTest();
                var loginScene = new BotSrv.Scenes.Scene.LoginScene(new RobotPlayer());
                var selectScene = new BotSrv.Scenes.Scene.SelectChrScene(new RobotPlayer());
                string loginTag = ReadClientTag(loginScene, "_clientSocket");
                string selectTag = ReadClientTag(selectScene, "ClientSocket");
                Check("G2e-socket-tags",
                    new ScoketClient().MemTag == ScoketClient.TagOther
                    && gameClient.MemTag == ScoketClient.TagGame
                    && loginTag == ScoketClient.TagLogin
                    && selectTag == ScoketClient.TagSelect,
                    $"game={gameClient.MemTag} login={loginTag} select={selectTag}");
                bool escaped = false;
                try
                {
                    gameClient.RunRecvLoopCoreForTest(buf => throw new InvalidOperationException("selftest-tag-exit"));
                }
                catch (InvalidOperationException)
                {
                    escaped = true;
                }
                string seamJson = MemGauge.SelfCheckSnapshotJson();
                Check("G2e-recvloop-finally-conservation",
                    escaped && GetInt(seamJson, "recv_loops_active") == 0
                    && GetInt(seamJson, "recv_buf_bytes_active") == 0
                    && GetInt(seamJson, "recv_loops_active_tag_sum") == 0
                    && GetInt(seamJson, "recv_buf_bytes_active_tag_sum") == 0
                    && GetInt(seamJson, "recv_loops_peak_game") == 1
                    && GetInt(seamJson, "recv_buf_bytes_peak_game") == 65536, seamJson);

                // G12..G14: P0-1-AOI-HIST per-bot histogram + map aggregation + off zero behavior
                RunAoiHistChecks((n, o, d) => Check(n, o, d), dir);

                // G6..G9: P0-1 MemGcDump + MemExcTop selftests (isolated temp subdirs + env save/restore)
                var savedEnv = SaveP01Env();
                long savedAnchor = LoadMetrics.SelfCheckSetStartTickMs(Environment.TickCount - 1000);
                try
                {
                    RunMemGcDumpChecks((n, o, d) => Check(n, o, d), dir);
                    RunMemExcTopChecks((n, o, d) => Check(n, o, d), dir);
                }
                finally
                {
                    MemGcDump.SelfCheckResetForTest();
                    MemExcTop.Uninstall();
                    MemExcTop.SelfCheckResetForTest();
                    LoadMetrics.SelfCheckSetStartTickMs(savedAnchor);
                    RestoreP01Env(savedEnv);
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
                ? "MEMGAUGE SELFTEST PASS: G1 off 零行为 / G2 队列+socket+TMap 计数守恒 / G3 Actor 采样 / G4 mem_gauge.ndjson 落盘 / G12-G14 AOI hist+map"
                : $"MEMGAUGE SELFTEST FAIL: {failed} 项不符（见上方 FAIL 行）");
            return failed == 0 ? 0 : 1;
        }

        private static RobotPlayer NewAoiTestBot(int actorCount, string mapName)
        {
            var bot = new RobotPlayer();
            if (mapName != null) bot.Map.m_sCurrentMap = mapName;
            for (int i = 0; i < actorCount; i++) bot.PlayScene.ActorList.Add(null);
            return bot;
        }

        private static (string map, long bots, long sum, long min, long max)[] ParseAoiMaps(JsonElement root)
        {
            var list = new List<(string, long, long, long, long)>();
            if (!root.TryGetProperty("aoi_maps", out JsonElement arr) || arr.ValueKind != JsonValueKind.Array) return Array.Empty<(string, long, long, long, long)>();
            foreach (JsonElement m in arr.EnumerateArray())
            {
                string map = m.TryGetProperty("map", out JsonElement me) && me.ValueKind == JsonValueKind.String ? me.GetString() : "<missing>";
                list.Add((map, GetLong(m, "bots"), GetLong(m, "sum"), GetLong(m, "min"), GetLong(m, "max")));
            }
            return list.ToArray();
        }

        private static void RunAoiHistChecks(Action<string, bool, string> Check, string rootDir)
        {
            MemGauge.SelfCheckSetEnabledOverride(true);
            MemGauge.SelfCheckResetForTest();
            MemGauge.SelfCheckFreeAoiBuffersForTest();

            // G12: boundary buckets 0,1,31,32,33,159,160(overflow) + conservation + overflow upper bound via actors_max
            int[] counts = { 0, 1, 31, 32, 33, 1023, 1024, 5119, 5120, 6000 };
            var cm = new ClientManager();
            for (int i = 0; i < counts.Length; i++) cm.AddClient("aoi-g12-" + i, NewAoiTestBot(counts[i], "m0"));
            BotShare.ClientMgr = cm;
            string json = MemGauge.SelfCheckSnapshotJson();
            using (JsonDocument doc = JsonDocument.Parse(json))
            {
                JsonElement root = doc.RootElement;
                long[] hist = GetLongArray(root, "actors_hist", 161);
                long total = counts.Sum();
                long lower = 0, upper = 0;
                if (hist != null)
                {
                    for (int i = 0; i < 160; i++)
                    {
                        lower += 32L * i * hist[i];
                        upper += (32L * i + 31) * hist[i];
                    }
                    lower += 5120L * hist[160];
                    upper += GetLong(root, "actors_max") * hist[160];
                }
                bool histOk = hist != null && hist[0] == 3 && hist[1] == 2 && hist[31] == 1
                    && hist[32] == 1 && hist[159] == 1 && hist[160] == 2 && hist.Sum() == 10;
                Check("G12-hist-boundaries-conservation",
                    histOk && GetLong(root, "actors_min") == 0 && GetLong(root, "actors_max") == 6000
                    && GetLong(root, "actors_total") == total && GetLong(root, "actor_bots_sampled") == 10
                    && GetLong(root, "actors_hist_width") == 32 && GetLong(root, "actors_hist_overflow_bucket") == 160
                    && lower <= total && total <= upper,
                    $"histOk={histOk} lower={lower} total={total} upper={upper}");
                var maps = ParseAoiMaps(root);
                Check("G12-map-single-row",
                    GetLong(root, "aoi_maps_max") == 8 && maps.Length == 1 && maps[0].map == "m0"
                    && maps[0].bots == 10 && maps[0].sum == total && maps[0].min == 0 && maps[0].max == 6000,
                    json);
            }

            // G12b: stale hist/maps cleared between samples (new ClientMgr + different map; old buckets gone)
            var cmb = new ClientManager();
            cmb.AddClient("aoi-g12b-0", NewAoiTestBot(7, "zmap"));
            BotShare.ClientMgr = cmb;
            string jsonB = MemGauge.SelfCheckSnapshotJson();
            using (JsonDocument docB = JsonDocument.Parse(jsonB))
            {
                JsonElement root = docB.RootElement;
                long[] hist = GetLongArray(root, "actors_hist", 161);
                bool zeros = hist != null && hist.Sum() == 1 && hist[0] == 1 && hist[160] == 0;
                var maps = ParseAoiMaps(root);
                Check("G12b-hist-map-clear-between-samples",
                    zeros && GetLong(root, "actors_min") == 7 && GetLong(root, "actors_max") == 7
                    && GetLong(root, "actors_total") == 7 && maps.Length == 1 && maps[0].map == "zmap",
                    jsonB);
            }

            // G13: >8 maps -> sorted first 8 + __other__; long-name truncation-before-merge; reserved __none__/__other__; JSON escape
            var cm13 = new ClientManager();
            for (int i = 0; i < 9; i++) cm13.AddClient("aoi-g13-" + i, NewAoiTestBot(i + 1, "m" + (i + 1)));
            BotShare.ClientMgr = cm13;
            string json13 = MemGauge.SelfCheckSnapshotJson();
            using (JsonDocument doc13 = JsonDocument.Parse(json13))
            {
                JsonElement root = doc13.RootElement;
                var maps = ParseAoiMaps(root);
                string[] names = maps.Select(x => x.map).ToArray();
                bool namesOk = maps.Length == 9 && names.Take(8).SequenceEqual(new[] { "m1", "m2", "m3", "m4", "m5", "m6", "m7", "m8" })
                    && names[8] == "__other__" && maps[8].bots == 1 && maps[8].sum == 9 && maps[8].min == 9 && maps[8].max == 9
                    && maps.Sum(x => x.bots) == 9 && maps.Take(8).Select((x, idx) => x.bots == 1 && x.sum == idx + 1 && x.min == idx + 1 && x.max == idx + 1).All(b => b);
                Check("G13-map-cap-sorted-other", namesOk, string.Join(";", maps.Select(x => $"{x.map}:{x.bots}/{x.sum}")));
            }

            var cm13b = new ClientManager();
            string long64 = new string('x', 64);
            cm13b.AddClient("aoi-g13b-0", NewAoiTestBot(2, long64 + "a"));
            cm13b.AddClient("aoi-g13b-1", NewAoiTestBot(4, long64 + "b"));
            BotShare.ClientMgr = cm13b;
            string json13b = MemGauge.SelfCheckSnapshotJson();
            using (JsonDocument doc13b = JsonDocument.Parse(json13b))
            {
                var maps = ParseAoiMaps(doc13b.RootElement);
                Check("G13b-map-truncate-before-aggregate",
                    maps.Length == 1 && maps[0].map == long64 && maps[0].bots == 2 && maps[0].sum == 6
                    && maps[0].min == 2 && maps[0].max == 4,
                    string.Join(";", maps.Select(x => $"{x.map}:{x.bots}/{x.sum}/{x.min}/{x.max}")));
            }

            var cm13c = new ClientManager();
            cm13c.AddClient("aoi-g13c-0", NewAoiTestBot(1, ""));
            cm13c.AddClient("aoi-g13c-1", NewAoiTestBot(2, "__none__"));
            cm13c.AddClient("aoi-g13c-2", NewAoiTestBot(3, "__other__"));
            cm13c.AddClient("aoi-g13c-3", NewAoiTestBot(4, "a\"b\\c\n"));
            BotShare.ClientMgr = cm13c;
            string json13c = MemGauge.SelfCheckSnapshotJson();
            using (JsonDocument doc13c = JsonDocument.Parse(json13c))
            {
                var maps = ParseAoiMaps(doc13c.RootElement);
                var byMap = maps.ToDictionary(x => x.map, x => x);
                Check("G13c-map-none-reserved-jsonescape",
                    maps.Length == 4 && byMap.ContainsKey("__none__") && byMap["__none__"].bots == 1
                    && byMap.ContainsKey("__none__#") && byMap["__none__#"].bots == 1
                    && byMap.ContainsKey("__other__#") && byMap["__other__#"].bots == 1
                    && byMap.ContainsKey("a\"b\\c\n") && byMap["a\"b\\c\n"].sum == 4,
                    json13c);
            }

            // G14: off after freeing buffers => no allocation, zeros, empty maps; on => fields present/parseable
            MemGauge.SelfCheckFreeAoiBuffersForTest();
            MemGauge.SelfCheckSetEnabledOverride(false);
            MemGauge.SelfCheckResetForTest();
            string offJson = MemGauge.SelfCheckSnapshotJson();
            using (JsonDocument offDoc = JsonDocument.Parse(offJson))
            {
                JsonElement root = offDoc.RootElement;
                long[] hist = GetLongArray(root, "actors_hist", 161);
                bool zero = hist != null && hist.Sum() == 0;
                Check("G14-off-aoi-zero-noalloc-json",
                    !MemGauge.AoiBuffersAllocatedForTest && zero && GetLong(root, "actors_min") == 0
                    && ParseAoiMaps(root).Length == 0 && GetLong(root, "mem_gauge_enabled") == 0,
                    offJson);
            }
            MemGauge.SelfCheckSetEnabledOverride(true);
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

        private static readonly string[] P01EnvNames =
        {
            "MIR2_BOT_OUT",
            "MIR2_BOT_MEM_GC_DUMP", "MIR2_BOT_MEM_GC_DUMP_AT_MS", "MIR2_BOT_MEM_GC_DUMP_DIR",
            "MIR2_BOT_MEM_EXC_TOP", "MIR2_BOT_MEM_EXC_TOP_N", "MIR2_BOT_MEM_EXC_TOP_MAX_TYPES",
        };

        private static Dictionary<string, string> SaveP01Env()
        {
            var d = new Dictionary<string, string>(StringComparer.Ordinal);
            foreach (string n in P01EnvNames) d[n] = Environment.GetEnvironmentVariable(n);
            return d;
        }

        private static void RestoreP01Env(Dictionary<string, string> saved)
        {
            foreach (string n in P01EnvNames)
            {
                saved.TryGetValue(n, out string v);
                Environment.SetEnvironmentVariable(n, v);
            }
        }

        private static string ReadClientTag(object owner, string fieldName)
        {
            FieldInfo f = owner.GetType().GetField(fieldName, BindingFlags.Instance | BindingFlags.NonPublic);
            if (f == null) return "<missing:" + fieldName + ">";
            var c = f.GetValue(owner) as ScoketClient;
            return c == null ? "<null>" : c.MemTag;
        }

        private static long GetLong(JsonElement e, string name)
        {
            if (!e.TryGetProperty(name, out JsonElement v) || v.ValueKind != JsonValueKind.Number) return long.MinValue;
            if (v.TryGetInt64(out long l)) return l;
            try { return (long)Math.Floor(v.GetDouble()); } catch { return long.MinValue; }
        }

        private static long[] GetLongArray(JsonElement e, string name, int expectedLen)
        {
            if (!e.TryGetProperty(name, out JsonElement v) || v.ValueKind != JsonValueKind.Array) return null;
            var list = new List<long>();
            foreach (JsonElement x in v.EnumerateArray())
            {
                if (x.ValueKind != JsonValueKind.Number) return null;
                list.Add(x.GetInt64());
            }
            return list.Count == expectedLen ? list.ToArray() : null;
        }


        private static string[] ReadLinesShared(string path)
        {
            using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
            using (var sr = new StreamReader(fs))
            {
                var list = new List<string>();
                string l;
                while ((l = sr.ReadLine()) != null) list.Add(l);
                return list.ToArray();
            }
        }

        private static string ReadTextShared(string path)
        {
            using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
            using (var sr = new StreamReader(fs))
            {
                return sr.ReadToEnd();
            }
        }

        private static void RunMemGcDumpChecks(Action<string, bool, string> check, string rootDir)
        {
            string root = Path.Combine(rootDir, "p01-gc");
            Directory.CreateDirectory(root);

            // G6: off (env literal 0/unset) => no GC, no file, disabled
            string offDir = Path.Combine(root, "off");
            Directory.CreateDirectory(offDir);
            MemGcDump.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", offDir);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP", "0");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_AT_MS", (LoadMetrics.UptimeMs() + 100000).ToString());
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_DIR", null);
            int offBefore = GC.CollectionCount(2);
            MemGcDump.Init(offDir);
            MemGcDump.Tick();
            int offAfter = GC.CollectionCount(2);
            check("G6-gcdump-off-no-gc-no-file",
                !MemGcDump.IsEnabledForTest && offBefore == offAfter
                && !File.Exists(Path.Combine(offDir, "mem_gc_dump.ndjson")),
                $"enabled={MemGcDump.IsEnabledForTest} c2={offBefore}->{offAfter}");

            // G6b: fail-closed on missing MIR2_BOT_OUT
            string noOutDir = Path.Combine(root, "noout");
            Directory.CreateDirectory(noOutDir);
            MemGcDump.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", null);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP", "1");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_AT_MS", "100");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_DIR", null);
            MemGcDump.Init(noOutDir);
            check("G6b-gcdump-no-out-failclosed",
                !MemGcDump.IsEnabledForTest && MemGcDump.LastDisabledReasonForTest == "no_out_dir"
                && !File.Exists(Path.Combine(noOutDir, "mem_gc_dump.ndjson")),
                "reason=" + MemGcDump.LastDisabledReasonForTest);

            // G6c: invalid AT_MS fail-closed
            string badDir = Path.Combine(root, "badmarks");
            Directory.CreateDirectory(badDir);
            MemGcDump.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", badDir);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP", "1");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_AT_MS", "abc,100");
            MemGcDump.Init(badDir);
            check("G6c-gcdump-invalid-marks-failclosed",
                !MemGcDump.IsEnabledForTest && MemGcDump.LastDisabledReasonForTest == "invalid_marks"
                && !File.Exists(Path.Combine(badDir, "mem_gc_dump.ndjson")),
                "reason=" + MemGcDump.LastDisabledReasonForTest);

            // G7: active two marks (duplicate dedup + past skipped + both due on same tick)
            string runDir = Path.Combine(root, "run");
            Directory.CreateDirectory(runDir);
            MemGcDump.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", runDir);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP", "1");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_DIR", null);
            long now = LoadMetrics.UptimeMs();
            long past = now - 500;
            long mark0 = now + 40;
            long mark1 = now + 70;
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_AT_MS", past + "," + mark0 + "," + mark0 + "," + mark1);
            MemGcDump.Init(runDir);
            bool enabled = MemGcDump.IsEnabledForTest;
            Thread.Sleep(150);
            long beforeTick = LoadMetrics.UptimeMs();
            MemGcDump.Tick();
            long afterTick = LoadMetrics.UptimeMs();
            MemGcDump.Tick(); // idempotent: no extra triggers
            string path = Path.Combine(runDir, "mem_gc_dump.ndjson");
            string[] lines = File.Exists(path) ? ReadLinesShared(path) : Array.Empty<string>();
            string sentinel0 = Path.Combine(runDir, "gc_ready_0.json");
            string sentinel1 = Path.Combine(runDir, "gc_ready_1.json");
            check("G7-trigger-two-marks-same-tick-meta",
                enabled && MemGcDump.TriggerCountForTest == 2 && lines.Length == 3
                && File.Exists(sentinel0) && File.Exists(sentinel1),
                $"enabled={enabled} triggers={MemGcDump.TriggerCountForTest} lines={lines.Length}");
            if (lines.Length == 3)
            {
                using (var meta = JsonDocument.Parse(lines[0]))
                using (var s0 = JsonDocument.Parse(lines[1]))
                using (var s1 = JsonDocument.Parse(lines[2]))
                using (var rd0 = JsonDocument.Parse(ReadTextShared(sentinel0)))
                {
                    JsonElement m = meta.RootElement;
                    JsonElement a = s0.RootElement;
                    JsonElement b = s1.RootElement;
                    JsonElement r0 = rd0.RootElement;
                    long[] metaMarks = GetLongArray(m, "marks_ms", 3);
                    long[] metaSkipped = GetLongArray(m, "skipped_ms", 1);
                    long[] metaActive = GetLongArray(m, "active_marks_ms", 2);
                    bool metaOk = m.GetProperty("event").GetString() == "meta"
                        && metaMarks != null && metaMarks[0] == past && metaMarks[1] == mark0 && metaMarks[2] == mark1
                        && metaSkipped != null && metaSkipped[0] == past
                        && metaActive != null && metaActive[0] == mark0 && metaActive[1] == mark1
                        && GetLong(m, "uptime_offset_ms") == 0 && GetLong(m, "anchor_offset_ms") == 0
                        && m.TryGetProperty("uptime_anchor", out JsonElement anchor)
                        && anchor.GetString() == "load_metrics.TickCount-_startTickMs";
                    check("G7-meta-dedup-sorted-skipped-anchor", metaOk, lines[0]);

                    long start0 = GetLong(a, "snapshot_start_uptime_ms");
                    long done0 = GetLong(a, "gc_done_uptime_ms");
                    long start1 = GetLong(b, "snapshot_start_uptime_ms");
                    long done1 = GetLong(b, "gc_done_uptime_ms");
                    long[] beforeArr = GetLongArray(a, "gc_collect_count_before", 3);
                    long[] after1 = GetLongArray(a, "gc_collect_count_after_stage1", 3);
                    long[] after2 = GetLongArray(a, "gc_collect_count_after_stage2", 3);
                    long[] after3 = GetLongArray(a, "gc_collect_count_after", 3);
                    long[] d1 = GetLongArray(a, "gc_stage1_collect_delta", 3);
                    long[] d2 = GetLongArray(a, "gc_stage2_collect_delta", 3);
                    long[] d3 = GetLongArray(a, "gc_stage3_collect_delta", 3);
                    long[] dTotal = GetLongArray(a, "gc_collect_count_delta", 3);
                    bool countsOk = beforeArr != null && after1 != null && after2 != null && after3 != null
                        && d1 != null && d2 != null && d3 != null && dTotal != null
                        && d1[2] >= 1 && d2[2] >= 1 && d3[2] >= 1 && dTotal[2] >= 3
                        && after1[2] - beforeArr[2] == d1[2]
                        && after2[2] - after1[2] == d2[2]
                        && after3[2] - after2[2] == d3[2]
                        && after3[2] - beforeArr[2] == dTotal[2];
                    bool fieldsOk = a.GetProperty("event").GetString() == "snapshot"
                        && GetLong(a, "trigger_index") == 0 && GetLong(a, "at_ms") == mark0
                        && GetLong(a, "snapshot_start_t_ms") > 0 && GetLong(a, "gc_done_t_ms") >= GetLong(a, "snapshot_start_t_ms")
                        && start0 >= beforeTick && start0 <= afterTick
                        && done0 >= start0 && GetLong(a, "duration_ms") == done0 - start0
                        && GetLong(a, "gc_wall_compacting_ms") >= 0
                        && GetLong(a, "gc_wait_finalizers_ms") >= 0
                        && GetLong(a, "gc_wall_noncompacting_ms") >= 0
                        && GetLong(a, "gc_wall_live_ms") >= 0
                        && GetLong(a, "pre_ws_bytes") > 0 && GetLong(a, "pre_priv_bytes") > 0
                        && GetLong(a, "post_ws_bytes") > 0 && GetLong(a, "post_priv_bytes") > 0
                        && GetLong(a, "live_after_full_gc_bytes") >= 0
                        && GetLong(a, "live_approx_bytes") >= 0
                        && GetLong(a, "post_heap_size_bytes") > 0
                        && GetLong(a, "post_fragmented_bytes") >= 0
                        && GetLong(a, "post_total_committed_bytes") > 0
                        && GetLong(a, "gc_collect_expected") == 3
                        && a.TryGetProperty("managed_garbage_approx_bytes", out _);
                    bool lohOk = a.TryGetProperty("loh_source", out JsonElement lsrc)
                        && lsrc.GetString() == "generation_info"
                        && GetLong(a, "loh_after_gc_bytes") >= 0;
                    bool secondOk = GetLong(b, "trigger_index") == 1 && GetLong(b, "at_ms") == mark1
                        && start1 >= done0 && done1 >= start1 && GetLong(b, "duration_ms") == done1 - start1;
                    bool sentinelOk = GetLong(r0, "trigger_index") == 0 && GetLong(r0, "idx") == 0
                        && r0.TryGetProperty("trigger", out JsonElement trig) && trig.GetString() == "gc_done"
                        && GetLong(r0, "snapshot_start_t_ms") == GetLong(a, "snapshot_start_t_ms")
                        && GetLong(r0, "snapshot_start_uptime_ms") == start0
                        && GetLong(r0, "gc_done_t_ms") == GetLong(a, "gc_done_t_ms")
                        && GetLong(r0, "gc_done_uptime_ms") == done0
                        && GetLong(r0, "duration_ms") == GetLong(a, "duration_ms")
                        && GetLong(r0, "live_after_full_gc_bytes") == GetLong(a, "live_after_full_gc_bytes");
                    check("G7-snapshot-fields-walls", fieldsOk && countsOk, lines[1]);
                    check("G7-snapshot-loh-generation-info", lohOk, "loh_source=" + (a.TryGetProperty("loh_source", out JsonElement ls) ? ls.GetString() : "<missing>"));
                    check("G7-second-mark-sequential", secondOk, lines[2]);
                    check("G7-sentinel-matches-snapshot", sentinelOk, ReadTextShared(sentinel0));
                }
            }
            else
            {
                check("G7-snapshot-fields-walls", false, "missing lines");
                check("G7-snapshot-loh-generation-info", false, "missing lines");
                check("G7-second-mark-sequential", false, "missing lines");
                check("G7-sentinel-matches-snapshot", false, "missing lines");
                check("G7-meta-dedup-sorted-skipped-anchor", false, "missing lines");
            }

            // G8: GC_DUMP_DIR override (writes there, not MIR2_BOT_OUT)
            string out2 = Path.Combine(root, "out2");
            string custom = Path.Combine(root, "custom");
            Directory.CreateDirectory(out2);
            Directory.CreateDirectory(custom);
            MemGcDump.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", out2);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP", "1");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_DIR", custom);
            long now2 = LoadMetrics.UptimeMs();
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_AT_MS", (now2 + 30).ToString());
            MemGcDump.Init(out2);
            Thread.Sleep(80);
            MemGcDump.Tick();
            check("G8-gcdump-dir-override",
                MemGcDump.IsEnabledForTest && MemGcDump.TriggerCountForTest == 1
                && File.Exists(Path.Combine(custom, "mem_gc_dump.ndjson"))
                && File.Exists(Path.Combine(custom, "gc_ready_0.json"))
                && !File.Exists(Path.Combine(out2, "mem_gc_dump.ndjson")),
                $"custom={File.Exists(Path.Combine(custom, "mem_gc_dump.ndjson"))} out2={File.Exists(Path.Combine(out2, "mem_gc_dump.ndjson"))}");
            // G7b: forced snapshot failure is isolated in MemGcDump.Tick (no escape, no metric_flush_failed)
            string failDir = Path.Combine(root, "fail");
            Directory.CreateDirectory(failDir);
            MemGcDump.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", failDir);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP", "1");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_DIR", null);
            long nowFail = LoadMetrics.UptimeMs();
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_GC_DUMP_AT_MS", (nowFail + 30).ToString());
            MemGcDump.Init(failDir);
            Thread.Sleep(80);
            long mfBefore = BotErrorCensus.Get(BotErrorCensus.MetricFlushFailure);
            bool escapedFail = false;
            MemGcDump.SelfCheckSetThrowOnSnapshotForTest(true);
            try { MemGcDump.Tick(); }
            catch { escapedFail = true; }
            MemGcDump.SelfCheckSetThrowOnSnapshotForTest(false);
            long mfAfter = BotErrorCensus.Get(BotErrorCensus.MetricFlushFailure);
            check("G7b-gcdump-failure-isolated-no-metric-flush-pollution",
                !escapedFail && mfBefore == mfAfter && MemGcDump.TriggerCountForTest == 0,
                $"escaped={escapedFail} mf={mfBefore}->{mfAfter} triggers={MemGcDump.TriggerCountForTest}");
            MemGcDump.SelfCheckResetForTest();
        }

        private static void RunMemExcTopChecks(Action<string, bool, string> check, string rootDir)
        {
            string root = Path.Combine(rootDir, "p01-exc");
            Directory.CreateDirectory(root);

            // G9: off => not installed, no dictionary, no file, throws not counted
            string offDir = Path.Combine(root, "off");
            Directory.CreateDirectory(offDir);
            MemExcTop.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", offDir);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP", "0");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP_N", null);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP_MAX_TYPES", null);
            bool offInit = MemExcTop.InitFromEnvironment();
            for (int i = 0; i < 3; i++)
            {
                try { throw new InvalidOperationException("off"); } catch (InvalidOperationException) { }
            }
            MemExcTop.FlushSnapshot();
            check("G9-exctop-off-zero-alloc-not-installed",
                !offInit && !MemExcTop.IsInstalledForTest && !MemExcTop.HasCountsDictionaryForTest
                && MemExcTop.TotalCountForTest == 0
                && !File.Exists(Path.Combine(offDir, "mem_exc_top.ndjson")),
                $"installed={MemExcTop.IsInstalledForTest} dict={MemExcTop.HasCountsDictionaryForTest}");

            // G9b: missing MIR2_BOT_OUT fail-closed
            MemExcTop.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", null);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP", "1");
            bool noOutInit = MemExcTop.InitFromEnvironment();
            check("G9b-exctop-no-out-failclosed",
                !noOutInit && !MemExcTop.IsInstalledForTest && !MemExcTop.HasCountsDictionaryForTest
                && MemExcTop.LastDisabledReasonForTest == "no_out_dir",
                "reason=" + MemExcTop.LastDisabledReasonForTest);

            // G10: on => install idempotent, handler counts, FullName null -> __unknown__, Uninstall stops
            string onDir = Path.Combine(root, "on");
            Directory.CreateDirectory(onDir);
            MemExcTop.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", onDir);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP", "1");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP_N", "10");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP_MAX_TYPES", "8");
            bool init1 = MemExcTop.InitFromEnvironment();
            bool init2 = MemExcTop.InitFromEnvironment();
            try { throw new InvalidOperationException("one"); } catch (InvalidOperationException) { }
            try { throw new InvalidOperationException("two"); } catch (InvalidOperationException) { }
            try { throw new ArgumentException("arg"); } catch (ArgumentException) { }
            try { throw new FormatException("fmt"); } catch (FormatException) { }
            Type nullNameType = typeof(List<>).GetGenericArguments()[0];
            string fmtNull = MemExcTop.FormatTypeNameForTest(nullNameType);
            MemExcTop.SelfCheckCountTypeForTest(nullNameType);
            long totalBeforeUninstall = MemExcTop.TotalCountForTest;
            MemExcTop.FlushSnapshot();
            string onPath = Path.Combine(onDir, "mem_exc_top.ndjson");
            string onLine = File.Exists(onPath) ? ReadTextShared(onPath).Trim() : string.Empty;
            bool lineOk = false;
            if (onLine.Length > 0)
            {
                using (var doc = JsonDocument.Parse(onLine))
                {
                    JsonElement r = doc.RootElement;
                    bool hasInv = false, hasArg = false, hasFmt = false, hasUnknown = false;
                    foreach (JsonElement t in r.GetProperty("top").EnumerateArray())
                    {
                        string name = t.GetProperty("type").GetString();
                        long cnt = t.GetProperty("count").GetInt64();
                        if (name == "System.InvalidOperationException" && cnt == 2) hasInv = true;
                        if (name == "System.ArgumentException" && cnt == 1) hasArg = true;
                        if (name == "System.FormatException" && cnt == 1) hasFmt = true;
                        if (name == "__unknown__" && cnt == 1) hasUnknown = true;
                    }
                    lineOk = GetLong(r, "total") == 5 && GetLong(r, "other_count") == 0
                        && hasInv && hasArg && hasFmt && hasUnknown;
                }
            }
            check("G10-exctop-on-idempotent-counts-file",
                init1 && init2 && MemExcTop.IsInstalledForTest && MemExcTop.HasCountsDictionaryForTest
                && totalBeforeUninstall == 5 && fmtNull == "__unknown__" && lineOk, onLine);
            MemExcTop.Uninstall();
            long totalAfterUninstallStart = MemExcTop.TotalCountForTest;
            try { throw new InvalidOperationException("after-uninstall"); } catch (InvalidOperationException) { }
            MemExcTop.FlushSnapshot();
            string onLine2 = File.Exists(onPath) ? ReadTextShared(onPath).Trim() : string.Empty;
            check("G10b-exctop-uninstall-stops-counting",
                !MemExcTop.IsInstalledForTest && MemExcTop.TotalCountForTest == totalAfterUninstallStart
                && onLine2 == onLine,
                $"installed={MemExcTop.IsInstalledForTest} total={MemExcTop.TotalCountForTest}");
            MemExcTop.SelfCheckResetForTest();
            check("G10c-exctop-reset-dict-null", !MemExcTop.HasCountsDictionaryForTest && !MemExcTop.IsInstalledForTest, "reset");

            // G11: MAX_TYPES cap overflow -> __other__
            string capDir = Path.Combine(root, "cap");
            Directory.CreateDirectory(capDir);
            MemExcTop.SelfCheckResetForTest();
            Environment.SetEnvironmentVariable("MIR2_BOT_OUT", capDir);
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP", "1");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP_N", "10");
            Environment.SetEnvironmentVariable("MIR2_BOT_MEM_EXC_TOP_MAX_TYPES", "2");
            bool capInit = MemExcTop.InitFromEnvironment();
            try { throw new InvalidOperationException("1"); } catch (InvalidOperationException) { }
            try { throw new ArgumentException("2"); } catch (ArgumentException) { }
            try { throw new FormatException("3"); } catch (FormatException) { }
            MemExcTop.FlushSnapshot();
            string capPath = Path.Combine(capDir, "mem_exc_top.ndjson");
            string capLine = File.Exists(capPath) ? ReadTextShared(capPath).Trim() : string.Empty;
            bool capOk = false;
            if (capLine.Length > 0)
            {
                using (var doc = JsonDocument.Parse(capLine))
                {
                    JsonElement r = doc.RootElement;
                    bool hasOther = false;
                    long typeSum = 0;
                    foreach (JsonElement t in r.GetProperty("top").EnumerateArray())
                    {
                        string name = t.GetProperty("type").GetString();
                        long cnt = t.GetProperty("count").GetInt64();
                        if (name == "__other__") hasOther = true;
                        else typeSum += cnt;
                    }
                    capOk = GetLong(r, "total") == 3 && GetLong(r, "other_count") == 1
                        && hasOther && typeSum == 2;
                }
            }
            check("G11-exctop-cap-overflow-other",
                capInit && MemExcTop.OtherCountForTest == 1 && capOk, capLine);
            MemExcTop.Uninstall();
            MemExcTop.SelfCheckResetForTest();
        }
    }
}
