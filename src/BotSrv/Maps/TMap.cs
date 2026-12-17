using BotSrv.Player;
using OpenMir2;
using System.Drawing;
using System.IO;

namespace BotSrv.Maps
{
    public class TMap : PathMap
    {
        private readonly RobotPlayer robotClient;
        public Point[] Path
        {
            get
            {
                return FPath;
            }
            set
            {
                FPath = value;
            }
        }
        private Point[] FPath;
        // R2 design: 无地图文件时所有 TMap 共享全零只读图（写前 COW 到私有实例）。
        private static readonly MapInfo[,] SharedEmptyMArr =
            new MapInfo[BotConst.MAXX * 3, BotConst.MAXY * 3];
        internal static MapInfo[,] SharedEmptyMArrForTest => SharedEmptyMArr;
        public MapInfo[,] m_MArr;
        public bool m_boChange = false;
        public Rectangle m_ClientRect;
        public Rectangle m_OClientRect;
        public Rectangle m_OldClientRect;
        public int m_nBlockLeft = 0;
        public int m_nBlockTop = 0;
        public int m_nOldLeft = 0;
        public int m_nOldTop = 0;
        public string m_sOldMap = string.Empty;
        public int m_nCurUnitX = 0;
        public int m_nCurUnitY = 0;
        public string m_sCurrentMap = string.Empty;
        public FileStream m_nCurrentMap;
        public int m_nSegXCount = 0;
        public int m_nSegYCount = 0;

        public TMap(RobotPlayer robotClient) : base()
        {
            this.robotClient = robotClient;
            m_ClientRect = new Rectangle(0, 0, 0, 0);
            m_boChange = false;
            m_sCurrentMap = "";
            m_nCurrentMap = null;
            m_nSegXCount = 0;
            m_nSegYCount = 0;
            m_nCurUnitX = -1;
            m_nCurUnitY = -1;
            m_nBlockLeft = -1;
            m_nBlockTop = -1;
            m_sOldMap = "";
            m_MArr = SharedEmptyMArr;
            MemGauge.TMapConstructed();
        }

        private MapInfo[,] EnsurePrivateMArr()
        {
            lock (this)
            {
                if (ReferenceEquals(m_MArr, SharedEmptyMArr))
                {
                    m_MArr = new MapInfo[BotConst.MAXX * 3, BotConst.MAXY * 3];
                    MemGauge.TMapMArrAllocated();
                }
                return m_MArr;
            }
        }

        public void LoadMapData(bool bFirst = false)
        {
            int X;
            int Y;
            int n;
            bool canMove;
            if (m_nCurrentMap != null)
            {
                if (m_MapBuf == null)
                {
                    //nMapSize = this.m_MapHeader.wWidth * sizeof(TMapInfo) * this.m_MapHeader.wHeight;
                    //this.m_MapBuf = AllocMem(nMapSize);
                    //FileSeek(m_nCurrentMap); switch ((byte)this.m_MapHeader.Reserved[0])
                    //{
                    //    case 6:
                    //        FileRead(m_nCurrentMap, this.m_MapBuf, nMapSize);
                    //        break;
                    //    case 2:
                    //        n = this.m_MapHeader.wWidth * sizeof(TMapInfo_2) * this.m_MapHeader.wHeight;
                    //        TempMapInfoArr2 = AllocMem(n);
                    //        FileRead(m_nCurrentMap, TempMapInfoArr2, n);
                    //        for (X = 0; X < this.m_MapHeader.wWidth * this.m_MapHeader.wHeight; X++)
                    //        {
                    //            Move(TempMapInfoArr2[X], this.m_MapBuf[X]);
                    //        }
                    //        FreeMem(TempMapInfoArr2);
                    //        break;
                    //    default:
                    //        n = this.m_MapHeader.wWidth * sizeof(TMapInfo_Old) * this.m_MapHeader.wHeight;
                    //        TempMapInfoArr = AllocMem(n);
                    //        FileRead(m_nCurrentMap, TempMapInfoArr, n);
                    //        for (X = 0; X < this.m_MapHeader.wWidth * this.m_MapHeader.wHeight; X++)
                    //        {
                    //            Move(TempMapInfoArr[X], this.m_MapBuf[X]);
                    //        }
                    //        FreeMem(TempMapInfoArr);
                    //        break;
                    //}
                }
                if (m_MapBuf != null)
                {
                    if (m_MapData.Length <= 0)
                    {
                        m_MapData = new CellParams[m_MapHeader.wWidth, m_MapHeader.wHeight];
                    }
                    for (X = 0; X < m_MapHeader.wWidth; X++)
                    {
                        n = X * m_MapHeader.wHeight;
                        for (Y = 0; Y < m_MapHeader.wHeight; Y++)
                        {
                            m_MapData[X, Y].TCellActor = false;
                            canMove = ((m_MapBuf[n + Y].wBkImg & 0x8000) + (m_MapBuf[n + Y].wFrImg & 0x8000)) == 0;
                            if (canMove)
                            {
                                m_MapData[X, Y].TerrainType = false;
                            }
                            else
                            {
                                m_MapData[X, Y].TerrainType = true;
                            }
                        }
                    }
                    ReLoadMapData(false);
                }
            }
        }

        public bool ReLoadMapData(bool IntActor = false)
        {
            bool result = false;
            if ((MShare.MySelf != null) && (m_nCurrentMap != null) && (m_MapBuf != null))
            {
                for (int nX = MShare.MySelf.CurrX - 32; nX <= MShare.MySelf.CurrX + 32; nX++)
                {
                    for (int nY = MShare.MySelf.CurrY - 32; nY <= MShare.MySelf.CurrY + 32; nY++)
                    {
                        if ((nX >= 0) && (nX < m_MapHeader.wWidth) && (nY >= 0) && (nY < m_MapHeader.wHeight))
                        {
                            m_MapData[nX, nY].TCellActor = false;
                        }
                    }
                }
                Objects.Actor[] actors = robotClient.PlayScene.SnapshotActors();
                for (int i = 0; i < actors.Length; i++)
                {
                    Objects.Actor Actor = actors[i];
                    if (Actor == MShare.MySelf)
                    {
                        continue;
                    }
                    if ((Actor.CurrX >= MShare.MySelf.CurrX - 32) && (Actor.CurrX <= MShare.MySelf.CurrX + 32) && (Actor.CurrY >= MShare.MySelf.CurrY - 32) && (Actor.CurrY <= MShare.MySelf.CurrY + 32))
                    {
                        if (Actor.Visible && Actor.m_boHoldPlace && (!Actor.Death))
                        {
                            m_MapData[Actor.CurrX, Actor.CurrY].TCellActor = true;
                        }
                    }
                }
            }
            return result;
        }

        private void LoadMapArr(int nCurrX, int nCurrY)
        {
            int nAline;
            int nLx;
            int nRx;
            int nTy;
            int nBy;
            bool gauge = MemGauge.Enabled;
            int gaugeCells = 0;
            int gaugeBtUnknownCells = 0;
            try
            {
            if (m_nCurrentMap != null)
            {
                //FillChar(m_MArr); 
                EnsurePrivateMArr();
                nLx = (nCurrX - 1) * BotConst.LOGICALMAPUNIT;
                nRx = (nCurrX + 2) * BotConst.LOGICALMAPUNIT;
                nTy = (nCurrY - 1) * BotConst.LOGICALMAPUNIT;
                nBy = (nCurrY + 2) * BotConst.LOGICALMAPUNIT;
                if (nLx < 0)
                {
                    nLx = 0;
                }
                if (nTy < 0)
                {
                    nTy = 0;
                }
                if (nBy >= m_MapHeader.wHeight)
                {
                    nBy = m_MapHeader.wHeight;
                }
                switch ((byte)m_MapHeader.Reserved[0])
                {
                    case 6:
                        nAline = MapInfo.PacketSize * m_MapHeader.wHeight;
                        for (int i = nLx; i < nRx; i++)
                        {
                            if ((i >= 0) && (i < m_MapHeader.wWidth))
                            {
                                m_nCurrentMap.Seek(MapHeader.PacketSize + (nAline * i) + (MapInfo.PacketSize * nTy), SeekOrigin.Begin);
                                byte[] readData = new byte[MapInfo.PacketSize];
                                m_nCurrentMap.Read(readData, 0, MapInfo.PacketSize);
                                m_MArr[i - nLx, 0] = new MapInfo(readData);
                                if (gauge) { gaugeCells++; gaugeBtUnknownCells++; }
                            }
                        }
                        break;
                    case 2:
                        nAline = TMapInfo_2.PacketSize * m_MapHeader.wHeight;
                        for (int i = nLx; i < nRx; i++)
                        {
                            if ((i >= 0) && (i < m_MapHeader.wWidth))
                            {
                                m_nCurrentMap.Seek(MapHeader.PacketSize + (nAline * i) + (TMapInfo_2.PacketSize * nTy), SeekOrigin.Begin);
                                for (int j = 0; j < nBy - nTy; j++)
                                {
                                    byte[] readData = new byte[TMapInfo_2.PacketSize];
                                    m_nCurrentMap.Read(readData, 0, TMapInfo_2.PacketSize);
                                    m_MArr[i - nLx, j] = new MapInfo(readData);
                                    if (gauge) gaugeCells++;
                                }
                            }
                        }
                        break;
                    default:
                        nAline = TMapInfo_Old.PacketSize * m_MapHeader.wHeight;
                        for (int i = nLx; i < nRx; i++)
                        {
                            if ((i >= 0) && (i < m_MapHeader.wWidth))
                            {
                                m_nCurrentMap.Seek(MapHeader.PacketSize + (nAline * i) + (TMapInfo_Old.PacketSize * nTy), SeekOrigin.Begin);
                                for (int j = 0; j < nBy - nTy; j++)
                                {
                                    byte[] readData = new byte[TMapInfo_Old.PacketSize];
                                    m_nCurrentMap.Read(readData, 0, readData.Length);
                                    m_MArr[i - nLx, j] = new MapInfo(readData);
                                    if (gauge) gaugeCells++;
                                }
                            }
                        }
                        break;
                }
            }
            }
            finally
            {
                if (gauge)
                {
                    MemGauge.TMapLoadArr(gaugeCells, gaugeBtUnknownCells);
                }
            }
        }

        public void ReadyReload()
        {
            m_nCurUnitX = -1;
            m_nCurUnitY = -1;
        }

        public void UpdateMapSquare(int cx, int cy)
        {
            if ((cx != m_nCurUnitX) || (cy != m_nCurUnitY))
            {
                LoadMapArr(cx, cy);
                m_nCurUnitX = cx;
                m_nCurUnitY = cy;
            }
        }

        public void UpdateMapPos_Unmark(int xx, int yy, ref int cx, ref int cy)
        {
            if ((cx == xx / BotConst.LOGICALMAPUNIT) && (cy == yy / BotConst.LOGICALMAPUNIT))
            {
                if (ReferenceEquals(m_MArr, SharedEmptyMArr)) return;
                var arr = EnsurePrivateMArr();
                int ax = xx - m_nBlockLeft;
                int ay = yy - m_nBlockTop;
                arr[ax, ay].wFrImg = (ushort)(arr[ax, ay].wFrImg & 0x7FFF);
                arr[ax, ay].wBkImg = (ushort)(arr[ax, ay].wBkImg & 0x7FFF);
            }
        }

        public void UpdateMapPos(int mx, int my)
        {
            int cx = mx / BotConst.LOGICALMAPUNIT;
            int cy = my / BotConst.LOGICALMAPUNIT;
            m_nBlockLeft = HUtil32._MAX(0, (cx - 1) * BotConst.LOGICALMAPUNIT);
            m_nBlockTop = HUtil32._MAX(0, (cy - 1) * BotConst.LOGICALMAPUNIT);
            UpdateMapSquare(cx, cy);
            if ((m_nOldLeft != m_nBlockLeft) || (m_nOldTop != m_nBlockTop) || (m_sOldMap != m_sCurrentMap))
            {
                if (m_sCurrentMap == "3")
                {
                    UpdateMapPos_Unmark(624, 278, ref cx, ref cy);
                    UpdateMapPos_Unmark(627, 278, ref cx, ref cy);
                    UpdateMapPos_Unmark(634, 271, ref cx, ref cy);
                    UpdateMapPos_Unmark(564, 287, ref cx, ref cy);
                    UpdateMapPos_Unmark(564, 286, ref cx, ref cy);
                    UpdateMapPos_Unmark(661, 277, ref cx, ref cy);
                    UpdateMapPos_Unmark(578, 296, ref cx, ref cy);
                }
            }
            m_nOldLeft = m_nBlockLeft;
            m_nOldTop = m_nBlockTop;
        }

        public void LoadMap(string sMapName, int nMx, int nMy)
        {
            MemGauge.TMapLoadMapCall();
            m_nCurUnitX = -1;
            m_nCurUnitY = -1;
            m_sCurrentMap = sMapName;
            if (m_nCurrentMap != null)
            {
                m_nCurrentMap.Close();
                m_nCurrentMap.Dispose();
                m_nCurrentMap = null;
                MemGauge.TMapLoadedExit();
            }
            bool loadCompleted = false;
            try
            {
                string sFileName = $"{MAP_BASEPATH}{m_sCurrentMap}{".map"}";
                if (File.Exists(sFileName))
                {
                    m_nCurrentMap = File.Open(sFileName, FileMode.Open, FileAccess.Read, FileShare.Read);
                    if (m_nCurrentMap != null)
                    {
                        byte[] headerData = new byte[MapHeader.PacketSize];
                        m_nCurrentMap.Read(headerData, 0, headerData.Length);
                        m_MapHeader = new MapHeader(headerData);
                        if (headerData.Length == 0)
                        {
                            m_nCurrentMap.Close();
                            m_nCurrentMap = null;
                        }
                    }
                    UpdateMapPos(nMx, nMy);
                }
                loadCompleted = true;
            }
            finally
            {
                if (loadCompleted && m_nCurrentMap != null)
                {
                    MemGauge.TMapLoadedEnter();
                }
            }
            m_sOldMap = m_sCurrentMap;
        }

        public void MarkCanWalk(int mx, int my, bool bowalk)
        {
            // P3 IW-4 设计边界：即使 bowalk=true 在共享零图上清 0x8000，也先 EnsurePrivateMArr()
            // 做 COW（M2 静态写点门要求所有写经 EnsurePrivateMArr 且写目标=robotClient.Map）；
            // 该优化（共享零图清位可 no-op）会改 COW 语义/门，留作设计边界；真机小窗以
            // tmap_marr_allocations≈1 核对（small-window v3 已覆盖，见 p3-cleanup verify）。
            int cx = mx - m_nBlockLeft;
            int cy = my - m_nBlockTop;
            if ((cx < 0) || (cy < 0))
            {
                return;
            }
            var arr = robotClient.Map.EnsurePrivateMArr();
            if (bowalk)
            {
                arr[cx, cy].wFrImg = (ushort)(arr[cx, cy].wFrImg & 0x7FFF);
            }
            else
            {
                arr[cx, cy].wFrImg = (ushort)(arr[cx, cy].wFrImg | 0x8000);
            }
        }

        public bool CanMove(int mx, int my)
        {
            int cx = mx - m_nBlockLeft;
            int cy = my - m_nBlockTop;
            if ((cx < 0) || (cy < 0))
            {
                return false;
            }
            // 上界守卫：原实现只挡了负方向，自动挂机走到地图右/下边界外时
            // m_MArr[cx, cy] 越界 ⇒ IndexOutOfRangeException 直接把 BotSrv 打崩（2026-10-10 压测实测，
            // 200 假人快爬坡下 68 个登录后崩）。压测要求假人长时间在世界里走，这条必须挡。
            var mapArr = robotClient.Map.m_MArr;
            if (mapArr == null || cx >= mapArr.GetLength(0) || cy >= mapArr.GetLength(1))
            {
                return false;
            }
            bool result = ((robotClient.Map.m_MArr[cx, cy].wBkImg & 0x8000) + (robotClient.Map.m_MArr[cx, cy].wFrImg & 0x8000)) == 0;
            if (result)
            {
                if ((robotClient.Map.m_MArr[cx, cy].btDoorIndex & 0x80) > 0)
                {
                    if ((robotClient.Map.m_MArr[cx, cy].btDoorOffset & 0x80) == 0)
                    {
                        result = false;
                    }
                }
            }
            return result;
        }

        /// <summary>坐标是否落在本地图数组内（负方向 + 上界都挡）。
        /// C6 第 4 轮实测：`CanMove` 已补过守卫，但 `GetDoor`/`IsDoorOpen`/`CanFly`/`OpenDoor`/`CloseDoor`
        /// 只挡了负方向（或什么都没挡）——自动挂机走到地图右/下边界外时 `m_MArr[cx, cy]` 越界，
        /// tier-1000 稳态每个 tick 都在抛 `IndexOutOfRangeException`（`internal_errors` 线性增长）。</summary>
        private bool InMapRange(int cx, int cy)
        {
            var mapArr = robotClient.Map.m_MArr;
            return (mapArr != null) && cx >= 0 && cy >= 0 && cx < mapArr.GetLength(0) && cy < mapArr.GetLength(1);
        }

        public bool CanFly(int mx, int my)
        {
            int cx = mx - m_nBlockLeft;
            int cy = my - m_nBlockTop;
            if (!InMapRange(cx, cy))
            {
                return false;
            }
            bool result = (robotClient.Map.m_MArr[cx, cy].wFrImg & 0x8000) == 0;
            if (result)
            {
                if ((robotClient.Map.m_MArr[cx, cy].btDoorIndex & 0x80) > 0)
                {
                    if ((robotClient.Map.m_MArr[cx, cy].btDoorOffset & 0x80) == 0)
                    {
                        result = false;
                    }
                }
            }
            return result;
        }

        public int GetDoor(int mx, int my)
        {
            int result = 0;
            int cx = mx - m_nBlockLeft;
            int cy = my - m_nBlockTop;
            if (!InMapRange(cx, cy))
            {
                return 0;
            }
            if ((robotClient.Map.m_MArr[cx, cy].btDoorIndex & 0x80) > 0)
            {
                result = robotClient.Map.m_MArr[cx, cy].btDoorIndex & 0x7F;
            }
            return result;
        }

        public bool IsDoorOpen(int mx, int my)
        {
            bool result = false;
            int cx = mx - m_nBlockLeft;
            int cy = my - m_nBlockTop;
            if (!InMapRange(cx, cy))
            {
                return false;
            }
            if ((robotClient.Map.m_MArr[cx, cy].btDoorIndex & 0x80) > 0)
            {
                result = (robotClient.Map.m_MArr[cx, cy].btDoorOffset & 0x80) != 0;
            }
            return result;
        }

        public void OpenDoor(int mx, int my)
        {
            int cx = mx - m_nBlockLeft;
            int cy = my - m_nBlockTop;
            if (!InMapRange(cx, cy))
            {
                return;
            }
            if ((robotClient.Map.m_MArr[cx, cy].btDoorIndex & 0x80) > 0)
            {
                var arr = robotClient.Map.EnsurePrivateMArr();
                int idx = arr[cx, cy].btDoorIndex & 0x7F;
                for (int i = cx - 10; i <= cx + 10; i++)
                {
                    for (int j = cy - 10; j <= cy + 10; j++)
                    {
                        if (InMapRange(i, j))
                        {
                            if ((arr[i, j].btDoorIndex & 0x7F) == idx)
                            {
                                arr[i, j].btDoorOffset = (byte)(arr[i, j].btDoorOffset | 0x80);
                            }
                        }
                    }
                }
            }
        }

        public void CloseDoor(int mx, int my)
        {
            int cx = mx - m_nBlockLeft;
            int cy = my - m_nBlockTop;
            if (!InMapRange(cx, cy))
            {
                return;
            }
            if ((robotClient.Map.m_MArr[cx, cy].btDoorIndex & 0x80) > 0)
            {
                var arr = robotClient.Map.EnsurePrivateMArr();
                int idx = arr[cx, cy].btDoorIndex & 0x7F;
                for (int i = cx - 8; i <= cx + 10; i++)
                {
                    for (int j = cy - 8; j <= cy + 10; j++)
                    {
                        if (InMapRange(i, j) && ((arr[i, j].btDoorIndex & 0x7F) == idx))
                        {
                            arr[i, j].btDoorOffset = (byte)(arr[i, j].btDoorOffset & 0x7F);
                        }
                    }
                }
            }
        }

        public Point[] FindPath(int StartX, int StartY, int StopX, int StopY, int PathSpace)
        {
            m_nPathWidth = PathSpace;
            m_PathMapArray = FillPathMap(StartX, StartY, StopX, StopY);
            return FindPathOnMap(StopX, StopY);
        }

        public Point[] FindPath(int StopX, int StopY)
        {
            return FindPathOnMap(StopX, StopY);
        }

        public void SetStartPos(int StartX, int StartY, int PathSpace)
        {
            m_nPathWidth = PathSpace;
            m_PathMapArray = FillPathMap(StartX, StartY, -1, -1);
        }
    }
}

