using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;

namespace Echoplex.Services;

/// <summary>
/// Un archivo en internet leído por trozos, como un servicio de streaming: lo leído se guarda en memoria y nunca en el disco.
/// Para reproducir se usa una sola descarga continua (Drive tarda 1–2 s en empezar a servir cada petición, así que
/// pedir trozo a trozo se come ese tiempo una y otra vez): suena en cuanto llega el primer trozo y la misma conexión
/// sigue trayendo el resto. Al saltar lejos, la descarga sigue desde allí. Para leer etiquetas se piden solo los trozos
/// que hagan falta.
/// </summary>
public sealed class RemoteFile : IDisposable
{
    private static readonly HttpClient Http = CreateClient();
    private const int TailBlocks = 2; // leer el final (etiquetas al final del archivo) no mueve la descarga continua
    private static readonly HashSet<string> TailFormats = new(StringComparer.OrdinalIgnoreCase)
        { ".mp3", ".m4a", ".mp4", ".aac", ".alac", ".wma", ".ogg", ".opus" };

    private readonly string _url;
    // a dónde se piden los trozos: la dirección final tras las redirecciones (algunos servidores mandan a otro en cada
    // petición; así solo se sigue la redirección una vez)
    private string _fetchUrl;
    private readonly int _block;
    public int BlockSize => _block;
    private readonly bool _playback;
    private readonly Dictionary<long, byte[]> _blocks = new();
    // trozos sueltos que se están pidiendo ahora (quien los necesite espera a esa petición en vez de repetirla)
    private readonly Dictionary<long, Task> _inflight = new();
    private readonly object _lock = new();
    private readonly CancellationTokenSource _cts = new();
    private int _readers; // flujos abiertos sobre este archivo (la que suena, la preparada, el móvil)

    // Límites para no quedarse esperando a una conexión muerta: lo que puede tardar en llegar algo (cada lectura, no el
    // archivo entero), en responder a una petición y en total mientras la canción suena
    private static readonly TimeSpan IdleLimit = TimeSpan.FromSeconds(12);
    private static readonly TimeSpan StreamAnswerLimit = TimeSpan.FromSeconds(15);
    private static readonly TimeSpan AnswerLimit = TimeSpan.FromSeconds(30);
    private static readonly TimeSpan Patience = TimeSpan.FromSeconds(45);

    // la descarga continua: desde qué trozo empezó, cuál es el siguiente que traerá y cómo pararla
    private CancellationTokenSource? _stream;
    private long _streamStart = -1;
    private long _streamNext = -1;

    // Ventana de descarga de la que aún no suena (la siguiente, preparada): solo se baja hasta tantos trozos por delante
    // de lo leído, no la canción entera. 0 = sin límite (la que suena).
    private int _aheadBlocks;
    private long _maxRead = -1;

    private RemoteFile(string url, string fetchUrl, long length, int blockSize, bool playback)
    {
        _url = url;
        _fetchUrl = fetchUrl;
        Length = length;
        _block = blockSize;
        _playback = playback;
    }

    public string Url => _url;
    public long Length { get; }
    /// <summary>Nombre para el registro (el del archivo en la carpeta en línea).</summary>
    public string Name { get; private set; } = "";
    /// <summary>¿Lo está leyendo alguien? (entonces no se cierra para dejar sitio a otros)</summary>
    public bool InUse => Volatile.Read(ref _readers) > 0;

    internal void AddReader() => Interlocked.Increment(ref _readers);
    internal void RemoveReader() => Interlocked.Decrement(ref _readers);

    private static HttpClient CreateClient()
    {
        var http = new HttpClient(new OnlineHttpHandler(new SocketsHttpHandler
        {
            AutomaticDecompression = DecompressionMethods.None,
            PooledConnectionLifetime = TimeSpan.FromMinutes(5),
            MaxConnectionsPerServer = 12, // el primer listado, las carátulas y lo que suena, a la vez sin esperarse
        }))
        {
            // una descarga continua de una canción larga puede durar minutos: el límite lo pone cada lectura
            Timeout = Timeout.InfiniteTimeSpan,
        };
        http.DefaultRequestHeaders.UserAgent.ParseAdd($"Echoplex/{UpdateService.CurrentVersion} (+https://github.com/{UpdateService.Repository})");
        return http;
    }

    /// <summary>Para diagnosticar: cada petición (trozo pedido y lo que tardó).</summary>
    public static Action<string>? Trace;

    /// <summary>Lo usa también la lectura de carpetas en línea (mismo cliente, misma identificación).</summary>
    public static HttpClient Client => Http;

    /// <summary>
    /// Abre el archivo: pide desde el principio y, en cuanto llegan <paramref name="initialBlocks"/> trozos, vuelve.
    /// Con <paramref name="stream"/>, esa misma petición sigue trayendo el resto en segundo plano.
    /// </summary>
    /// <param name="blockSize">Tamaño de cada trozo: grande para reproducir, pequeño para leer etiquetas.</param>
    public static RemoteFile Open(string url, int blockSize = 256 * 1024, CancellationToken ct = default, string name = "",
        int initialBlocks = 1, bool stream = false, bool playback = false, int aheadBlocks = 0)
    {
        var clock = System.Diagnostics.Stopwatch.StartNew();
        int first = blockSize * Math.Max(1, initialBlocks);
        var req = new HttpRequestMessage(HttpMethod.Get, url);
        req.Headers.Range = stream ? new RangeHeaderValue(0, null) : new RangeHeaderValue(0, first - 1);
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(ct);
        limit.CancelAfter(AnswerLimit);
        HttpResponseMessage? resp = null;
        try
        {
            var opened = resp = Send(req, limit.Token);
            Stream body;
            byte[] start;
            using (limit.Token.Register(() => Cut(opened)))
            {
                body = resp.Content.ReadAsStream(limit.Token);
                start = ReadAll(body, first, limit);
            }
            long length;
            if (resp.StatusCode == HttpStatusCode.PartialContent && resp.Content.Headers.ContentRange?.Length is { } total) length = total;
            else if (resp.Content.Headers.ContentLength is { } len && resp.StatusCode == HttpStatusCode.OK) length = len;
            else length = start.Length;

            var file = new RemoteFile(url, resp.RequestMessage?.RequestUri?.AbsoluteUri ?? url, length, blockSize, playback) { Name = name, _aheadBlocks = aheadBlocks };
            file.Store(0, start);
            Trace?.Invoke($"{name}: abrir · primeros {start.Length / 1024} KB de {length / 1024} KB en {clock.ElapsedMilliseconds} ms"
                          + (resp.StatusCode == HttpStatusCode.PartialContent ? "" : " (el servidor no da trozos)") + (stream ? " · sigue bajando" : ""));
            if (stream && start.Length < length)
            {
                file.StartStream(resp, body, start.Length, clock);
                resp = null; // ahora es de la descarga continua
            }
            return file;
        }
        catch (Exception ex) when (limit.IsCancellationRequested && !ct.IsCancellationRequested)
        {
            throw new IOException("la carpeta en línea no responde", ex);
        }
        finally
        {
            resp?.Dispose();
        }
    }

    /// <summary>Corta la conexión de una respuesta a medio leer (quien la esté leyendo recibe un error).</summary>
    private static void Cut(HttpResponseMessage resp)
    {
        try { resp.Dispose(); } catch { }
    }

    private static HttpResponseMessage Send(HttpRequestMessage req, CancellationToken ct)
    {
        var resp = Http.Send(req, HttpCompletionOption.ResponseHeadersRead, ct);
        try
        {
            if (resp.StatusCode == HttpStatusCode.NotFound) throw new IOException("el archivo ya no está en la carpeta en línea");
            if (resp.StatusCode is HttpStatusCode.Forbidden or HttpStatusCode.Unauthorized)
                throw new IOException("no hay permiso para leer el archivo (¿la carpeta sigue compartida?)");
            if ((int)resp.StatusCode == 429) throw new IOException("el servidor pide esperar un poco (demasiadas descargas seguidas)");
            resp.EnsureSuccessStatusCode();
            if (resp.Content.Headers.ContentType?.MediaType == "text/html")
                throw new IOException("el servidor devolvió una página en vez del archivo (¿cuota de descargas de Drive agotada?)");
            return resp;
        }
        catch
        {
            resp.Dispose();
            throw;
        }
    }

    /// <param name="idle">Se cancela si pasa <see cref="IdleLimit"/> sin llegar nada (lo que tarde en total da igual).</param>
    private static byte[] ReadAll(Stream s, int max, CancellationTokenSource idle)
    {
        var buf = new byte[max];
        int got = 0;
        while (got < max)
        {
            idle.CancelAfter(IdleLimit);
            int n = s.Read(buf, got, max - got);
            if (n <= 0) break;
            got += n;
        }
        idle.CancelAfter(Timeout.InfiniteTimeSpan);
        if (got < max) Array.Resize(ref buf, got);
        return buf;
    }

    private void Store(long offset, byte[] data)
    {
        lock (_lock)
        {
            for (long pos = 0; pos < data.Length; pos += _block)
            {
                long index = (offset + pos) / _block;
                int len = (int)Math.Min(_block, data.Length - pos);
                if ((offset + pos) % _block != 0) continue; // solo trozos alineados
                if (len < _block && offset + pos + len < Length) continue; // trozo a medias (no el último): se volverá a pedir
                if (!_blocks.ContainsKey(index)) _blocks[index] = data.AsSpan((int)pos, len).ToArray();
            }
            Monitor.PulseAll(_lock); // quien esperaba un trozo mira si ya llegó
        }
    }

    private bool Has(long index)
    {
        lock (_lock) return _blocks.ContainsKey(index);
    }

    private long BlockCount => (Length + _block - 1) / _block;

    // ======================================================================
    // Descarga continua
    // ======================================================================

    /// <summary>Sigue leyendo la respuesta ya abierta (la del primer trozo) hasta el final, guardando trozo a trozo.</summary>
    private void StartStream(HttpResponseMessage resp, Stream body, long position, System.Diagnostics.Stopwatch clock)
    {
        var cts = CancellationTokenSource.CreateLinkedTokenSource(_cts.Token);
        lock (_lock)
        {
            _stream?.Cancel();
            _stream = cts;
            _streamStart = position / _block;
            _streamNext = position / _block;
        }
        Task.Run(() => RunStream(resp, body, position, cts, clock));
    }

    /// <summary>Empieza (o mueve) la descarga continua para que cubra el trozo <paramref name="index"/> y lo que sigue.</summary>
    public void EnsureStreamFrom(long index)
    {
        long from;
        CancellationTokenSource cts;
        lock (_lock)
        {
            if (_stream is { IsCancellationRequested: false } && index >= _streamStart && index <= _streamNext + 16) return; // ya viene
            from = index;
            while (from < BlockCount && _blocks.ContainsKey(from)) from++;
            if (from >= BlockCount) return; // ya está todo
            _stream?.Cancel();
            _stream = cts = CancellationTokenSource.CreateLinkedTokenSource(_cts.Token);
            _streamStart = from;
            _streamNext = from;
        }
        long position = from * _block;
        Task.Run(() =>
        {
            var clock = System.Diagnostics.Stopwatch.StartNew();
            try
            {
                var req = new HttpRequestMessage(HttpMethod.Get, _fetchUrl);
                req.Headers.Range = new RangeHeaderValue(position, null);
                using var answer = CancellationTokenSource.CreateLinkedTokenSource(cts.Token);
                answer.CancelAfter(StreamAnswerLimit);
                var resp = Send(req, answer.Token);
                answer.CancelAfter(Timeout.InfiniteTimeSpan);
                if (resp.StatusCode != HttpStatusCode.PartialContent)
                {
                    // sin trozos: viene entero desde el principio
                    lock (_lock)
                        if (_stream == cts) _streamStart = _streamNext = 0;
                    RunStream(resp, resp.Content.ReadAsStream(cts.Token), 0, cts, clock);
                    return;
                }
                Trace?.Invoke($"{Name}: sigue bajando desde {position / 1024} KB (respondió en {clock.ElapsedMilliseconds} ms)");
                RunStream(resp, resp.Content.ReadAsStream(cts.Token), position, cts, clock);
            }
            catch (Exception ex)
            {
                if (!cts.IsCancellationRequested) _fetchUrl = _url; // la dirección final pudo caducar: se vuelve a la original
                lock (_lock)
                {
                    if (_stream == cts) _stream = null; // quien espera un trozo ve que ya no viene y lo pide
                    Monitor.PulseAll(_lock);
                }
                if (!cts.IsCancellationRequested) Trace?.Invoke($"{Name}: no se pudo seguir bajando ({ex.Message})");
            }
        });
    }

    private void RunStream(HttpResponseMessage resp, Stream body, long position, CancellationTokenSource cts, System.Diagnostics.Stopwatch clock)
    {
        long startedAt = position;
        using (resp)
        using (body)
        using (cts.Token.Register(() => Cut(resp))) // parar = cortar la conexión
        using (var idle = new CancellationTokenSource())
        using (idle.Token.Register(() => Cut(resp))) // conexión muerta sin avisar: se corta y se abre otra
        {
            try
            {
                while (position < Length && !cts.IsCancellationRequested)
                {
                    // la que aún no suena: espera (sin cortar la conexión) a que la lectura avance
                    lock (_lock)
                    {
                        bool paused = false;
                        while (_aheadBlocks > 0 && position / _block > Math.Max(0, _maxRead) + _aheadBlocks && !cts.IsCancellationRequested)
                        {
                            if (!paused) Trace?.Invoke($"{Name}: preparada · pausa la descarga en {position / 1024} KB hasta que suene");
                            paused = true;
                            Monitor.Wait(_lock, 500);
                        }
                    }
                    if (cts.IsCancellationRequested) break;
                    int want = (int)Math.Min(_block - position % _block, Length - position);
                    var chunk = ReadAll(body, want, idle);
                    if (chunk.Length == 0) break;
                    Store(position, chunk);
                    position += chunk.Length;
                    lock (_lock)
                        if (_stream == cts) _streamNext = position / _block;
                }
                if (!cts.IsCancellationRequested)
                    Trace?.Invoke($"{Name}: descarga continua terminada · {(position - startedAt) / 1024} KB en {clock.ElapsedMilliseconds} ms");
            }
            catch (Exception ex)
            {
                if (!cts.IsCancellationRequested) Trace?.Invoke($"{Name}: se cortó la descarga continua en {position / 1024} KB ({ex.Message})");
            }
            finally
            {
                lock (_lock)
                {
                    if (_stream == cts) _stream = null;
                    Monitor.PulseAll(_lock);
                }
            }
        }
    }

    /// <summary>
    /// Otra canción pasó a sonar: se para la descarga continua y de esta solo se guarda el principio (el primer mega),
    /// para volver a ella al instante sin acumular canciones enteras en memoria.
    /// </summary>
    public void Release(int keepBlocks = 4)
    {
        lock (_lock)
        {
            _aheadBlocks = Math.Max(_aheadBlocks, RemoteFiles.PreparedAhead);
            _maxRead = -1;
            bool streaming = _stream != null;
            _stream?.Cancel();
            _stream = null;
            int before = _blocks.Count;
            foreach (var index in _blocks.Keys.Where(i => i >= keepBlocks && i < BlockCount - TailBlocks).ToList()) _blocks.Remove(index);
            if (streaming || before != _blocks.Count)
                Trace?.Invoke($"{Name}: ya no suena · descarga parada, se quedan {_blocks.Count * (long)_block / 1024} KB en memoria");
        }
    }

    // ======================================================================
    // Lectura
    // ======================================================================

    /// <summary>Lee de cualquier posición: espera a la descarga continua o, si no viene por ahí, pide el trozo.</summary>
    /// <param name="ct">Deja de esperar a la red (lo ya bajado se devuelve igual).</param>
    public int ReadAt(long position, byte[] buffer, int offset, int count, CancellationToken ct = default)
    {
        if (position >= Length || count <= 0) return 0;
        count = (int)Math.Min(count, Length - position);
        int done = 0;
        while (done < count)
        {
            long pos = position + done;
            long index = pos / _block;
            var block = WaitFor(index, ct);
            int inBlock = (int)(pos - index * _block);
            int n = Math.Min(count - done, block.Length - inBlock);
            if (n <= 0) break;
            Buffer.BlockCopy(block, inBlock, buffer, offset + done, n);
            done += n;
        }
        return done;
    }

    private byte[] WaitFor(long index, CancellationToken ct)
    {
        lock (_lock)
            if (_blocks.TryGetValue(index, out var ready)) return ready;

        using var wake = ct.Register(() => { lock (_lock) Monitor.PulseAll(_lock); });
        // para reproducir: lo trae la descarga continua (se empieza o se mueve aquí si hace falta); el final del archivo,
        // que a veces se mira para las etiquetas, se pide suelto para no mover la descarga
        if (!_playback || index >= BlockCount - TailBlocks) return FetchBlock(index, _playback ? "final del archivo" : "lectura", ct);

        lock (_lock)
        {
            if (index > _maxRead)
            {
                _maxRead = index; // la ventana avanza con la lectura
                Monitor.PulseAll(_lock);
            }
        }
        var waited = System.Diagnostics.Stopwatch.StartNew();
        while (true)
        {
            EnsureStreamFrom(index);
            lock (_lock)
            {
                while (!_blocks.ContainsKey(index) && _stream != null)
                {
                    _cts.Token.ThrowIfCancellationRequested();
                    ct.ThrowIfCancellationRequested();
                    if (waited.Elapsed > Patience)
                    {
                        // sigue abierta pero no trae el trozo: fuera (la próxima lectura abre otra)
                        _stream.Cancel();
                        _stream = null;
                        break;
                    }
                    Monitor.Wait(_lock, 250);
                }
                if (_blocks.TryGetValue(index, out var arrived))
                {
                    if (waited.ElapsedMilliseconds > 40) Trace?.Invoke($"{Name}: la lectura del byte {index * _block} esperó {waited.ElapsedMilliseconds} ms a la descarga");
                    return arrived;
                }
            }
            // la descarga se cortó: se pide el trozo suelto y, si tampoco (un corte de la red), se insiste un rato
            try
            {
                return FetchBlock(index, "lectura", ct);
            }
            catch (IOException ex) when (waited.Elapsed < Patience && !Refused(ex) && !ct.IsCancellationRequested && !_cts.IsCancellationRequested)
            {
                ct.WaitHandle.WaitOne(1000);
            }
        }
    }

    private byte[] FetchBlock(long index, string why, CancellationToken ct)
    {
        Fetch(index, ahead: 4, why, ct);
        lock (_lock)
            if (_blocks.TryGetValue(index, out var fetched)) return fetched;
        throw new IOException("no se pudo leer el archivo de la carpeta en línea");
    }

    /// <summary>¿El servidor contestó que no (ya no está, sin permiso…)? Insistir no sirve.</summary>
    private static bool Refused(IOException ex) =>
        ex.InnerException is HttpRequestException { StatusCode: { } code } && (int)code is >= 400 and < 500 and not (408 or 429);

    /// <summary>
    /// Lee de lo que ya se ha bajado para reproducir, sin mover la descarga de la que suena (para analizarla según llega):
    /// si el trozo aún no está, espera a que lo traiga la descarga continua o, si se cortó, a que la reproducción la reanude
    /// al llegar ahí (como hace siempre). Solo si se saltó por delante y quedó atrás un hueco que ya no se va a bajar, pide
    /// ese hueco (sin conexión, lo reintenta mientras siga sonando). Falla si la canción deja de sonar o se cancela.
    /// </summary>
    public int ReadDownloaded(long position, byte[] buffer, int offset, int count, CancellationToken ct)
    {
        if (position >= Length || count <= 0) return 0;
        long index = position / _block;
        byte[]? block;
        int fetched = 0;
        while (true)
        {
            lock (_lock)
            {
                while (!_blocks.TryGetValue(index, out block))
                {
                    ct.ThrowIfCancellationRequested();
                    // ya no es la que suena (se soltó o se cerró): lo que falta no va a llegar
                    if (_cts.IsCancellationRequested || _aheadBlocks > 0) throw new IOException("la canción ya no suena");
                    if (_stream == null && DownloadedAfter(index)) break; // un hueco
                    Monitor.Wait(_lock, 250);
                }
            }
            if (block != null) break;
            if (++fetched > 3) throw new IOException("no se pudo bajar el hueco");
            try
            {
                Fetch(index, ahead: 63, why: "hueco sin bajar, para calcular el BPM", ct); // hasta 4 MB por petición
            }
            catch (IOException) when (!ct.IsCancellationRequested)
            {
                fetched = 0; // sin conexión: se vuelve a intentar dentro de un poco
                lock (_lock) Monitor.Wait(_lock, 5000);
            }
        }
        int inBlock = (int)(position - index * _block);
        int n = Math.Min(count, block.Length - inBlock);
        Buffer.BlockCopy(block, inBlock, buffer, offset, n);
        return n;
    }

    /// <summary>¿Hay algo ya bajado después de este trozo? (sin contar el final del archivo, que se pide aparte)</summary>
    private bool DownloadedAfter(long index)
    {
        for (long b = index + 1; b < BlockCount - TailBlocks; b++)
            if (_blocks.ContainsKey(b)) return true;
        return false;
    }

    /// <summary>
    /// Pide el trozo y los siguientes que falten (hasta <paramref name="ahead"/>) en una sola petición. Si alguno ya se
    /// está pidiendo, espera a esa en vez de repetirla. Con <paramref name="ct"/> cancelado se corta la petición y no se
    /// guarda nada.
    /// </summary>
    private void Fetch(long index, int ahead, string why = "", CancellationToken ct = default)
    {
        Task? running;
        TaskCompletionSource? mine = null;
        long last = index;
        lock (_lock)
        {
            if (_blocks.ContainsKey(index)) return;
            if (!_inflight.TryGetValue(index, out running))
            {
                while (last + 1 < BlockCount && last - index < ahead && !_blocks.ContainsKey(last + 1) && !_inflight.ContainsKey(last + 1)) last++;
                mine = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                for (long b = index; b <= last; b++) _inflight[b] = mine.Task;
            }
        }
        if (mine == null)
        {
            // espera a esa petición, o a que el trozo llegue antes por otro lado (la descarga continua)
            lock (_lock)
            {
                while (!_blocks.ContainsKey(index) && !running!.IsCompleted)
                {
                    _cts.Token.ThrowIfCancellationRequested();
                    ct.ThrowIfCancellationRequested();
                    Monitor.Wait(_lock, 100);
                }
                if (_blocks.ContainsKey(index)) return;
            }
            Fetch(index, ahead, why, ct); // la otra petición falló: se intenta aquí
            return;
        }

        try
        {
            long from = index * _block, to = Math.Min(Length, (last + 1) * _block) - 1;
            Exception? error = null;
            for (int attempt = 0; attempt < 3; attempt++)
            {
                try
                {
                    var started = System.Diagnostics.Stopwatch.StartNew();
                    using var req = new HttpRequestMessage(HttpMethod.Get, _fetchUrl);
                    req.Headers.Range = new RangeHeaderValue(from, to);
                    ct.ThrowIfCancellationRequested();
                    using var cancel = new CancellationTokenSource(AnswerLimit);
                    using var linked = CancellationTokenSource.CreateLinkedTokenSource(cancel.Token, _cts.Token, ct);
                    using var resp = Http.Send(req, HttpCompletionOption.ResponseHeadersRead, linked.Token);
                    using var cut = linked.Token.Register(() => Cut(resp)); // también a media lectura
                    resp.EnsureSuccessStatusCode();
                    using var body = resp.Content.ReadAsStream(linked.Token);
                    bool partial = resp.StatusCode == HttpStatusCode.PartialContent;
                    var data = ReadAll(body, partial ? (int)(to - from + 1) : (int)Math.Min(Length, int.MaxValue), cancel);
                    ct.ThrowIfCancellationRequested();
                    Store(partial ? from : 0, data); // sin trozos: viene entero
                    Trace?.Invoke($"{Name}: {why} {from}-{to} ({(to - from + 1) / 1024} KB) en {started.ElapsedMilliseconds} ms");
                    return;
                }
                catch (Exception ex) when (!_cts.IsCancellationRequested && !ct.IsCancellationRequested)
                {
                    error = ex;
                    _fetchUrl = _url; // la dirección final pudo caducar: se vuelve a la original
                    ct.WaitHandle.WaitOne(400 * (attempt + 1));
                }
            }
            if (error != null) throw new IOException("se cortó la conexión con la carpeta en línea", error);
        }
        finally
        {
            lock (_lock)
                for (long b = index; b <= last; b++) _inflight.Remove(b);
            mine.SetResult();
        }
    }

    /// <summary>
    /// Pide ya el final del archivo, en paralelo: algunos formatos (MP3, M4A) lo miran antes de empezar a sonar, y así
    /// esa espera se solapa con la del principio en vez de sumarse.
    /// </summary>
    public void PrefetchTail()
    {
        // FLAC y WAV no lo miran: ahí sería una petición de más
        if (BlockCount <= TailBlocks + 1 || !TailFormats.Contains(System.IO.Path.GetExtension(Name))) return;
        Task.Run(() =>
        {
            try { Fetch(BlockCount - TailBlocks, ahead: TailBlocks, why: "final del archivo, por adelantado"); }
            catch { /* ya se pedirá si hace falta */ }
        });
    }

    /// <summary>Pasa a sonar: se baja ya entera, sin ventana.</summary>
    public void Unlimit()
    {
        lock (_lock)
        {
            if (_aheadBlocks == 0) return;
            _aheadBlocks = 0;
            Monitor.PulseAll(_lock);
        }
    }

    public void Dispose()
    {
        _cts.Cancel();
        lock (_lock)
        {
            _blocks.Clear();
            Monitor.PulseAll(_lock);
        }
    }
}

/// <summary>Flujo de solo lectura sobre un <see cref="RemoteFile"/> (lo que necesita el decodificador).</summary>
public sealed class RemoteStream : Stream
{
    private readonly RemoteFile _file;
    private long _position;
    private readonly CancellationTokenSource _closed = new();
    private CancellationTokenSource? _reading; // la lectura en curso
    private volatile bool _broken;
    private int _disposed;

    public RemoteStream(RemoteFile file)
    {
        _file = file;
        file.AddReader();
    }

    /// <summary>¿Falló o se cortó alguna lectura? El decodificador que lo lee ya no es de fiar: hay que abrir otro.</summary>
    public bool Broken => _broken;

    /// <summary>Si hay una lectura esperando a la red, la corta (las siguientes funcionan). Desde cualquier hilo.</summary>
    public void Interrupt()
    {
        try { Volatile.Read(ref _reading)?.Cancel(); }
        catch (ObjectDisposedException) { /* acaba de terminar */ }
    }

    /// <summary>Se va a cerrar: ni la lectura en curso ni las siguientes esperan ya a la red. Desde cualquier hilo.</summary>
    public void Cancel() => _closed.Cancel();

    protected override void Dispose(bool disposing)
    {
        if (disposing && Interlocked.Exchange(ref _disposed, 1) == 0) _file.RemoveReader();
        base.Dispose(disposing);
    }

    public override bool CanRead => true;
    public override bool CanSeek => true;
    public override bool CanWrite => false;
    public override long Length => _file.Length;

    public override long Position
    {
        get => _position;
        set => Seek(value, SeekOrigin.Begin);
    }

    public override int Read(byte[] buffer, int offset, int count)
    {
        // tras un fallo, el decodificador de Windows vuelve a pedir lo mismo: que no espere otra vez entera
        if (_broken) throw new IOException("la lectura se cortó");
        using var reading = CancellationTokenSource.CreateLinkedTokenSource(_closed.Token);
        Volatile.Write(ref _reading, reading);
        try
        {
            int n = _file.ReadAt(_position, buffer, offset, count, reading.Token);
            _position += n;
            return n;
        }
        catch
        {
            _broken = true;
            throw;
        }
        finally
        {
            Volatile.Write(ref _reading, null);
        }
    }

    public override long Seek(long offset, SeekOrigin origin)
    {
        long target = origin switch
        {
            SeekOrigin.Current => _position + offset,
            SeekOrigin.End => Length + offset,
            _ => offset,
        };
        _position = Math.Clamp(target, 0, Length);
        return _position;
    }

    public override void Flush() { }
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
}

/// <summary>
/// Flujo de solo lectura sobre lo ya bajado de un <see cref="RemoteFile"/> que suena (<see cref="RemoteFile.ReadDownloaded"/>):
/// para analizar la canción según llega, sin pedir nada aparte.
/// </summary>
public sealed class DownloadedStream(RemoteFile file, CancellationToken ct) : Stream
{
    private long _position;

    /// <summary>¿Se dejó de leer antes del final? (dejó de sonar o se canceló): lo leído no es la canción entera.</summary>
    public bool GaveUp { get; private set; }

    /// <summary>
    /// Espera aquí, en el hilo de quien analiza, a tener bajado lo próximo que va a leer el decodificador. Windows decodifica
    /// todo con unos pocos hilos: si la espera fuera dentro de <see cref="Read"/>, podría parar también a la que suena.
    /// </summary>
    public void WaitAhead(long bytes)
    {
        var one = new byte[1];
        long end = Math.Min(Length, _position + bytes);
        try
        {
            for (long block = _position / file.BlockSize; block * file.BlockSize < end; block++)
                file.ReadDownloaded(block * file.BlockSize, one, 0, 1, ct);
        }
        catch
        {
            GaveUp = true;
            throw;
        }
    }

    public override bool CanRead => true;
    public override bool CanSeek => true;
    public override bool CanWrite => false;
    public override long Length => file.Length;

    public override long Position
    {
        get => _position;
        set => Seek(value, SeekOrigin.Begin);
    }

    public override int Read(byte[] buffer, int offset, int count)
    {
        try
        {
            int n = file.ReadDownloaded(_position, buffer, offset, count, ct);
            _position += n;
            return n;
        }
        catch
        {
            GaveUp = true;
            throw;
        }
    }

    public override long Seek(long offset, SeekOrigin origin)
    {
        long target = origin switch
        {
            SeekOrigin.Current => _position + offset,
            SeekOrigin.End => Length + offset,
            _ => offset,
        };
        _position = Math.Clamp(target, 0, Length);
        return _position;
    }

    public override void Flush() { }
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
}

/// <summary>Para leer etiquetas con TagLib directamente de la nube (solo pide los trozos que mira).</summary>
public sealed class RemoteTagFile : TagLib.File.IFileAbstraction
{
    private readonly RemoteFile _file;

    public RemoteTagFile(string name, RemoteFile file)
    {
        Name = name;
        _file = file;
    }

    public string Name { get; }
    public Stream ReadStream => new RemoteStream(_file);
    public Stream WriteStream => throw new NotSupportedException();
    public void CloseStream(Stream stream) => stream.Dispose();
}

/// <summary>
/// Los archivos en línea abiertos para reproducir: el que suena, el siguiente (preparado de antemano o sin pausas entre
/// canciones) y algunos más. Al saltar hacia atrás (que reabre el archivo) no se vuelve a bajar nada; solo el que suena
/// sigue descargándose. Los demás se sueltan de memoria.
/// </summary>
public static class RemoteFiles
{
    private const int Keep = 4;
    private const int PlaybackBlock = 64 * 1024;

    /// <summary>Lo que se baja por delante de la que aún no suena: 32 trozos de 64 KB = 2 MB (para empezar y fundirse).</summary>
    public const int PreparedAhead = 32;
    private static readonly LinkedList<RemoteFile> Open = new();
    private static readonly object Lock = new();

    private static RemoteFile? Cached(string url)
    {
        lock (Lock)
        {
            var node = Open.First;
            while (node != null && node.Value.Url != url) node = node.Next;
            if (node == null) return null;
            Open.Remove(node);
            Open.AddFirst(node);
            return node.Value;
        }
    }

    private static void Remember(RemoteFile file)
    {
        lock (Lock)
        {
            Open.AddFirst(file);
            // sobran los que hace más que no se usan, nunca uno que se esté leyendo (la que suena, la preparada, el móvil)
            for (var node = Open.Last; node != null && node != Open.First && Open.Count > Keep;)
            {
                var previous = node.Previous;
                if (!node.Value.InUse)
                {
                    Open.Remove(node);
                    node.Value.Dispose();
                }
                node = previous;
            }
        }
    }

    /// <summary>Para reproducir: el ya abierto (o preparado) o uno nuevo, con la descarga continua en marcha.</summary>
    public static RemoteFile Get(string url, string name = "")
    {
        // con ventana hasta que se diga que es la que suena (Focus): la siguiente preparada no se baja entera antes de tiempo
        if (Cached(url) is { } file)
        {
            file.EnsureStreamFrom(0);
            return file;
        }
        // trozos de 64 KB: suena en cuanto llegan los primeros 64 KB (la cabecera); el resto sigue por la misma conexión
        file = RemoteFile.Open(url, blockSize: PlaybackBlock, name: name, stream: true, playback: true, aheadBlocks: PreparedAhead);
        file.PrefetchTail();
        Remember(file);
        return file;
    }

    /// <summary>El ya abierto para reproducir, sin tocar su descarga (null si no lo está).</summary>
    public static RemoteFile? Opened(string url)
    {
        lock (Lock) return Open.FirstOrDefault(f => f.Url == url);
    }

    /// <summary>Esta es la que suena: las demás dejan de descargarse y se quedan solo con su principio.</summary>
    public static void Focus(string url)
    {
        List<RemoteFile> files;
        lock (Lock) files = Open.ToList();
        foreach (var f in files)
            if (f.Url != url) f.Release(keepBlocks: 4);
            else f.Unlimit();
    }
}
