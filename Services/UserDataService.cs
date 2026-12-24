using System.Collections.ObjectModel;
using System.Text.Json;
using System.Windows.Threading;
using Echoplex.Models;

namespace Echoplex.Services;

public sealed class PlaylistData
{
    public string Id { get; set; } = Guid.NewGuid().ToString("N");
    public string Name { get; set; } = "";
    public List<string> Songs { get; set; } = new();
    public DateTime Created { get; set; } = DateTime.Now;
    /// <summary>Solo en las inteligentes (las versiones anteriores lo ignoran y la leen como una normal).</summary>
    [System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)]
    public SmartRules? Smart { get; set; }
}

public sealed class HistoryEntry
{
    public string P { get; set; } = "";
    public DateTime At { get; set; }
}

public sealed class PlayStat
{
    public int Count { get; set; }
    public double Seconds { get; set; }
    public DateTime Last { get; set; }
}

public sealed class UserData
{
    public List<string> Favorites { get; set; } = new();
    public List<PlaylistData> Playlists { get; set; } = new();
    public List<HistoryEntry> History { get; set; } = new();
    public Dictionary<string, PlayStat> Stats { get; set; } = new(StringComparer.OrdinalIgnoreCase);
    /// <summary>Segundos escuchados por día (yyyy-MM-dd).</summary>
    public Dictionary<string, double> Daily { get; set; } = new();
}

/// <summary>Favoritas, playlists, historial y estadísticas de escucha.</summary>
public sealed class UserDataService
{
    private const int MaxHistory = 3000;
    /// <summary>Copias diarias que se guardan en backups\ (una por día, la del primer guardado).</summary>
    private const int KeepBackups = 14;
    private readonly string _file = Path.Combine(SettingsStore.DataDirectory, "userdata.json");
    private UserData _data = new();
    private HashSet<string> _favorites = new(StringComparer.OrdinalIgnoreCase);
    private bool _dirty;
    private bool _saveQueued;
    private string? _backupDay;

    public ObservableCollection<Playlist> Playlists { get; } = new();

    public event Action? FavoritesChanged;
    public event Action? PlaylistsChanged;

    public IReadOnlyList<string> Favorites => _data.Favorites;
    public IReadOnlyList<HistoryEntry> History => _data.History;
    public IReadOnlyDictionary<string, PlayStat> Stats => _data.Stats;
    public IReadOnlyDictionary<string, double> Daily => _data.Daily;

    public void Load()
    {
        var result = JsonStore.Read<UserData>(_file, out var loaded);
        if (result == JsonStore.Result.Damaged)
        {
            // estropeado: se aparta y se vuelve a la copia diaria más reciente que se lea bien
            JsonStore.SetAside(_file);
            loaded = LatestBackup();
        }
        // no se ha podido ni leer: no se guarda nada encima de lo que hay
        _locked = result == JsonStore.Result.Locked;
        _data = loaded ?? new UserData();
        _data.Stats = new Dictionary<string, PlayStat>(_data.Stats, StringComparer.OrdinalIgnoreCase);
        _favorites = new HashSet<string>(_data.Favorites, StringComparer.OrdinalIgnoreCase);
    }

    private bool _locked;
    /// <summary>No se pudo leer porque otro programa lo tenía cogido: esta vez va vacío, y no se guarda.</summary>
    public bool Unreadable => _locked;

    private static string BackupFolder => Path.Combine(SettingsStore.DataDirectory, "backups");

    private static UserData? LatestBackup()
    {
        try
        {
            foreach (var f in new DirectoryInfo(BackupFolder).GetFiles("userdata-*.json").OrderByDescending(f => f.Name))
                if (JsonStore.Read<UserData>(f.FullName, out var data) == JsonStore.Result.Ok) return data;
        }
        catch
        {
            // sin copias
        }
        return null;
    }

    /// <summary>Rellena la colección observable (debe llamarse desde el hilo de la interfaz).</summary>
    public void PopulatePlaylists()
    {
        Playlists.Clear();
        foreach (var p in _data.Playlists) Playlists.Add(new Playlist(p.Id, p.Name, p.Songs, p.Created) { Smart = p.Smart });
    }

    private readonly object _writeLock = new();

    /// <summary>Guarda ya, esperando a que esté escrito (al cerrar).</summary>
    public void Save(bool force = false) => Write(Snapshot(force));

    /// <summary>
    /// Guardado periódico mientras suena: los datos se copian a bytes aquí (en el hilo de la interfaz, que es
    /// donde cambian) y el archivo se escribe en segundo plano, sin parar la interfaz.
    /// </summary>
    public void SaveInBackground()
    {
        var data = Snapshot(false);
        if (data != null) Task.Run(() => Write(data));
    }

    /// <summary>Los datos en un momento dado, numerados: si dos guardados llegan cambiados de orden, el viejo no pisa al nuevo.</summary>
    private sealed record Saved(int Number, byte[] Bytes);
    private int _snapshots;
    private int _written;

    private Saved? Snapshot(bool force)
    {
        if (_locked || !_dirty && !force) return null;
        try
        {
            _data.Playlists = Playlists.Select(p => new PlaylistData { Id = p.Id, Name = p.Name, Songs = p.Songs, Created = p.Created, Smart = p.Smart }).ToList();
            var bytes = JsonSerializer.SerializeToUtf8Bytes(_data);
            _dirty = false;
            return new Saved(++_snapshots, bytes);
        }
        catch
        {
            return null; // se reintenta en el siguiente guardado
        }
    }

    /// <summary>
    /// Favoritas y playlists se guardan enseguida, sin esperar al guardado periódico: son lo que más duele perder si
    /// Echoplex no llega a cerrarse bien (apagar el PC, un cuelgue). Varios cambios seguidos se guardan juntos.
    /// </summary>
    private void SaveSoon()
    {
        _dirty = true;
        if (_saveQueued) return;
        _saveQueued = true;
        Dispatcher.CurrentDispatcher.BeginInvoke(() =>
        {
            _saveQueued = false;
            SaveInBackground();
        }, DispatcherPriority.Normal);
    }

    private void Write(Saved? data)
    {
        if (data == null) return;
        lock (_writeLock) // de uno en uno: el de cierre espera al que esté en marcha
        {
            if (data.Number < _written) return; // ya se guardó algo más nuevo
            try
            {
                Directory.CreateDirectory(SettingsStore.DataDirectory);
                BackupDaily();
                JsonStore.WriteDurable(_file, data.Bytes);
                _written = data.Number;
            }
            catch
            {
                _dirty = true; // se reintenta en el siguiente guardado
            }
        }
    }

    /// <summary>
    /// Antes del primer guardado de cada día, copia lo que había en backups\userdata-AAAA-MM-DD.json (se quedan las
    /// de las dos últimas semanas): si algo se pierde, se puede volver al día anterior.
    /// </summary>
    private void BackupDaily()
    {
        var day = DateTime.Today.ToString("yyyy-MM-dd");
        if (_backupDay == day) return;
        try
        {
            if (File.Exists(_file))
            {
                var dir = BackupFolder;
                Directory.CreateDirectory(dir);
                var target = Path.Combine(dir, $"userdata-{day}.json");
                if (!File.Exists(target)) File.Copy(_file, target);
                foreach (var old in new DirectoryInfo(dir).GetFiles("userdata-*.json").OrderByDescending(f => f.Name).Skip(KeepBackups))
                    old.Delete();
            }
            _backupDay = day;
        }
        catch
        {
            // sin copia hoy: se vuelve a intentar en el siguiente guardado
        }
    }

    // ---------- favoritas ----------

    public bool IsFavorite(string path) => _favorites.Contains(path);

    public void SetFavorite(Song song, bool value)
    {
        if (value == _favorites.Contains(song.Path)) { song.IsFavorite = value; return; }
        if (value)
        {
            _favorites.Add(song.Path);
            _data.Favorites.Insert(0, song.Path);
        }
        else
        {
            _favorites.Remove(song.Path);
            _data.Favorites.RemoveAll(p => string.Equals(p, song.Path, StringComparison.OrdinalIgnoreCase));
        }
        song.IsFavorite = value;
        SaveSoon();
        FavoritesChanged?.Invoke();
    }

    // ---------- playlists ----------

    public Playlist CreatePlaylist(string name, IEnumerable<Song>? songs = null)
    {
        var p = new Playlist(Guid.NewGuid().ToString("N"), name, songs?.Select(s => s.Path).ToList() ?? new(), DateTime.Now);
        Playlists.Add(p);
        Touch();
        return p;
    }

    /// <summary>Playlist inteligente: sus canciones las ponen sus reglas (<see cref="SetSongs"/>).</summary>
    public Playlist CreateSmartPlaylist(string name, SmartRules rules)
    {
        var p = new Playlist(Guid.NewGuid().ToString("N"), name, new(), DateTime.Now) { Smart = rules };
        Playlists.Add(p);
        Touch();
        return p;
    }

    public void SetRules(Playlist p, SmartRules rules)
    {
        p.Smart = rules;
        Touch(p);
    }

    /// <summary>Las canciones que dan ahora sus reglas (solo se guarda si cambió algo).</summary>
    public void SetSongs(Playlist p, IList<string> paths)
    {
        if (p.Songs.SequenceEqual(paths, StringComparer.OrdinalIgnoreCase)) return;
        p.Songs.Clear();
        p.Songs.AddRange(paths);
        Touch(p);
    }

    public void RenamePlaylist(Playlist p, string name)
    {
        p.Name = name;
        Touch();
    }

    public void DeletePlaylist(Playlist p)
    {
        Playlists.Remove(p);
        Touch();
    }

    public int AddToPlaylist(Playlist p, IEnumerable<Song> songs)
    {
        if (p.IsSmart) return 0; // se rellena sola
        int added = 0;
        var inside = new HashSet<string>(p.Songs, StringComparer.OrdinalIgnoreCase);
        foreach (var s in songs)
        {
            if (!inside.Add(s.Path)) continue;
            p.Songs.Add(s.Path);
            added++;
        }
        Touch(p);
        return added;
    }

    public void RemoveFromPlaylist(Playlist p, IEnumerable<Song> songs)
    {
        var set = new HashSet<string>(songs.Select(s => s.Path), StringComparer.OrdinalIgnoreCase);
        p.Songs.RemoveAll(set.Contains);
        Touch(p);
    }

    public void MoveInPlaylist(Playlist p, Song song, int delta)
    {
        int i = p.Songs.FindIndex(x => string.Equals(x, song.Path, StringComparison.OrdinalIgnoreCase));
        int j = i + delta;
        if (i < 0 || j < 0 || j >= p.Songs.Count) return;
        (p.Songs[i], p.Songs[j]) = (p.Songs[j], p.Songs[i]);
        Touch(p);
    }

    private void Touch(Playlist? p = null)
    {
        p?.NotifySongsChanged();
        SaveSoon();
        PlaylistsChanged?.Invoke();
    }

    // ---------- escucha ----------

    public void RecordListen(Song song, double seconds)
    {
        if (seconds <= 0) return;
        if (!_data.Stats.TryGetValue(song.Path, out var st)) _data.Stats[song.Path] = st = new PlayStat();
        st.Seconds += seconds;
        // se llama 4 veces por segundo: la clave del día solo se rehace cuando cambia la fecha
        var today = DateTime.Today;
        if (today != _dayDate)
        {
            _dayDate = today;
            _dayKey = today.ToString("yyyy-MM-dd");
        }
        _data.Daily[_dayKey] = _data.Daily.GetValueOrDefault(_dayKey) + seconds;
        _dirty = true;
    }

    private DateTime _dayDate;
    private string _dayKey = "";

    public void RecordPlay(Song song)
    {
        if (!_data.Stats.TryGetValue(song.Path, out var st)) _data.Stats[song.Path] = st = new PlayStat();
        st.Count++;
        st.Last = DateTime.Now;
        _data.History.Insert(0, new HistoryEntry { P = song.Path, At = DateTime.Now });
        if (_data.History.Count > MaxHistory) _data.History.RemoveRange(MaxHistory, _data.History.Count - MaxHistory);
        _dirty = true;
    }

    public PlayStat? GetStat(string path) => _data.Stats.GetValueOrDefault(path);
}
