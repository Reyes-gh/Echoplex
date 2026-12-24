using System.Windows.Threading;

namespace Echoplex.Services;

/// <summary>
/// Un hilo propio para componer imágenes de WPF (mosaicos de portadas, desenfoques) con los mismos dibujos de siempre
/// pero sin parar la interfaz. Lo que devuelve tiene que ir congelado (Freeze).
/// </summary>
public static class RenderThread
{
    private static readonly Lazy<Dispatcher> Worker = new(() =>
    {
        var ready = new TaskCompletionSource<Dispatcher>();
        var thread = new Thread(() =>
        {
            ready.SetResult(Dispatcher.CurrentDispatcher);
            Dispatcher.Run();
        })
        { IsBackground = true, Name = "Render", Priority = ThreadPriority.BelowNormal };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        return ready.Task.Result;
    });

    public static Task<T> Run<T>(Func<T> draw) => Worker.Value.InvokeAsync(draw).Task;
}
