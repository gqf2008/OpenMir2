using System;
using OpenMir2;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Runtime.ExceptionServices;
using System.Text;
using System.Threading;

namespace BotSrv
{
    /// <summary>
    /// 卡 P0-1：FirstChanceException topN 只读仪表（默认 off）。
    /// env: MIR2_BOT_MEM_EXC_TOP=1（仅字面 1）、MIR2_BOT_MEM_EXC_TOP_N（默认 10）、
    ///      MIR2_BOT_MEM_EXC_TOP_MAX_TYPES（默认 64）、MIR2_BOT_OUT（缺失即 fail-closed）。
    /// off：静态字典字段保持 null（零分配）、不注册 handler、不建文件。
    /// on：仅 Program 非 selftest 服务启动路径调用 InitFromEnvironment(); 每 5s
    ///     LoadMetrics.Flush 调 FlushSnapshot() 写 &lt;out&gt;/mem_exc_top.ndjson。
    /// 热路径只用 Type 作键计数（Interlocked），不保存 Exception 对象/堆栈/消息；
    /// FullName 仅在 flush 输出时取，null -> __unknown__；帽满归 __other__。
    /// </summary>
    public static class MemExcTop
    {
        public const string EnvEnable = "MIR2_BOT_MEM_EXC_TOP";
        public const string EnvTopN = "MIR2_BOT_MEM_EXC_TOP_N";
        public const string EnvMaxTypes = "MIR2_BOT_MEM_EXC_TOP_MAX_TYPES";
        private const string OutEnv = "MIR2_BOT_OUT";

        private sealed class Counter
        {
            public long Value;
        }

        private static readonly object _installSync = new object();
        private static readonly Type UnknownKey = typeof(MemExcTop);
        private static readonly UTF8Encoding Utf8 = new UTF8Encoding(false);

        private static int _installed; // 0/1
        private static ConcurrentDictionary<Type, Counter> _counts; // null when off (zero alloc)
        private static int _reservedTypes;
        private static long _otherCount;
        private static long _total;
        private static int _maxTypes = 64;
        private static int _topN = 10;
        private static string _outDir;
        private static string _lastDisabledReason = "";
        private static bool _loggedDisabled;
        private static bool _loggedWriteFailure;

        internal static bool IsInstalledForTest => Volatile.Read(ref _installed) == 1;
        internal static bool HasCountsDictionaryForTest => Volatile.Read(ref _counts) != null;
        internal static string LastDisabledReasonForTest => _lastDisabledReason;
        internal static long TotalCountForTest => Interlocked.Read(ref _total);
        internal static long OtherCountForTest => Interlocked.Read(ref _otherCount);

        private static string Env(string name)
        {
            return Environment.GetEnvironmentVariable(name) ?? string.Empty;
        }

        private static int ParsePositive(string raw, int fallback, int max)
        {
            if (int.TryParse(raw.Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out int v) && v > 0)
            {
                return v > max ? max : v;
            }
            return fallback;
        }

        private static void LogDisabledOnce(string reason)
        {
            _lastDisabledReason = reason;
            if (_loggedDisabled) return;
            _loggedDisabled = true;
            BotErrorCensus.SafeLog(() => LogService.Warn("MemExcTop disabled: " + reason));
        }

        private static void LogWriteFailureOnce(Exception ex)
        {
            if (_loggedWriteFailure) return;
            _loggedWriteFailure = true;
            BotErrorCensus.SafeLog(() => LogService.Warn("MemExcTop write failure: " + ex.GetType().Name + ": " + ex.Message));
        }

        /// <summary>仅 Program 非 selftest 启动路径调用；幂等（重复调用不重复订阅）。</summary>
        public static bool InitFromEnvironment()
        {
            lock (_installSync)
            {
                if (Volatile.Read(ref _installed) == 1)
                {
                    return true;
                }
                _lastDisabledReason = "";
                _loggedDisabled = false;
                _loggedWriteFailure = false;
                if (!string.Equals(Env(EnvEnable).Trim(), "1", StringComparison.Ordinal))
                {
                    _lastDisabledReason = "disabled";
                    return false;
                }
                string outEnv = Env(OutEnv).Trim();
                if (outEnv.Length == 0)
                {
                    LogDisabledOnce("no_out_dir");
                    return false;
                }
                _topN = ParsePositive(Env(EnvTopN), 10, 1000);
                _maxTypes = ParsePositive(Env(EnvMaxTypes), 64, 4096);
                _outDir = outEnv;
                _reservedTypes = 0;
                Interlocked.Exchange(ref _otherCount, 0);
                Interlocked.Exchange(ref _total, 0);
                Volatile.Write(ref _counts, new ConcurrentDictionary<Type, Counter>());
                AppDomain.CurrentDomain.FirstChanceException += OnFirstChance;
                Volatile.Write(ref _installed, 1);
                return true;
            }
        }

        /// <summary>注销 handler；幂等。selftest teardown 与测试均须调用。</summary>
        public static void Uninstall()
        {
            lock (_installSync)
            {
                if (Volatile.Read(ref _installed) == 1)
                {
                    AppDomain.CurrentDomain.FirstChanceException -= OnFirstChance;
                    Volatile.Write(ref _installed, 0);
                }
            }
        }

        private static void OnFirstChance(object sender, FirstChanceExceptionEventArgs e)
        {
            if (Volatile.Read(ref _installed) == 0) return;
            try
            {
                Exception ex = e != null ? e.Exception : null;
                CountType(ex != null ? ex.GetType() : null);
            }
            catch
            {
                // handler 护栏：绝不改变异常传播/线程异常计数。
            }
        }

        private static void CountType(Type t)
        {
            ConcurrentDictionary<Type, Counter> dict = Volatile.Read(ref _counts);
            if (dict == null) return;
            Type key = t ?? UnknownKey;
            if (dict.TryGetValue(key, out Counter existing))
            {
                Interlocked.Increment(ref existing.Value);
                Interlocked.Increment(ref _total);
                return;
            }
            int used = Interlocked.Increment(ref _reservedTypes);
            if (used <= _maxTypes)
            {
                var nc = new Counter();
                if (dict.TryAdd(key, nc))
                {
                    Interlocked.Increment(ref nc.Value);
                    Interlocked.Increment(ref _total);
                    return;
                }
                Interlocked.Decrement(ref _reservedTypes);
                if (dict.TryGetValue(key, out existing))
                {
                    Interlocked.Increment(ref existing.Value);
                    Interlocked.Increment(ref _total);
                    return;
                }
            }
            else
            {
                Interlocked.Decrement(ref _reservedTypes);
            }
            Interlocked.Increment(ref _otherCount);
            Interlocked.Increment(ref _total);
        }

        internal static void SelfCheckCountTypeForTest(Type t)
        {
            if (Volatile.Read(ref _installed) == 0) return;
            try { CountType(t); } catch { }
        }

        internal static string FormatTypeNameForTest(Type t)
        {
            return FormatTypeName(t);
        }

        private static string FormatTypeName(Type t)
        {
            if (t == null || t == UnknownKey)
            {
                return "__unknown__";
            }
            string full = null;
            try { full = t.FullName; } catch { }
            return string.IsNullOrEmpty(full) ? "__unknown__" : full;
        }

        private static string JsonEsc(string s)
        {
            if (string.IsNullOrEmpty(s)) return string.Empty;
            var sb = new StringBuilder(s.Length + 8);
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
            return sb.ToString();
        }

        private static void AppendTypeName(StringBuilder sb, Type t)
        {
            string name = FormatTypeName(t);
            sb.Append('"').Append(JsonEsc(name)).Append('"');
        }

        private static string BuildSnapshotLine(ConcurrentDictionary<Type, Counter> dict)
        {
            var merged = new Dictionary<string, long>(StringComparer.Ordinal);
            foreach (KeyValuePair<Type, Counter> kv in dict)
            {
                long v = Interlocked.Read(ref kv.Value.Value);
                if (v <= 0) continue;
                string name = FormatTypeName(kv.Key);
                merged.TryGetValue(name, out long prev);
                merged[name] = prev + v;
            }
            var list = new List<KeyValuePair<string, long>>(merged);
            list.Sort((a, b) =>
            {
                int c = b.Value.CompareTo(a.Value);
                return c != 0 ? c : string.CompareOrdinal(a.Key, b.Key);
            });
            int take = list.Count < _topN ? list.Count : _topN;
            long total = Interlocked.Read(ref _total);
            long other = Interlocked.Read(ref _otherCount);
            var sb = new StringBuilder(512);
            sb.Append("{\"t_ms\":").Append(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds())
              .Append(",\"uptime_ms\":").Append(LoadMetrics.UptimeMs())
              .Append(",\"total\":").Append(total)
              .Append(",\"top_n\":").Append(_topN)
              .Append(",\"max_types\":").Append(_maxTypes)
              .Append(",\"other_count\":").Append(other)
              .Append(",\"top\":[");
            bool first = true;
            for (int i = 0; i < take; i++)
            {
                if (!first) sb.Append(',');
                first = false;
                sb.Append("{\"type\":\"").Append(JsonEsc(list[i].Key)).Append("\",\"count\":").Append(list[i].Value).Append('}');
            }
            if (other > 0)
            {
                if (!first) sb.Append(',');
                sb.Append("{\"type\":\"__other__\",\"count\":").Append(other).Append('}');
            }
            sb.Append("]}");
            return sb.ToString();
        }

        /// <summary>由 LoadMetrics.Flush 每 5s 调用；自身 try/catch，不污染 metric_flush_failed。</summary>
        public static void FlushSnapshot()
        {
            if (Volatile.Read(ref _installed) == 0) return;
            try
            {
                ConcurrentDictionary<Type, Counter> dict = Volatile.Read(ref _counts);
                string dir = _outDir;
                if (dict == null || string.IsNullOrEmpty(dir)) return;
                string line = BuildSnapshotLine(dict);
                Directory.CreateDirectory(dir);
                string path = Path.Combine(dir, "mem_exc_top.ndjson");
                byte[] bytes = Utf8.GetBytes(line + "\n");
                using (var fs = new FileStream(path, FileMode.Append, FileAccess.Write, FileShare.ReadWrite))
                {
                    fs.Write(bytes, 0, bytes.Length);
                    fs.Flush(true);
                }
            }
            catch (Exception ex)
            {
                LogWriteFailureOnce(ex);
            }
        }

        internal static void SelfCheckResetForTest()
        {
            lock (_installSync)
            {
                if (Volatile.Read(ref _installed) == 1)
                {
                    AppDomain.CurrentDomain.FirstChanceException -= OnFirstChance;
                    Volatile.Write(ref _installed, 0);
                }
                Volatile.Write(ref _counts, null);
                _reservedTypes = 0;
                Interlocked.Exchange(ref _otherCount, 0);
                Interlocked.Exchange(ref _total, 0);
                _maxTypes = 64;
                _topN = 10;
                _outDir = null;
                _lastDisabledReason = "";
                _loggedDisabled = false;
                _loggedWriteFailure = false;
            }
        }
    }
}
