using System.Runtime;
using System;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace BotSrv
{
    internal class Program
    {
        private static async Task Main(string[] args)
        {
            Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
            // 卡 `botsrv-selftest-prefix-fallthrough`：自检入口登记表（唯一事实源）。
            // 首参以 `--selftest-` 开头但不在表内（拼错/改名/新增未登记）⇒ 打 usage + exit 2，
            // 绝不落到下面 `new AppServer()` / `StartAsync` 真起服务（占端口、连栈、拉假人）。
            if (IsSelfTestArg(args))
            {
                Func<int> run = FindSelfTest(args[0]);
                if (run == null)
                {
                    WriteSelfTestUsage();
                    System.Environment.Exit(2);
                }
                System.Environment.Exit(run());
            }
            // 进程级兜底：线程入口/事件处理器之外的遗漏路径（例如 runThread 之外的线程）至少在
            // fatal.ndjson 留一行，并计入 unhandled_exception；未观察 Task 同理。
            AppDomain.CurrentDomain.UnhandledException += (sender, e) =>
                BotErrorCensus.OnUnhandledException(e.ExceptionObject as System.Exception);
            TaskScheduler.UnobservedTaskException += (sender, e) =>
            {
                BotErrorCensus.OnUnobservedTaskException(e.Exception);
                e.SetObserved();
            };
            GCSettings.LargeObjectHeapCompactionMode = GCLargeObjectHeapCompactionMode.CompactOnce;
            GCSettings.LatencyMode = GCSettings.IsServerGC ? GCLatencyMode.Batch : GCLatencyMode.Interactive;
            // P0-1：仅非 selftest 服务启动路径在此注册 FirstChanceException topN（默认 off）。
            MemExcTop.InitFromEnvironment();
            AppServer serviceRunner = new AppServer();
            await serviceRunner.StartAsync(CancellationToken.None);
        }

        // 自检入口登记表（卡 `botsrv-selftest-prefix-fallthrough`）：每项都必须是
        // 「不启动服务/不连端口」的无栈自检；新增入口只改这张表（分派与 usage 自动跟随）。
        internal static readonly (string Name, Func<int> Run)[] SelfTests =
        {
            // M-2（reviewer-5 76e433f0）：attacker 精确选择的无栈自检入口（不启动服务/不连端口）。
            ("--selftest-attackrole", AttackRoleSelfCheck.Run),
            // M3⑤（T-29 家族扩展）：商店夹具 op/分支/价格纯函数的无栈自检（不启动服务/不连端口）。
            ("--selftest-shopseq", ShopSeqSelfCheck.Run),
            // M3⑧（T-46 家族扩展）：行会/攻城夹具 步解析/角色判定/分支归类 纯函数的无栈自检（不启动服务/不连端口）。
            ("--selftest-guildcastle", GuildCastleSeqSelfCheck.Run),
            // M3⑨（T-45 家族扩展）：英雄/宠物夹具 步解析/角色判定/分支归类 纯函数的无栈自检（不启动服务/不连端口）。
            ("--selftest-heropet", HeroPetSeqSelfCheck.Run),
            // M3⑥（T-41 家族扩展）：任务夹具 步解析/分支归类/说词抽取 纯函数的无栈自检（不启动服务/不连端口）。
            ("--selftest-questseq", QuestSeqSelfCheck.Run),
            // M3④（T-22/T-29 家族扩展）：掉落/经验夹具 attacker 选择/击杀归类/字段抽取/行组装 纯函数的无栈自检（不启动服务/不连端口）。
            ("--selftest-dropseq", DropExpSeqSelfCheck.Run),
            // 卡 `openmir2-botsrv-attacker-no-target-positioning`（P3 测具）：攻击器目标选取
            // （邻格贴怪/视野走近/无怪等待/族判定/8 向往返）纯函数的无栈自检（不启动服务/不连端口）。
            ("--selftest-attacktarget", AttackerTargetSelfCheck.Run),
            // M3⑦（T-43 家族扩展）：组队/交易夹具 步解析/角色判定/分支归类 纯函数的无栈自检（不启动服务/不连端口）。
            ("--selftest-pairtrade", PairTradeSeqSelfCheck.Run),
            // M3⑩（T-44 家族扩展）：元宝寄售夹具 步解析/角色判定/分支归类 纯函数的无栈自检（不启动服务/不连端口）。
            ("--selftest-selloff", SellOffSeqSelfCheck.Run),
            // M3 RNG 场景驱动器（T-59 家族扩展）：固定动作序列解析 / 固定怪 key / 场景描述件行组装
            // 纯函数的无栈自检（不启动服务/不连端口）。
            ("--selftest-sceneseq", SceneSeqSelfCheck.Run),
            // 压测动作探针坐标口径（卡 `openmir2-botsrv-action-probe-turn-coords`）：服务端驱动位移后的
            // 探针坐标跟随 + 重入落点刷新（不启动服务/不连端口）。
            ("--selftest-probecoords", ProbeCoordsSelfCheck.Run),
            // 场景空 Actor 健壮性（卡 `openmir2-botsrv-autoplay-nre`）：null 槽位跳过 + MySelf 快照
            // + 未知 actor 帧的显式跳过（照抄冻结 Delphi 客户端 PlayScn.pas:3670-3690 语义）。
            ("--selftest-scene-null", SceneGuardSelfCheck.Run),
            // 卡 `openmir2-botsrv-recv-thread-nre`：错误类别普查的逐类牙（不启动服务/不连端口）。
            ("--selftest-error-census", ErrorCensusSelfCheck.Run),
            // 卡 `openmir2-botsrv-decode-compat`：Ability 52 / ClientItem 621 解码兼容的牙
            // （不启动服务/不连端口；含静默全零拒绝与旧分派计数负例）。
            ("--selftest-decode-compat", DecodeCompatSelfCheck.Run),
            // 卡 `openmir2-botsrv-useitems-null`：UseItems 空槽语义（FillChar 14 槽）+ 202/203
            // 消费点判空（空槽帧不 NRE，recv 类别不涨；真实物品帧照常落槽）。
            ("--selftest-useitems-null", UseItemsNullSelfCheck.Run),
            // 卡 `openmir2-botsrv-mousetimer-firstindex-aoore`：MouseTimerTimer 耐久告警循环
            // 边界 13..0（首下标 Length-1、下界 0）的牙；不接线、不改 g_gcGeneral 初值（A4）。
            ("--selftest-mousetimer", MouseTimerSelfCheck.Run),
            // 卡 `openmir2-botsrv-shared-state-locks`：跨 bot 共享态（MySelf 线程本地 /
            // ActorList 细粒度锁）的牙（不启动服务/不连端口）。
            ("--selftest-shared-state", SharedStateSelfCheck.Run),
            // 卡 `openmir2-botsrv-loginconns-buffer`：登录连接明细落盘复用缓冲 + 输出逐字节等价的牙
            // （不启动服务/不连端口；含旧实现复刻 diff=0、golden SHA256、缩容截断、单次分配量）。
            ("--selftest-loadmetrics", LoadMetricsSelfCheck.Run),
            // 卡 `openmir2-botsrv-recv-null-leftworld-gate`：类级门禁（per-bot `_leftWorld`）的离线牙
            // （不启动服务/不连端口；L1–L6 + L7a/L7b）。
            ("--selftest-leftworld-gate", LeftWorldGateSelfCheck.Run),
            // 卡 `openmir2-botsrv-recv-null-residual`：软关后残留排队帧在 `MShare.MySelf == null`
            // 上下文里的确定性离屏复现（不启动服务/不连端口；红→绿牙 + 非 null 路径等价牙）。
            ("--selftest-recv-null-context", RecvNullContextSelfCheck.Run),
            // 卡 `openmir2-botsrv-selchr-relogin-valid-reset`：churn 重登卡死（ClearChrs 未复位 Valid
            // ⇒ 重登不发 CM_SELCHR 干等 30s）与 select/落槽同源的离线牙（不启动服务/不连端口）。
            ("--selftest-selchr-relogin", SelChrReloginSelfCheck.Run),
            // 卡 `openmir2-botsrv-notifyevent-race`：SceneBase.DoNotifyEvent 回调清空竞态
            // （先摘除后锁外调用 + tick 回绕安全）的无栈自检（不启动服务/不连端口）。
            ("--selftest-notifyevent-race", NotifyEventRaceSelfCheck.Run),
            // 卡 `openmir2-botsrv-mem-gauge`（Phase0）：入世内存仪表（queue/socket/actor/TMap）的离线牙
            // （不启动服务/不连端口；MIR2_BOT_MEM_GAUGE=1 才有 mem_gauge.ndjson）。
            ("--selftest-mem-gauge", MemGaugeSelfCheck.Run),
            // 卡 `openmir2-botsrv-inworld-mem`：入世内存结构优化（MapInfo 共享/COW、切场景关旧
            // select socket、queue 有界、Actor 惰性、TChrMsg 大容量 trim）的离线牙（不启动服务/不连端口）。
            ("--selftest-inworld-mem", InWorldMemSelfCheck.Run),
            // 卡 `botsrv-selftest-prefix-fallthrough`：本分派的回归牙（24 个既有入口仍可精确分派、
            // 未登记前缀必拒、非自检参数不受影响；不启动服务/不连端口）。
            ("--selftest-dispatch", SelfTestDispatchSelfCheck.Run),
        };

        /// <summary>首参是否为 `--selftest-` 前缀（**大小写不敏感**：`--SELFTEST-*`/`--Selftest-*` 也进分派，
        /// 否则未登记的自检名按原大小写绕过前缀拒绝、落到 StartAsync 真起服务）。</summary>
        internal static bool IsSelfTestArg(string[] args)
        {
            return args.Length > 0 && args[0].StartsWith("--selftest-", StringComparison.OrdinalIgnoreCase);
        }

        /// <summary>在登记表里**逐字精确**（Ordinal）找入口；未登记返回 null（调用方必须 fail-fast，
        /// 不得起服务）。大小写不敏感只用于前缀判定，名字匹配保持精确——`--selftest-AttackRole`
        /// 仍按未登记拒绝，既有 24 名的行为/退出码不受影响。</summary>
        internal static Func<int> FindSelfTest(string name)
        {
            foreach (var st in SelfTests)
            {
                if (st.Name == name)
                {
                    return st.Run;
                }
            }
            return null;
        }

        /// <summary>未登记/拼错/大小写不符的 `--selftest-*` ⇒ true（应打 usage 并 exit 2）。</summary>
        internal static bool WouldRejectSelfTestArgs(string[] args)
        {
            return IsSelfTestArg(args) && FindSelfTest(args[0]) == null;
        }

        private static void WriteSelfTestUsage()
        {
            Console.Error.WriteLine($"BotSrv: unknown self-test argument; {SelfTests.Length} registered:");
            foreach (var st in SelfTests)
            {
                Console.Error.WriteLine("  " + st.Name);
            }
            Console.Error.WriteLine("unknown --selftest-* is rejected with exit 2 and never starts the service.");
        }
    }
}
