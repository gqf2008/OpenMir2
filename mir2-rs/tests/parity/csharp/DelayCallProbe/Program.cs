// DelayCallProbe —— 卡 `openmir2-delaycall-followup` 阶段 1 探针。
//
// 问题：oracle `ActionOfDelayCall` 一次点亮 `DelayCall*` 与 `TimeGoto*` 两组字段；`PlayObject.Run`
// 两条独立检查各自调 `GotoLable`（`PlayObject.Message.cs:229-248`）。本探针用**真** `PlayObject.Run()`
// 观察同一动作到点后目标 label 跑几次、`ClearDelayGoto` 能否取消 DelayCall 半边、非 IMerchant 的
// `TimeGotoNpc` 是否让该 tick 的后续（含 DelayCall 检查）整段跳过。
//
// 只读：临时目录写合成 `Market_Def` 脚本；不连 MySQL、不起 socket、不碰现网文件。
// 观测手段：目标 label 每次执行发 `GIVE 金币 1`（`ActionOfGiveItem`，`ExecutionProcessingSys.cs:4868-4870`）
// ⇒ 数 `PlayObject.Gold`；字段用 PlayObject 的公开属性读。
//
// 用法（仓库根）：dotnet run --project mir2-rs/tests/parity/csharp/DelayCallProbe -c Release

using System.Reflection;
using System.Text;
using GameSrv.Npc;
using M2Server;
using M2Server.Maps;
using M2Server.Net;
using M2Server.Npc;
using M2Server.Player;
using OpenMir2;
using OpenMir2.Data;
using OpenMir2.Enums;
using OpenMir2.Packets.ClientPackets;
using OpenMir2.Packets.ServerPackets;
using ScriptSystem;
using Serilog;
using SystemModule;
using SystemModule.Actors;
using SystemModule.SubSystem;

namespace DelayCallProbe;

internal sealed class ProbeItemSystem : IItemSystem
{
    public StdItem GetStdItem(ushort nItemIdx) => null;
    public string GetStdItemName(int itemIdx) => string.Empty;
    public int GetUpgradeStdItem(StdItem stdItem, UserItem userItem, ref ClientItem clientItem)
    {
        clientItem ??= new ClientItem();
        return 0;
    }
    public int RealAttackSpeed(short wAtkSpd) => wAtkSpd <= 10 ? -wAtkSpd : wAtkSpd - 10;
    public void AddItem(StdItem stdItem) => throw new NotSupportedException();
    public void Clear() => throw new NotSupportedException();
    public int ItemCount => 0;
    public ushort GetStdItemIdx(string itemName) => throw new NotSupportedException();
    public bool CopyToUserItemFromName(string sItemName, ref UserItem item) => throw new NotSupportedException();
    public StdItem GetStdItem(string sItemName) => throw new NotSupportedException();
    public int GetStdItemWeight(int nItemIdx) => throw new NotSupportedException();
    public int GetUpgrade2(int x, int a) => throw new NotSupportedException();
    public void RandomSetUnknownItem(StdItem stdItem, UserItem pu) => throw new NotSupportedException();
    public void RandomUpgradeItem(StdItem stdItem, UserItem pu) => throw new NotSupportedException();
}

internal sealed class CapFrame
{
    public int ident;
    public int len;
}

internal sealed class CaptureNetChannel : INetChannel
{
    public readonly List<CapFrame> Frames = new();

    public void AddGateBuffer(int gateIdx, byte[] senData)
    {
        if (senData == null || senData.Length < 32)
        {
            Frames.Add(new CapFrame { ident = -1, len = senData?.Length ?? 0 });
            return;
        }
        Frames.Add(new CapFrame
        {
            ident = BitConverter.ToUInt16(senData, 24),
            len = senData.Length,
        });
    }

    public void AddGameGateQueue(int gateIdx, ServerMessage packet, byte[] data) { }
    public void CloseAllGate() { }
    public void CloseUser(int gateIdx, int nSocket) { }
    public void Initialize() { }
    public void KickUser(string account, int sessionId, int payMode) { }
    public void Run() { }
    public void SendOutConnectMsg(int gateIdx, int nSocket, ushort nGsIdx) { }
    public void SendServerStopMsg() { }
    public void SetGateUserList(int gateIdx, int nSocket, IPlayerActor playObject) { }
    public Task Start(CancellationToken cancellationToken = default) => Task.CompletedTask;
    public void Send(string connectId, byte[] buff) { }
    public void CloseGate(string connectionId, string endPoint) { }
    public Task StopAsync(CancellationToken cancellationToken = default) => Task.CompletedTask;
}

internal class WorldProxy : DispatchProxy
{
    public object Npc;

    public static IWorldEngine Create(object npc)
    {
        var p = DispatchProxy.Create<IWorldEngine, WorldProxy>();
        ((WorldProxy)(object)p).Npc = npc;
        return p;
    }

    protected override object Invoke(MethodInfo targetMethod, object[] args)
    {
        if (targetMethod.Name == "FindNpc" || targetMethod.Name == "FindMerchant")
        {
            return Npc;
        }
        var rt = targetMethod.ReturnType;
        if (rt == typeof(void))
        {
            return null;
        }
        return rt.IsValueType ? Activator.CreateInstance(rt) : null;
    }
}

internal sealed class CaseSpec
{
    public string Name;
    public string Main;
    public string Target;
    public bool ForceDue = true;
    public bool ReplaceTimeGotoNpcWithNormNpc;
    public string ExtraTarget;
    public bool DirectGotoX;
    public int Runs = 1;
    public string DirectLabel;
}

internal static class Program
{
    private static int _npcSeq = 0x7100;

    private static string Render(string name, string main, string target, string extraTarget = "")
    {
        var sb = new StringBuilder();
        sb.Append("[@main]\r\n#ACT\r\n").Append(main).Append("\r\nbreak\r\n");
        sb.Append("[@x]\r\n#ACT\r\n").Append(target).Append("\r\nbreak\r\n");
        if (!string.IsNullOrEmpty(extraTarget))
        {
            sb.Append("[@y]\r\n#ACT\r\n").Append(extraTarget).Append("\r\nbreak\r\n");
        }
        return sb.ToString();
    }

    private static string RunCase(CaseSpec spec, string tmp, Envirnoment envir, CaptureNetChannel net)
    {
        net.Frames.Clear();
        var npcId = _npcSeq++;
        var rel = "probe_" + npcId;
        var md = Path.Combine(tmp, "Market_Def");
        Directory.CreateDirectory(md);
        File.WriteAllBytes(Path.Combine(md, rel + ".txt"), Encoding.GetEncoding("gb2312").GetBytes(Render(spec.Name, spec.Main, spec.Target, spec.ExtraTarget)));

        var npc = new Merchant
        {
            ActorId = npcId,
            ChrName = "probe-npc-" + npcId,
            Envir = envir,
            CurrX = 10,
            CurrY = 10,
            MapName = "0",
        };
        new ScriptParsers().LoadScriptFile(npc, "Market_Def", rel, true);
        SystemShare.ActorMgr.CleanObject();
        SystemShare.ActorMgr.Add(npc);
        SystemShare.WorldEngine = WorldProxy.Create(npc);

        var po = new PlayObject
        {
            Race = (byte)ActorRace.Play,
            ActorId = 0x1234 + npcId,
            ChrName = "probe-player-" + npcId,
            Envir = envir,
            CurrX = 10,
            CurrY = 10,
            MapName = "0",
            IsCanDeal = true,
            Death = false,
            ItemList = new List<UserItem>(),
            MagicList = new List<UserMagic>(),
        };
        po.Gold = 0;

        M2Share.ScriptEngine.GotoLable(po, npcId, "@main", false);
        if (spec.DirectGotoX)
        {
            M2Share.ScriptEngine.GotoLable(po, npcId, "@x", false);
        }
        if (spec.DirectLabel != null)
        {
            M2Share.ScriptEngine.GotoLable(po, npcId, spec.DirectLabel, false);
        }
        var pre = $"pre: IsTimeGoto={po.IsTimeGoto} TimeGotoLable={po.TimeGotoLable} TimeGotoTick-now={po.TimeGotoTick - HUtil32.GetTickCount()} DelayCall={po.DelayCall} IsDelayCall={po.IsDelayCall} DelayCallLabel={po.DelayCallLabel} DelayCallNpc={po.DelayCallNpc} Gold={po.Gold}";
        if (spec.ReplaceTimeGotoNpcWithNormNpc)
        {
            po.TimeGotoNpc = new NormNpc { ActorId = 0x7FFF, ChrName = "probe-normnpc", Envir = envir, CurrX = 10, CurrY = 10, MapName = "0" };
        }
        if (spec.ForceDue)
        {
            po.TimeGotoTick = HUtil32.GetTickCount() - 5;
            po.DelayCallTick = HUtil32.GetTickCount() - 1000;
        }
        var golds = new List<int>();
        var flags = new List<string>();
        string err = "none";
        for (int r = 0; r < spec.Runs; r++)
        {
            if (spec.ForceDue && r > 0)
            {
                po.TimeGotoTick = HUtil32.GetTickCount() - 5;
                po.DelayCallTick = HUtil32.GetTickCount() - 1000;
            }
            try
            {
                po.Run();
            }
            catch (Exception e)
            {
                err = e.GetType().Name + ": " + e.Message;
            }
            golds.Add(po.Gold);
            flags.Add($"IsTimeGoto={po.IsTimeGoto},IsDelayCall={po.IsDelayCall},DelayCallLabel={po.DelayCallLabel}");
        }
        var dump = new StringBuilder();
        foreach (var si in npc.ScriptList)
        {
            foreach (var kv in si.RecordList)
            {
                dump.Append(kv.Key).Append("(procs=").Append(kv.Value.ProcedureList.Count).Append(",acts=");
                var acts = new List<string>();
                foreach (var pr in kv.Value.ProcedureList)
                {
                    acts.Add($"[{string.Join("+", pr.ActionList.Select(a => a.nCmdCode))}|{string.Join("+", pr.ConditionList.Select(c => c.CmdCode))}]");
                }
                dump.Append(string.Join(";", acts)).Append(") ");
            }
        }
        var post = $"post: script={dump} Golds=[{string.Join(",", golds)}] flags=[{string.Join(" | ", flags)}] frames={net.Frames.Count} run_throw={err}";
        return $"[{spec.Name}]\n  {pre}\n  {post}";
    }

    private static int Main(string[] args)
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
        LogService.Logger = new LoggerConfiguration().CreateLogger();
        var tmp = Path.Combine(Path.GetTempPath(), "delaycall-probe-" + Environment.ProcessId);
        Directory.CreateDirectory(Path.Combine(tmp, "Market_Def"));
        SystemShare.Config.EnvirDir = tmp;

        var net = new CaptureNetChannel();
        M2Share.NetChannel = net;
        SystemShare.ItemSystem = new ProbeItemSystem();
        M2Share.ScriptEngine = new ScriptEngine();

        var envir = new Envirnoment();
        var cases = new List<CaseSpec>
        {
            // ① DelayCall(346) 在 oracle 未注册（静默跳过）——A20 前提对照
            new() { Name = "delaycall_unregistered_control", Main = "DelayCall 50 @x", Target = "GIVE 金币 1" },
            // ② DelayGoto 终端标签（首动作 GIVE，执行后返回、不重排）⇒ 推演双触发
            new() { Name = "delaygoto_terminal", Main = "DelayGoto 50 @x", Target = "GIVE 金币 1" },
            // ③ 首动作是 DelayGoto @y（自我重排）⇒ 第二检查应被刷新为假（仅一次、转入 @y 待发）
            new() { Name = "delaygoto_rearm_first", Main = "DelayGoto 50 @x", Target = "DelayGoto 50 @y", ExtraTarget = "GIVE 金币 1" },
            // ④ 上接：连跑两次（每次强制到点）⇒ @y 是否又被双触发
            new() { Name = "delaygoto_rearm_first_two_runs", Main = "DelayGoto 50 @x", Target = "DelayGoto 50 @y", ExtraTarget = "GIVE 金币 1", Runs = 2 },
            // ⑤ 标签内 ClearDelayGoto（首动作）⇒ 只清 TimeGoto；DelayCall 半边应仍触发
            new() { Name = "clear_delaygoto_first", Main = "DelayGoto 50 @x", Target = "ClearDelayGoto\r\nGIVE 金币 1" },
            // ⑥ TimeGotoNpc 非 IMerchant ⇒ 强转抛异常被吞，当 tick 的 DelayCall 检查被跳过
            new() { Name = "timegoto_non_merchant", Main = "DelayGoto 50 @x", Target = "GIVE 金币 1" , ReplaceTimeGotoNpcWithNormNpc = true },
            // ⑦ 接上：下一次到点 ⇒ DelayCall 半边（FindMerchant 命中）应补触发
            new() { Name = "timegoto_non_merchant_next_tick", Main = "DelayGoto 50 @x", Target = "GIVE 金币 1", ReplaceTimeGotoNpcWithNormNpc = true, Runs = 2 },
            // ⑧ 未到点对照
            new() { Name = "not_due_control", Main = "DelayGoto 50 @x", Target = "GIVE 金币 1", ForceDue = false },
            // ⑨ 直接执行 @y（无 #IF 的 #ACT 标签）——验证 @y 本身可跑
            // ⑩ 单独执行 ClearDelayGoto（@y 首动作）⇒ 预检应显示 TimeGoto 清、DelayCall 保留
            new() { Name = "clear_isolated", Main = "DelayGoto 50 @x", Target = "GIVE 金币 1", ExtraTarget = "ClearDelayGoto", DirectLabel = "@y", ForceDue = false },
            new() { Name = "direct_y_control", Main = "DelayGoto 50 @x", Target = "GIVE 金币 1", ExtraTarget = "GIVE 金币 1", DirectLabel = "@y", ForceDue = false },
        };
        foreach (var c in cases)
        {
            Console.WriteLine(RunCase(c, tmp, envir, net));
        }
        return 0;
    }
}
