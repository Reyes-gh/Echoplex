using System.Runtime.InteropServices;
using System.Windows.Threading;
using NAudio.CoreAudioApi;
using NAudio.CoreAudioApi.Interfaces;
using NAudio.Wave;

namespace Echoplex.Services;

public sealed record OutputDevice(string Id, string Name, bool IsDefault);

/// <summary>
/// Salida de audio con WASAPI (NAudio + decodificadores de Media Foundation).
/// • Modo normal: salida compartida por el dispositivo predeterminado; Windows mezcla y convierte.
/// • Modo bit a bit: WASAPI exclusivo por el dispositivo elegido, sin mezclar, sin remuestrear y sin
///   volumen digital. Si el dispositivo solo acepta contenedores más anchos (24/32 bits) las muestras
///   se alinean a la izquierda rellenando con ceros, lo que no altera la señal.
/// </summary>
public sealed class AudioOutput : IDisposable, IMMNotificationClient
{
    private const int ExclusiveNotAllowed = unchecked((int)0x8889000E);
    private const int DeviceInUse = unchecked((int)0x8889000A);
    private const int DeviceInvalidated = unchecked((int)0x88890004);
    private const int UnsupportedFormat = unchecked((int)0x88890008);

    /// <summary>Motivo de <see cref="LoadAsync"/> cuando falla la salida y no la canción (con otra pasaría lo mismo).</summary>
    public const string NoDevice = "no hay ninguna salida de audio activa";

    // Dos cerrojos, y siempre en este orden: _deviceLock y luego _lock.
    // • _deviceLock: abrir, pausar y soltar la tarjeta (_out). Quien lo tiene puede esperar a que acabe el hilo de audio
    //   (Stop), así que nunca se pide con _lock tomado, ni desde ese hilo, ni desde la interfaz.
    // • _lock: los lectores. Lo tiene la lectura de audio mientras decodifica, y en una canción en línea eso puede ser
    //   esperar a la red: la interfaz no lo pide nunca (deja el recado y lo recoge la próxima lectura o un hilo de fondo).
    private readonly object _deviceLock = new();
    private readonly object _playingLock = new();
    private readonly Dispatcher _ui;
    private readonly object _lock = new();
    private readonly MMDeviceEnumerator _enumerator = new();
    private volatile WaveStream? _reader;
    private volatile PcmProvider? _provider;
    private volatile WasapiOut? _out;
    private PcmProvider? _outProvider;      // con lo que se abrió _out
    private volatile bool _wantPlaying;     // lo último que se pidió: sonar o no (abrir el dispositivo tarda)
    private float _volume = 1f;
    private bool _muted;
    private string _deviceName = "";
    private Func<WaveStream>? _open;
    // los flujos en línea que se están abriendo: el de un salto atrás, el de la carga en curso y el de la siguiente. Si dejan
    // de hacer falta hay que cortarlos: Windows decodifica todo con unos pocos hilos, y uno esperando a la red puede parar
    // también a la canción que sí tiene que sonar
    private volatile RemoteStream? _reopening, _opening;
    private RemoteStream? _preparing;
    private long _position;                 // por dónde va la que suena (lo apunta quien lee, para no esperarle)
    private long _seekTarget;
    private int _seekVersion, _seekDone;    // el último salto pedido y el último terminado
    private int _songVersion;               // cambia con la canción: un salto pedido para la anterior no vale
    // siguiente pista ya abierta (sin pausas entre canciones): la lectura de audio salta a ella al acabar la actual
    private WaveStream? _nextReader;
    private Func<WaveStream>? _nextOpen;
    private object? _nextTag;
    private int _nextTicket;       // la petición de la preparada; si ya no es _nextVersion, no vale
    private int _nextVersion;
    private string? _nextPath;
    private double _nextGain;
    private double _nextFade;      // segundos de fundido con la preparada (0 = enlace sin pausa)
    private double _currentGain;   // normalización de la que suena (para igualar la que entra en el fundido)
    // la que suena (para la medida de volumen y tempo) y su medida, si la está sonando entera desde el principio
    private string? _path;
    private SongMeters? _meter;
    private Action? _measured;     // la medida de la que acaba de terminar, por avisar

    private sealed record GainRequest(string Path, double Db);
    private GainRequest? _gainRequest;

    /// <summary>
    /// ¿Medir también el tempo de esta canción mientras suena? (se pregunta al empezar cada una; null = nunca). Solo las que
    /// lo necesitan: columna BPM a la vista, su ajuste encendido y aún sin calcular.
    /// </summary>
    public Func<string, bool>? WantsBpm { get; set; }

    /// <summary>Lo que se mide de la canción mientras suena entera: su volumen y, si se pide, su tempo.</summary>
    private sealed class SongMeters(int sampleRate, int channels, bool bpm)
    {
        public LoudnessMeter Loudness { get; } = new(sampleRate, channels);
        public BpmEstimator? Bpm { get; } = bpm ? new(sampleRate, channels) : null;

        public void Add(ReadOnlySpan<float> samples)
        {
            Loudness.Add(samples);
            Bpm?.Add(samples);
        }
    }

    public AudioOutput(Dispatcher ui)
    {
        _ui = ui;
        try { _enumerator.RegisterEndpointNotificationCallback(this); } catch { }
    }

    public event Action? Ended;
    /// <summary>La salida enlazó sin pausa con la pista preparada (su etiqueta); la anterior ya terminó.</summary>
    public event Action<object>? Advanced;
    /// <summary>Se cortó la reproducción: el motivo y si la culpa es de la canción (false = de la salida de audio).</summary>
    public event Action<string, bool>? Failed;
    public event Action<bool>? PlayingChanged;
    /// <summary>Una canción sonó entera de principio a fin en la salida normal: su sonoridad (LUFS), pico y duración.</summary>
    public event Action<string, double, double, double>? Measured;
    /// <summary>Una canción sonó entera de principio a fin en la salida normal: su tempo calculado.</summary>
    public event Action<string, BpmEstimate>? BpmMeasured;
    /// <summary>El dispositivo desapareció (p. ej. se apagaron los cascos Bluetooth).</summary>
    public event Action? DeviceLost;
    /// <summary>Windows cambió la salida predeterminada.</summary>
    public event Action? DefaultDeviceChanged;

    public bool IsLoaded => _reader != null;
    public bool IsExclusive => _provider is { Exclusive: true };
    public bool IsPlaying { get; private set; }
    /// <summary>Lo último que se pidió fue sonar (también mientras se abre el dispositivo, que aún no suena).</summary>
    public bool PlayRequested => _wantPlaying;
    public string DeviceName => _deviceName;
    public string FormatText { get; private set; } = "";

    /// <summary>¿Hay un salto pedido sin terminar?</summary>
    private bool Seeking => Volatile.Read(ref _seekVersion) != Volatile.Read(ref _seekDone);

    // mientras salta, a dónde va (sin volver atrás)
    public TimeSpan Position => new(Seeking ? Volatile.Read(ref _seekTarget) : Volatile.Read(ref _position));

    public TimeSpan Duration => _reader?.TotalTime ?? TimeSpan.Zero;

    public static List<OutputDevice> ListDevices()
    {
        var en = new MMDeviceEnumerator();
        string? def = null;
        try { def = en.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia).ID; } catch { }
        return en.EnumerateAudioEndPoints(DataFlow.Render, DeviceState.Active)
            .Select(d => new OutputDevice(d.ID, d.FriendlyName, d.ID == def))
            .ToList();
    }

    /// <summary>
    /// Prepara el archivo (abrirlo es lo que hace que OneDrive lo descargue si está en la nube).
    /// Devuelve null si está listo, o el motivo por el que no se puede.
    /// </summary>
    /// <param name="gainDb">Normalización de volumen de esta canción (solo en la salida normal).</param>
    public Task<string?> LoadAsync(string path, string? deviceId, bool exclusive, double gainDb = 0)
    {
        // cada carga lleva su número: si mientras abre el archivo (p. ej. bajando de OneDrive) se pide otra,
        // esta ya no debe instalarse ni cerrar lo que haya cargado la nueva
        int ticket = Interlocked.Increment(ref _loadTicket);
        NewNextVersion(); // la siguiente que se estuviera abriendo ya no vale
        _wantPlaying = false;
        _gainRequest = null;
        _loadGain = gainDb;
        return Task.Run(() => Load(path, deviceId, exclusive, ticket));
    }

    private double _loadGain;

    /// <summary>
    /// Cambia la normalización de la que suena (al cambiar de modo en Ajustes): se oye en unos milisegundos. La aplica la
    /// próxima lectura de audio, si aún suena esa canción (si ya se enlazó con otra, esa lleva la suya).
    /// </summary>
    public void SetGain(double gainDb, string path) => Volatile.Write(ref _gainRequest, new GainRequest(path, gainDb));

    /// <summary>Abre un archivo para medirlo (decodificado como al reproducirlo).</summary>
    public static WaveStream OpenForAnalysis(string path) => OpenFile(path);

    /// <summary>Abre un flujo para medirlo (decodificado como al reproducir las de carpetas en línea; lo cierra al terminar).</summary>
    public static WaveStream OpenForAnalysis(Stream stream) => new OwningStreamReader(stream);

    private int _loadTicket;
    private const string Superseded = "sustituida por otra carga";

    private string? Load(string path, string? deviceId, bool exclusive, int ticket)
    {
        if (!Unload(ticket)) return Superseded;
        MMDevice device;
        try
        {
            // Los objetos de audio de Windows se usan siempre desde hilos de fondo (MTA).
            var en = new MMDeviceEnumerator();
            device = exclusive && deviceId != null
                ? en.GetDevice(deviceId)
                : en.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
            if (device.State != DeviceState.Active) return exclusive ? $"«{device.FriendlyName}» no está conectado" : NoDevice;
        }
        catch
        {
            return exclusive ? "el dispositivo elegido ya no está disponible" : NoDevice;
        }

        WaveStream reader;
        try
        {
            reader = OpenFile(path, s =>
            {
                _opening = s;
                if (ticket != Volatile.Read(ref _loadTicket)) s?.Cancel();
            });
        }
        catch (Exception ex)
        {
            return "no se pudo abrir el archivo (" + ex.Message + ")";
        }

        var src = reader.WaveFormat;
        var srcText = $"{src.BitsPerSample} bits / {src.SampleRate / 1000.0:0.#} kHz";

        if (!exclusive)
        {
            return Commit(reader, device, reader.WaveFormat, false, ticket, path, srcText) ? null : Superseded;
        }

        if (src.Encoding is not (WaveFormatEncoding.Pcm or WaveFormatEncoding.Extensible) || src.BitsPerSample is not (16 or 24 or 32))
        {
            reader.Dispose();
            return $"formato decodificado no compatible ({src.Encoding} {src.BitsPerSample} bits)";
        }

        // Formatos sin pérdida, del más fiel al más ancho. Muchas tarjetas (Realtek) solo aceptan 24 bits
        // dentro de un contenedor de 32 ("24 en 32"), no empaquetados en 3 bytes ni 32 bits completos.
        var candidates = new List<WaveFormat> { new WaveFormatExtensible(src.SampleRate, src.BitsPerSample, src.Channels) };
        if (src.BitsPerSample == 16) candidates.Add(new WaveFormatExtensible(src.SampleRate, 24, src.Channels));
        if (src.BitsPerSample <= 24) candidates.Add(new Pcm24In32(src.SampleRate, src.Channels));
        if (src.BitsPerSample < 32) candidates.Add(new WaveFormatExtensible(src.SampleRate, 32, src.Channels));
        foreach (var fmt in candidates)
        {
            bool ok;
            try
            {
                ok = device.AudioClient.IsFormatSupported(AudioClientShareMode.Exclusive, fmt);
            }
            catch (COMException ex) when (ex.HResult == ExclusiveNotAllowed)
            {
                reader.Dispose();
                return $"el modo exclusivo está desactivado para «{device.FriendlyName}» en Windows";
            }
            catch (COMException ex) when (ex.HResult == DeviceInUse)
            {
                reader.Dispose();
                return $"otro programa está usando «{device.FriendlyName}» en exclusivo";
            }
            catch
            {
                reader.Dispose();
                throw;
            }
            if (!ok) continue;

            var text = fmt.BitsPerSample == src.BitsPerSample ? srcText : $"{srcText} en contenedor de {fmt.BitsPerSample} bits";
            return Commit(reader, device, fmt, true, ticket, path, text) ? null : Superseded;
        }

        reader.Dispose();
        return $"«{device.FriendlyName}» no admite {srcText} en exclusivo";
    }

    /// <param name="opening">Recibe el flujo de una canción en línea antes de empezar a leerlo (para poder cortarlo).</param>
    private static WaveStream OpenFile(string path, Action<RemoteStream?>? opening = null)
    {
        // carpeta en línea: se lee de la nube mientras suena (en memoria; nada se guarda en el disco)
        var stream = OnlineLibrary.IsOnline(path) ? OnlineLibrary.OpenStream(path)
            : path.EndsWith(".flac", StringComparison.OrdinalIgnoreCase) ? FlacSanitizer.TryOpen(path) : null;
        if (stream == null) return new MediaFoundationReader(path);
        opening?.Invoke(stream as RemoteStream);
        try
        {
            return new OwningStreamReader(stream);
        }
        catch
        {
            stream.Dispose();
            throw;
        }
    }

    /// <summary>Lector de un flujo que además lo cierra al terminar (el de NAudio deja abierto el archivo).</summary>
    private sealed class OwningStreamReader : StreamMediaFoundationReader
    {
        private readonly Stream _stream;

        public OwningStreamReader(Stream stream) : base(stream) => _stream = stream;

        // solo hacen algo en las canciones en línea, las únicas que pueden quedarse esperando (a la red)
        public bool Broken => _stream is RemoteStream { Broken: true };
        public void Interrupt() => (_stream as RemoteStream)?.Interrupt();
        public void Cancel() => (_stream as RemoteStream)?.Cancel();

        protected override void Dispose(bool disposing)
        {
            base.Dispose(disposing);
            if (disposing) _stream.Dispose();
        }
    }

    private static bool SameFormat(WaveFormat a, WaveFormat b) =>
        a.Encoding == b.Encoding && a.SampleRate == b.SampleRate && a.Channels == b.Channels && a.BitsPerSample == b.BitsPerSample;

    /// <summary>
    /// Abre ya la siguiente pista para enlazarla sin pausa cuando acabe la actual. Solo si decodifica al mismo
    /// formato (frecuencia, bits, canales): la salida sigue abierta con el formato de la primera y en bit a bit no
    /// se puede convertir sin perder la fidelidad. Devuelve false si no se puede (se cambiará de pista como siempre).
    /// </summary>
    /// <param name="crossfadeSeconds">Fundido con la que acaba (0 = enlazada sin pausa, como dentro de un disco).</param>
    public Task<bool> PrepareNextAsync(string path, object tag, double gainDb = 0, double crossfadeSeconds = 0)
    {
        // como las cargas, con número: si mientras se abre se pide otra (o ninguna), esta ya no se instala
        int version = NewNextVersion();
        return Task.Run(() => PrepareNext(path, tag, gainDb, crossfadeSeconds, version));
    }

    /// <summary>Número para otra siguiente (o ninguna): la que hubiera deja de valer y, si se estaba abriendo, se corta.</summary>
    private int NewNextVersion()
    {
        int version = Interlocked.Increment(ref _nextVersion);
        if (Volatile.Read(ref _preparing) is { } old) Task.Run(old.Cancel);
        return version;
    }

    private bool PrepareNext(string path, object tag, double gainDb, double crossfadeSeconds, int version)
    {
        if (_reader == null) return false;
        WaveStream next;
        RemoteStream? stream = null;
        try
        {
            next = OpenFile(path, s =>
            {
                Volatile.Write(ref _preparing, stream = s);
                if (version != Volatile.Read(ref _nextVersion)) s?.Cancel();
            });
        }
        catch
        {
            return false;
        }
        finally
        {
            // antes de instalarla: ya abierta, no se corta (podría ser la que suena para entonces)
            if (stream != null) Interlocked.CompareExchange(ref _preparing, null, stream);
        }
        lock (_lock)
        {
            if (version == Volatile.Read(ref _nextVersion) && _provider is { } provider && _reader is { } current && SameFormat(next.WaveFormat, current.WaveFormat))
            {
                DropNext();
                _nextReader = next;
                _nextOpen = Reopener(path);
                _nextTag = tag;
                _nextTicket = version;
                _nextPath = path;
                _nextGain = gainDb;
                _nextFade = provider.Exclusive ? 0 : crossfadeSeconds;
                return true;
            }
        }
        next.Dispose();
        return false;
    }

    private Func<WaveStream> Reopener(string path) => () => OpenFile(path, s => _reopening = s);

    /// <summary>
    /// Descarta la pista preparada (cambió la cola, el orden, la repetición…). Deja de valer ya; cerrarla puede tener que
    /// esperar a la lectura en curso, así que se hace aparte.
    /// </summary>
    public void CancelNext()
    {
        int version = NewNextVersion();
        Task.Run(() =>
        {
            lock (_lock)
                if (version == Volatile.Read(ref _nextVersion)) DropNext();
        });
    }

    /// <summary>¿Hay una siguiente preparada que siga valiendo? Con el cerrojo tomado.</summary>
    private bool NextReady => _nextReader is not (null or OwningStreamReader { Broken: true }) && _nextTicket == Volatile.Read(ref _nextVersion);

    /// <summary>Cierra la preparada (y el fundido con ella). Con el cerrojo tomado.</summary>
    private void DropNext()
    {
        _provider?.CancelFade();
        _nextReader?.Dispose();
        _nextReader = null;
        _nextOpen = null;
        _nextTag = null;
    }

    /// <summary>Al empezar cada lectura de audio, con el cerrojo tomado: lo que la interfaz dejó pedido.</summary>
    private void BeforeRead(PcmProvider provider)
    {
        if (Interlocked.Exchange(ref _gainRequest, null) is { } gain && gain.Path == _path && provider.Eq != null)
        {
            provider.Eq.SetGain(gain.Db, immediate: false);
            _currentGain = gain.Db;
        }
        if (!NextReady) provider.CancelFade();
    }

    /// <summary>
    /// Desde la lectura de audio, con el cerrojo tomado: la que sonaba llegó al final. Si sonó entera desde el principio,
    /// su medida de volumen se avisa (se guarda para normalizarla la próxima vez), y su tempo.
    /// </summary>
    private void SourceEnded()
    {
        if (_reader is OwningStreamReader { Broken: true }) _meter = null; // no acabó: se cortó la conexión
        if (_meter is { } m && _path is { } path && m.Loudness.Seconds >= 5)
        {
            double lufs = m.Loudness.Integrated(), peak = m.Loudness.Peak, seconds = m.Loudness.Seconds;
            if (!double.IsNaN(lufs)) _measured = () => Measured?.Invoke(path, lufs, peak, seconds);
            // el tempo, fuera del hilo de audio
            if (m.Bpm is { } bpm)
                _ = Task.Run(() =>
                {
                    if (bpm.Estimate() is { } est) _ui.BeginInvoke(() => BpmMeasured?.Invoke(path, est));
                });
        }
        _meter = null;
    }

    /// <summary>
    /// Avisa de la medida de la que acabó. Siempre después de avisar del enlace: quien la recibe vuelve a pedir la
    /// normalización de la que suena, y tiene que saber ya cuál es.
    /// </summary>
    private void PostMeasured()
    {
        if (_measured is { } measured) _ui.BeginInvoke(measured);
        _measured = null;
    }

    /// <summary>Desde la lectura de audio, con el cerrojo tomado: la actual se acabó; pasa a la preparada si la hay.</summary>
    /// <param name="faded">Entró con fundido: ya suena igualada, así que su normalización va de golpe.</param>
    private WaveStream? TakeNext(bool faded)
    {
        if (!NextReady || _provider is not { } provider)
        {
            PostMeasured();
            return null;
        }
        var old = _reader;
        var tag = _nextTag!;
        _reader = _nextReader;
        _open = _nextOpen;
        if (_nextPath != null && OnlineLibrary.IsOnline(_nextPath)) OnlineLibrary.Focus(_nextPath);
        // la siguiente entra con su normalización y empieza a medirse desde su principio
        provider.Eq?.SetGain(_nextGain, immediate: faded);
        _currentGain = _nextGain;
        _path = _nextPath;
        _meter = provider.Eq != null
            ? new SongMeters(provider.WaveFormat.SampleRate, provider.WaveFormat.Channels, _path != null && WantsBpm?.Invoke(_path) == true)
            : null;
        _nextPath = null;
        _nextReader = null;
        _nextOpen = null;
        _nextTag = null;
        Interlocked.Increment(ref _songVersion);
        old?.Dispose();
        // si para cuando le toque ya se ha pedido otra canción, el aviso sobra (movería la cola dos veces)
        int ticket = provider.Ticket;
        _ui.BeginInvoke(() =>
        {
            if (ticket == Volatile.Read(ref _loadTicket)) Advanced?.Invoke(tag);
        });
        PostMeasured();
        return _reader;
    }

    /// <summary>Instala lo cargado, salvo que entretanto se haya pedido otra carga (entonces lo cierra).</summary>
    private bool Commit(WaveStream reader, MMDevice device, WaveFormat format, bool exclusive, int ticket, string path, string formatText)
    {
        string deviceName;
        try { deviceName = device.FriendlyName; } catch { deviceName = "dispositivo de audio"; }
        lock (_lock)
        {
            if (ticket != Volatile.Read(ref _loadTicket))
            {
                reader.Dispose();
                return false;
            }
            Interlocked.Increment(ref _songVersion);
            _reader = reader;
            _open = Reopener(path);
            // el ecualizador solo en la salida normal: en bit a bit la señal llega intacta. En la normal se entrega en coma
            // flotante de 32 bits (como mezcla Windows): sin volver a redondear a 16 bits lo que sale del ecualizador
            _provider = exclusive
                ? new PcmProvider(this, reader, format, _lock, TakeNext, null) { Device = device, Exclusive = true, Ticket = ticket }
                : new PcmProvider(this, reader, format.Channels > 2 ? new MultichannelFloat(format.SampleRate, format.Channels) : WaveFormat.CreateIeeeFloatWaveFormat(format.SampleRate, format.Channels), _lock, TakeNext,
                    new EqualizerProcessor(format.SampleRate, format.Channels), () => _meter, SourceEnded)
                {
                    Device = device,
                    Ticket = ticket,
                    // el fundido con la preparada: cuántas tramas y cuánto subir o bajar la que entra para igualarla
                    Crossfade = () => NextReady && _nextReader is { } next && _nextFade > 0 ? (next, (int)(_nextFade * format.SampleRate), _nextGain - _currentGain) : null,
                    Crossfaded = () => _meter = null, // la que entró con fundido no ha sonado entera: no vale como medida
                };
            _currentGain = exclusive ? 0 : _loadGain;
            _provider.Eq?.SetGain(exclusive ? 0 : _loadGain, immediate: true);
            _path = path;
            _meter = exclusive ? null : new SongMeters(format.SampleRate, format.Channels, WantsBpm?.Invoke(path) == true);
            FormatText = formatText;
            _deviceName = deviceName;
            if (OnlineLibrary.IsOnline(path)) OnlineLibrary.Focus(path); // la que suena: las demás en línea dejan de bajar
        }
        return true;
    }

    /// <summary>Empieza o reanuda la reproducción (en exclusivo, toma el dispositivo).</summary>
    public Task PlayAsync()
    {
        int ticket = Volatile.Read(ref _loadTicket);
        _wantPlaying = true;
        return Task.Run(() => Play(ticket));
    }

    private void Play(int ticket)
    {
        // de uno en uno: abrir el dispositivo tarda, y dos a la vez dejaban dos salidas sonando
        lock (_deviceLock)
        {
            var provider = _provider;
            // ¿sigue haciendo falta? (pudo pedirse pausa u otra canción, antes o mientras se abría el dispositivo)
            bool Wanted() => _wantPlaying && provider != null && provider == _provider && provider.Ticket == ticket && ticket == Volatile.Read(ref _loadTicket);
            if (!Wanted()) return;
            if (_out != null && _outProvider != provider) ReleaseDevice();
            if (_out is { } ready)
            {
                ready.Play();
                SetPlaying(true);
                return;
            }
            WasapiOut? output = null;
            try
            {
                // búfer de 100 ms en la salida normal: lo que cambia (ecualizador, saltos) se oye casi al momento
                output = new WasapiOut(provider!.Device, provider.Exclusive ? AudioClientShareMode.Exclusive : AudioClientShareMode.Shared, true, provider.Exclusive ? 120 : 100);
                output.PlaybackStopped += OnStopped;
                output.Init(provider);
            }
            catch
            {
                try { output?.Dispose(); } catch { }
                if (!Wanted()) return; // ya no importa
                _wantPlaying = false;
                throw;
            }
            if (!Wanted())
            {
                try { output.Dispose(); } catch { }
                return;
            }
            _out = output;
            _outProvider = provider;
            ApplyVolume();
            output.Play();
            SetPlaying(true);
        }
    }

    /// <summary>¿El fallo al empezar a sonar es de la canción (un formato que la salida no admite) y no del dispositivo?</summary>
    public static bool IsSongProblem(Exception ex) => ex is ArgumentException or NotSupportedException || ex.HResult == UnsupportedFormat;

    /// <summary>Pausa. En exclusivo además suelta el dispositivo para que el resto de programas vuelvan a sonar.</summary>
    public void Pause()
    {
        _wantPlaying = false;
        bool exclusive = IsExclusive;
        Task.Run(() =>
        {
            lock (_deviceLock)
            {
                if (_wantPlaying) return; // ya se volvió a dar a reproducir
                if (_outProvider is { Exclusive: true }) ReleaseDevice();
                else
                {
                    try { _out?.Pause(); } catch { }
                    SetPlaying(false);
                }
            }
        });
        if (!exclusive) SetPlaying(false);
    }

    /// <summary>
    /// Salto exacto a la muestra. El salto de Media Foundation no es fiable (en FLAC cae lejos o vuelve
    /// al principio sin avisar), así que se decodifica y descarta hasta el punto pedido: hacia delante
    /// desde donde está, hacia atrás reabriendo el archivo. Decodificar es muy rápido (~50 ms por minuto).
    /// </summary>
    public void Seek(TimeSpan position)
    {
        _meter = null; // con saltos no ha sonado entera: no vale como medida
        var total = Duration;
        if (total > TimeSpan.Zero && position > total - TimeSpan.FromMilliseconds(250)) position = total - TimeSpan.FromMilliseconds(250);
        if (position < TimeSpan.Zero) position = TimeSpan.Zero;
        int song = Volatile.Read(ref _songVersion);
        Volatile.Write(ref _seekTarget, position.Ticks);
        int version = Interlocked.Increment(ref _seekVersion); // desde aquí el salto anterior se deja a medias
        Task.Run(() => SeekTo(position, version, song));
    }

    private void SeekTo(TimeSpan position, int version, int song)
    {
        while (!Monitor.TryEnter(_lock, 50))
        {
            if (version != Volatile.Read(ref _seekVersion)) return; // hay otro salto más nuevo
            if (song != Volatile.Read(ref _songVersion)) continue;
            // quien lee está esperando a la red, y lo que espera ya no hace falta
            (_reader as OwningStreamReader)?.Interrupt();
            (_nextReader as OwningStreamReader)?.Interrupt();
            _reopening?.Interrupt();
        }
        try
        {
            if (version != Volatile.Read(ref _seekVersion) || song != Volatile.Read(ref _songVersion) || _reader is not { } reader || _open == null) return;
            _provider?.CancelFade();
            var fmt = reader.WaveFormat;
            long target = (long)(position.TotalSeconds * fmt.SampleRate) * fmt.BlockAlign;
            if (target < reader.Position || reader is OwningStreamReader { Broken: true })
            {
                var fresh = _open();
                reader.Dispose();
                reader = fresh;
                _reader = fresh;
                _provider?.SetSource(fresh);
            }
            var buffer = new byte[fmt.BlockAlign * 16384];
            long skip = target - reader.Position;
            while (skip > 0 && version == Volatile.Read(ref _seekVersion))
            {
                int n = reader.Read(buffer, 0, (int)Math.Min(buffer.Length, skip));
                if (n <= 0) break;
                skip -= n;
            }
        }
        catch
        {
            // si falla, sigue sonando desde donde esté
        }
        finally
        {
            _reopening = null;
            if (_reader is { } now) Volatile.Write(ref _position, now.CurrentTime.Ticks);
            if (version == Volatile.Read(ref _seekVersion)) Volatile.Write(ref _seekDone, version);
            Monitor.Exit(_lock);
        }
    }

    /// <summary>Modo normal: volumen de la propia sesión. Bit a bit: volumen del dispositivo (no toca las muestras).</summary>
    public void SetVolume(double volume, bool muted)
    {
        _volume = (float)Math.Clamp(volume, 0, 1);
        _muted = muted;
        Task.Run(ApplyVolume);
    }

    private void ApplyVolume()
    {
        try
        {
            if (_provider is { Exclusive: true, Device: var device })
            {
                device.AudioEndpointVolume.MasterVolumeLevelScalar = _volume;
                device.AudioEndpointVolume.Mute = _muted;
            }
            else if (_out is { } output)
            {
                var sv = output.AudioStreamVolume;
                var v = _muted ? 0f : _volume;
                for (int ch = 0; ch < sv.ChannelCount; ch++) sv.SetChannelVolume(ch, v);
            }
        }
        catch
        {
            // sin control de volumen
        }
    }

    public void Unload() => Unload(Interlocked.Increment(ref _loadTicket));

    /// <summary>
    /// Cierra lo que suena, sin esperar a la red. No hace nada (y devuelve false) si ya se pidió otra carga: lo que hubiera
    /// abierto podría ser de esa.
    /// </summary>
    private bool Unload(int ticket)
    {
        do
        {
            // primero se cortan las lecturas: quien tenga el cerrojo (la de audio, un salto) lo suelta en cuanto se entera
            var provider = _provider;
            var reading = _reader as OwningStreamReader;
            var preparing = _nextReader as OwningStreamReader;
            var reopening = _reopening;
            var opening = _opening;
            if (ticket != Volatile.Read(ref _loadTicket)) return false;
            provider?.Close();
            reading?.Cancel();
            preparing?.Cancel();
            reopening?.Cancel();
            opening?.Cancel();
        }
        while (!Monitor.TryEnter(_lock, 50));
        try
        {
            if (ticket != Volatile.Read(ref _loadTicket)) return false;
            Interlocked.Increment(ref _songVersion);
            Volatile.Write(ref _position, 0);
            Volatile.Write(ref _seekDone, Interlocked.Increment(ref _seekVersion));
            DropNext();
            _reader?.Dispose();
            _reader = null;
            _provider = null;
            _open = null;
            _path = null;
            _meter = null;
            FormatText = "";
        }
        finally
        {
            Monitor.Exit(_lock);
        }
        lock (_deviceLock)
            if (_out == null || _outProvider != _provider) ReleaseDevice(); // salvo que ya sea la salida de otra carga más nueva
        return true;
    }

    /// <summary>Para y cierra la salida. Con el cerrojo del dispositivo tomado.</summary>
    private void ReleaseDevice()
    {
        var output = _out;
        _out = null;
        _outProvider = null;
        if (output != null)
        {
            try { output.Stop(); } catch { }
            try { output.Dispose(); } catch { }
        }
        SetPlaying(false);
    }

    private void SetPlaying(bool playing)
    {
        lock (_playingLock) // desde varios hilos: que los avisos salgan en el orden de los cambios
        {
            if (IsPlaying == playing) return;
            IsPlaying = playing;
            _ui.BeginInvoke(() => PlayingChanged?.Invoke(playing));
        }
    }

    /// <summary>La salida terminó: por acabarse la canción, por un fallo o porque la paramos aquí. Desde su hilo de audio.</summary>
    private void OnStopped(object? sender, StoppedEventArgs e) => Task.Run(() =>
    {
        int ticket;
        bool songFailed;
        lock (_deviceLock)
        {
            if (_out == null || sender != _out) return; // la paramos aquí, o ya hay otra
            ticket = _outProvider!.Ticket;
            songFailed = _outProvider.ReadFailed;
            if (ticket == Volatile.Read(ref _loadTicket)) _wantPlaying = false;
            ReleaseDevice();
        }
        var ex = e.Exception;
        _ui.BeginInvoke(() =>
        {
            if (ticket != Volatile.Read(ref _loadTicket)) return; // entretanto se pidió otra canción
            if (ex == null) Ended?.Invoke();
            else if (!songFailed && ex is COMException { HResult: DeviceInvalidated }) DeviceLost?.Invoke();
            else Failed?.Invoke(ex.Message, songFailed);
        });
    });

    public void Dispose()
    {
        try { _enumerator.UnregisterEndpointNotificationCallback(this); } catch { }
        // con límite: un controlador de audio atascado no puede impedir que se cierre Echoplex
        Task.Run(Unload).Wait(TimeSpan.FromSeconds(3));
    }

    // ---------- avisos de Windows sobre dispositivos ----------

    void IMMNotificationClient.OnDefaultDeviceChanged(DataFlow flow, Role role, string defaultDeviceId)
    {
        if (flow == DataFlow.Render && role == Role.Multimedia) _ui.BeginInvoke(() => DefaultDeviceChanged?.Invoke());
    }

    void IMMNotificationClient.OnDeviceStateChanged(string deviceId, DeviceState newState) { }
    void IMMNotificationClient.OnDeviceAdded(string pwstrDeviceId) { }
    void IMMNotificationClient.OnDeviceRemoved(string deviceId) { }
    void IMMNotificationClient.OnPropertyValueChanged(string pwstrDeviceId, PropertyKey key) { }

    /// <summary>PCM de 24 bits válidos en muestras de 32 (WAVEFORMATEXTENSIBLE con wValidBitsPerSample = 24).</summary>
    [StructLayout(LayoutKind.Sequential, Pack = 2)]
    private sealed class Pcm24In32 : WaveFormat
    {
        private readonly short _validBits;
        private readonly int _channelMask;
        private readonly Guid _subFormat;

        public Pcm24In32(int sampleRate, int channels) : base(sampleRate, 32, channels)
        {
            waveFormatTag = WaveFormatEncoding.Extensible;
            extraSize = 22;
            _validBits = 24;
            _channelMask = channels switch { 1 => 0x4, 2 => 0x3, _ => (1 << channels) - 1 };
            _subFormat = new Guid("00000001-0000-0010-8000-00aa00389b71"); // KSDATAFORMAT_SUBTYPE_PCM
        }
    }

    /// <summary>
    /// Coma flotante de 32 bits con más de dos canales: Windows exige saber qué altavoz es cada uno (el orden de siempre en
    /// FLAC y WAV).
    /// </summary>
    [StructLayout(LayoutKind.Sequential, Pack = 2)]
    private sealed class MultichannelFloat : WaveFormat
    {
        private readonly short _validBits;
        private readonly int _channelMask;
        private readonly Guid _subFormat;

        public MultichannelFloat(int sampleRate, int channels) : base(sampleRate, 32, channels)
        {
            waveFormatTag = WaveFormatEncoding.Extensible;
            extraSize = 22;
            _validBits = 32;
            _channelMask = channels switch { 3 => 0x7, 4 => 0x33, 5 => 0x37, 6 => 0x3F, 7 => 0x70F, 8 => 0x63F, _ => 0 };
            _subFormat = new Guid("00000003-0000-0010-8000-00aa00389b71"); // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        }
    }

    /// <summary>
    /// Entrega el PCM tal cual, alineado a un contenedor más ancho (relleno con ceros) o, en la salida normal, en coma
    /// flotante de 32 bits (sin pérdida: 16 y 24 bits caben enteros). Al acabarse el lector, sigue en la misma lectura con
    /// la pista preparada: la salida no se entera y no hay pausa entre canciones.
    /// </summary>
    private sealed class PcmProvider : IWaveProvider
    {
        private readonly AudioOutput _owner;
        private WaveStream _source;
        private readonly object _lock;
        private readonly Func<bool, WaveStream?> _takeNext;
        private readonly EqualizerProcessor? _eq;
        private readonly int _inBytes;
        private readonly int _outBytes;
        private readonly bool _inFloat;
        private readonly bool _toFloat;
        private byte[] _buffer = Array.Empty<byte>();

        private readonly Func<SongMeters?>? _meter;
        private readonly Action? _ended;
        private volatile bool _closed;

        public required MMDevice Device { get; init; }
        public bool Exclusive { get; init; }
        /// <summary>La carga que lo creó.</summary>
        public required int Ticket { get; init; }
        /// <summary>Lo que cortó la salida fue leer la canción, no el dispositivo.</summary>
        public bool ReadFailed { get; private set; }

        /// <summary>Se va a cerrar: lo que la salida pida desde ahora es silencio.</summary>
        public void Close() => _closed = true;

        /// <summary>La preparada si hay que fundirse con ella: su lector, las tramas del fundido y la diferencia de normalización.</summary>
        public Func<(WaveStream next, int frames, double gainDb)?>? Crossfade { get; init; }
        /// <summary>Se pasó a la siguiente con fundido.</summary>
        public Action? Crossfaded { get; init; }

        private WaveStream? _fadeNext;
        private int _fadeLen, _fadePos;
        private float _fadeScale = 1;
        private byte[] _fadeBuffer = Array.Empty<byte>();

        /// <summary>Un salto o un cambio de la siguiente cortan el fundido; la siguiente vuelve a su principio.</summary>
        public void CancelFade()
        {
            if (_fadeNext == null) return;
            try { _fadeNext.Position = 0; } catch { }
            _fadeNext = null;
        }

        public PcmProvider(AudioOutput owner, WaveStream source, WaveFormat target, object sync, Func<bool, WaveStream?> takeNext, EqualizerProcessor? eq,
            Func<SongMeters?>? meter = null, Action? ended = null)
        {
            _owner = owner;
            _meter = meter;
            _ended = ended;
            _source = source;
            _lock = sync;
            _takeNext = takeNext;
            _eq = eq;
            WaveFormat = target;
            _inBytes = source.WaveFormat.BitsPerSample / 8;
            _outBytes = target.BitsPerSample / 8;
            _inFloat = IsFloat(source.WaveFormat);
            _toFloat = IsFloat(target) && !_inFloat;
        }

        private static readonly Guid FloatSubFormat = new("00000003-0000-0010-8000-00aa00389b71"); // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT

        private static bool IsFloat(WaveFormat f) =>
            f.Encoding == WaveFormatEncoding.IeeeFloat || f is MultichannelFloat || (f is WaveFormatExtensible ext && ext.SubFormat == FloatSubFormat);

        public WaveFormat WaveFormat { get; }

        public EqualizerProcessor? Eq => _eq;

        /// <summary>Cambia el lector (tras reabrir el archivo para saltar hacia atrás). Llamar con el cerrojo tomado.</summary>
        public void SetSource(WaveStream source)
        {
            _source = source;
            _eq?.Reset();
        }

        public int Read(byte[] buffer, int offset, int count)
        {
            AudioThread.Register();
            lock (_lock)
            {
                if (Waiting) return Silence(buffer, offset, count);
                _owner.BeforeRead(this);
                try
                {
                    int n = ReadBlock(buffer, offset, count);
                    if (!_closed) Volatile.Write(ref _owner._position, _source.CurrentTime.Ticks);
                    return n;
                }
                catch when (Waiting)
                {
                    return Silence(buffer, offset, count); // la cortó un salto, o se está cerrando
                }
                catch
                {
                    ReadFailed = true;
                    throw;
                }
            }
        }

        /// <summary>Hay un salto pendiente o se está cerrando: lo que venía ya no debe sonar ni pasar a la siguiente.</summary>
        private bool Waiting => _closed || _owner.Seeking;

        private static int Silence(byte[] buffer, int offset, int count)
        {
            Array.Clear(buffer, offset, count);
            return count;
        }

        private int ReadBlock(byte[] buffer, int offset, int count)
        {
            if (_toFloat || _inFloat) StartFadeIfDue();
            int n = ReadSource(_source, buffer, offset, count);
            int nextBytes = _fadeNext != null ? ReadFadeNext(count) : -1;
            if (nextBytes >= 0)
            {
                // fundido: la que acaba baja y la siguiente sube (curvas de igual potencia: el volumen no se hunde a la mitad)
                if (_meter?.Invoke() is { } cm && n > 0)
                    cm.Add(System.Runtime.InteropServices.MemoryMarshal.Cast<byte, float>(buffer.AsSpan(offset, n - n % 4)));
                var cur = System.Runtime.InteropServices.MemoryMarshal.Cast<byte, float>(buffer.AsSpan(offset, count - count % 4));
                var nxt = System.Runtime.InteropServices.MemoryMarshal.Cast<byte, float>(_fadeBuffer.AsSpan(0, nextBytes - nextBytes % 4));
                int ch = WaveFormat.Channels;
                int total = Math.Max(n, nextBytes) / 4;
                for (int i = 0; i < total; i++)
                {
                    double t = Math.Min(1, (_fadePos + i / ch) / (double)_fadeLen);
                    float a = i < n / 4 ? cur[i] : 0, b = i < nxt.Length ? nxt[i] * _fadeScale : 0;
                    cur[i] = (float)(a * Math.Cos(t * Math.PI / 2) + b * Math.Sin(t * Math.PI / 2));
                }
                _fadePos += total / ch;
                bool over = n < count || _fadePos >= _fadeLen;
                n = total * 4;
                // antes de pasar a la siguiente: este bloque está igualado para salir con la normalización de la que acaba
                if (n > 0) _eq?.Process(buffer, offset, n);
                if (over && !Waiting)
                {
                    // la que acababa terminó: la siguiente pasa a ser la que suena (ya va por donde iba el fundido)
                    _ended?.Invoke();
                    if (_takeNext(true) is { } next) _source = next;
                    _fadeNext = null;
                    Crossfaded?.Invoke();
                }
                return n;
            }
            if (n == 0)
            {
                if (Waiting) return Silence(buffer, offset, count);
                _ended?.Invoke(); // la que sonaba llegó al final
                if (_takeNext(false) is { } next)
                {
                    _source = next;
                    n = ReadSource(_source, buffer, offset, count);
                }
            }
            // la medida de volumen y tempo, de lo que trae el archivo (antes del ecualizador y la normalización)
            if (n > 0 && _eq != null && _meter?.Invoke() is { } m)
                m.Add(System.Runtime.InteropServices.MemoryMarshal.Cast<byte, float>(buffer.AsSpan(offset, n - n % 4)));
            // con los ajustes que haya justo ahora: el cambio se oye en este mismo bloque, sin transición
            if (n > 0) _eq?.Process(buffer, offset, n);
            return n;
        }

        /// <summary>Lo que toca de la que entra; −1 si no se puede leer (se descarta, y la que suena sigue sin fundido).</summary>
        private int ReadFadeNext(int count)
        {
            if (_fadeBuffer.Length < count) _fadeBuffer = new byte[count];
            int read = -1;
            try { read = ReadSource(_fadeNext!, _fadeBuffer, 0, count); } catch { }
            // Windows a veces da un corte de la red por el final del archivo, sin error
            if (read >= 0 && _fadeNext is not OwningStreamReader { Broken: true }) return read;
            _fadeNext = null;
            _owner.DropNext();
            return -1;
        }

        /// <summary>¿Quedan ya solo los segundos del fundido? Entonces empieza (con la siguiente ya abierta).</summary>
        private void StartFadeIfDue()
        {
            if (_fadeNext != null || Crossfade?.Invoke() is not { } f || f.frames <= 0) return;
            long left = (_source.Length - _source.Position) / Math.Max(1, _source.WaveFormat.BlockAlign);
            if (left > f.frames || left <= 0) return;
            _fadeNext = f.next;
            _fadeLen = (int)left;
            _fadePos = 0;
            _fadeScale = (float)Math.Pow(10, f.gainDb / 20);
        }

        private int ReadSource(WaveStream source, byte[] buffer, int offset, int count)
        {
            {
                if (_toFloat) return ReadAsFloat(source, buffer, offset, count);
                if (_inBytes == _outBytes) return source.Read(buffer, offset, count);

                int samples = count / _outBytes;
                int need = samples * _inBytes;
                if (_buffer.Length < need) _buffer = new byte[need];
                int read = source.Read(_buffer, 0, need);
                int got = read / _inBytes;
                int pad = _outBytes - _inBytes;
                for (int i = 0; i < got; i++)
                {
                    int o = offset + i * _outBytes;
                    for (int z = 0; z < pad; z++) buffer[o + z] = 0;
                    Buffer.BlockCopy(_buffer, i * _inBytes, buffer, o + pad, _inBytes);
                }
                return got * _outBytes;
            }
        }

        /// <summary>PCM entero (16, 24 o 32 bits) a coma flotante de −1 a 1.</summary>
        private int ReadAsFloat(WaveStream source, byte[] buffer, int offset, int count)
        {
            int samples = count / 4;
            int need = samples * _inBytes;
            if (_buffer.Length < need) _buffer = new byte[need];
            int got = source.Read(_buffer, 0, need) / _inBytes;
            var dst = MemoryMarshal.Cast<byte, float>(buffer.AsSpan(offset, got * 4));
            var src = _buffer;
            switch (_inBytes)
            {
                case 2:
                    for (int i = 0, p = 0; i < got; i++, p += 2) dst[i] = (short)(src[p] | src[p + 1] << 8) / 32768f;
                    break;
                case 3:
                    for (int i = 0, p = 0; i < got; i++, p += 3) dst[i] = ((src[p] | src[p + 1] << 8 | src[p + 2] << 16) << 8 >> 8) / 8388608f;
                    break;
                default:
                    for (int i = 0, p = 0; i < got; i++, p += 4) dst[i] = (float)(BitConverter.ToInt32(src, p) / 2147483648.0);
                    break;
            }
            return got * 4;
        }
    }
}

/// <summary>
/// El hilo que entrega el sonido a la tarjeta (el de NAudio, que lee de PcmProvider) se apunta al servicio de audio de
/// Windows (MMCSS, tarea «Pro Audio»): así va por delante de todo lo demás del equipo y no se queda sin turno aunque el
/// procesador esté ocupado. NAudio no lo hace por su cuenta.
/// </summary>
internal static class AudioThread
{
    [ThreadStatic] private static bool _registered;

    public static void Register()
    {
        // una vez por hilo, y nunca uno del pool (se quedaría con la prioridad para otras tareas)
        if (_registered || Thread.CurrentThread.IsThreadPoolThread) return;
        _registered = true;
        try
        {
            int task = 0;
            AvSetMmThreadCharacteristics("Pro Audio", ref task);
        }
        catch { /* sin el servicio (Windows sin audio): sigue con la prioridad normal */ }
    }

    [DllImport("avrt.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr AvSetMmThreadCharacteristics(string taskName, ref int taskIndex);
}
