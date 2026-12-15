using BotSrv.Player;
using OpenMir2;
using OpenMir2.Packets.ClientPackets;
using System;

namespace BotSrv.Scenes.Scene
{
    public class SelectChrScene : SceneBase
    {

        private readonly ScoketClient ClientSocket;
        private int NewIndex = 0;
        private readonly SelChar[] ChrArr;

        public SelectChrScene(RobotPlayer robotClient) : base(SceneType.SelectChr, robotClient)
        {
            ChrArr = new SelChar[2];
            ChrArr[0].UserChr = new UserCharacterInfo();
            ChrArr[1].UserChr = new UserCharacterInfo();
            NewIndex = 0;
            ClientSocket = new ScoketClient(ScoketClient.TagSelect);
            ClientSocket.OnConnected += CSocketConnect;
            ClientSocket.OnDisconnected += CSocketDisconnect;
            ClientSocket.OnReceivedData += CSocketRead;
            ClientSocket.OnError += CSocketError;
        }

        public override void OpenScene()
        {
            ConnectionStep = ConnectionStep.QueryChr;
            ClientSocket.Connect(MShare.SelChrAddr, MShare.SelChrPort);
        }

        internal ScoketClient ClientSocketForTest => ClientSocket;

        public override void CloseScene()
        {
            ClearNotifyEvent();
            CloseSocket();
        }

        /// <summary>A3⑤ churn 重登（卡 openmir2-botload-logout-churn-device-impl）：复位选角场景的
        /// 连接与角色缓存——离场时排的 CloseSocket 必须先清掉，否则重登进本场景的第一个 tick
        /// 会把刚建好的 selgate 连接关掉（重登必卡死）。</summary>
        internal void ResetForChurn()
        {
            ClearNotifyEvent();
            ConnectionStep = ConnectionStep.QueryChr;
            ClearChrs();
            ClientSocket.Disconnect();
        }

        private void SendSelChr(string chrname)
        {
            if (string.IsNullOrEmpty(chrname))
            {
                return;
            }
            RobotClient.ChrName = chrname;
            CommandMessage msg = Messages.MakeMessage(Messages.CM_SELCHR, 0, 0, 0, 0);
            SendSocket(EDCode.EncodeMessage(msg) + EDCode.EncodeString(RobotClient.LoginId + "/" + chrname));
            LogService.Info($"选择角色 {chrname}");
        }

        private void SendDelChr(string chrname)
        {
            CommandMessage msg = Messages.MakeMessage(Messages.CM_DELCHR, 0, 0, 0, 0);
            SendSocket(EDCode.EncodeMessage(msg) + EDCode.EncodeString(chrname));
        }

        private void ClearChrs()
        {
            // 卡 `openmir2-botsrv-selchr-relogin-valid-reset`：Valid 必须随名字一起复位。
            // 旧实现只清 Name 不清 Valid ⇒ 重登（第二次 SM_QUERYCHR）时 0 号槽仍 stale-valid，
            // 解析出的角色被放进 1 号槽，而发送读 0 号槽（已清空）⇒ SendSelChr("") 静默 return，
            // 重登干等 30s 超时（churn 重登全 timeout 的装置侧根因；定位见
            // E:/UserTemp/relogin-diag-20261210/relogin-locate-20261210.md）。
            for (int i = 0; i < ChrArr.Length; i++)
            {
                ChrArr[i].UserChr.Name = "";
                ChrArr[i].Valid = false;
            }
        }

        private void AddChr(int index, string uname, int job, int hair, int level, int sex)
        {
            // 落槽与 select 同源：服务端下发的第 i 个角色固定落 ChrArr[i]（2 角色场景不得错位）。
            // Valid 是槽占用不变量：ClearChrs 未复位时该槽 stale-valid ⇒ 拒绝落槽（fail-closed），
            // 牙 `--selftest-selchr-relogin` 的 S2 就钉它（删 ClearChrs 的 Valid 复位 ⇒ 重登发不出 CM_SELCHR ⇒ 红）。
            if (index < 0 || index >= ChrArr.Length || ChrArr[index].Valid)
            {
                return;
            }
            ChrArr[index].UserChr.Name = uname;
            ChrArr[index].Valid = true;
        }

        private void MakeNewChar(int index)
        {
            NewIndex = index;
            ChrArr[NewIndex].Valid = true;
        }

        public override void PlayScene()
        {
            //if (MShare.g_boOpenAutoPlay && (MShare.g_nAPReLogon == 2))
            //{
            //    if (MShare.GetTickCount() - MShare.g_nAPReLogonWaitTick > MShare.g_nAPReLogonWaitTime)
            //    {
            //        MShare.g_nAPReLogonWaitTick = MShare.GetTickCount();
            //        MShare.g_nAPReLogon = 3;
            //        SendSelChr(robotClient.m_sChrName);
            //    }
            //}
        }

        public void ClientGetReceiveChrs(string body)
        {
            string chrname = string.Empty;
            string job = string.Empty;
            string hair = string.Empty;
            string level = string.Empty;
            string sex = string.Empty;
            if (MShare.OpenAutoPlay && (MShare.g_nAPReLogon == 1))
            {
                MShare.g_nAPReLogon = 2;
                MShare.g_nAPReLogonWaitTick = MShare.GetTickCount();
                MShare.g_nAPReLogonWaitTime = 5000 + RandomNumber.GetInstance().Random(10) * 1000;
            }
            ClearChrs();
            // 新账号没有角色时服务端回空 body：DeCodeString("") 会抛 ArgumentNullException，
            // 导致机器人卡在查询角色、走不到下面的「无角色则建角」分支（2026-10-10 C 线修复）
            string str = string.IsNullOrEmpty(body) ? string.Empty : EDCode.DeCodeString(body);
            int select = 0;
            int nChrCount = 0;
            // 按服务端索引 i 逐个解析落槽（上限 = 槽数 2）。旧实现只解析 1 个（i < 1），
            // 2 角色时 select 与落槽不同源（卡 `openmir2-botsrv-selchr-relogin-valid-reset` ②）。
            for (int i = 0; i < ChrArr.Length; i++)
            {
                if (string.IsNullOrEmpty(str))
                {
                    break;
                }
                str = HUtil32.GetValidStr3(str, ref chrname, HUtil32.Backslash);
                str = HUtil32.GetValidStr3(str, ref job, HUtil32.Backslash);
                str = HUtil32.GetValidStr3(str, ref hair, HUtil32.Backslash);
                str = HUtil32.GetValidStr3(str, ref level, HUtil32.Backslash);
                str = HUtil32.GetValidStr3(str, ref sex, HUtil32.Backslash);
                if ((!string.IsNullOrEmpty(chrname)) && (!string.IsNullOrEmpty(level)) && (!string.IsNullOrEmpty(sex)))
                {
                    if (chrname[0] == '*')
                    {
                        select = i;
                        chrname = chrname[1..];
                    }
                    AddChr(i, chrname, HUtil32.StrToInt(job, 0), HUtil32.StrToInt(hair, 0), HUtil32.StrToInt(level, 0), HUtil32.StrToInt(sex, 0));
                    nChrCount++;
                }
            }
            if (nChrCount > 0)
            {
                if (MShare.g_boStopAfterCharCreated)
                {
                    // M3 预热相根因修（白名单 T-29 扩展；owner 2026-10-12 19:20）：
                    // 只建号，**不发 CM_SELCHR**——若进了世界，`run_bots` 的 Stop-Process 会被 GameSvr
                    // 当成真实下线，走 `WorldServer.SaveHumanRcd`（异步）把预热末态写回、覆盖随后的 SQL
                    // pin ⇒ 「首轮只 pin 1/2」的真根因。默认 false = 原行为（逐字节不变）。
                    LogService.Info($"预热建角完成（StopAfterCharCreated；不进世界） {ChrArr[select].UserChr.Name}");
                    return;
                }
                SendSelChr(ChrArr[select].UserChr.Name);
            }
            else
            {
                SetNotifyEvent(NewChr, 1000);
            }
        }

        private void NewChr()
        {
            ConnectionStep = ConnectionStep.NewChr;
            SelectChrCreateNewChr(RobotClient.ChrName);
        }

        private void SelectChrCreateNewChr(string sChrName)
        {
            byte sHair;
            byte sJob;
            byte sSex;
            if (MShare.g_boFixedNewChr)
            {
                // M3 跨侧对拍夹具确定性（T-6）：固定建角输入，使 C# 侧与 Rust 侧跑同一序列。
                // 默认关闭时走下面的原随机路径（逐字节保持改动前行为）。
                sHair = (byte)MShare.g_nNewChrHair;
                sJob = (byte)MShare.g_nNewChrJob;
                sSex = (byte)MShare.g_nNewChrSex;
            }
            else
            {
                sHair = 0;
                switch (RandomNumber.GetInstance().Random(1))
                {
                    case 0:
                        sHair = 2;
                        break;
                    case 1:
                        switch (new Random(1).Next())
                        {
                            case 0:
                                sHair = 1;
                                break;
                            case 1:
                                sHair = 3;
                                break;
                        }
                        break;
                }
                sJob = (byte)RandomNumber.GetInstance().Random(2);
                sSex = (byte)RandomNumber.GetInstance().Random(1);
            }
            SendNewChr(RobotClient.LoginId, sChrName, sHair, sJob, sSex);
            LogService.Info($"创建角色 {sChrName}");
        }

        public void ClientGetStartPlay(string body)
        {
            LogService.Info("准备进入游戏");
            string addr = string.Empty;
            string Str = EDCode.DeCodeString(body);
            string sport = HUtil32.GetValidStr3(Str, ref addr, HUtil32.Backslash);
            MShare.RunServerPort = HUtil32.StrToInt(sport, 0);
            MShare.RunServerAddr = addr;
            MShare.ConnectionStep = ConnectionStep.Play;
        }

        private void CloseSocket()
        {
            ClientSocket.Disconnect(notifyClosed: false);
        }

        public void ClientGetReconnect(string body)
        {
            //string addr = string.Empty;
            //string sport = string.Empty;
            //string Str = EDcode.DeCodeString(body);
            //sport = HUtil32.GetValidStr3(Str, ref addr, HUtil32.Backslash);
            //MShare.g_boServerChanging = true;
            //MShare.g_ConnectionStep = TConnectionStep.cnsPlay;
            //CloseSocket();//断开游戏网关链接
            //ClientSocket.Host = addr;
            //ClientSocket.Port = HUtil32.StrToInt(sport, 0);
            //ClientSocket.Connect();
            //robotClient.SocStr = string.Empty;
            //robotClient.BufferStr = string.Empty;
        }

        private void SendNewChr(string uid, string uname, byte shair, byte sjob, byte ssex)
        {
            CommandMessage msg = Messages.MakeMessage(Messages.CM_NEWCHR, 0, 0, 0, 0);
            SendSocket(EDCode.EncodeMessage(msg) + EDCode.EncodeString(uid + "/" + uname + "/" + shair + "/" + sjob + "/" + ssex));
        }

        public void SendQueryChr()
        {
            ConnectionStep = ConnectionStep.QueryChr;
            CommandMessage DefMsg = Messages.MakeMessage(Messages.CM_QUERYCHR, 0, 0, 0, 0);
            SendSocket(EDCode.EncodeMessage(DefMsg) + EDCode.EncodeString(RobotClient.LoginId + "/" + RobotClient.Certification));
            LogService.Info("查询角色.");
        }

        private void SendSocket(string sendstr)
        {
            if (ClientSocket.IsConnected)
            {
                ClientSocket.SendText($"#1{sendstr}!");
            }
            else
            {
                LogService.Warn($"Socket Close {ClientSocket.RemoteEndPoint}");
            }
        }

        #region Socket Events

        private void CSocketConnect(object sender, DSCClientConnectedEventArgs e)
        {
            MShare.ServerConnected = true;
            if (ConnectionStep == ConnectionStep.QueryChr)
            {
                SetNotifyEvent(SendQueryChr, 1000);
                ConnectionStep = ConnectionStep.SelChr;
            }
            LogService.Info($"连接角色网关:[{MShare.SelChrAddr}:{MShare.SelChrPort}]");
        }

        private void CSocketDisconnect(object sender, DSCClientConnectedEventArgs e)
        {
            MShare.ServerConnected = false;
            if (MShare.g_SoftClosed)
            {
                MShare.g_SoftClosed = false;
            }
        }

        private void CSocketError(object sender, DSCClientErrorEventArgs e)
        {
            switch (e.ErrorCode)
            {
                case System.Net.Sockets.SocketError.ConnectionRefused:
                    LogService.Warn($"角色服务器[{ClientSocket.RemoteEndPoint}拒绝链接...");
                    break;
                case System.Net.Sockets.SocketError.ConnectionReset:
                    LogService.Warn($"角色服务器[{ClientSocket.RemoteEndPoint}关闭连接...");
                    break;
                case System.Net.Sockets.SocketError.TimedOut:
                    LogService.Warn($"角色服务器[{ClientSocket.RemoteEndPoint}链接超时...");
                    break;
            }
        }

        private void CSocketRead(object sender, DSCClientDataInEventArgs e)
        {
            string sData = HUtil32.GetString(e.Buff, 0, e.BuffLen);
            if (!string.IsNullOrEmpty(sData))
            {
                BotShare.ClientMgr.AddPacket(RobotClient.SessionId, sData);
            }
        }

        #endregion

    }

    public struct SelChar
    {
        public bool Valid;
        public UserCharacterInfo UserChr;
    }

    public class UserCharacterInfo
    {
        public string Name;
    }
}