using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;
using Echoplex.Services;
using Echoplex.ViewModels;

namespace Echoplex;

/// <summary>
/// Modo ligero: con la ventana sin ver (minimizada, oculta en la bandeja o tras el mini reproductor, en otro escritorio
/// virtual, con la sesión bloqueada o la pantalla apagada) no se anima ni se repinta nada de ella, y los análisis en segundo
/// plano ceden el paso (<see cref="LightMode"/>). La reproducción no se toca. Al volver, todo se pone al día antes del primer
/// fotograma: la barra, el tiempo y la letra están donde estarían si no hubiera parado. Tapada por otras ventanas no
/// cuenta: Windows no avisa cuando deja de estarlo, y se vería un instante desfasada.
/// </summary>
public partial class MainWindow
{
    private IntPtr _awayHwnd;
    private bool _cloaked, _locked, _displayOff;
    private IntPtr _cloakHook;
    private WinEventProc? _cloakProc; // vivo mientras dure el gancho (si no, el recolector se lo llevaría)
    private IntPtr _displayNotify;

    private void InitAway(IntPtr hwnd)
    {
        _awayHwnd = hwnd;
        HwndSource.FromHwnd(hwnd)?.AddHook(AwayHook);
        // sesión bloqueada o desconectada, y pantalla apagada (Windows manda el estado actual nada más apuntarse)
        try { WTSRegisterSessionNotification(hwnd, NotifyForThisSession); } catch { }
        var display = SessionDisplayStatus;
        try { _displayNotify = RegisterPowerSettingNotification(hwnd, ref display, DeviceNotifyWindowHandle); } catch { }
        // otro escritorio virtual: DWM oculta (cloak) la ventana sin minimizarla
        _cloakProc = OnCloakEvent;
        _cloakHook = SetWinEventHook(EventObjectCloaked, EventObjectUncloaked, IntPtr.Zero, _cloakProc, (uint)Environment.ProcessId, 0, WinEventOutOfContext);
        StateChanged += (s, e) => UpdateAway();
        // al volver a mostrarse (bandeja, mini reproductor), WPF avisa a la ventana antes de que sus elementos se vean: la
        // puesta al día va justo después (prioridad normal, antes de pintar), o la letra no podría colocarse
        IsVisibleChanged += (s, e) =>
        {
            if (IsVisible) Dispatcher.BeginInvoke(DispatcherPriority.Normal, new Action(UpdateAway));
            else UpdateAway();
        };
        _vm.PropertyChanged += (s, e) =>
        {
            if (e.PropertyName == nameof(MainViewModel.LightWhenAway)) UpdateAway();
        };
        // también al cambiar de canción (la de antes, si era en línea, estaba entera en memoria) y al pausar
        _vm.Player.SongOpened += _ => RestSoon();
        _vm.Player.PropertyChanged += (s, e) =>
        {
            if (e.PropertyName == nameof(PlayerService.IsPlaying) && !_vm.Player.IsPlaying) RestSoon();
        };
        _restTimer.Tick += (s, e) => Rest();
        Closed += (s, e) =>
        {
            if (_cloakHook != IntPtr.Zero) UnhookWinEvent(_cloakHook);
            if (_displayNotify != IntPtr.Zero) UnregisterPowerSettingNotification(_displayNotify);
            try { WTSUnRegisterSessionNotification(hwnd); } catch { }
        };
    }

    private void UpdateAway()
    {
        bool away = _vm.LightWhenAway && (!IsVisible || WindowState == WindowState.Minimized || _cloaked || _locked || _displayOff);
        if (away == Anim.Away) return;
        if (away) EnterAway();
        else LeaveAway();
    }

    // con un respiro: si solo se minimiza un momento no hay nada que soltar, y la canción nueva ya está abierta
    private readonly DispatcherTimer _restTimer = new() { Interval = TimeSpan.FromSeconds(5) };
    private CancellationTokenSource? _rest;

    private void RestSoon()
    {
        if (!Anim.Away) return;
        _restTimer.Stop();
        _restTimer.Start();
    }

    /// <summary>Suelta la memoria que no hace falta mientras la ventana no se ve. Lo que hay en pantalla se queda como está.</summary>
    private void Rest()
    {
        _restTimer.Stop();
        if (!Anim.Away) return;
        var onScreen = new HashSet<object>(ReferenceEqualityComparer.Instance);
        void Look(DependencyObject at)
        {
            if (at is FrameworkElement { DataContext: IHasCover item }) onScreen.Add(item);
            for (int i = 0, n = VisualTreeHelper.GetChildrenCount(at); i < n; i++) Look(VisualTreeHelper.GetChild(at, i));
        }
        Look(PageHost);
        _vm.ReleaseCovers(onScreen);
        StopResting();
        var ct = (_rest = new CancellationTokenSource()).Token;
        Task.Run(() => LightMode.GiveBackMemory(() => _vm.Player.WantsToPlay, ct));
        _ = ReleaseGraphics(ct);
    }

    private bool _graphicsReleased;

    /// <summary>
    /// Suelta la memoria de vídeo. WPF no la devuelve por esconder la ventana, sino al pasar a dibujar por software, y solo
    /// cuando prepara fotogramas; como con la ventana escondida no prepara ninguno, se le piden en otra de un píxel, transparente.
    /// Solo si no queda nada a la vista: en otro escritorio o con la sesión bloqueada, Windows sigue enseñando la ventana.
    /// </summary>
    private async Task ReleaseGraphics(CancellationToken ct)
    {
        if (_graphicsReleased || _mini != null || (IsVisible && WindowState != WindowState.Minimized)) return;
        _graphicsReleased = true;
        RenderOptions.ProcessRenderMode = RenderMode.SoftwareOnly;
        var dot = new System.Windows.Shapes.Rectangle();
        // WS_POPUP | WS_VISIBLE; sin foco, sin botón en la barra de tareas y sin recibir clics
        using var helper = new HwndSource(new HwndSourceParameters("Echoplex", 1, 1)
        {
            PositionX = 0,
            PositionY = 0,
            WindowStyle = unchecked((int)0x90000000),
            ExtendedWindowStyle = 0x08000000 | 0x80 | 0x20,
            UsesPerPixelOpacity = true,
        }) { RootVisual = dot };
        for (int i = 0; i < 20 && !ct.IsCancellationRequested; i++)
        {
            dot.Fill = new SolidColorBrush(Color.FromArgb(1, (byte)i, 0, 0));
            await Task.Delay(30);
        }
    }

    /// <summary>Vuelve a dibujar con la tarjeta gráfica, antes de que se vea nada.</summary>
    private void RestoreGraphics()
    {
        if (!_graphicsReleased) return;
        _graphicsReleased = false;
        RenderOptions.ProcessRenderMode = RenderMode.Default;
    }

    private void StopResting()
    {
        _rest?.Cancel();
        _rest = null;
    }

    private void EnterAway()
    {
        Anim.Away = true;  // barras de la carpeta, fundidos de la letra, transiciones
        _vm.Away = true;   // barras de la fila que suena, círculo del BPM, línea de la letra
        LightMode.Set(true);
        _panelLyrics.Stop();
        _fullLyrics.Stop();
        UpdateAuroraRunning();
        UpdateFullRunning();
        RestSoon();
    }

    private void LeaveAway()
    {
        _restTimer.Stop();
        StopResting();
        RestoreGraphics();
        // todavía con Anim.Away puesto: lo que se pone al día llega de golpe, sin fundidos ni deslizamientos
        LightMode.Set(false);
        _vm.Away = false; // la línea de la letra que suena
        _shownSecond = -1;
        _fullShownSecond = -1;
        ShowDuration();
        ShowPosition();
        UpdateLayout(); // las líneas de una letra nueva ya existen y tienen su sitio
        ScrollToActiveLyric(smooth: false);
        Anim.Away = false;
        UpdateAuroraRunning();
        UpdateFullRunning();
    }

    private IntPtr AwayHook(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == WmWtsSessionChange)
        {
            switch ((int)wParam)
            {
                case WtsSessionLock or WtsConsoleDisconnect or WtsRemoteDisconnect:
                    _locked = true;
                    UpdateAway();
                    break;
                case WtsSessionUnlock or WtsConsoleConnect or WtsRemoteConnect:
                    _locked = false;
                    if ((int)wParam != WtsSessionUnlock) _displayOff = false; // otra pantalla: la de antes ya no cuenta
                    UpdateAway();
                    break;
            }
        }
        else if (msg == WmPowerBroadcast && (int)wParam == PbtPowerSettingChange && lParam != IntPtr.Zero)
        {
            var setting = Marshal.PtrToStructure<PowerBroadcastSetting>(lParam);
            if (setting.PowerSetting == SessionDisplayStatus)
            {
                _displayOff = setting.Data == 0; // 0 apagada, 1 encendida, 2 atenuada (se sigue viendo)
                UpdateAway();
            }
        }
        return IntPtr.Zero;
    }

    private void OnCloakEvent(IntPtr hook, uint eventType, IntPtr hwnd, int idObject, int idChild, uint thread, uint time)
    {
        if (hwnd != _awayHwnd || idObject != 0 || idChild != 0) return;
        _cloaked = eventType == EventObjectCloaked;
        UpdateAway();
    }

    private const int WmWtsSessionChange = 0x02B1, WmPowerBroadcast = 0x0218, PbtPowerSettingChange = 0x8013;
    private const int WtsConsoleConnect = 1, WtsConsoleDisconnect = 2, WtsRemoteConnect = 3, WtsRemoteDisconnect = 4;
    private const int WtsSessionLock = 7, WtsSessionUnlock = 8, NotifyForThisSession = 0, DeviceNotifyWindowHandle = 0;
    private const uint EventObjectCloaked = 0x8017, EventObjectUncloaked = 0x8018, WinEventOutOfContext = 0;

    /// <summary>
    /// GUID_SESSION_DISPLAY_STATUS: la pantalla de esta sesión apagada, encendida o atenuada (la de la consola no vale: por
    /// Escritorio remoto se apaga el monitor del PC mientras Echoplex se está viendo).
    /// </summary>
    private static readonly Guid SessionDisplayStatus = new("2B84C20E-AD23-4DDF-93DB-05FFBD7EFCA5");

    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    private struct PowerBroadcastSetting
    {
        public Guid PowerSetting;
        public uint DataLength;
        public uint Data;
    }

    private delegate void WinEventProc(IntPtr hook, uint eventType, IntPtr hwnd, int idObject, int idChild, uint thread, uint time);

    [DllImport("user32.dll")]
    private static extern IntPtr SetWinEventHook(uint eventMin, uint eventMax, IntPtr module, WinEventProc proc, uint processId, uint threadId, uint flags);

    [DllImport("user32.dll")] private static extern bool UnhookWinEvent(IntPtr hook);
    [DllImport("user32.dll")] private static extern IntPtr RegisterPowerSettingNotification(IntPtr recipient, ref Guid setting, int flags);
    [DllImport("user32.dll")] private static extern bool UnregisterPowerSettingNotification(IntPtr handle);
    [DllImport("wtsapi32.dll")] private static extern bool WTSRegisterSessionNotification(IntPtr hwnd, int flags);
    [DllImport("wtsapi32.dll")] private static extern bool WTSUnRegisterSessionNotification(IntPtr hwnd);
}
