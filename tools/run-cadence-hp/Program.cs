using System.Diagnostics;
using System.Reflection;
using System.Reflection.Emit;
using System.Text;
using System.Text.Json;
using M2Server.Actor;
using SystemModule;
using SystemModule.Actors;

namespace OpenMir2RunCadenceHp
{
    /// <summary>
    /// Subclass of concrete BaseObject (ctor is protected). RunBase() calls base.Run() which the C#
    /// compiler emits as non-virtual OpCodes.Call to BaseObject.Run (never PlayObject.Run).
    /// </summary>
    public class ProbeObject : BaseObject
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

        /// <summary>Deliberate virtual-dispatch negative control for the IL decoder.</summary>
        public static void VirtualControlMethod(ProbeObject o)
        {
            o.Run();
        }

        public sealed class IlCheckResult
        {
            public bool Pass { get; set; }
            public bool FoundCall { get; set; }
            public bool FoundCallvirt { get; set; }
            public int DecodedInstructions { get; set; }
        }

        private static int OperandSize(OperandType t, byte[] il, int pos) => t switch
        {
            OperandType.InlineNone => 0,
            OperandType.ShortInlineBrTarget or OperandType.ShortInlineI or OperandType.ShortInlineVar => 1,
            OperandType.InlineVar => 2,
            OperandType.InlineI or OperandType.InlineBrTarget or OperandType.InlineField or OperandType.InlineMethod or OperandType.InlineSig or OperandType.InlineTok or OperandType.InlineType => 4,
            OperandType.ShortInlineR => 4,
            OperandType.InlineI8 or OperandType.InlineR => 8,
            OperandType.InlineSwitch => 4 + BitConverter.ToInt32(il, pos) * 4,
            _ => throw new InvalidOperationException("unhandled operand type " + t)
        };

        public static IlCheckResult CheckIlMethodBody(MethodInfo helper)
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
            var res = new IlCheckResult();
            int pos = 0;
            while (pos < il.Length)
            {
                OpCode op;
                byte b = il[pos++];
                if (b == 0xFE) { op = twoByte[il[pos++]]; } else { op = oneByte[b]; }
                res.DecodedInstructions++;
                if (op.OperandType == OperandType.InlineMethod)
                {
                    int t = BitConverter.ToInt32(il, pos);
                    var m = helper.Module.ResolveMethod(t, helper.DeclaringType.GetGenericArguments(), null);
                    if (m != null && m.Name == "Run" && m.DeclaringType == typeof(BaseObject))
                    {
                        if (op.Value == OpCodes.Call.Value) res.FoundCall = true;
                        if (op.Value == OpCodes.Callvirt.Value) res.FoundCallvirt = true;
                    }
                }
                pos += OperandSize(op.OperandType, il, pos);
            }
            res.Pass = res.FoundCall && !res.FoundCallvirt;
            return res;
        }

        public static Action<ProbeObject> CreateProbeCallDelegate()
        {
            IlCheckResult r = CheckIlMethodBody(typeof(ProbeObject).GetMethod(nameof(ProbeObject.RunBase))!);
            if (!r.Pass)
                throw new InvalidOperationException($"RunBase IL check failed: foundCall={r.FoundCall} foundCallvirt={r.FoundCallvirt}");
            return static o => o.RunBase();
        }

        /// <summary>
        /// Single emitter for the DynamicMethod body and its instruction trace. OpCodes.Call is used
        /// explicitly; a Callvirt to BaseObject.Run is never emitted.
        /// </summary>
        private static DynamicMethod BuildNonVirtualDynamicMethod(List<string> emittedTrace)
        {
            var dm = new DynamicMethod("CallBaseObjectRunNonVirtual", typeof(void), new[] { typeof(ProbeObject) }, typeof(ProbeObject).Module, skipVisibility: true);
            ILGenerator il = dm.GetILGenerator();
            il.Emit(OpCodes.Ldarg_0);
            emittedTrace.Add("Ldarg_0");
            il.Emit(OpCodes.Call, BaseRunMethod);
            emittedTrace.Add("Call M2Server.Actor.BaseObject::Run");
            il.Emit(OpCodes.Ret);
            emittedTrace.Add("Ret");
            return dm;
        }

        public static Action<ProbeObject> CreateDynamicMethodCallDelegate(out List<string> emittedTrace)
        {
            var trace = new List<string>();
            var dm = BuildNonVirtualDynamicMethod(trace);
            bool hasCall = trace.Any(s => s.StartsWith("Call ") && s.Contains("BaseObject::Run"));
            bool hasCallvirt = trace.Any(s => s.StartsWith("Callvirt") && s.Contains("BaseObject::Run"));
            if (!hasCall || hasCallvirt)
                throw new InvalidOperationException($"DynamicMethod trace IL assertion failed: hasCall={hasCall} hasCallvirt={hasCallvirt}");
            emittedTrace = trace;
            return dm.CreateDelegate<Action<ProbeObject>>();
        }

        public sealed class OverrideTrapObject : ProbeObject
        {
            public override void Run() => throw new InvalidOperationException("VIRTUAL_OVERRIDE_TRAP_HIT");
        }

        public abstract class BaseToy { public virtual string Run() => "BASE"; }
        public sealed class DerivedToy : BaseToy { public override string Run() => "DERIVED"; }

        public static string MethodInfoInvokeDispatchProof()
        {
            object o = new DerivedToy();
            return (string)typeof(BaseToy).GetMethod(nameof(BaseToy.Run))!.Invoke(o, null)!;
        }
    }

    internal static class PortAudit
    {
        [System.Runtime.InteropServices.DllImport("iphlpapi.dll", SetLastError = true)]
        private static extern uint GetExtendedTcpTable(IntPtr pTcpTable, ref int dwOutBufLen, bool sort, int ipVersion, int tblClass, int reserved);

        [System.Runtime.InteropServices.DllImport("iphlpapi.dll", SetLastError = true)]
        private static extern uint GetExtendedUdpTable(IntPtr pUdpTable, ref int dwOutBufLen, bool sort, int ipVersion, int tblClass, int reserved);

        private static ushort SwapPort(int raw) => (ushort)(((raw & 0xFF) << 8) | ((raw >> 8) & 0xFF));

        public static List<int> GetOwnedTcpListeners(int pid)
        {
            var ports = new List<int>();
            // AF_INET=2 and AF_INET6=23; TCP_TABLE_OWNER_PID_LISTENER=5
            foreach (int af in new[] { 2, 23 })
            {
                int size = 0;
                _ = GetExtendedTcpTable(IntPtr.Zero, ref size, true, af, 5, 0);
                if (size <= 0) continue;
                IntPtr buf = System.Runtime.InteropServices.Marshal.AllocHGlobal(size);
                try
                {
                    if (GetExtendedTcpTable(buf, ref size, true, af, 5, 0) != 0) continue;
                    int count = System.Runtime.InteropServices.Marshal.ReadInt32(buf);
                    int rowSize = af == 2 ? 24 : 56;
                    int pidOff = af == 2 ? 20 : 52;
                    int portOff = af == 2 ? 8 : 20;
                    IntPtr row = IntPtr.Add(buf, 4);
                    for (int i = 0; i < count; i++)
                    {
                        int owningPid = System.Runtime.InteropServices.Marshal.ReadInt32(row, pidOff);
                        if (owningPid == pid)
                            ports.Add(SwapPort(System.Runtime.InteropServices.Marshal.ReadInt32(row, portOff)));
                        row = IntPtr.Add(row, rowSize);
                    }
                }
                finally
                {
                    System.Runtime.InteropServices.Marshal.FreeHGlobal(buf);
                }
            }
            return ports.Distinct().OrderBy(x => x).ToList();
        }

        public static List<int> GetOwnedUdpBoundPorts(int pid)
        {
            var ports = new List<int>();
            // AF_INET=2 and AF_INET6=23; UDP_TABLE_OWNER_PID=1
            foreach (int af in new[] { 2, 23 })
            {
                int size = 0;
                _ = GetExtendedUdpTable(IntPtr.Zero, ref size, true, af, 1, 0);
                if (size <= 0) continue;
                IntPtr buf = System.Runtime.InteropServices.Marshal.AllocHGlobal(size);
                try
                {
                    if (GetExtendedUdpTable(buf, ref size, true, af, 1, 0) != 0) continue;
                    int count = System.Runtime.InteropServices.Marshal.ReadInt32(buf);
                    int rowSize = af == 2 ? 12 : 28;
                    int pidOff = af == 2 ? 8 : 24;
                    int portOff = af == 2 ? 4 : 20;
                    IntPtr row = IntPtr.Add(buf, 4);
                    for (int i = 0; i < count; i++)
                    {
                        int owningPid = System.Runtime.InteropServices.Marshal.ReadInt32(row, pidOff);
                        if (owningPid == pid)
                            ports.Add(SwapPort(System.Runtime.InteropServices.Marshal.ReadInt32(row, portOff)));
                        row = IntPtr.Add(row, rowSize);
                    }
                }
                finally
                {
                    System.Runtime.InteropServices.Marshal.FreeHGlobal(buf);
                }
            }
            return ports.Distinct().OrderBy(x => x).ToList();
        }
    }

    public static class RunCadenceHpProgram
    {
        private const int MaxHpConst = 20669;
        private const int NonFullDeficit = 6000;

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

        private static void InitOracleFields(BaseObject obj, string hpGroup, int now)
        {
            obj.WAbil.Level = 255;
            obj.WAbil.MaxHP = (ushort)MaxHpConst;
            obj.WAbil.HP = (ushort)(hpGroup == "nonfull" ? (MaxHpConst - NonFullDeficit) : MaxHpConst);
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
            obj.DenyRefStatus = true;
            obj.VerifyTick = now + 600000;
            obj.ShowHp = false;
            obj.SuperMan = false;
        }

        public static async Task<int> Main(string[] args)
        {
            if (args.Contains("--help") || args.Contains("-h"))
            {
                Console.WriteLine("Usage: RunCadenceHp --method probe_call|dynamicmethod_call --hp-group full|nonfull --timer-ms 50 --duration-sec 20 --mode smoke|formal --out <fresh.ndjson> --repo-root <wt> [--run-time N] [--action-interval-ms N] [--clean-load-go-token T] [--bypass-note S]");
                return 0;
            }

            string method = _argStr(args, "--method", "probe_call");
            string hpGroup = _argStr(args, "--hp-group", "full");
            string mode = _argStr(args, "--mode", "smoke");
            int timerMs = _argInt(args, "--timer-ms", 50);
            int runTimeOverride = _argInt(args, "--run-time", -1);
            int durationSec = _argInt(args, "--duration-sec", 20);
            int actionIntervalMs = _argInt(args, "--action-interval-ms", 0);
            string cleanLoadGoToken = _argStr(args, "--clean-load-go-token", "");
            string bypassNote = _argStr(args, "--bypass-note", "");
            string label = _argStr(args, "--label", method);
            string outPath = Path.GetFullPath(_argStr(args, "--out", @"E:\UserTemp\t237-hp-default\probe.ndjson"));
            string repoRoot = Path.GetFullPath(_argStr(args, "--repo-root", @"E:\nonexistent-default"));

            // All refusal checks happen BEFORE any file, directory or config write.
            if (mode != "smoke" && mode != "formal")
            {
                Console.Error.WriteLine("REFUSE: --mode must be smoke or formal");
                return 2;
            }
            if (mode == "smoke" && durationSec > 20)
            {
                Console.Error.WriteLine("REFUSE: smoke duration_sec > 20 is forbidden (formal 3x120s requires Leader CLEAN_LOAD_GO)");
                return 2;
            }
            if (durationSec <= 0 || timerMs <= 0 || actionIntervalMs < 0)
            {
                Console.Error.WriteLine("REFUSE: invalid duration/timer/action-interval");
                return 2;
            }
            if (mode == "formal" && string.IsNullOrWhiteSpace(cleanLoadGoToken))
            {
                Console.Error.WriteLine("REFUSE: formal mode requires --clean-load-go-token from Leader CLEAN_LOAD_GO");
                return 2;
            }
            if (method != "probe_call" && method != "dynamicmethod_call")
            {
                Console.Error.WriteLine("REFUSE: unknown --method " + method);
                return 2;
            }
            if (hpGroup != "full" && hpGroup != "nonfull")
            {
                Console.Error.WriteLine("REFUSE: unknown --hp-group " + hpGroup);
                return 2;
            }

            string outNorm = outPath.TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
            string repoNorm = repoRoot.TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
            if (outNorm.StartsWith(repoNorm, StringComparison.OrdinalIgnoreCase))
            {
                Console.Error.WriteLine("REFUSE: --out is inside --repo-root: " + outPath);
                return 2;
            }
            foreach (string banned in new[] { @"E:\tmp\conformance", @"E:\UserFleet\w-a-conf-20261222", @"E:\MirServer", @"E:\OPC\evidence" })
            {
                if (outNorm.StartsWith(banned.TrimEnd('\\') + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                {
                    Console.Error.WriteLine("REFUSE: --out touches protected root: " + outPath);
                    return 2;
                }
            }
            if (File.Exists(outPath))
            {
                Console.Error.WriteLine("REFUSE: --out file already exists (no overwrite permitted): " + outPath);
                return 2;
            }

            Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);

            ProbeObject obj;
            Action<ProbeObject> runBase;
            int runTime;
            int healthFillTime, spellFillTime;
            string priorityClass;
            int ilProbeInstrCount = 0;
            int oracleVsEnvTickDiffMs = 0;
            bool ilDecoderCatchesCallvirt = false;
            string dynamicMethodTrace = "";

            try
            {
                OpenMir2.LogService.Logger = new Serilog.LoggerConfiguration().CreateLogger();

                bool isVirtual = NonVirtualInvoker.BaseRunMethod.IsVirtual;
                string invokeProof = NonVirtualInvoker.MethodInfoInvokeDispatchProof();
                if (!isVirtual || invokeProof != "DERIVED")
                    throw new InvalidOperationException($"virtual contract preflight failed: isVirtual={isVirtual} invokeProof={invokeProof}");

                // IL positive + negative control on real method bodies.
                var ilProbe = NonVirtualInvoker.CheckIlMethodBody(typeof(ProbeObject).GetMethod(nameof(ProbeObject.RunBase))!);
                ilProbeInstrCount = ilProbe.DecodedInstructions;
                var ilVirt = NonVirtualInvoker.CheckIlMethodBody(typeof(NonVirtualInvoker).GetMethod(nameof(NonVirtualInvoker.VirtualControlMethod))!);
                ilDecoderCatchesCallvirt = ilVirt.FoundCallvirt && !ilVirt.Pass && ilProbe.Pass;
                if (!ilDecoderCatchesCallvirt)
                    throw new InvalidOperationException("IL decoder negative control failed (did not catch deliberate callvirt)");

                // Real oracle OverrideTrapObject triple proof: Invoke virtual vs probe_call non-virtual vs dynamicmethod non-virtual.
                var trap = new NonVirtualInvoker.OverrideTrapObject();
                InitOracleFields(trap, "full", Environment.TickCount);
                trap.AutoRecoveryTick = Environment.TickCount - 1000;
                trap.HealthTick = 0;
                bool invokeHitTrap = false;
                try { NonVirtualInvoker.BaseRunMethod.Invoke(trap, null); }
                catch (TargetInvocationException tie) when (tie.InnerException != null && tie.InnerException.Message == "VIRTUAL_OVERRIDE_TRAP_HIT") { invokeHitTrap = true; }
                if (!invokeHitTrap) throw new InvalidOperationException("MethodInfo.Invoke did NOT hit override trap on BaseObject.Run");

                Action<ProbeObject> probeNonVirt = NonVirtualInvoker.CreateProbeCallDelegate();
                trap.AutoRecoveryTick = Environment.TickCount - 1000; trap.HealthTick = 0;
                probeNonVirt(trap); // must NOT throw VIRTUAL_OVERRIDE_TRAP_HIT
                if (trap.HealthTick < 40 || trap.HealthTick > 300) throw new InvalidOperationException($"probe_call on trap did not execute BaseObject.Run cleanly (HealthTick={trap.HealthTick})");

                Action<ProbeObject> dynNonVirt = NonVirtualInvoker.CreateDynamicMethodCallDelegate(out var trace);
                dynamicMethodTrace = string.Join("; ", trace);
                trap.AutoRecoveryTick = Environment.TickCount - 1000; trap.HealthTick = 0;
                dynNonVirt(trap); // must NOT throw VIRTUAL_OVERRIDE_TRAP_HIT
                if (trap.HealthTick < 40 || trap.HealthTick > 300) throw new InvalidOperationException($"dynamicmethod_call on trap did not execute BaseObject.Run cleanly (HealthTick={trap.HealthTick})");

                runBase = method switch
                {
                    "probe_call" => probeNonVirt,
                    "dynamicmethod_call" => dynNonVirt,
                    _ => throw new ArgumentException("unknown --method " + method)
                };

                healthFillTime = SystemShare.Config.HealthFillTime;
                spellFillTime = SystemShare.Config.SpellFillTime;

                int now = Environment.TickCount;
                obj = new ProbeObject();
                InitOracleFields(obj, hpGroup, now);
                if (runTimeOverride >= 0) obj.RunTime = runTimeOverride;
                runTime = obj.RunTime;

                var curProc = Process.GetCurrentProcess();
                if (mode == "formal" || args.Contains("--priority-above-normal"))
                    curProc.PriorityClass = ProcessPriorityClass.AboveNormal;
                priorityClass = curProc.PriorityClass.ToString();

                int tickA = Environment.TickCount;
                int tickB = OpenMir2.HUtil32.GetTickCount();
                oracleVsEnvTickDiffMs = Math.Abs(tickB - tickA);
                if (oracleVsEnvTickDiffMs > 50)
                    throw new InvalidOperationException($"HUtil32.GetTickCount differs from Environment.TickCount ({oracleVsEnvTickDiffMs}ms) - _tickOverride not default null?");
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine("PREFLIGHT_EXCEPTION " + ex);
                try
                {
                    using var fs = new FileStream(outPath + ".preflight-error.json", FileMode.CreateNew, FileAccess.Write, FileShare.None);
                    var bytes = Encoding.UTF8.GetBytes(JsonSerializer.Serialize(new { phase = "preflight", error = ex.ToString() }));
                    fs.Write(bytes, 0, bytes.Length);
                }
                catch (Exception ioEx) { Console.Error.WriteLine("PREFLIGHT_ERROR_WRITE_FAIL " + ioEx.Message); }
                return 21;
            }

            var opts = new JsonSerializerOptions { WriteIndented = false };
            int tickCount = 0;
            int gatedCount = 0;
            int resetCount = 0;
            int hpStepCount = 0;
            int hpNon276StepCount = 0;
            int actionInjectCount = 0;
            int lastActionInject = Environment.TickCount;
            int initialRunTick = obj.RunTick;
            int initialHp = obj.WAbil.HP;
            var deltas = new List<double>();
            int lastGatedT = 0;
            int firstGatedT = 0;
            string fatal = null;
            Stopwatch sw = Stopwatch.StartNew();

            try
            {
                using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(durationSec));
                using var timer = new PeriodicTimer(TimeSpan.FromMilliseconds(timerMs));
                using var fs = new FileStream(outPath, FileMode.CreateNew, FileAccess.Write, FileShare.None);
                using var writer = new StreamWriter(fs, new UTF8Encoding(false));

                await writer.WriteLineAsync(JsonSerializer.Serialize(new
                {
                    kind = "meta",
                    schema_version = 2,
                    label,
                    mode,
                    method,
                    hp_group = hpGroup,
                    initial_hp = initialHp,
                    max_hp = obj.WAbil.MaxHP,
                    max_mp = obj.WAbil.MaxMP,
                    hp_heal_step = obj.WAbil.MaxHP / 75 + 1,
                    timer_ms = timerMs,
                    run_time = runTime,
                    duration_sec = durationSec,
                    action_interval_ms = actionIntervalMs,
                    action_simulation = actionIntervalMs > 0,
                    action_simulation_note = actionIntervalMs > 0 ? "Test-side reproduction of WorldServer.cs:1009 playObject.RunTick -= 100 before gate evaluation; NOT inside BaseObject.Run" : "none",
                    bypass_note = bypassNote,
                    initial_run_tick = initialRunTick,
                    priority_class_at_start = priorityClass,
                    health_fill_time = healthFillTime,
                    spell_fill_time = spellFillTime,
                    race = obj.Race.ToString(),
                    is_base_run_virtual = NonVirtualInvoker.BaseRunMethod.IsVirtual,
                    il_nonvirtual_verified = true,
                    il_probe_decoded_instructions = ilProbeInstrCount,
                    il_decoder_catches_callvirt_mutation = ilDecoderCatchesCallvirt,
                    dynamicmethod_emitted_trace = dynamicMethodTrace,
                    tick_override_touched = false,
                    oracle_vs_env_tick_diff_ms = oracleVsEnvTickDiffMs,
                    clock_source = "Environment.TickCount real wall clock (HUtil32.GetTickCount verified equal; _tickOverride never touched)"
                }, opts));

                while (await timer.WaitForNextTickAsync(cts.Token))
                {
                    int now = Environment.TickCount;
                    int actionOffsetMs = 0;
                    if (actionIntervalMs > 0 && (now - lastActionInject) >= actionIntervalMs)
                    {
                        obj.RunTick -= 100; // test-side simulation of WorldServer.cs:1009 outside BaseObject.Run
                        lastActionInject = now;
                        actionOffsetMs = 100;
                        actionInjectCount++;
                    }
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
                        obj.RunTick = now; // WorldServer.cs:776 order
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
                    int hpGain = obj.WAbil.HP - hpb;
                    if (hpGain > 0)
                    {
                        hpStepCount++;
                        if (!(hpGain == obj.WAbil.MaxHP / 75 + 1 || obj.WAbil.HP == obj.WAbil.MaxHP))
                            hpNon276StepCount++;
                    }
                    int runTickAfter = obj.RunTick;

                    var row = new
                    {
                        seq = tickCount,
                        t_ms = now,
                        delta_ms = deltaMs,
                        run_tick_before = runTickBefore,
                        run_tick_after = runTickAfter,
                        action_offset_ms = actionOffsetMs,
                        action_inject_count = actionInjectCount,
                        recovery_tick = recoveryModel,
                        health_tick_before = hb,
                        health_tick_after = ha,
                        spell_tick_before = sb,
                        spell_tick_after = sa,
                        hp_before = hpb,
                        hp_after = obj.WAbil.HP,
                        hp_gain = hpGain,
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
                // normal duration end
            }
            catch (Exception ex)
            {
                fatal = ex.ToString();
                Console.Error.WriteLine("RUN_FATAL_EXCEPTION " + fatal);
            }

            string priorityAtEnd = Process.GetCurrentProcess().PriorityClass.ToString();
            var sortedNonFirst = deltas.Count > 1 ? deltas.GetRange(1, deltas.Count - 1).OrderBy(x => x).ToList() : new List<double>();
            double median = sortedNonFirst.Count > 0 ? Percentile(sortedNonFirst, 0.5) : 0;
            double p90 = Percentile(sortedNonFirst, 0.90);
            double meanDelta = sortedNonFirst.Count > 0 ? sortedNonFirst.Average() : 0;
            double meanRecovery = sortedNonFirst.Count > 0 ? sortedNonFirst.Average(d => Math.Floor(d / 20.0)) : 0;
            double rateFromModelPerSec = meanDelta > 0 ? meanRecovery * 1000.0 / meanDelta : 0;

            var tcpPorts = PortAudit.GetOwnedTcpListeners(Environment.ProcessId);
            var udpPorts = PortAudit.GetOwnedUdpBoundPorts(Environment.ProcessId);
            var summary = new
            {
                kind = "summary",
                label,
                mode,
                method,
                hp_group = hpGroup,
                timer_ms = timerMs,
                run_time = runTime,
                fatal,
                tick_count = tickCount,
                gated_count = gatedCount,
                health_reset_count = resetCount,
                hp_step_count = hpStepCount,
                hp_non_276_step_count = hpNon276StepCount,
                action_inject_count = actionInjectCount,
                duration_ms_wall = sw.ElapsedMilliseconds,
                span_ms_first_to_last_gated = lastGatedT - firstGatedT,
                median_delta_ms_nonfirst = median,
                p90_delta_ms_nonfirst = p90,
                mean_delta_ms_nonfirst = meanDelta,
                mean_model_recovery_per_run = meanRecovery,
                model_recovery_points_per_sec = rateFromModelPerSec,
                hp_initial = initialHp,
                hp_final = obj.WAbil.HP,
                hp_gain_total = obj.WAbil.HP - initialHp,
                mp_final = obj.WAbil.MP,
                priority_class_at_end = priorityAtEnd,
                pid = Environment.ProcessId,
                owned_listening_ports_at_end = tcpPorts,
                owned_udp_endpoints_at_end = udpPorts
            };
            string summaryLine = JsonSerializer.Serialize(summary, opts);
            Console.WriteLine(summaryLine);
            await File.AppendAllTextAsync(outPath, summaryLine + "\n");
            return fatal == null ? 0 : 20;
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
    }
}
