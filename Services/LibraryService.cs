using System.Text.RegularExpressions;
using Echoplex.Models;

namespace Echoplex.Services;

public sealed record AlbumInfo(string Key, string Name, string Artist, string Directory, List<Song> Songs)
{
    /// <summary>Año más repetido en sus canciones (0 si no lo dicen).</summary>
    public uint Year { get; } = Songs.Where(s => s.Year > 0).GroupBy(s => s.Year).OrderByDescending(g => g.Count()).Select(g => g.Key).FirstOrDefault();
}
public sealed record ArtistInfo(string Name, List<Song> Songs);

/// <summary>
/// Índice de todos los archivos de audio bajo las carpetas de música (sin leer su contenido).
/// Puede haber varias carpetas raíz; <see cref="AllKey"/> es la carpeta virtual "Toda tu música" que las reúne.
/// </summary>
public sealed partial class LibraryService
{
    public static readonly HashSet<string> AudioExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".mp3", ".flac", ".m4a", ".aac", ".wav", ".ogg", ".opus", ".wma", ".aiff", ".aif"
    };

    /// <summary>Clave de "Toda tu música" (no es una ruta real: sus hijas son las carpetas raíz).</summary>
    public const string AllKey = "::todo";

    private Dictionary<string, int> _counts = new(StringComparer.OrdinalIgnoreCase);
    private Dictionary<string, List<string>> _children = new(StringComparer.OrdinalIgnoreCase);
    private Dictionary<string, Song> _byPath = new(StringComparer.OrdinalIgnoreCase);

    public LibraryService(IEnumerable<string> roots) => Roots = Clean(roots);

    /// <summary>Carpetas de música configuradas (existan o no).</summary>
    public IReadOnlyList<string> Roots { get; private set; }
    public List<Song> Songs { get; private set; } = new();

    public static string Normalize(string root) => Path.TrimEndingDirectorySeparator(Path.GetFullPath(root));

    /// <summary>Normaliza, quita duplicados y las carpetas que ya están dentro de otra de la lista.</summary>
    public static List<string> Clean(IEnumerable<string> roots)
    {
        var list = roots.Where(r => !string.IsNullOrWhiteSpace(r)).Select(Normalize)
            .Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        return list.Where(r => !list.Any(o => !Eq(o, r) && IsUnder(r, o))).ToList();
    }

    public static bool IsUnder(string path, string root) =>
        path.Length > root.Length && path.StartsWith(WithSeparator(root), StringComparison.OrdinalIgnoreCase);

    /// <summary>La carpeta con la barra del final: una unidad entera como carpeta de música ("E:\") ya la lleva.</summary>
    public static string WithSeparator(string dir) => Path.EndsInDirectorySeparator(dir) ? dir : dir + Path.DirectorySeparatorChar;

    private static bool Eq(string a, string b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);

    public bool IsRoot(string path) => Roots.Any(r => Eq(r, path));

    /// <summary>La carpeta de música que contiene esta ruta.</summary>
    public string? RootOf(string path) => Roots.FirstOrDefault(r => Eq(r, path) || IsUnder(path, r));

    /// <summary>Ruta para mostrar: "Raíz / sub / carpeta" (con el nombre de su carpeta de música delante si hay varias).</summary>
    public string DisplayPath(string path)
    {
        var root = RootOf(path);
        if (root == null) return path;
        var parts = new List<string>();
        if (Roots.Count > 1 || Eq(root, path)) parts.Add(RootName(root));
        if (!Eq(root, path)) parts.AddRange(Path.GetRelativePath(root, path).Split(Path.DirectorySeparatorChar));
        return string.Join(" / ", parts);
    }

    /// <summary>Nombre de una carpeta de música: el de la carpeta o, si es en línea, el que le puso el usuario.</summary>
    public static string RootName(string root) =>
        OnlineLibrary.RootName(root) ?? (Path.GetFileName(root) is { Length: > 0 } name ? name : root.TrimEnd(Path.DirectorySeparatorChar));

    [GeneratedRegex(@"^(?:\d{1,2}[-.])?(?:(?<n>\d{2,3})(?:\s*[-._)]\s*|\s+)|(?<n>\d)\s*[-._)]\s*)")]
    private static partial Regex TrackPrefix();

    public static bool IsCloudOnly(FileAttributes a) =>
        ((int)a & (0x400000 /* RECALL_ON_DATA_ACCESS */ | 0x40000 /* RECALL_ON_OPEN */ | (int)FileAttributes.Offline)) != 0;

    /// <summary>Resultado de <see cref="Load"/>.</summary>
    /// <param name="Changed">Hay canciones o carpetas nuevas, quitadas o cambiadas: el índice es otro (canciones nuevas incluidas).</param>
    /// <param name="Cloud">Canciones de antes que pasaron a estar solo en la nube (true) o en el dispositivo (false).</param>
    public sealed record LoadResult(bool Changed, IReadOnlyList<(Song Song, bool IsCloud)> Cloud);

    /// <summary>
    /// Recorre las carpetas de música (o una lista nueva, si se indica) y sustituye el índice de golpe al terminar,
    /// así la interfaz nunca ve datos a medias durante un reescaneo. Las carpetas que no existen se saltan.
    /// Si no cambió nada (mismas carpetas y mismos archivos, con el mismo tamaño y fecha), el índice se queda como estaba. Y si
    /// cambió algo, las canciones que siguen igual son las mismas de antes (el mismo objeto): las páginas abiertas, la cola y
    /// el historial de Atrás siguen sabiendo cuál suena.
    /// </summary>
    public LoadResult Load(MetadataCache cache, IEnumerable<string>? newRoots = null)
    {
        var roots = newRoots != null ? Clean(newRoots) : Roots.ToList();
        var opts = new EnumerationOptions
        {
            RecurseSubdirectories = true,
            IgnoreInaccessible = true,
            AttributesToSkip = FileAttributes.System | FileAttributes.Hidden,
        };

        var list = new List<Song>();
        var counts = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
        var children = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);
        var present = new List<string>();
        var under = new Dictionary<string, List<Song>>(StringComparer.OrdinalIgnoreCase);
        var known = _byPath;
        var cloud = new List<(Song, bool)>();
        var reading = new System.Diagnostics.Stopwatch();
        // la de antes si es el mismo archivo (o una nueva); lo de la nube se cambia después, en el hilo de la interfaz
        Song SongFor(string root, string path, long length, long modified, long created, bool isCloud)
        {
            var relative = Relative(root, path);
            if (known.TryGetValue(path, out var same) && same.Length == length && same.LastWriteTicks == modified
                && string.Equals(same.Path, path, StringComparison.Ordinal) && string.Equals(same.RelativePath, relative, StringComparison.Ordinal))
            {
                if (same.IsCloud != isCloud) cloud.Add((same, isCloud));
                return same;
            }
            var song = new Song(path, relative, length, modified, created, isCloud);
            ApplyFallback(song, root);
            if (cache.TryGet(song, out var meta)) ApplyMeta(song, meta);
            else if (known.Count > 0)
            {
                // editada con otro programa o recién llegada: sus etiquetas ya, si son pocas (si no, su página se rehacía sin
                // ellas y la canción desaparecía de su álbum o su género); las demás, en segundo plano, con las de antes mientras
                if (same != null) CopyTags(same, song);
                if (!isCloud && !OnlineLibrary.IsOnline(path) && reading.Elapsed < TimeSpan.FromSeconds(1.5))
                {
                    reading.Start();
                    if (MetadataReader.Read(path) is { } read)
                    {
                        cache.Put(song, read);
                        ApplyMeta(song, read);
                    }
                    reading.Stop();
                }
            }
            return song;
        }
        foreach (var root in roots)
        {
            bool online = OnlineLibrary.IsOnlineRoot(root);
            if (!online && !Directory.Exists(root)) continue;
            present.Add(root);
            counts[root] = 0; // la raíz existe aunque aún no tenga canciones
            var songs = new List<Song>();
            if (online)
            {
                // carpeta en línea: lo que dice su índice (no hay nada en el disco; se reproduce desde la nube)
                foreach (var path in OnlineLibrary.AudioFiles(root, AudioExtensions)) songs.Add(SongFor(root, path, 0, 0, 0, false));
            }
            else foreach (var fi in new DirectoryInfo(root).EnumerateFiles("*", opts))
            {
                if (!AudioExtensions.Contains(fi.Extension)) continue;
                songs.Add(SongFor(root, fi.FullName, fi.Length, fi.LastWriteTimeUtc.Ticks, fi.CreationTimeUtc.Ticks, IsCloudOnly(fi.Attributes)));
            }
            songs = InFolderOrder(songs);

            foreach (var s in songs)
            {
                var dir = s.Directory;
                while (true)
                {
                    // la primera canción de una carpeta es también la que la apunta como hija de la de encima
                    bool first = !under.TryGetValue(dir, out var inside);
                    if (first) under[dir] = inside = new List<Song>();
                    inside!.Add(s);
                    counts[dir] = counts.GetValueOrDefault(dir) + 1;
                    if (Eq(dir, root)) break;
                    var parent = Path.GetDirectoryName(dir);
                    if (parent == null) break;
                    if (!children.TryGetValue(parent, out var kids)) children[parent] = kids = new List<string>();
                    if (first) kids.Add(dir);
                    dir = parent;
                }
            }
            list.AddRange(songs); // en el orden de las carpetas de música
        }
        var old = Songs;
        if (SameFiles(old, roots, present, list)) return new LoadResult(false, cloud);

        foreach (var kids in children.Values)
            kids.Sort((a, b) => NaturalComparer.Instance.Compare(Path.GetFileName(a), Path.GetFileName(b)));
        children[AllKey] = present;
        counts[AllKey] = list.Count;
        var byPath = list.GroupBy(s => s.Path, StringComparer.OrdinalIgnoreCase).ToDictionary(g => g.Key, g => g.First(), StringComparer.OrdinalIgnoreCase);

        _counts = counts;
        _children = children;
        _byPath = byPath;
        _byDir = list.GroupBy(s => s.Directory, StringComparer.OrdinalIgnoreCase).ToDictionary(g => g.Key, g => g.ToList(), StringComparer.OrdinalIgnoreCase);
        lock (_underLock)
        {
            Songs = list;
            _under = under;
        }
        Roots = roots;
        return new LoadResult(true, cloud);
    }

    /// <summary>
    /// Lo recorrido es lo mismo que ya hay en el índice (las canciones salen siempre en el mismo orden). Las rutas se
    /// comparan con mayúsculas: renombrar «cancion.mp3» a «Canción.mp3» también es un cambio.
    /// </summary>
    private bool SameFiles(List<Song> songs, List<string> roots, List<string> present, List<Song> list)
    {
        if (songs.Count != list.Count || !roots.SequenceEqual(Roots, StringComparer.OrdinalIgnoreCase)
            || !present.SequenceEqual(PresentRoots, StringComparer.OrdinalIgnoreCase)) return false;
        for (int i = 0; i < list.Count; i++)
        {
            Song a = songs[i], b = list[i];
            if (a.Length != b.Length || a.LastWriteTicks != b.LastWriteTicks || !string.Equals(a.Path, b.Path, StringComparison.Ordinal)) return false;
        }
        return true;
    }

    /// <summary>Carpetas de música que existen ahora mismo (las hijas de "Toda tu música").</summary>
    public IReadOnlyList<string> PresentRoots => GetChildren(AllKey);

    private Dictionary<string, List<Song>> _byDir = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Canciones que están justo en esta carpeta (sin subcarpetas).</summary>
    public IReadOnlyList<Song> SongsIn(string dir) => _byDir.TryGetValue(dir, out var l) ? l : Array.Empty<Song>();

    public Song? Find(string path) => _byPath.GetValueOrDefault(path);

    public List<Song> Resolve(IEnumerable<string> paths) => paths.Select(Find).Where(s => s != null).Cast<Song>().ToList();

    public int GetCount(string dir) => _counts.GetValueOrDefault(dir);

    public bool HasFolder(string dir) => _counts.ContainsKey(dir);

    public IReadOnlyList<string> GetChildren(string dir) =>
        _children.TryGetValue(dir, out var kids) ? kids : Array.Empty<string>();

    // canciones bajo cada carpeta: salen del propio recorrido (las piden mucho las miniaturas de carpetas)
    private Dictionary<string, List<Song>> _under = new(StringComparer.OrdinalIgnoreCase);
    private readonly object _underLock = new();

    /// <summary>Todas las canciones dentro de la carpeta (con subcarpetas), en el orden de la biblioteca. Copia nueva.</summary>
    public List<Song> SongsUnder(string dir)
    {
        if (Eq(dir, AllKey)) return Songs.ToList();
        lock (_underLock)
        {
            if (!_under.TryGetValue(dir, out var list))
            {
                var prefix = WithSeparator(dir);
                _under[dir] = list = Songs.Where(s => s.Path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)).ToList();
            }
            return list.ToList();
        }
    }

    public static string AlbumKey(Song s) => AlbumDirectory(s.Directory) + "|" + s.Album.ToLowerInvariant();

    [GeneratedRegex(@"^(cd|dis[ck]o?|disc|disk|volume|vol\.?)[\s._-]*\d{1,2}(\b.*)?$", RegexOptions.IgnoreCase)]
    private static partial Regex DiscFolder();

    /// <summary>
    /// Carpeta del álbum: la de la canción o, si es una de discos («CD 1», «Disc 2», «Disco 1»…), la de encima. Así un
    /// álbum doble repartido en subcarpetas es un solo álbum.
    /// </summary>
    public static string AlbumDirectory(string dir) => AlbumDirectories.GetOrAdd(dir, static d =>
        DiscFolder().IsMatch(Path.GetFileName(d) ?? "") && Path.GetDirectoryName(d) is { Length: > 0 } up ? up : d);

    // se pregunta por cada canción, y siempre por las mismas carpetas
    private static readonly System.Collections.Concurrent.ConcurrentDictionary<string, string> AlbumDirectories = new(StringComparer.Ordinal);

    /// <summary>Un catálogo ya calculado y con qué se calculó: vale mientras no cambien ni las canciones ni sus etiquetas.</summary>
    private sealed record Catalog<T>(List<Song> Songs, int Tags, List<T> Items);
    private Catalog<AlbumInfo>? _albums;
    private Catalog<ArtistInfo>? _artists;

    private List<T> Cached<T>(ref Catalog<T>? cache, Func<List<Song>, List<T>> build)
    {
        var songs = Songs;
        int tags = Song.TagVersion;
        if (Volatile.Read(ref cache) is { } c && ReferenceEquals(c.Songs, songs) && c.Tags == tags) return c.Items;
        var items = build(songs);
        Volatile.Write(ref cache, new Catalog<T>(songs, tags, items));
        return items;
    }

    /// <summary>Álbumes: canciones de la misma carpeta con el mismo nombre de álbum. La lista es compartida: no se modifica.</summary>
    public List<AlbumInfo> GetAlbums() => Cached(ref _albums, BuildAlbums);

    private static List<AlbumInfo> BuildAlbums(List<Song> all) => all
        .GroupBy(AlbumKey, StringComparer.OrdinalIgnoreCase)
        .Select(g => BuildAlbum(g.Key, g))
        .OrderBy(a => a.Name, NaturalComparer.Instance)
        .ToList();

    private static AlbumInfo BuildAlbum(string key, IEnumerable<Song> group)
    {
        var first = group.First();
        // por número de pista de los metadatos, o por nombre de archivo si esa carpeta usa nombres de fichero
        // un álbum doble no mezcla sus discos (1 del primero, 1 del segundo, 2 del primero…): primero el disco, por su
        // etiqueta o por su carpeta de disco
        var songs = (first.UseFileName
            ? group.OrderBy(s => s.Directory, NaturalComparer.Instance).ThenBy(s => s.FileName, NaturalComparer.Instance)
            : group.OrderBy(s => s.DiscNumber == 0 ? uint.MaxValue : s.DiscNumber)
                .ThenBy(s => s.Directory, NaturalComparer.Instance)
                .ThenBy(s => s.TrackNumber == 0 ? uint.MaxValue : s.TrackNumber)
                .ThenBy(s => s.FileName, NaturalComparer.Instance)).ToList();
        var artist = songs.Any(s => s.IsCompilation) ? "Varios artistas"
            : songs.GroupBy(s => s.ArtistKey).OrderByDescending(x => x.Count()).First().Key;
        return new AlbumInfo(key, songs[0].Album, artist, AlbumDirectory(songs[0].Directory), songs);
    }

    /// <summary>
    /// Un álbum por su clave, sin agrupar toda la biblioteca: la clave empieza por su carpeta (una ruta de Windows
    /// no puede contener "|"), así que basta con las canciones de esa carpeta. Mismo resultado que en GetAlbums.
    /// </summary>
    public AlbumInfo? GetAlbum(string key)
    {
        int bar = key.IndexOf('|');
        if (bar <= 0) return null;
        var dir = key[..bar];
        // también las de sus carpetas de disco («CD 1», «CD 2»…)
        var candidates = SongsIn(dir).Concat(GetChildren(dir).Where(c => DiscFolder().IsMatch(Path.GetFileName(c) ?? "")).SelectMany(SongsIn));
        var group = candidates.Where(s => string.Equals(AlbumKey(s), key, StringComparison.OrdinalIgnoreCase)).ToList();
        return group.Count == 0 ? null : BuildAlbum(AlbumKey(group[0]), group);
    }

    /// <summary>
    /// Artistas por el artista del álbum (o el de la canción si las etiquetas no lo dicen). Los recopilatorios no crean un
    /// artista por cada canción suelta: sus canciones salen en los álbumes, y en la página de cada artista que aparezca.
    /// La lista es compartida: no se modifica.
    /// </summary>
    public List<ArtistInfo> GetArtists() => Cached(ref _artists, BuildArtists);

    private static List<ArtistInfo> BuildArtists(List<Song> all) => all
        .Where(s => !s.IsCompilation)
        .GroupBy(s => s.ArtistKey, StringComparer.OrdinalIgnoreCase)
        .Where(g => g.Key.Length > 0)
        .Select(g => new ArtistInfo(g.First().ArtistKey, g.ToList()))
        .OrderBy(a => a.Name, NaturalComparer.Instance)
        .ToList();

    /// <summary>Las suyas (como artista del álbum) y en las que sale (como artista de la canción, también en recopilatorios).</summary>
    public List<Song> SongsByArtist(string name) =>
        Songs.Where(s => string.Equals(s.ArtistKey, name, StringComparison.OrdinalIgnoreCase)
                         || string.Equals(s.PrimaryArtist, name, StringComparison.OrdinalIgnoreCase)).ToList();

    /// <summary>Géneros de las etiquetas, con sus canciones (los que no tienen género no salen).</summary>
    public List<ArtistInfo> GetGenres() => Songs
        .Where(s => s.Genre.Length > 0)
        .GroupBy(s => s.Genre, StringComparer.OrdinalIgnoreCase)
        .Select(g => new ArtistInfo(g.First().Genre, g.ToList()))
        .OrderBy(a => a.Name, NaturalComparer.Instance)
        .ToList();

    public List<Song> SongsByGenre(string name) =>
        Songs.Where(s => string.Equals(s.Genre, name, StringComparison.OrdinalIgnoreCase)).ToList();

    /// <summary>Título/artista/álbum deducidos de la ruta, para archivos sin etiquetas leídas.</summary>
    /// <summary>
    /// Lo mismo que <see cref="Path.GetRelativePath(string, string)"/> para algo de dentro de la carpeta, sin preguntar al
    /// disco: esa lo hace por cada ruta que lleve «~» (podría ser un nombre corto), y las canciones en línea ni están en él.
    /// </summary>
    public static string Relative(string root, string path)
    {
        if (!path.StartsWith(root, StringComparison.OrdinalIgnoreCase)) return Path.GetRelativePath(root, path);
        if (path.Length == root.Length) return ".";
        if (Path.EndsInDirectorySeparator(root)) return path[root.Length..]; // la raíz de un disco
        return path[root.Length] == Path.DirectorySeparatorChar ? path[(root.Length + 1)..] : Path.GetRelativePath(root, path);
    }

    /// <summary>
    /// Por carpeta y, dentro, por nombre de archivo. Las carpetas se ordenan aparte, una vez cada una: comparar así es lento,
    /// y casi todas las comparaciones eran entre las mismas rutas.
    /// </summary>
    public static List<Song> InFolderOrder(List<Song> songs)
    {
        var dirs = songs.Select(s => s.Directory).Distinct(StringComparer.Ordinal).ToList();
        dirs.Sort(NaturalComparer.Instance);
        var order = new Dictionary<string, int>(dirs.Count, StringComparer.Ordinal);
        int place = 0;
        for (int i = 0; i < dirs.Count; i++)
        {
            // las que solo cambian en mayúsculas valen lo mismo: sus canciones van mezcladas, por nombre
            if (i > 0 && NaturalComparer.Instance.Compare(dirs[i - 1], dirs[i]) != 0) place = i;
            order[dirs[i]] = place;
        }
        var placed = songs.ConvertAll(s => (Place: order[s.Directory], Song: s));
        placed.Sort((a, b) => a.Place != b.Place ? a.Place.CompareTo(b.Place) : NaturalComparer.Instance.Compare(a.Song.FileName, b.Song.FileName));
        return placed.ConvertAll(p => p.Song);
    }

    private static void ApplyFallback(Song s, string root)
    {
        var name = Path.GetFileNameWithoutExtension(s.FileName);
        var m = TrackPrefix().Match(name);
        if (m.Success && m.Length < name.Length)
        {
            if (uint.TryParse(m.Groups["n"].Value, out var n)) s.TrackNumber = n;
            name = name[m.Length..];
        }
        s.Title = name.Trim();

        var rel = Relative(root, s.Directory);
        var parts = rel == "." ? Array.Empty<string>() : rel.Split(Path.DirectorySeparatorChar);
        s.Artist = parts.Length > 0 ? parts[0] : "Artista desconocido";
        s.Album = parts.Length > 0 ? parts[^1] : "Música";
    }

    /// <summary>Las etiquetas de la misma canción antes de cambiar su archivo, hasta que se lean las nuevas.</summary>
    private static void CopyTags(Song from, Song to)
    {
        to.Title = from.MetaTitle;
        to.Artist = from.Artist;
        to.Album = from.Album;
        to.TrackNumber = from.TrackNumber;
        to.Duration = from.Duration;
        to.AlbumArtist = from.AlbumArtist;
        to.DiscNumber = from.DiscNumber;
        to.Year = from.Year;
        to.Genre = from.Genre;
        to.TrackGain = from.TrackGain;
        to.AlbumGain = from.AlbumGain;
        to.TrackPeak = from.TrackPeak;
        to.AlbumPeak = from.AlbumPeak;
        to.TagBpm = from.TagBpm;
    }

    public static void ApplyMeta(Song s, CachedMeta m)
    {
        if (!string.IsNullOrWhiteSpace(m.T)) s.Title = m.T.Trim();
        if (!string.IsNullOrWhiteSpace(m.A)) s.Artist = m.A.Trim();
        if (!string.IsNullOrWhiteSpace(m.B)) s.Album = m.B.Trim();
        if (m.N > 0) s.TrackNumber = m.N;
        if (m.Ms > 0) s.Duration = TimeSpan.FromMilliseconds(m.Ms);
        s.AlbumArtist = m.AA?.Trim() ?? "";
        s.DiscNumber = m.D;
        s.Year = m.Y;
        s.Genre = m.G?.Trim() ?? "";
        s.TrackGain = m.RT;
        s.AlbumGain = m.RA;
        s.TrackPeak = m.PT;
        s.AlbumPeak = m.PA;
        s.TagBpm = m.Bpm;
        // leída con una versión anterior: se usa ya, y se vuelve a leer en segundo plano para completar lo nuevo
        // (y una vacía que no se sepa ilegible fue un fallo pasajero de una versión anterior: también se vuelve a leer)
        s.MetadataLoaded = m.V >= CachedMeta.Current && (!m.IsEmpty || m.Unreadable);
        Song.TagsChanged();
    }
}
