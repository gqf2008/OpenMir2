namespace OpenMir2
{
    /// <summary>
    /// 负 TickCount 自锁族的统一判定（卡 openmir2-negativetick-family-fix）。
    ///
    /// 背景：`HUtil32.GetTickCount()` = `Environment.TickCount`（int32 开机毫秒），本机
    /// uptime &gt; 2^31 ms 后为负（2026-12-02 04:41:37 起）。凡「tick 字段初值 0 + 差值门 +
    /// 唯一写点在门内」的门，负钟下差值恒负 ⇒ 自锁。修法：**0 视为「从未发生」哨兵**；
    /// 其余一律按 int32 未检查回绕差值判定（与 C# `int` 减法默认 unchecked 语义一致）。
    ///
    /// 正 tick 下与原表达式逐字等价：
    /// * 原 `now - last &gt; interval`：last 被写过时非 0（或恰为 0 的退化窗口），加 `last == 0 ||`
    ///   只在原门恒假（负钟）时生效；
    /// * 原 `now - last &lt; interval`：加 `last != 0 &amp;&amp;` 只在原门恒真（负钟）时生效。
    /// </summary>
    public static class TickGate
    {
        /// <summary>
        /// `now - last &gt; interval`（过门/到期）；`last == 0` 视为「从未发生」⇒ true。
        /// </summary>
        public static bool ElapsedBeyond(int now, int last, int interval)
        {
            return last == 0 || unchecked(now - last) > interval;
        }

        /// <summary>
        /// `now - last &lt; interval`（节流窗内）；`last == 0` 视为「从未发生」⇒ false。
        /// </summary>
        public static bool WithinInterval(int now, int last, int interval)
        {
            return last != 0 && unchecked(now - last) < interval;
        }
    }
}
