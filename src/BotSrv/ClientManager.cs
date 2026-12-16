using BotSrv.Objects;
using BotSrv.Player;
using OpenMir2;
using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Channels;
using System.Threading.Tasks;

namespace BotSrv
{
    public class ClientManager
    {

        private int g_dwProcessTimeMin = 0;
        private int g_dwProcessTimeMax = 0;
        private int g_nPosition = 0;
        private int dwRunTick = 0;
        private int AutoRunTick = 0;
        private readonly ConcurrentDictionary<string, RobotPlayer> _clients;
        private readonly IList<RobotPlayer> _clientList;
        private readonly IList<AutoPlayRunTime> _autoList;
        // 卡 openmir2-botsrv-recv-thread-nre（A6）：`_clientList` / `_autoList` 是普通 List，
        // 写者来自两个线程——runThread（AddClient / Run / RunAutoPlay）与收包线程（SocketError →
        // DelClient）。不加锁时 List 内部状态会被并发改坏（AOORE/InvalidOperationException）。
        // 读写都走这把锁；迭代前取快照，避免持锁跑挂机轮次。
        private readonly object _clientSync = new object();
        private readonly Channel<RecvicePacket> _reviceQueue;
        internal const int DefaultRecvQueueCapacity = 32768;
        private readonly int _queueCapacity;
        // P3 IW-9：CancellationToken 是 struct 不能直接标 volatile；Start 在服务启动前单线程赋值，
        // 慢路径若窗口内读到 None，Stop 的 Writer.TryComplete() 仍会解除 WriteAsync 并走
        // ChannelClosedException/OperationCanceledException 分支计数，不挂死（窗口观察 queue_closed_drops）。
        private CancellationToken _stoppingToken = CancellationToken.None;
        internal int QueueCapacityForTest => _queueCapacity;
        internal static Action<RecvicePacket> ProcessedPacketHookForTest;

        private static int ResolveRecvQueueCapacity()
        {
            string raw = Environment.GetEnvironmentVariable("MIR2_BOT_RECV_QUEUE_CAP");
            if (string.IsNullOrWhiteSpace(raw)) return DefaultRecvQueueCapacity;
            if (int.TryParse(raw.Trim(), out int cap) && cap > 0) return cap;
            BotErrorCensus.SafeLog(() => LogService.Warn("MIR2_BOT_RECV_QUEUE_CAP 非法，回退默认 " + DefaultRecvQueueCapacity + "：" + raw));
            return DefaultRecvQueueCapacity;
        }

        public ClientManager()
        {
            _clientList = new List<RobotPlayer>();
            _autoList = new List<AutoPlayRunTime>();
            _clients = new ConcurrentDictionary<string, RobotPlayer>();
            _queueCapacity = ResolveRecvQueueCapacity();
            _reviceQueue = Channel.CreateBounded<RecvicePacket>(new BoundedChannelOptions(_queueCapacity)
            {
                SingleReader = true,
                SingleWriter = false,
                FullMode = BoundedChannelFullMode.Wait,
                AllowSynchronousContinuations = false,
            });
            MemGauge.QueueConfigured(_queueCapacity);
        }

        public Task Start(CancellationToken stoppingToken)
        {
            _stoppingToken = stoppingToken;
            BotErrorCensus.SafeLog(() => LogService.Info("消息处理线程启动..."));
            return ProcessReviceMessage(stoppingToken);
        }

        public void Stop(CancellationToken stoppingToken)
        {
            _reviceQueue.Writer.TryComplete();
        }

        private async Task ProcessReviceMessage(CancellationToken stoppingToken)
        {
            while (await _reviceQueue.Reader.WaitToReadAsync(stoppingToken))
            {
                if (_reviceQueue.Reader.TryRead(out RecvicePacket message))
                {
                    MemGauge.QueueDequeued();
                    ProcessOnePacket(message);
                }
            }
        }

        /// <summary>收包线程的 per-packet 处理。**所有异常必须在这里分类计数**（N1 的 3.95 万条
        /// `[ERR] Object reference not set` 以前只进日志、不进 `internal_errors`）。</summary>
        // 卡 `openmir2-botsrv-myself-wiring-tooth`：改为 internal 只为自检直接钉住
        // 「按包设置/恢复 MShare.MySelf」的接线；生产逻辑不变。
        internal void ProcessOnePacket(RecvicePacket message)
        {
            InvokeProcessedPacketHook(message);
            RunPacketGuard(() =>
            {
                if (_clients.TryGetValue(message.SessionId, out RobotPlayer client))
                {
                    // per-packet per-bot 上下文（卡 `openmir2-botsrv-shared-state-locks`）：
                    // 收包线程处理多个 bot，`MShare.MySelf` 必须按本包的 bot 设置，处理完恢复。
                    THumActor prev = MShare.MySelf;
                    MShare.MySelf = client.MyActor;
                    try
                    {
                        client.ProcessPacket(message.ReviceData);
                    }
                    finally
                    {
                        MShare.MySelf = prev;
                    }
                }
            });
        }

        /// <summary>P3 IW-8：测试 hook 正常路径每包可调用；若 hook 自身抛异常，finally 立即复位
        /// 静态 hook，避免异常路径污染后续自检/同进程调用（生产 hook 为 null，无额外分支）。</summary>
        private static void InvokeProcessedPacketHook(RecvicePacket message)
        {
            Action<RecvicePacket> hook = ProcessedPacketHookForTest;
            if (hook == null) return;
            bool completed = false;
            try
            {
                hook(message);
                completed = true;
            }
            finally
            {
                if (!completed)
                {
                    ProcessedPacketHookForTest = null;
                }
            }
        }

        /// <summary>收包线程异常护栏（自检直接注入本方法证明「每类 +1」）。
        /// 计数走 `LoadMetrics.InternalError(category)` ⇒ `internal_errors` 与 census 同步增长。</summary>
        internal static void RunPacketGuard(Action action)
        {
            try
            {
                action();
            }
            catch (Exception ex)
            {
                LoadMetrics.InternalError(BotErrorCensus.RecvPacketCategory(ex));
                BotErrorCensus.SafeLog(() => LogService.Error(ex));
            }
        }

        public void AddPacket(string sessionId, string reviceData)
        {
            RecvicePacket clientPacket = new RecvicePacket();
            clientPacket.SessionId = sessionId;
            clientPacket.ReviceData = reviceData;
            if (_reviceQueue.Writer.TryWrite(clientPacket))
            {
                MemGauge.QueueEnqueued();
                return;
            }
            MemGauge.QueueWaitStarted();
            try
            {
                _reviceQueue.Writer.WriteAsync(clientPacket, _stoppingToken).AsTask().GetAwaiter().GetResult();
                MemGauge.QueueEnqueued();
            }
            catch (ChannelClosedException)
            {
                MemGauge.QueueClosedDrop();
            }
            catch (OperationCanceledException)
            {
                MemGauge.QueueClosedDrop();
            }
        }

        /// <summary>
        /// Phase0/AOI-HIST 只读采样：在册 bot 的 PlayScene.ActorList.Count 总/最大/最小 + 固定宽直方图
        /// + per-map 聚合（仅 MemGauge on 时调用；hist/maps 由调用方分配/清空，本方法不保留 bot 引用）。
        /// </summary>
        internal (int bots, int total, int max, int min) SampleActorCountsForGauge(
            int[] hist, Dictionary<string, MemGauge.AoiMapAgg> maps)
        {
            RobotPlayer[] snapshot;
            lock (_clientSync)
            {
                snapshot = new RobotPlayer[_clientList.Count];
                for (int i = 0; i < snapshot.Length; i++)
                {
                    snapshot[i] = _clientList[i];
                }
            }
            int bots = 0, total = 0, max = 0, min = int.MaxValue;
            for (int i = 0; i < snapshot.Length; i++)
            {
                var bot = snapshot[i];
                if (bot == null) continue;
                var scene = bot.PlayScene;
                if (scene == null) continue;
                int c = scene.ActorCountLocked();
                bots++;
                total += c;
                if (c > max) max = c;
                if (c < min) min = c;
                if (hist != null)
                {
                    int bucket = c / MemGauge.AoiHistWidth;
                    if (bucket >= MemGauge.AoiHistOverflowBucket) bucket = MemGauge.AoiHistOverflowBucket;
                    if (bucket >= 0 && bucket < hist.Length) hist[bucket]++;
                }
                if (maps != null)
                {
                    string mapKey = "__none__";
                    var map = bot.Map;
                    if (map != null)
                    {
                        string rawMap = Volatile.Read(ref map.m_sCurrentMap);
                        mapKey = MemGauge.NormalizeAoiMapName(rawMap);
                    }
                    if (!maps.TryGetValue(mapKey, out MemGauge.AoiMapAgg agg))
                    {
                        agg = new MemGauge.AoiMapAgg();
                        maps[mapKey] = agg;
                    }
                    agg.Bots++;
                    agg.Sum += c;
                    if (c < agg.Min) agg.Min = c;
                    if (c > agg.Max) agg.Max = c;
                }
            }
            return (bots, total, max, bots > 0 ? min : 0);
        }

        public void AddClient(string sessionId, RobotPlayer objClient)
        {
            lock (_clientSync)
            {
                _autoList.Add(new AutoPlayRunTime()
                {
                    SessionId = sessionId,
                    RunTick = HUtil32.GetTickCount()
                });
                _clientList.Add(objClient);
            }
            _clients.TryAdd(sessionId, objClient);
        }

        public void DelClient(string sessionId)
        {
            _clients.TryRemove(sessionId, out RobotPlayer robotClient);
            lock (_clientSync)
            {
                for (int i = 0; i < _autoList.Count; i++)
                {
                    if (_autoList[i].SessionId == sessionId)
                    {
                        _autoList.RemoveAt(i);
                        break;
                    }
                }
                if (robotClient != null)
                {
                    _clientList.Remove(robotClient);
                }
            }
            if (robotClient != null)
            {
                LogService.Info("机器人[{0}] 会话ID:{1}]掉线或断开链接.", robotClient.ChrName, sessionId);
            }
        }

        public void Run()
        {
            dwRunTick = HUtil32.GetTickCount();
            bool boProcessLimit = false;
            // 快照后迭代：收包线程的 DelClient 会并发改 `_clientList`（A6）。
            RobotPlayer[] clients;
            lock (_clientSync)
            {
                clients = new RobotPlayer[_clientList.Count];
                _clientList.CopyTo(clients, 0);
            }
            for (int i = g_nPosition; i < clients.Length; i++)
            {
                // **逐个假人**兜异常（不要把 try 包在整段循环外）：假人的挂机/移动层建立在跨假人共享的
                // MShare.* 上，N 个假人会互相踩（实测 500 档 internal_errors 一路涨到 1248+）。
                // 包在循环外时，一个假人抛异常就**中断整轮**——后面的假人永远轮不到（实测：500 档爬到
                // 474/500 后再不动、tick 采样冻结、统计也不再落盘）。逐个兜住 ⇒ 一个坏假人不拖住其余。
                SafeRun(clients[i]);
                if (((HUtil32.GetTickCount() - dwRunTick) > 20))
                {
                    g_nPosition = i;
                    boProcessLimit = true;
                    break;
                }
            }
            if (!boProcessLimit)
            {
                g_nPosition = 0;
            }
            g_dwProcessTimeMin = HUtil32.GetTickCount() - dwRunTick;
            if (g_dwProcessTimeMin > g_dwProcessTimeMax)
            {
                g_dwProcessTimeMax = g_dwProcessTimeMin;
            }
            RunAutoPlay();
        }

        private void RunAutoPlay()
        {
            // M1③ 退出路径夹具（白名单 M1-EXIT）：关掉自动挂机（默认 false = 原行为）。
            // 挂机走位是客户端无种子 RNG 驱动的随机游走 ⇒ 存档 CX/CY 不可复现，跨侧对拍会假红。
            if (MShare.g_boDisableAutoPlay)
            {
                return;
            }
            AutoRunTick = HUtil32.GetTickCount();
            if (_autoList.Count > 0)
            {
                // 快照后迭代：DelClient（收包线程）会并发改 `_autoList`（A6）。
                AutoPlayRunTime[] autos;
                lock (_clientSync)
                {
                    autos = new AutoPlayRunTime[_autoList.Count];
                    _autoList.CopyTo(autos, 0);
                }
                for (int i = 0; i < autos.Length; i++)
                {
                    if ((AutoRunTick - autos[i].RunTick) > 800)
                    {
                        autos[i].RunTick = HUtil32.GetTickCount();
                        // 压测：进图后挂机定时器会被停掉，这里确保它一直开着（否则假人静止、收不到 +GD）
                        // 修（C6 退回补做，2026-10-11）：原来错用 `_clientList[i]`——循环变量属于 `_autoList`，
                        // 两个列表长度/顺序并不一致（增删各自独立），N 大时 `_clientList[i]` 越界 ⇒
                        // `IndexOutOfRangeException`（1000 档实测 internal_errors 十万级），而且即便不越界也**打错了假人**。
                        // 改为按本条目自己的 SessionId 取回对应假人。
                        if (_clients.TryGetValue(autos[i].SessionId, out RobotPlayer autoRobot))
                        {
                            // F4（T-12）：挂机只对**本会话自己那条连接**确认过进世界（SM_LOGON ⇒ `InWorld`）的
                            // 假人执行。旧行为只看跨假人共享的 `MShare.MySelf` ⇒ 未进世界的假人也被挂机、
                            // 日志写在共享态上，不能当作“该假人进世界”的证据（`MIR2_BOT_LEGACY_SHARED_AUTOPLAY=1` 保留旧行为做对照）。
                            if (autoRobot.InWorld || LoadMetrics.LegacySharedAutoPlay)
                            {
                                SafeRun(autoRobot, ensureAutoPlay: true);
                            }
                            else
                            {
                                LoadMetrics.AutoPlaySkippedPreWorld();
                            }
                        }
                    }
                }
            }
        }

        /// <summary>跑一个假人的一轮（可带挂机重臂），异常就地兜住 + 分类计数 + 前若干条打日志。</summary>
        private static void SafeRun(RobotPlayer robot, bool ensureAutoPlay = false)
        {
            RunBotRound(() =>
            {
                if (ensureAutoPlay)
                {
                    robot.EnsureAutoPlay();
                    robot.RunAutoPlay();
                }
                else
                {
                    robot.Run();
                }
            }, robot);
        }

        /// <summary>每假人一轮的异常护栏（自检注入本方法证明 null/index/other 三类各自 +1）。
        /// `robot` 可为 null（只在自检里），不影响计数。</summary>
        internal static void RunBotRound(Action round, RobotPlayer robot)
        {
            // per-bot 上下文（卡 `openmir2-botsrv-shared-state-locks`）：runThread 依次跑多个 bot，
            // `MShare.MySelf` 必须按本 bot 设置；本轮结束恢复（自检 robot=null ⇒ null）。
            THumActor prev = MShare.MySelf;
            MShare.MySelf = robot?.MyActor;
            try
            {
                try
                {
                    round();
                }
                catch (Exception ex)
                {
                    LoadMetrics.InternalError(BotErrorCensus.RunRoundCategory(ex));
                    if (LoadMetrics.ShouldLogInternalError())
                    {
                        // 打完整 ToString()（含堆栈）——只记 type+message 时定位不到越界点
                        // （2026-10-11 第 4 轮实测：internal_errors 非零但不知道是哪一行）。
                        string id = robot == null ? "?" : robot.LoginId;
                        BotErrorCensus.SafeLog(() => LogService.Warn("假人[" + id + "]异常被兜住[" + LoadMetrics.InternalErrors + "]："
                            + ex.ToString()));
                    }
                }
            }
            finally
            {
                MShare.MySelf = prev;
            }
        }
    }

    public struct RecvicePacket
    {
        public string SessionId;
        public string ReviceData;
    }

    public class AutoPlayRunTime
    {
        public string SessionId;
        public int RunTick;
    }
}
