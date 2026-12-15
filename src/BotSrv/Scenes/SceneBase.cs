using BotSrv.Player;
using OpenMir2;
using System;

namespace BotSrv.Scenes
{
    public class SceneBase
    {
        public SceneType Scenetype;
        public RobotPlayer RobotClient;
        // 卡 `openmir2-botsrv-notifyevent-race`：回调与时间戳是跨线程共享状态（run 线程
        // DoNotifyEvent 与收包线程 SetNotifyEvent 竞态）；字段私有，唯一写点受 _notifySync 保护，
        // 自检只读走 HasPendingNotifyForTest()。
        private readonly object _notifySync = new object();
        private Action _notifyEvent = null;
        private int _notifyEventTick = 0;
        /// <summary>
        /// 当前游戏网络连接步骤
        /// </summary>
        public ConnectionStep ConnectionStep;

        public SceneBase(SceneType scenetype, RobotPlayer robotClient)
        {
            Scenetype = scenetype;
            this.RobotClient = robotClient;
        }

        public virtual void Initialize()
        {

        }

        public virtual void OpenScene()
        {

        }

        public virtual void CloseScene()
        {

        }

        public virtual void OpeningScene()
        {

        }

        public virtual void PlayScene()
        {

        }

        protected void SetNotifyEvent(Action ANotifyEvent, int nTime)
        {
            lock (_notifySync)
            {
                _notifyEventTick = unchecked(HUtil32.GetTickCount() + nTime);
                _notifyEvent = ANotifyEvent;
            }
        }

        protected void ClearNotifyEvent()
        {
            lock (_notifySync)
            {
                _notifyEvent = null;
                _notifyEventTick = 0;
            }
        }

        internal bool HasPendingNotifyForTest()
        {
            lock (_notifySync)
            {
                return _notifyEvent != null;
            }
        }

        public void DoNotifyEvent()
        {
            Action ev = null;
            lock (_notifySync)
            {
                if (_notifyEvent != null)
                {
                    int now = HUtil32.GetTickCount();          // 与原实现同点位（锁内采样，避免锁外采样边界差）
                    if (NotifyEventTickUtil.HasPassed(now, _notifyEventTick))
                    {
                        ev = _notifyEvent;
                        _notifyEvent = null;                   // 先摘除：回调期间（本线程/收包线程）新排事件不被覆盖
                        _notifyEventTick = 0;
                    }
                }
            }
            if (ev != null)
            {
                ev();   // 锁外调用：避免持锁执行长回调/跨线程互等
            }
        }
    }
}