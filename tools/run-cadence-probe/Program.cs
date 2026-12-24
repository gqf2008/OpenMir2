using System.Diagnostics;
using System.Reflection;
using System.Reflection.Emit;
using System.Text.Json;
using M2Server.Actor;
using SystemModule;
using SystemModule.Actors;

namespace OpenMir2RunCadenceProbe
{
    /// <summary>
    /// Subclass of concrete BaseObject (ctor is protected) so base.Run() compiles to non-virtual 'call'.
    /// Does not override Run, so BaseObject.Run is the direct base segment (not PlayObject.Run).
    /// </summary>
    public sealed class ProbeObject : BaseObject
    {
        public void RunBase()
        {
            base.Run();
        }
    }

    internal static class NonVirtualInvoker
    {
        public static readonly MethodInfo BaseRunMethod =
            typeof(BaseObject).GetMethod("Run", BindingFlags.Public | BindingFlags.Instance)
            ?? throw new InvalidOperationException("BaseObject.Run not found");

        /// <summary>
        /// Verify that a static helper method's IL calls BaseObject.Run via OpCodes.Call (0x28)
        /// and not OpCodes.Callvirt (0x6F).
        /// </summary>
        public static void AssertIlUsesOpCodesCall(MethodInfo helper)
        {
            MethodBody body = helper.GetMethodBody() ?? throw new InvalidOperationException("no method body");
            byte[] il = body.GetILAsByteArray() ?? Array.Empty<byte>();
            var oneByte = new Dictionary<byte, OpCode>();
            var twoByte = new Dictionary<byte, OpCode>();
            foreach (var f in typeof(OpCodes).GetFields(BindingFlags.Public | BindingFlags.Static))
            {
                if (f.GetValue(null) is OpCode op)
                {
                    ushort v = (ushort)op.Value;
                    if (v < 0x100) oneByte[(byte)v] = op;
                    else if ((v & 0xFF00) == 0xFE00) twoByte[(byte)(v & 0xFF)] = op;
                }
            }
            bool foundCall = false;
            bool foundCallvirt = false;
            int pos = 0;
            while (pos < il.Length)
            {
                OpCode op;
                byte b = il[pos++];
                if (b == 0xFE) { op = twoByte[il[pos++]]; } else { op = oneByte[b]; }
                if (op.OperandType == OperandType.InlineMethod)
                {
                    int t = BitConverter.ToInt32(il, pos);
                    var m = helper.Module.ResolveMethod(t, helper.DeclaringType.GetGenericArguments(), null);
                    if (m != null && m.Name == "Run" && m.DeclaringType == typeof(BaseObject))
                    {
                        if (op.Value == OpCodes.Call.Value) foundCall = true;
                        if (op.Value == OpCodes.Callvirt.Value) foundCallvirt = true;
                    }
                }
                pos += OperandSize(op.OperandType, il, pos);
            }
            if (!foundCall || foundCallvirt)
            {
                throw new InvalidOperationException($"IL check failed for {helper.Name}: foundCall={foundCall} foundCallvirt={foundCallvirt}");
            }
        }

        public static Action<ProbeObject> CreateProbeCallDelegate()
        {
            AssertIlUsesOpCodesCall(typeof(ProbeObject).GetMethod(nameof(ProbeObject.RunBase))!);
            return static o => o.RunBase();
        }

        private static int OperandSize(OperandType t, byte[] il, int pos) => t switch
        {
            OperandType.InlineNone => 0,
            OperandType.ShortInlineBrTarget or OperandType.ShortInlineI or OperandType.ShortInlineVar => 1,
            OperandType.InlineVar => 2,
            OperandType.InlineI or OperandType.InlineBrTarget or OperandType.InlineField or OperandType.InlineMethod or OperandType.InlineSig or OperandType.InlineString or OperandType.InlineTok or OperandType.InlineType => 4,
            OperandType.ShortInlineR => 4,
            OperandType.InlineI8 or OperandType.InlineR => 8,
            OperandType.InlineSwitch => 4 + BitConverter.ToInt32(il, pos) * 4,
            _ => throw new InvalidOperationException("unhandled operand type " + t)
        };

        public sealed class OverrideTrapObject : BaseObject
        {
            public override void Run() => throw new InvalidOperationException("VIRTUAL_OVERRIDE_TRAP_HIT");
        }

        public static Action<ProbeObject> CreateDynamicMethodCallDelegate()
        {
            var dm = new DynamicMethod("CallBaseObjectRunNonVirtual", typeof(void), new[] { typeof(ProbeObject) }, typeof(ProbeObject).Module, skipVisibility: true);
            ILGenerator il = dm.GetILGenerator();
            il.Emit(OpCodes.Ldarg_0);
            il.Emit(OpCodes.Call, BaseRunMethod); // non-virtual call to BaseObject.Run, even if a subclass overrides Run
            il.Emit(OpCodes.Ret);
            return dm.CreateDelegate<Action<ProbeObject>>();
        }

        /// <summary>
        /// Demonstrates (on an inert local toy hierarchy, no oracle state touched) that MethodInfo.Invoke
        /// on a virtual method performs virtual dispatch.
        /// </summary>
        public static string MethodInfoInvokeDispatchProof()
        {
            object o = new DerivedToy();
            return (string)typeof(BaseToy).GetMethod(nameof(BaseToy.Run))!.Invoke(o, null)!;
        }

        public abstract class BaseToy { public virtual string Run() => "BASE"; }
        public sealed class DerivedToy : BaseToy { public override string Run() => "DERIVED"; }
    }

    internal static class TcpListenerAudit
    {
        [System.Runtime.InteropServices.DllImport("iphlpapi.dll", SetLastError = true)]
        private static extern uint GetExtendedTcpTable(IntPtr pTcpTable, ref int dwOutBufLen, bool sort, int ipVersion, int tblClass, int reserved);

        public static List<int> GetOwnedListeningPorts(int pid)
        {
            var ports = new List<int>();
            int size = 0;
            _ = GetExtendedTcpTable(IntPtr.Zero, ref size, true, 2, 5, 0); // AF_INET=2, TCP_TABLE_OWNER_PID_LISTENER=5
            if (size <= 0) return ports;
            IntPtr buf = System.Runtime.InteropServices.Marshal.AllocHGlobal(size);
            try
            {
                if (GetExtendedTcpTable(buf, ref size, true, 2, 5, 0) != 0) return ports;
                int count = System.Runtime.InteropServices.Marshal.ReadInt32(buf);
                IntPtr row = IntPtr.Add(buf, 4);
                const int rowSize = 24; // MIB_TCPROW_OWNER_PID = 6 DWORDs
                for (int i = 0; i < count; i++)
                {
                    int owningPid = System.Runtime.InteropServices.Marshal.ReadInt32(row, 20);
                    if (owningPid == pid)
                    {
                        int rawPort = System.Runtime.InteropServices.Marshal.ReadInt32(row, 8);
                        ports.Add(((rawPort & 0xFF) << 8) | ((rawPort >> 8) & 0xFF));
                    }
                    row = IntPtr.Add(row, rowSize);
                }
            }
            finally
            {
                System.Runtime.InteropServices.Marshal.FreeHGlobal(buf);
            }
            ports.Sort();
            return ports;
        }
    }

    public static class RunCadenceProbeProgram
    {
        private static int _argInt(string[] args, string name, int def)
        {
            for (int i = 0; i < args.Length - 1; i++)
                if (args[i] == name && int.TryParse(args[i + 1], out int v)) return v;
            return def;
        }

        private static string _argStr(string[] args, string name, string def)
        {
            for (int i = 0; i < args.Length - 1; i++)
                if (args[i] == name) return args[i + 1];
            return def;
        }

        private static double Percentile(List<double> sorted, double p)
        {
            if (sorted.Count == 0) return 0;
            double pos = (sorted.Count - 1) * p;
            int lo = (int)Math.Floor(pos);
            int hi = (int)Math.Ceiling(pos);
            if (lo == hi) return sorted[lo];
            return sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo);
        }

        public static async Task<int> Main(string[] args)
        {
            // Standard BCL code-pages provider registration (GameSrv registers the same at startup);
            // needed by oracle ConfigFile reading GB2312 default conf files in our out-of-repo BaseDirectory.
            System.Text.Encoding.RegisterProvider(System.Text.CodePagesEncodingProvider.Instance);
            string method = _argStr(args, "--method", "probe_call");
            string label = _argStr(args, "--label", method);
            int timerMs = _argInt(args, "--timer-ms", 50);
            int runTimeOverride = _argInt(args, "--run-time", -1);
            int durationSec = _argInt(args, "--duration-sec", 15);
            string outPath = Path.GetFullPath(_argStr(args, "--out", @"E:\UserTemp\t237-a1-spike-out\probe.ndjson"));
            string repoRoot = Path.GetFullPath(_argStr(args, "--repo-root", @"E:\nonexistent"));

            string outNorm = outPath.TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
            string repoNorm = repoRoot.TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
            if (repoRoot != Path.GetFullPath(@"E:\nonexistent") && outNorm.StartsWith(repoNorm, StringComparison.OrdinalIgnoreCase))
            {
                Console.Error.WriteLine("REFUSE: --out is inside --repo-root: " + outPath);
                return 2;
            }
            foreach (string banned in new[] { @"E:\tmp\conformance", @"E:\UserFleet\w-a-conf-20261222", @"E:\MirServer" })
            {
                if (outNorm.StartsWith(banned + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                {
                    Console.Error.WriteLine("REFUSE: --out touches deployment root: " + outPath);
                    return 2;
                }
            }
            Directory.CreateDirectory(Path.GetDirectoryName(outPath)!);

            // Phase 1: static preflight + field setup (isolated try/catch so preflight crashes give full stack + phase tag)
            ProbeObject obj;
            Action<ProbeObject> runBase;
            int runTime;
            double healthFillTime, spellFillTime;
            try
            {
                // Pure test-process harness setup via public static field; touches zero oracle source bytes.
                // No-sink logger discards informational/error text without writing any file or socket.
                OpenMir2.LogService.Logger = new Serilog.LoggerConfiguration().CreateLogger();

                bool isVirtual = NonVirtualInvoker.BaseRunMethod.IsVirtual;
                string invokeProof = NonVirtualInvoker.MethodInfoInvokeDispatchProof();
                if (!isVirtual || invokeProof != "DERIVED")
                    throw new InvalidOperationException($"virtual contract preflight failed: isVirtual={isVirtual} invokeProof={invokeProof}");

                // Real oracle method dispatch proof on OverrideTrapObject (overrides Run to throw)
                var trap = new NonVirtualInvoker.OverrideTrapObject();
                trap.WAbil.HP = 20669; trap.WAbil.MaxHP = 20669; trap.WAbil.MP = 15; trap.WAbil.MaxMP = 15;
                trap.SlaveList = new List<IMonsterActor>(); trap.Master = null;
                trap.DenyRefStatus = true; trap.VerifyTick = Environment.TickCount + 600000;
                trap.AutoRecoveryTick = Environment.TickCount - 1000; trap.HealthTick = 0;
                bool invokeHitTrap = false;
                try { NonVirtualInvoker.BaseRunMethod.Invoke(trap, null); }
                catch (TargetInvocationException tie) when (tie.InnerException != null && tie.InnerException.Message == "VIRTUAL_OVERRIDE_TRAP_HIT") { invokeHitTrap = true; }
                if (!invokeHitTrap) throw new InvalidOperationException("MethodInfo.Invoke did NOT hit override trap on BaseObject.Run");

                var dmBase = new DynamicMethod("CallBaseOnTrap", typeof(void), new[] { typeof(NonVirtualInvoker.OverrideTrapObject) }, typeof(ProbeObject).Module, true);
                var dmi = dmBase.GetILGenerator();
                dmi.Emit(OpCodes.Ldarg_0); dmi.Emit(OpCodes.Call, NonVirtualInvoker.BaseRunMethod); dmi.Emit(OpCodes.Ret);
                var directAct = dmBase.CreateDelegate<Action<NonVirtualInvoker.OverrideTrapObject>>();
                trap.AutoRecoveryTick = Environment.TickCount - 1000; trap.HealthTick = 0;
                directAct(trap); // must NOT throw trap exception; BaseObject.Run must run and add HealthTick
                if (trap.HealthTick < 40) throw new InvalidOperationException($"DynamicMethod OpCodes.Call did not execute BaseObject.Run (HealthTick={trap.HealthTick})");

                runBase = method switch
                {
                    "probe_call" => NonVirtualInvoker.CreateProbeCallDelegate(),
                    "dynamicmethod_call" => NonVirtualInvoker.CreateDynamicMethodCallDelegate(),
                    _ => throw new ArgumentException("unknown --method " + method)
                };

                obj = new ProbeObject();
                // SystemShare.Config defaults verified (300/800 expected)
                healthFillTime = SystemShare.Config.HealthFillTime;
                spellFillTime = SystemShare.Config.SpellFillTime;

                int now = Environment.TickCount;
                obj.WAbil.Level = 255;
                obj.WAbil.HP = 20669;
                obj.WAbil.MaxHP = 20669;
                obj.WAbil.MP = 15;
                obj.WAbil.MaxMP = 15;
                obj.HealthTick = 0;
                obj.SpellTick = 0;
                obj.AutoRecoveryTick = now;
                obj.RunTick = now;
                obj.Death = false;
                obj.Master = null;
                obj.SlaveList = new List<IMonsterActor>();
                obj.TargetCret = null;
                obj.LastHiter = null;
                obj.ExpHitter = null;
                obj.DenyRefStatus = true; // extra guard: even if VerifyTick elapsed, VerifyMapTime branch skips Envir
                obj.VerifyTick = now + 600000; // push VerifyTick far into future per design §3.2
                obj.ShowHp = false;
                obj.SuperMan = false;
                // Race left at ctor default (Animal) => HealthSpellChanged() sends neither RM nor RefMsg.
                if (runTimeOverride >= 0) obj.RunTime = runTimeOverride;
                runTime = obj.RunTime;
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine("PREFLIGHT_EXCEPTION " + ex);
                await File.WriteAllTextAsync(outPath + ".preflight-error.json",
                    JsonSerializer.Serialize(new { phase = "preflight", error = ex.ToString() }));
                return 21;
            }

            // Phase 2: PeriodicTimer driving loop replicating WorldServer.ProcessPlayObjectData gate (strict >)
            var opts = new JsonSerializerOptions { WriteIndented = false };
            int tickCount = 0;
            int gatedCount = 0;
            int resetCount = 0;
            var deltas = new List<double>();
            int lastGatedT = 0;
            int firstGatedT = 0;
            long sumHealthNonReset = 0;
            string fatal = null;
            Stopwatch sw = Stopwatch.StartNew();

            try
            {
                using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(durationSec));
                using var timer = new PeriodicTimer(TimeSpan.FromMilliseconds(timerMs));
                using var writer = new StreamWriter(outPath, false, new System.Text.UTF8Encoding(false));

                // Header metadata line (explicit kind=meta so parsers can skip)
                await writer.WriteLineAsync(JsonSerializer.Serialize(new
                {
                    kind = "meta",
                    label,
                    method,
                    timer_ms = timerMs,
                    run_time = runTime,
                    duration_sec = durationSec,
                    health_fill_time = healthFillTime,
                    spell_fill_time = spellFillTime,
                    race = obj.Race.ToString(),
                    is_base_run_virtual = NonVirtualInvoker.BaseRunMethod.IsVirtual,
                    il_nonvirtual_verified = true
                }, opts));

                while (await timer.WaitForNextTickAsync(cts.Token))
                {
                    int now = Environment.TickCount;
                    int runTickBefore = obj.RunTick;
                    bool gated = (now - runTickBefore) > obj.RunTime;
                    int hb = obj.HealthTick;
                    int sb = obj.SpellTick;
                    ushort hpb = obj.WAbil.HP;
                    ushort mpb = obj.WAbil.MP;
                    int autoB = obj.AutoRecoveryTick;

                    int deltaMs = 0;
                    int recoveryModel = 0;
                    if (gated)
                    {
                        obj.RunTick = now; // oracle WorldServer.cs:647 assigns RunTick = dwCurTick before Run()
                        obj.VerifyTick = now + 600000;
                        runBase(obj);
                        deltaMs = lastGatedT == 0 ? 0 : now - lastGatedT;
                        if (lastGatedT == 0) firstGatedT = now;
                        lastGatedT = now;
                        recoveryModel = deltaMs / 20;
                        deltas.Add(deltaMs);
                        gatedCount++;
                    }

                    int ha = obj.HealthTick;
                    int sa = obj.SpellTick;
                    bool healthReset = gated && ha < hb;
                    if (healthReset) resetCount++;
                    else if (gated) sumHealthNonReset += (ha - hb);

                    var row = new
                    {
                        seq = tickCount,
                        t_ms = now,
                        delta_ms = deltaMs,
                        run_tick_before = runTickBefore,
                        recovery_tick = recoveryModel,
                        health_tick_before = hb,
                        health_tick_after = ha,
                        spell_tick_before = sb,
                        spell_tick_after = sa,
                        hp_before = hpb,
                        hp_after = obj.WAbil.HP,
                        mp_before = mpb,
                        mp_after = obj.WAbil.MP,
                        gated,
                        health_reset = healthReset,
                        auto_recovery_before = autoB,
                        auto_recovery_after = obj.AutoRecoveryTick
                    };
                    await writer.WriteLineAsync(JsonSerializer.Serialize(row, opts));
                    tickCount++;
                }
            }
            catch (OperationCanceledException)
            {
                // normal duration end (WaitForNextTickAsync throws OperationCanceledException on CTS cancel)
            }
            catch (Exception ex)
            {
                fatal = ex.ToString();
                Console.Error.WriteLine("RUN_FATAL_EXCEPTION " + fatal);
            }

            double median = deltas.Count > 1 ? Percentile(deltas.GetRange(1, deltas.Count - 1).OrderBy(x => x).ToList(), 0.5) : 0;
            var sortedNonFirst = deltas.Count > 1 ? deltas.GetRange(1, deltas.Count - 1).OrderBy(x => x).ToList() : new List<double>();
            double p90 = Percentile(sortedNonFirst, 0.90);
            double meanDelta = sortedNonFirst.Count > 0 ? sortedNonFirst.Average() : 0;
            double meanRecovery = sortedNonFirst.Count > 0
                ? sortedNonFirst.Average(d => Math.Floor(d / 20.0))
                : 0;
            double rateFromModelPerSec = meanDelta > 0 ? meanRecovery * 1000.0 / meanDelta : 0;

            var summary = new
            {
                kind = "summary",
                label,
                method,
                timer_ms = timerMs,
                run_time = runTime,
                fatal,
                tick_count = tickCount,
                gated_count = gatedCount,
                health_reset_count = resetCount,
                duration_ms_wall = sw.ElapsedMilliseconds,
                span_ms_first_to_last_gated = lastGatedT - firstGatedT,
                median_delta_ms_nonfirst = median,
                p90_delta_ms_nonfirst = p90,
                mean_delta_ms_nonfirst = meanDelta,
                mean_model_recovery_per_run = meanRecovery,
                model_recovery_points_per_sec = rateFromModelPerSec,
                health_tick_nonreset_sum = sumHealthNonReset,
                hp_final = obj.WAbil.HP,
                mp_final = obj.WAbil.MP,
                pid = Environment.ProcessId,
                owned_listening_ports_at_end = TcpListenerAudit.GetOwnedListeningPorts(Environment.ProcessId)
            };
            string summaryLine = JsonSerializer.Serialize(summary, opts);
            Console.WriteLine(summaryLine);
            await File.AppendAllTextAsync(outPath, summaryLine + "\n");
            return fatal == null ? 0 : 20;
        }
    }
}
