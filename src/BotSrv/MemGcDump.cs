using System;
using OpenMir2;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Runtime;
using System.Text;
using System.Threading;

namespace BotSrv
{
    /// <summary>
    /// 卡 P0-1：GC/LOH 两快照只读仪表（默认 off）。
    /// env: MIR2_BOT_MEM_GC_DUMP=1（仅字面 1）+ MIR2_BOT_MEM_GC_DUMP_AT_MS（必填正整数逗号列表）
    ///      + MIR2_BOT_MEM_GC_DUMP_DIR（可选，默认 MIR2_BOT_OUT）。
    /// 无 MIR2_BOT_OUT 或目录不可用 / AT_MS 非法 => fail-closed 停用（不 GC/不建文件/不注册）。
    /// 触发：LoadMetrics 5s Flush 中首个 uptime>=AT_MS 的 tick；多 mark 升序逐个、重复去重。
    /// 输出：<dir>/mem_gc_dump.ndjson（meta + snapshot 行）与原子哨兵 gc_ready_<idx>.json。
    /// </summary>
    public static class MemGcDump
    {
        public const string EnvEnable = "MIR2_BOT_MEM_GC_DUMP";
        public const string EnvAtMs = "MIR2_BOT_MEM_GC_DUMP_AT_MS";
        public const string EnvDir = "MIR2_BOT_MEM_GC_DUMP_DIR";
        private const string OutEnv = "MIR2_BOT_OUT";

        private static readonly object _sync = new object();
        private static bool _enabled;
        private static FileStream _fs;
        private static string _outDir;
        private static long[] _marksMs = Array.Empty<long>();
        private static int _nextMarkIndex;
        private static int _triggerCount;
        private static int _tickBusy;
        private static string _lastDisabledReason = "";
        private static bool _loggedDisabled;
        private static bool _loggedWriteFailure;
        private static Process _proc;
        private static bool _selfCheckThrowOnSnapshot;
        private static readonly UTF8Encoding Utf8 = new UTF8Encoding(false);

        internal static bool IsEnabledForTest => _enabled;
        internal static string LastDisabledReasonForTest => _lastDisabledReason;
        internal static int TriggerCountForTest => _triggerCount;

        private static string Env(string name)
        {
            return Environment.GetEnvironmentVariable(name) ?? string.Empty;
        }

        private static long NowWallMs()
        {
            return DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
        }

        private static void LogDisabledOnce(string reason)
        {
            _lastDisabledReason = reason;
            if (_loggedDisabled) return;
            _loggedDisabled = true;
            BotErrorCensus.SafeLog(() => LogService.Warn("MemGcDump disabled: " + reason));
        }

        private static void LogWriteFailureOnce(Exception ex)
        {
            if (_loggedWriteFailure) return;
            _loggedWriteFailure = true;
            BotErrorCensus.SafeLog(() => LogService.Warn("MemGcDump write failure: " + ex.GetType().Name + ": " + ex.Message));
        }

        private static void CloseLocked()
        {
            if (_fs != null)
            {
                try { _fs.Flush(true); } catch { }
                try { _fs.Dispose(); } catch { }
                _fs = null;
            }
        }

        public static void Init(string outDirIgnored)
        {
            lock (_sync)
            {
                CloseLocked();
                _enabled = false;
                _outDir = null;
                _marksMs = Array.Empty<long>();
                _nextMarkIndex = 0;
                _triggerCount = 0;
                _lastDisabledReason = "";
                _loggedDisabled = false;
                _loggedWriteFailure = false;

                string rawEnable = Env(EnvEnable).Trim();
                if (!string.Equals(rawEnable, "1", StringComparison.Ordinal))
                {
                    _lastDisabledReason = "disabled";
                    return;
                }
                string outEnv = Env(OutEnv).Trim();
                if (outEnv.Length == 0)
                {
                    LogDisabledOnce("no_out_dir");
                    return;
                }
                string dir = Env(EnvDir).Trim();
                if (dir.Length == 0) dir = outEnv;
                if (!Directory.Exists(dir))
                {
                    LogDisabledOnce("dir_unavailable");
                    return;
                }

                string rawMarks = Env(EnvAtMs).Trim();
                if (rawMarks.Length == 0)
                {
                    LogDisabledOnce("invalid_marks");
                    return;
                }
                var parsed = new List<long>();
                foreach (string part in rawMarks.Split(','))
                {
                    string s = part.Trim();
                    if (s.Length == 0 || !long.TryParse(s, NumberStyles.Integer, CultureInfo.InvariantCulture, out long v) || v <= 0)
                    {
                        LogDisabledOnce("invalid_marks");
                        return;
                    }
                    parsed.Add(v);
                }
                if (parsed.Count == 0)
                {
                    LogDisabledOnce("invalid_marks");
                    return;
                }
                parsed.Sort();
                var unique = new List<long>(parsed.Count);
                for (int i = 0; i < parsed.Count; i++)
                {
                    if (i == 0 || parsed[i] != parsed[i - 1]) unique.Add(parsed[i]);
                }

                long initUptime = LoadMetrics.UptimeMs();
                var skipped = new List<long>();
                var active = new List<long>();
                for (int i = 0; i < unique.Count; i++)
                {
                    if (unique[i] < initUptime) skipped.Add(unique[i]);
                    else active.Add(unique[i]);
                }
                if (active.Count == 0)
                {
                    LogDisabledOnce("all_marks_past");
                    return;
                }

                try
                {
                    string path = Path.Combine(dir, "mem_gc_dump.ndjson");
                    _fs = new FileStream(path, FileMode.Append, FileAccess.Write, FileShare.ReadWrite);
                    var sb = new StringBuilder(256);
                    sb.Append("{\"event\":\"meta\",\"uptime_ms\":").Append(initUptime)
                      .Append(",\"t_ms\":").Append(NowWallMs())
                      .Append(",\"marks_ms\":[").Append(JoinLongs(unique))
                      .Append("],\"skipped_ms\":[").Append(JoinLongs(skipped))
                      .Append("],\"active_marks_ms\":[").Append(JoinLongs(active))
                      .Append("],\"uptime_anchor\":\"load_metrics.TickCount-_startTickMs\"")
                      .Append(",\"uptime_offset_ms\":0,\"anchor_offset_ms\":0}")
                      .Append('\n');
                    WriteAndFlushLocked(sb.ToString());
                }
                catch (Exception ex)
                {
                    CloseLocked();
                    _lastDisabledReason = "open_failed";
                    LogDisabledOnce("open_failed");
                    return;
                }

                _outDir = dir;
                _marksMs = active.ToArray();
                _nextMarkIndex = 0;
                _triggerCount = 0;
                try { _proc = Process.GetCurrentProcess(); } catch { _proc = null; }
                _enabled = true;
            }
        }

        private static string JoinLongs(List<long> vals)
        {
            var sb = new StringBuilder();
            for (int i = 0; i < vals.Count; i++)
            {
                if (i > 0) sb.Append(',');
                sb.Append(vals[i].ToString(CultureInfo.InvariantCulture));
            }
            return sb.ToString();
        }

        private static string JoinInts(int[] vals)
        {
            var sb = new StringBuilder();
            for (int i = 0; i < vals.Length; i++)
            {
                if (i > 0) sb.Append(',');
                sb.Append(vals[i].ToString(CultureInfo.InvariantCulture));
            }
            return sb.ToString();
        }

        private static void WriteAndFlushLocked(string line)
        {
            if (_fs == null) throw new InvalidOperationException("writer_closed");
            byte[] bytes = Utf8.GetBytes(line);
            _fs.Write(bytes, 0, bytes.Length);
            _fs.Flush(true);
        }

        private static void WriteSentinelAtomic(string dir, int idx, string json)
        {
            string final = Path.Combine(dir, "gc_ready_" + idx.ToString(CultureInfo.InvariantCulture) + ".json");
            string tmp = final + ".tmp";
            using (var fs = new FileStream(tmp, FileMode.Create, FileAccess.Write, FileShare.Read))
            {
                byte[] bytes = Utf8.GetBytes(json);
                fs.Write(bytes, 0, bytes.Length);
                fs.Flush(true);
            }
            File.Move(tmp, final, true);
        }

        private static int[] CollectCounts()
        {
            return new[] { GC.CollectionCount(0), GC.CollectionCount(1), GC.CollectionCount(2) };
        }

        private static int[] DiffCounts(int[] after, int[] before)
        {
            return new[] { after[0] - before[0], after[1] - before[1], after[2] - before[2] };
        }

        private static void ReadProcBytes(out long ws, out long priv)
        {
            ws = 0;
            priv = 0;
            try
            {
                var p = _proc ?? (_proc = Process.GetCurrentProcess());
                p.Refresh();
                ws = p.WorkingSet64;
                priv = p.PrivateMemorySize64;
            }
            catch
            {
            }
        }

        private static string Fmt(double v)
        {
            return v.ToString("0.###", CultureInfo.InvariantCulture);
        }

        private static void RunSnapshot(long atMs, int triggerIndex)
        {
            if (_selfCheckThrowOnSnapshot)
            {
                throw new InvalidOperationException("selftest_forced_snapshot_failure");
            }
            long startWall = NowWallMs();
            long startUptime = LoadMetrics.UptimeMs();
            ReadProcBytes(out long preWs, out long prePriv);
            long preManaged = GC.GetTotalMemory(false);
            int[] before = CollectCounts();

            // Stage 1: force compacting Gen2 GC (LOH compaction via CompactOnce)
            GCSettings.LargeObjectHeapCompactionMode = GCLargeObjectHeapCompactionMode.CompactOnce;
            var sw = Stopwatch.StartNew();
            GC.Collect(2, GCCollectionMode.Forced, blocking: true, compacting: true);
            sw.Stop();
            double wallCompacting = sw.Elapsed.TotalMilliseconds;
            int[] after1 = CollectCounts();

            sw.Restart();
            GC.WaitForPendingFinalizers();
            sw.Stop();
            double waitFinalizers = sw.Elapsed.TotalMilliseconds;

            // Stage 2: second explicit non-compacting full blocking GC
            sw.Restart();
            GC.Collect(2, GCCollectionMode.Forced, blocking: true, compacting: false);
            sw.Stop();
            double wallNonCompacting = sw.Elapsed.TotalMilliseconds;
            int[] after2 = CollectCounts();

            // Stage 3: GetTotalMemory(true) may itself trigger a third full blocking GC; time it.
            sw.Restart();
            long liveAfter = GC.GetTotalMemory(true);
            sw.Stop();
            double wallLive = sw.Elapsed.TotalMilliseconds;
            int[] after3 = CollectCounts();

            long liveApprox = GC.GetTotalMemory(false);
            GCMemoryInfo gi = GC.GetGCMemoryInfo(GCKind.FullBlocking);
            long lohBytes = -1;
            string lohSource = "counters";
            try
            {
                ReadOnlySpan<GCGenerationInfo> gens = gi.GenerationInfo;
                if (gens.Length > 3)
                {
                    lohBytes = gens[3].SizeAfterBytes;
                    lohSource = "generation_info";
                }
            }
            catch
            {
            }

            ReadProcBytes(out long postWs, out long postPriv);
            long gcDoneWall = NowWallMs();
            long gcDoneUptime = LoadMetrics.UptimeMs();
            long durationMs = gcDoneUptime - startUptime;
            long managedGarbage = postPriv - liveAfter;

            int[] delta1 = DiffCounts(after1, before);
            int[] delta2 = DiffCounts(after2, after1);
            int[] delta3 = DiffCounts(after3, after2);
            int[] deltaTotal = DiffCounts(after3, before);

            var sb = new StringBuilder(1400);
            sb.Append("{\"event\":\"snapshot\",\"trigger_index\":").Append(triggerIndex)
              .Append(",\"at_ms\":").Append(atMs)
              .Append(",\"snapshot_start_t_ms\":").Append(startWall)
              .Append(",\"snapshot_start_uptime_ms\":").Append(startUptime)
              .Append(",\"gc_done_t_ms\":").Append(gcDoneWall)
              .Append(",\"gc_done_uptime_ms\":").Append(gcDoneUptime)
              .Append(",\"duration_ms\":").Append(durationMs)
              .Append(",\"pre_ws_bytes\":").Append(preWs)
              .Append(",\"pre_priv_bytes\":").Append(prePriv)
              .Append(",\"pre_managed_heap_bytes\":").Append(preManaged)
              .Append(",\"gc_wall_compacting_ms\":").Append(Fmt(wallCompacting))
              .Append(",\"gc_wait_finalizers_ms\":").Append(Fmt(waitFinalizers))
              .Append(",\"gc_wall_noncompacting_ms\":").Append(Fmt(wallNonCompacting))
              .Append(",\"gc_wall_live_ms\":").Append(Fmt(wallLive))
              .Append(",\"gc_collect_count_before\":[").Append(JoinInts(before))
              .Append("],\"gc_collect_count_after_stage1\":[").Append(JoinInts(after1))
              .Append("],\"gc_collect_count_after_stage2\":[").Append(JoinInts(after2))
              .Append("],\"gc_collect_count_after\":[").Append(JoinInts(after3))
              .Append("],\"gc_stage1_collect_delta\":[").Append(JoinInts(delta1))
              .Append("],\"gc_stage2_collect_delta\":[").Append(JoinInts(delta2))
              .Append("],\"gc_stage3_collect_delta\":[").Append(JoinInts(delta3))
              .Append("],\"gc_collect_count_delta\":[").Append(JoinInts(deltaTotal))
              .Append("],\"gc_collect_expected\":3")
              .Append(",\"post_ws_bytes\":").Append(postWs)
              .Append(",\"post_priv_bytes\":").Append(postPriv)
              .Append(",\"live_after_full_gc_bytes\":").Append(liveAfter)
              .Append(",\"live_approx_bytes\":").Append(liveApprox)
              .Append(",\"post_heap_size_bytes\":").Append(gi.HeapSizeBytes)
              .Append(",\"post_fragmented_bytes\":").Append(gi.FragmentedBytes)
              .Append(",\"post_total_committed_bytes\":").Append(gi.TotalCommittedBytes)
              .Append(",\"gc_kind\":\"FullBlocking\"")
              .Append(",\"loh_after_gc_bytes\":").Append(lohBytes)
              .Append(",\"loh_source\":\"").Append(lohSource).Append('"')
              .Append(",\"managed_garbage_approx_bytes\":").Append(managedGarbage)
              .Append('}')
              .Append('\n');

            string line = sb.ToString();
            var sentinel = new StringBuilder(256);
            sentinel.Append("{\"trigger_index\":").Append(triggerIndex)
                .Append(",\"idx\":").Append(triggerIndex)
                .Append(",\"trigger\":\"gc_done\"")
                .Append(",\"at_ms\":").Append(atMs)
                .Append(",\"snapshot_start_t_ms\":").Append(startWall)
                .Append(",\"snapshot_start_uptime_ms\":").Append(startUptime)
                .Append(",\"gc_done_t_ms\":").Append(gcDoneWall)
                .Append(",\"gc_done_uptime_ms\":").Append(gcDoneUptime)
                .Append(",\"duration_ms\":").Append(durationMs)
                .Append(",\"live_after_full_gc_bytes\":").Append(liveAfter)
                .Append('}');
            lock (_sync)
            {
                if (_fs == null || _outDir == null) return;
                WriteAndFlushLocked(line);
                WriteSentinelAtomic(_outDir, triggerIndex, sentinel.ToString());
            }
            Interlocked.Increment(ref _triggerCount);
        }

        public static void Tick()
        {
            if (!_enabled) return;
            if (Interlocked.CompareExchange(ref _tickBusy, 1, 0) != 0) return;
            try
            {
                while (true)
                {
                    long at;
                    int idx;
                    lock (_sync)
                    {
                        if (!_enabled || _nextMarkIndex >= _marksMs.Length) return;
                        if (LoadMetrics.UptimeMs() < _marksMs[_nextMarkIndex]) return;
                        at = _marksMs[_nextMarkIndex];
                        idx = _nextMarkIndex;
                        _nextMarkIndex++;
                    }
                    try
                    {
                        RunSnapshot(at, idx);
                    }
                    catch (Exception ex)
                    {
                        LogWriteFailureOnce(ex);
                    }
                }
            }
            catch (Exception ex)
            {
                LogWriteFailureOnce(ex);
            }
            finally
            {
                Interlocked.Exchange(ref _tickBusy, 0);
            }
        }

        internal static void SelfCheckSetThrowOnSnapshotForTest(bool value)
        {
            _selfCheckThrowOnSnapshot = value;
        }

        internal static void SelfCheckResetForTest()
        {
            lock (_sync)
            {
                CloseLocked();
                _selfCheckThrowOnSnapshot = false;
                _enabled = false;
                _outDir = null;
                _marksMs = Array.Empty<long>();
                _nextMarkIndex = 0;
                _triggerCount = 0;
                _lastDisabledReason = "";
                _loggedDisabled = false;
                _loggedWriteFailure = false;
                try { _proc?.Dispose(); } catch { }
                _proc = null;
            }
        }
    }
}
