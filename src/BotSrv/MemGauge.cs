using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Text;
using System.Threading;

namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-mem-gauge`（Phase0）：BotSrv 入世内存拆解用的最小仪表（只读、无产品行为改动）。
    ///
    /// 开关：环境变量 `MIR2_BOT_MEM_GAUGE=1`（仅字面 `1`；默认/其它值 = off）。
    /// off：所有计数点立即返回（零日志/零分配/不创建文件，行为与基线一致）。
    /// on：Interlocked 计数 + 由 LoadMetrics 5s 周期同刻调用 FlushSnapshot() 写
    ///     `<MIR2_BOT_OUT>/mem_gauge.ndjson`（独立文件，不改 `load_stats.ndjson` schema）。
    /// </summary>
    public static class MemGauge
    {
        public const string EnvName = "MIR2_BOT_MEM_GAUGE";

        // P0-1-AOI-HIST（卡 openmir2-aoi-hist）：每机器人 ActorList.Count 直方图 + 地图聚合。
        // 桶宽 32：bucket i<160 覆盖 [32i, 32i+31]；bucket 160 = c>=5120 溢出桶。
        internal const int AoiHistWidth = 32;
        internal const int AoiHistRegularBuckets = 160;
        internal const int AoiHistOverflowBucket = 160;
        internal const int AoiHistLength = 161;
        internal const int AoiMapsMax = 8;
        internal const int AoiMapNameMaxChars = 64;

        internal sealed class AoiMapAgg
        {
            public int Bots;
            public long Sum;
            public int Min = int.MaxValue;
            public int Max;
        }

        private sealed class AoiMapRow
        {
            public string Map = string.Empty;
            public int Bots;
            public long Sum;
            public int Min;
            public int Max;
        }
        private static readonly bool _envEnabled =
            string.Equals((Environment.GetEnvironmentVariable(EnvName) ?? string.Empty).Trim(), "1", StringComparison.Ordinal);
        private static int _enabledOverride = -1; // -1=env, 0=off, 1=on (selftest only)

        internal static bool Enabled
        {
            get
            {
                int ov = Volatile.Read(ref _enabledOverride);
                return ov == 1 || (ov < 0 && _envEnabled);
            }
        }

        private static long _queueEnqueued;
        private static long _queueDequeued;
        private static long _queuePeak;
        private static long _queueCapacity;
        private static long _queueWaitCount;
        private static long _queueClosedDrops;
        private static long _recvLoopsActive;
        private static long _recvLoopsPeak;
        private static long _recvBufBytesActive;
        private static long _recvBufBytesPeak;
        private static readonly string[] RecvTags = { "login", "select", "game", "other" };
        private static readonly long[] _tagRecvLoopsActive = new long[4];
        private static readonly long[] _tagRecvLoopsPeak = new long[4];
        private static readonly long[] _tagRecvBufBytesActive = new long[4];
        private static readonly long[] _tagRecvBufBytesPeak = new long[4];
        private static long _actorBotsSampled;
        private static long _actorsTotal;
        private static long _actorsMax;
        private static long _actorsMin;
        private static readonly object _aoiSync = new object();
        private static int[] _aoiHist;
        private static Dictionary<string, AoiMapAgg> _aoiMapAgg;
        private static List<AoiMapRow> _aoiMapRows;
        private static long _tmapConstructed;
        private static long _tmapMArrAllocations;
        private static long _tmapLoadedCurrent;
        private static long _tmapLoadMapCalls;
        private static long _tmapLoadMapOkTotal;
        private static long _tmapLoadArrCalls;
        private static long _tmapLoadArrCells;
        private static long _tmapBtUnknownCells;
        private static long _processThreadCount;

        private static readonly object _writerSync = new object();
        private static StreamWriter _writer;
        private static string _outDir;
        private static long _startTickMs;

        private static void UpdatePeak(ref long peak, long value)
        {
            long cur = Volatile.Read(ref peak);
            while (value > cur)
            {
                long prev = Interlocked.CompareExchange(ref peak, value, cur);
                if (prev == cur) break;
                cur = prev;
            }
        }

        public static void QueueEnqueued()
        {
            if (!Enabled) return;
            long enq = Interlocked.Increment(ref _queueEnqueued);
            long deq = Interlocked.Read(ref _queueDequeued);
            long depth = enq - deq;
            if (depth > 0)
            {
                UpdatePeak(ref _queuePeak, depth);
            }
        }

        public static void QueueDequeued()
        {
            if (!Enabled) return;
            // 单调计数；depth 由 enq-deq 派生（无共享 depth 钳位 ⇒ 并发下不会永久漂移）
            Interlocked.Increment(ref _queueDequeued);
        }

        public static void QueueConfigured(int capacity)
        {
            if (!Enabled) return;
            Interlocked.Exchange(ref _queueCapacity, capacity);
        }

        public static void QueueWaitStarted()
        {
            if (!Enabled) return;
            Interlocked.Increment(ref _queueWaitCount);
        }

        public static void QueueClosedDrop()
        {
            if (!Enabled) return;
            Interlocked.Increment(ref _queueClosedDrops);
        }

        public static void SocketRecvLoopEnter(int bufferBytes)
        {
            SocketRecvLoopEnter("other", bufferBytes);
        }

        public static void SocketRecvLoopEnter(string tag, int bufferBytes)
        {
            if (!Enabled) return;
            int ti = TagIndex(tag);
            long loops = Interlocked.Increment(ref _recvLoopsActive);
            UpdatePeak(ref _recvLoopsPeak, loops);
            long bytes = Interlocked.Add(ref _recvBufBytesActive, bufferBytes);
            UpdatePeak(ref _recvBufBytesPeak, bytes);
            long tl = Interlocked.Increment(ref _tagRecvLoopsActive[ti]);
            UpdatePeak(ref _tagRecvLoopsPeak[ti], tl);
            long tb = Interlocked.Add(ref _tagRecvBufBytesActive[ti], bufferBytes);
            UpdatePeak(ref _tagRecvBufBytesPeak[ti], tb);
        }

        public static void SocketRecvLoopExit(int bufferBytes)
        {
            SocketRecvLoopExit("other", bufferBytes);
        }

        public static void SocketRecvLoopExit(string tag, int bufferBytes)
        {
            if (!Enabled) return;
            int ti = TagIndex(tag);
            long l = Interlocked.Decrement(ref _recvLoopsActive);
            if (l < 0) Interlocked.Exchange(ref _recvLoopsActive, 0);
            long b = Interlocked.Add(ref _recvBufBytesActive, -bufferBytes);
            if (b < 0) Interlocked.Exchange(ref _recvBufBytesActive, 0);
            long tl = Interlocked.Decrement(ref _tagRecvLoopsActive[ti]);
            if (tl < 0) Interlocked.Exchange(ref _tagRecvLoopsActive[ti], 0);
            long tb = Interlocked.Add(ref _tagRecvBufBytesActive[ti], -bufferBytes);
            if (tb < 0) Interlocked.Exchange(ref _tagRecvBufBytesActive[ti], 0);
        }

        private static int TagIndex(string tag)
        {
            switch (tag)
            {
                case "login": return 0;
                case "select": return 1;
                case "game": return 2;
                default: return 3;
            }
        }

        public static void TMapConstructed()
        {
            if (!Enabled) return;
            Interlocked.Increment(ref _tmapConstructed);
        }

        public static void TMapMArrAllocated()
        {
            if (!Enabled) return;
            Interlocked.Increment(ref _tmapMArrAllocations);
        }

        public static void TMapLoadMapCall()
        {
            if (!Enabled) return;
            Interlocked.Increment(ref _tmapLoadMapCalls);
        }

        public static void TMapLoadedEnter()
        {
            if (!Enabled) return;
            Interlocked.Increment(ref _tmapLoadMapOkTotal);
            Interlocked.Increment(ref _tmapLoadedCurrent);
        }

        public static void TMapLoadedExit()
        {
            if (!Enabled) return;
            long c = Interlocked.Decrement(ref _tmapLoadedCurrent);
            if (c < 0) Interlocked.Exchange(ref _tmapLoadedCurrent, 0);
        }

        public static void TMapLoadArr(int cells, int btUnknownCells)
        {
            if (!Enabled) return;
            Interlocked.Increment(ref _tmapLoadArrCalls);
            if (cells > 0) Interlocked.Add(ref _tmapLoadArrCells, cells);
            if (btUnknownCells > 0) Interlocked.Add(ref _tmapBtUnknownCells, btUnknownCells);
        }

        public static void Init(string outDir)
        {
            if (!Enabled) return;
            lock (_writerSync)
            {
                CloseWriterLocked();
                _outDir = outDir;
                if (!string.IsNullOrEmpty(outDir))
                {
                    Directory.CreateDirectory(outDir);
                    string path = Path.Combine(outDir, "mem_gauge.ndjson");
                    _writer = new StreamWriter(
                        new FileStream(path, FileMode.Create, FileAccess.Write, FileShare.ReadWrite),
                        new UTF8Encoding(false)) { AutoFlush = false };
                }
                _startTickMs = Environment.TickCount;
            }
        }

        private static void CloseWriterLocked()
        {
            if (_writer != null)
            {
                try { _writer.Flush(); } catch { }
                try { _writer.Dispose(); } catch { }
                _writer = null;
            }
        }

        // AOI-4 记录项（维持现状）：UTF-16 长度 AoiMapNameMaxChars(64) 截断，仅在截点落在高代理时
        // 退 1 码元（保 BMP 边界）；JSON 仅转义 <0x20 控制字符（其余属合法 UTF-8/JSON）。
        internal static string NormalizeAoiMapName(string raw)
        {
            if (string.IsNullOrEmpty(raw)) return "__none__";
            int len = raw.Length;
            if (len > AoiMapNameMaxChars)
            {
                len = AoiMapNameMaxChars;
                if (char.IsHighSurrogate(raw[len - 1])) len--;
            }
            string s = raw.Substring(0, len);
            if (s == "__none__" || s == "__other__") s += "#";
            return s;
        }

        private static void BuildAoiMapRowsLocked(int bots)
        {
            if (_aoiMapAgg == null || _aoiMapAgg.Count == 0 || _aoiMapRows == null) return;
            var names = new List<string>(_aoiMapAgg.Keys);
            names.Sort(StringComparer.Ordinal);
            int take = Math.Min(AoiMapsMax, names.Count);
            for (int i = 0; i < take; i++)
            {
                AoiMapAgg agg = _aoiMapAgg[names[i]];
                if (agg.Bots <= 0) continue;
                _aoiMapRows.Add(new AoiMapRow
                {
                    Map = names[i], Bots = agg.Bots, Sum = agg.Sum,
                    Min = agg.Min == int.MaxValue ? 0 : agg.Min, Max = agg.Max,
                });
            }
            if (names.Count > AoiMapsMax)
            {
                int ob = 0, omin = int.MaxValue, omax = 0;
                long os = 0;
                for (int i = AoiMapsMax; i < names.Count; i++)
                {
                    AoiMapAgg agg = _aoiMapAgg[names[i]];
                    if (agg.Bots <= 0) continue;
                    ob += agg.Bots;
                    os += agg.Sum;
                    if (agg.Min < omin) omin = agg.Min;
                    if (agg.Max > omax) omax = agg.Max;
                }
                if (ob > 0)
                {
                    _aoiMapRows.Add(new AoiMapRow
                    {
                        Map = "__other__", Bots = ob, Sum = os,
                        Min = omin == int.MaxValue ? 0 : omin, Max = omax,
                    });
                }
            }
        }

        private static void SampleActors()
        {
            int bots = 0, total = 0, max = 0, min = 0;
            var cm = BotShare.ClientMgr;
            if (Enabled)
            {
                lock (_aoiSync)
                {
                    if (_aoiHist == null) _aoiHist = new int[AoiHistLength];
                    else Array.Clear(_aoiHist, 0, _aoiHist.Length);
                    if (_aoiMapAgg == null) _aoiMapAgg = new Dictionary<string, AoiMapAgg>(StringComparer.Ordinal);
                    else _aoiMapAgg.Clear();
                    if (_aoiMapRows == null) _aoiMapRows = new List<AoiMapRow>();
                    else _aoiMapRows.Clear();
                    if (cm != null)
                    {
                        try
                        {
                            var s = cm.SampleActorCountsForGauge(_aoiHist, _aoiMapAgg);
                            bots = s.bots;
                            total = s.total;
                            max = s.max;
                            min = s.min;
                        }
                        catch
                        {
                            LoadMetrics.RecordMetricFlushFailure();
                            Array.Clear(_aoiHist, 0, _aoiHist.Length);
                            _aoiMapAgg.Clear();
                            bots = 0;
                            total = 0;
                            max = 0;
                            min = 0;
                        }
                    }
                    BuildAoiMapRowsLocked(bots);
                    Interlocked.Exchange(ref _actorsMin, min);
                }
            }
            else
            {
                Interlocked.Exchange(ref _actorsMin, 0);
            }
            Interlocked.Exchange(ref _actorBotsSampled, bots);
            Interlocked.Exchange(ref _actorsTotal, total);
            Interlocked.Exchange(ref _actorsMax, max);
        }

        private static void AppendJsonString(StringBuilder sb, string s)
        {
            sb.Append('"');
            for (int i = 0; i < s.Length; i++)
            {
                char c = s[i];
                switch (c)
                {
                    case '\\': sb.Append("\\\\"); break;
                    case '"': sb.Append("\\\""); break;
                    case '\n': sb.Append("\\n"); break;
                    case '\r': sb.Append("\\r"); break;
                    case '\t': sb.Append("\\t"); break;
                    default:
                        if (c < 0x20) sb.Append("\\u").Append(((int)c).ToString("x4", CultureInfo.InvariantCulture));
                        else sb.Append(c);
                        break;
                }
            }
            sb.Append('"');
        }

        // AOI-2 约束：`_aoiHist`/`_aoiMapAgg`/`_aoiMapRows` 目前只在采样线程串行读写
        // （`SampleActors` 写、`FlushSnapshot` 同线程调本方法读；调用方不持 `_aoiSync`）。
        // 若未来改为跨线程读取，必须取 `_aoiSync` 或先做快照拷贝，勿直接跨线程读这些字段。
        private static string BuildSnapshotLine()
        {
            int threads = 0;
            if (Enabled)
            {
                try
                {
                    using (var p = Process.GetCurrentProcess())
                    {
                        threads = p.Threads.Count;
                    }
                }
                catch { }
            }
            Interlocked.Exchange(ref _processThreadCount, threads);
            long now = Environment.TickCount; // int32 开机毫秒，可为负（解析按有符号）
            long start = Volatile.Read(ref _startTickMs);
            long uptime = start == 0 ? 0 : now - start;
            long loadedCur = Interlocked.Read(ref _tmapLoadedCurrent);
            if (loadedCur < 0) loadedCur = 0;
            long qEnq = Interlocked.Read(ref _queueEnqueued);
            long qDeq = Interlocked.Read(ref _queueDequeued);
            long qDepth = qEnq - qDeq;
            if (qDepth < 0) qDepth = 0;
            long tagLoopsSum = 0, tagBufSum = 0;
            for (int ti = 0; ti < RecvTags.Length; ti++)
            {
                tagLoopsSum += Math.Max(0, Interlocked.Read(ref _tagRecvLoopsActive[ti]));
                tagBufSum += Math.Max(0, Interlocked.Read(ref _tagRecvBufBytesActive[ti]));
            }
            var sb = new StringBuilder(1200);
            sb.Append("{\"t_ms\":").Append(now)
              .Append(",\"uptime_ms\":").Append(uptime)
              .Append(",\"mem_gauge_enabled\":").Append(Enabled ? 1 : 0)
              .Append(",\"queue_enqueued\":").Append(qEnq)
              .Append(",\"queue_dequeued\":").Append(qDeq)
              .Append(",\"queue_depth\":").Append(qDepth)
              .Append(",\"queue_peak\":").Append(Interlocked.Read(ref _queuePeak))
              .Append(",\"queue_capacity\":").Append(Interlocked.Read(ref _queueCapacity))
              .Append(",\"queue_wait_count\":").Append(Interlocked.Read(ref _queueWaitCount))
              .Append(",\"queue_closed_drops\":").Append(Interlocked.Read(ref _queueClosedDrops))
              .Append(",\"recv_loops_active\":").Append(tagLoopsSum)
              .Append(",\"recv_loops_peak\":").Append(Interlocked.Read(ref _recvLoopsPeak))
              .Append(",\"recv_buf_bytes_active\":").Append(tagBufSum)
              .Append(",\"recv_buf_bytes_peak\":").Append(Interlocked.Read(ref _recvBufBytesPeak));
            for (int ti = 0; ti < RecvTags.Length; ti++)
            {
                string t = RecvTags[ti];
                sb.Append(",\"recv_loops_active_").Append(t).Append("\":").Append(Math.Max(0, Interlocked.Read(ref _tagRecvLoopsActive[ti])))
                  .Append(",\"recv_loops_peak_").Append(t).Append("\":").Append(Interlocked.Read(ref _tagRecvLoopsPeak[ti]))
                  .Append(",\"recv_buf_bytes_active_").Append(t).Append("\":").Append(Math.Max(0, Interlocked.Read(ref _tagRecvBufBytesActive[ti])))
                  .Append(",\"recv_buf_bytes_peak_").Append(t).Append("\":").Append(Interlocked.Read(ref _tagRecvBufBytesPeak[ti]));
            }
            sb.Append(",\"recv_loops_active_tag_sum\":").Append(tagLoopsSum)
              .Append(",\"recv_buf_bytes_active_tag_sum\":").Append(tagBufSum)
              .Append(",\"actor_bots_sampled\":").Append(Interlocked.Read(ref _actorBotsSampled))
              .Append(",\"actors_total\":").Append(Interlocked.Read(ref _actorsTotal))
              .Append(",\"actors_max\":").Append(Interlocked.Read(ref _actorsMax))
              .Append(",\"actors_min\":").Append(Interlocked.Read(ref _actorsMin))
              .Append(",\"actors_hist_width\":").Append(AoiHistWidth)
              .Append(",\"actors_hist_overflow_bucket\":").Append(AoiHistOverflowBucket)
              .Append(",\"actors_hist\":[");
            int[] aoiHist = Enabled ? _aoiHist : null;
            for (int i = 0; i < AoiHistLength; i++)
            {
                if (i > 0) sb.Append(',');
                sb.Append(aoiHist != null ? aoiHist[i] : 0);
            }
            sb.Append("],\"aoi_maps_max\":").Append(AoiMapsMax)
              .Append(",\"aoi_maps\":[");
            if (Enabled && _aoiMapRows != null)
            {
                for (int i = 0; i < _aoiMapRows.Count; i++)
                {
                    if (i > 0) sb.Append(',');
                    AoiMapRow r = _aoiMapRows[i];
                    sb.Append("{\"map\":");
                    AppendJsonString(sb, r.Map);
                    sb.Append(",\"bots\":").Append(r.Bots)
                      .Append(",\"sum\":").Append(r.Sum)
                      .Append(",\"min\":").Append(r.Min)
                      .Append(",\"max\":").Append(r.Max).Append('}');
                }
            }
            sb.Append(']')
              .Append(",\"tmap_constructed\":").Append(Interlocked.Read(ref _tmapConstructed))
              .Append(",\"tmap_marr_allocations\":").Append(Interlocked.Read(ref _tmapMArrAllocations))
              .Append(",\"tmap_loaded_current\":").Append(loadedCur)
              .Append(",\"tmap_loadmap_calls\":").Append(Interlocked.Read(ref _tmapLoadMapCalls))
              .Append(",\"tmap_loadmap_ok_total\":").Append(Interlocked.Read(ref _tmapLoadMapOkTotal))
              .Append(",\"tmap_loadarr_calls\":").Append(Interlocked.Read(ref _tmapLoadArrCalls))
              .Append(",\"tmap_loadarr_cells\":").Append(Interlocked.Read(ref _tmapLoadArrCells))
              .Append(",\"tmap_btunknown_cells\":").Append(Interlocked.Read(ref _tmapBtUnknownCells))
              .Append(",\"process_thread_count\":").Append(Interlocked.Read(ref _processThreadCount))
              .Append('}');
            return sb.ToString();
        }

        public static void FlushSnapshot()
        {
            if (!Enabled) return;
            try
            {
                SampleActors();
                string line = BuildSnapshotLine();
                lock (_writerSync)
                {
                    if (_writer == null) return;
                    _writer.WriteLine(line);
                    _writer.Flush();
                }
            }
            catch
            {
                LoadMetrics.RecordMetricFlushFailure();
            }
        }

        internal static void SelfCheckSetEnabledOverride(bool? enabled)
        {
            Volatile.Write(ref _enabledOverride, !enabled.HasValue ? -1 : (enabled.Value ? 1 : 0));
        }

        internal static bool AoiBuffersAllocatedForTest => _aoiHist != null || _aoiMapAgg != null || _aoiMapRows != null;

        internal static void SelfCheckFreeAoiBuffersForTest()
        {
            lock (_aoiSync)
            {
                _aoiHist = null;
                _aoiMapAgg = null;
                _aoiMapRows = null;
            }
        }

        internal static void SelfCheckResetForTest()
        {
            lock (_writerSync)
            {
                CloseWriterLocked();
                _outDir = null;
            }
            Interlocked.Exchange(ref _queueEnqueued, 0);
            Interlocked.Exchange(ref _queueDequeued, 0);
            Interlocked.Exchange(ref _queuePeak, 0);
            Interlocked.Exchange(ref _queueCapacity, 0);
            Interlocked.Exchange(ref _queueWaitCount, 0);
            Interlocked.Exchange(ref _queueClosedDrops, 0);
            Interlocked.Exchange(ref _recvLoopsActive, 0);
            Interlocked.Exchange(ref _recvLoopsPeak, 0);
            Interlocked.Exchange(ref _recvBufBytesActive, 0);
            Interlocked.Exchange(ref _recvBufBytesPeak, 0);
            for (int ti = 0; ti < RecvTags.Length; ti++)
            {
                Interlocked.Exchange(ref _tagRecvLoopsActive[ti], 0);
                Interlocked.Exchange(ref _tagRecvLoopsPeak[ti], 0);
                Interlocked.Exchange(ref _tagRecvBufBytesActive[ti], 0);
                Interlocked.Exchange(ref _tagRecvBufBytesPeak[ti], 0);
            }
            Interlocked.Exchange(ref _actorBotsSampled, 0);
            Interlocked.Exchange(ref _actorsTotal, 0);
            Interlocked.Exchange(ref _actorsMax, 0);
            Interlocked.Exchange(ref _actorsMin, 0);
            lock (_aoiSync)
            {
                if (_aoiHist != null) Array.Clear(_aoiHist, 0, _aoiHist.Length);
                _aoiMapAgg?.Clear();
                _aoiMapRows?.Clear();
            }
            Interlocked.Exchange(ref _tmapConstructed, 0);
            Interlocked.Exchange(ref _tmapMArrAllocations, 0);
            Interlocked.Exchange(ref _tmapLoadedCurrent, 0);
            Interlocked.Exchange(ref _tmapLoadMapCalls, 0);
            Interlocked.Exchange(ref _tmapLoadMapOkTotal, 0);
            Interlocked.Exchange(ref _tmapLoadArrCalls, 0);
            Interlocked.Exchange(ref _tmapLoadArrCells, 0);
            Interlocked.Exchange(ref _tmapBtUnknownCells, 0);
            Interlocked.Exchange(ref _processThreadCount, 0);
            Interlocked.Exchange(ref _startTickMs, Environment.TickCount);
        }

        internal static string SelfCheckSnapshotJson()
        {
            if (Enabled)
            {
                SampleActors();
            }
            return BuildSnapshotLine();
        }
    }
}
