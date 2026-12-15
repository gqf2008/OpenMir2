namespace BotSrv
{
    /// <summary>
    /// 卡 `openmir2-botsrv-notifyevent-race`：BotSrv 内 int32 tick 回绕安全到期判定
    /// （`HUtil32.GetTickCount()` = Environment.TickCount，约 49.7 天回绕）。
    /// 不改 `src/OpenMir2/TickGate.cs`（共享库零改动）。
    /// </summary>
    public static class NotifyEventTickUtil
    {
        /// <summary>到期判定：unchecked(now - deadline) &gt; 0（严格 &gt;，保持旧语义；跨 int32 wrap 安全）。</summary>
        public static bool HasPassed(int now, int deadline) => unchecked(now - deadline) > 0;
    }
}
