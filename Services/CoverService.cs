using System.Collections.Concurrent;
using System.Windows.Media.Imaging;
using Echoplex.Models;

namespace Echoplex.Services;

/// <summary>
/// Busca y decodifica portadas. Orden para una carpeta:
///   1. imágenes de la propia carpeta (cover/folder/front primero) y de sus subcarpetas de arte,
///   2. imágenes de las subcarpetas, en orden natural (el primer disco primero),
///   3. la portada incrustada en las canciones del primer disco que esté en el dispositivo.
/// Una imagen que no se pueda decodificar se salta y se prueba la siguiente.
/// Con allowDownload=false nunca toca imágenes que estén solo en OneDrive.
/// </summary>
public sealed class CoverService
{
    private static readonly Dictionary<string, int> ImageExt = new(StringComparer.OrdinalIgnoreCase)
    {
        [".jpg"] = 0, [".jpeg"] = 0, [".png"] = 0, [".bmp"] = -1, [".gif"] = -2, [".tif"] = -3, [".tiff"] = -3, [".webp"] = -2,
    };
    private static readonly string[] ArtFolders = { "scans", "scan", "covers", "cover", "artwork", "art", "images" };
    private static readonly string[] Preferred = { "cover", "folder", "front", "portada", "album" };
    private static readonly string[] Avoid = { "back", "cd", "disc", "disk", "inlay", "tray", "inside", "obi" };
    private const int MaxImageAttempts = 12;
    private const int MaxEmbeddedAttempts = 8;

    private readonly ConcurrentDictionary<string, string[]> _dirImages = new(StringComparer.OrdinalIgnoreCase);
    private readonly ConcurrentDictionary<string, BitmapSource?> _images = new(StringComparer.OrdinalIgnoreCase);
    private readonly SemaphoreSlim _gate = new(3);
    // las de carpetas en línea van por su propia cola: mientras se bajan de la nube (la primera vez, a veces varios MB),
    // las del disco no esperan detrás de ellas
    private readonly SemaphoreSlim _onlineGate = new(4);

    private SemaphoreSlim GateFor(string path) => OnlineLibrary.IsOnline(path) ? _onlineGate : _gate;
    // las portadas grandes (cabeceras, reproductor: ~1,6 MB cada una) y las miniaturas (~0,35 MB) no se guardan todas para
    // siempre: solo las más recientes de cada tipo; si se vuelve a pedir una más antigua, se decodifica otra vez del mismo
    // archivo (o se aprovecha la que siga a la vista en alguna página)
    private const int LargeSize = 500, MaxLarge = 80;
    private const long MaxSmallBytes = 160L << 20;
    private readonly ConcurrentQueue<string> _largeKeys = new();
    private readonly ConcurrentQueue<(string Key, long Bytes)> _smallKeys = new();
    private long _smallBytes;
    private readonly ConcurrentDictionary<string, WeakReference<BitmapSource>> _dropped = new(StringComparer.OrdinalIgnoreCase);

    public static bool IsImage(string extension) => ImageExt.ContainsKey(extension);

    /// <summary>Carátulas elegidas por el usuario: carpeta → imagen (en %LocalAppData%\Echoplex\covers). Mandan sobre todo lo demás.</summary>
    private Dictionary<string, string> _custom = new(StringComparer.OrdinalIgnoreCase);

    public void SetCustomCovers(IDictionary<string, string>? map)
    {
        _custom = map == null ? new(StringComparer.OrdinalIgnoreCase) : new Dictionary<string, string>(map, StringComparer.OrdinalIgnoreCase);
        ClearCache();
    }

    private string? CustomFor(string dir) => _custom.TryGetValue(dir, out var f) && File.Exists(f) ? f : null;

    public bool HasCustomCover(string dir) => CustomFor(dir) != null;

    /// <summary>La mejor imagen de una carpeta (sin mirar subcarpetas de discos); la personalizada primero.</summary>
    public string? FindCoverFile(string dir) => CustomFor(dir) ?? ImagesIn(dir).FirstOrDefault();

    /// <summary>Olvida las portadas encontradas (al cambiar de carpeta de música o de carátula personalizada).</summary>
    public void ClearCache()
    {
        _dirImages.Clear();
        _images.Clear();
        _dropped.Clear();
        _largeKeys.Clear();
        _smallKeys.Clear();
        Interlocked.Exchange(ref _smallBytes, 0);
    }

    /// <summary>
    /// Olvida lo que se sabe de una carpeta y de las de encima (su portada puede salir de esta), porque ha cambiado una imagen o una canción.
    /// </summary>
    public void Forget(string dir)
    {
        var up = new List<string>();
        for (var d = dir; !string.IsNullOrEmpty(d); d = Path.GetDirectoryName(d))
        {
            up.Add("folder:" + d + "|");
            _dirImages.TryRemove(d, out _);
        }
        var files = "file:" + LibraryService.WithSeparator(dir);
        var inside = "embedded:" + LibraryService.WithSeparator(dir);
        bool Mine(string key) => key.StartsWith(files, StringComparison.OrdinalIgnoreCase) || key.StartsWith(inside, StringComparison.OrdinalIgnoreCase) || up.Any(u => key.StartsWith(u, StringComparison.OrdinalIgnoreCase));
        foreach (var key in _images.Keys.Where(Mine)) _images.TryRemove(key, out _);
        foreach (var key in _dropped.Keys.Where(Mine)) _dropped.TryRemove(key, out _);
    }

    /// <summary>
    /// Suelta las portadas guardadas (con la ventana sin ver): las que estén puestas en alguna página se siguen aprovechando;
    /// las demás se vuelven a decodificar de su archivo si hacen falta. Lo averiguado de cada carpeta se conserva.
    /// </summary>
    public void Rest()
    {
        foreach (var (key, weak) in _dropped)
            if (!weak.TryGetTarget(out _)) _dropped.TryRemove(key, out _);
        foreach (var (key, img) in _images)
            if (img != null) Drop(key);
        _largeKeys.Clear();
        _smallKeys.Clear();
        Interlocked.Exchange(ref _smallBytes, 0);
    }

    private void Remember(string key, BitmapSource? img, int size)
    {
        bool isNew = !_images.ContainsKey(key);
        _images[key] = img;
        if (img == null || !isNew) return;
        if (size >= LargeSize)
        {
            _largeKeys.Enqueue(key);
            while (_largeKeys.Count > MaxLarge && _largeKeys.TryDequeue(out var oldest)) Drop(oldest);
            return;
        }
        long bytes = 4L * img.PixelWidth * img.PixelHeight;
        _smallKeys.Enqueue((key, bytes));
        Interlocked.Add(ref _smallBytes, bytes);
        while (Interlocked.Read(ref _smallBytes) > MaxSmallBytes && _smallKeys.TryDequeue(out var oldest))
        {
            Interlocked.Add(ref _smallBytes, -oldest.Bytes);
            Drop(oldest.Key);
        }
    }

    private void Drop(string key)
    {
        if (_images.TryRemove(key, out var img) && img != null) _dropped[key] = new WeakReference<BitmapSource>(img);
    }

    /// <summary>La guardada con esa clave (también una ya soltada que siga a la vista en alguna página).</summary>
    private bool Recall(string key, int size, out BitmapSource? img)
    {
        if (_images.TryGetValue(key, out img)) return true;
        if (!_dropped.TryRemove(key, out var weak) || !weak.TryGetTarget(out img)) return false;
        Remember(key, img, size);
        return true;
    }

    /// <summary>
    /// La miniatura de 75×75 que Windows deja en las carpetas de música (AlbumArtSmall.jpg): nunca es la carátula,
    /// ni siquiera a falta de otra. En el disco suele estar oculta, pero puede haber perdido el atributo al copiarla,
    /// y en las carpetas de OneDrive en línea no se sabe si lo está (antes ganaba a la buena por llamarse «Album…»).
    /// </summary>
    internal static bool IsWindowsThumbnail(string path) =>
        Path.GetFileNameWithoutExtension(path).Equals("AlbumArtSmall", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// Imágenes candidatas de una carpeta y sus subcarpetas de arte, de mejor a peor. Se ignoran las ocultas
    /// o de sistema: Windows deja en cada disco un AlbumArtSmall.jpg (75×75) y un Folder.jpg (200×200) ocultos.
    /// A igual puntuación gana el archivo más grande (más resolución).
    /// </summary>
    private string[] ImagesIn(string dir) => _dirImages.GetOrAdd(dir, d =>
    {
        // carpeta en línea: las imágenes que dice su índice, las de nombre de portada primero
        if (OnlineLibrary.IsOnline(d))
            return OnlineLibrary.ImagesIn(d)
                .Where(p => !IsWindowsThumbnail(p))
                .OrderByDescending(p => Preferred.Any(Path.GetFileNameWithoutExtension(p).ToLowerInvariant().Contains) ? 1 : 0)
                .ThenBy(p => p, NaturalComparer.Instance).ToArray();
        try
        {
            var root = new DirectoryInfo(d);
            var files = Visible(root).ToList();
            foreach (var sub in root.EnumerateDirectories())
                if (ArtFolders.Contains(sub.Name.ToLowerInvariant()))
                    files.AddRange(Visible(sub));

            int Score(FileInfo f)
            {
                var n = Path.GetFileNameWithoutExtension(f.Name).ToLowerInvariant();
                int s = ImageExt[f.Extension];
                if (Preferred.Any(n.Contains)) s += 10;
                if (Avoid.Any(a => n.Contains(a))) s -= 5;
                if (n.Contains("small") || n.Contains("thumb")) s -= 8;
                if (!string.Equals(f.DirectoryName, d, StringComparison.OrdinalIgnoreCase)) s -= 2; // las de la propia carpeta antes que los escaneos
                return s;
            }
            return files.OrderByDescending(Score).ThenByDescending(f => f.Length).ThenBy(f => f.FullName, NaturalComparer.Instance)
                .Select(f => f.FullName).ToArray();
        }
        catch
        {
            return Array.Empty<string>();
        }
    });

    private static IEnumerable<string> HiddenImagesIn(string dir)
    {
        try
        {
            return new DirectoryInfo(dir).EnumerateFiles()
                .Where(f => ImageExt.ContainsKey(f.Extension) && (f.Attributes & (FileAttributes.Hidden | FileAttributes.System)) != 0 && !IsWindowsThumbnail(f.Name))
                .OrderByDescending(f => f.Length).Select(f => f.FullName).ToList();
        }
        catch
        {
            return Array.Empty<string>();
        }
    }

    private static IEnumerable<FileInfo> Visible(DirectoryInfo dir) =>
        dir.EnumerateFiles().Where(f => ImageExt.ContainsKey(f.Extension) && (f.Attributes & (FileAttributes.Hidden | FileAttributes.System)) == 0 && !IsWindowsThumbnail(f.Name));

    /// <summary>Imágenes de la carpeta y luego de sus subcarpetas (primer disco primero).</summary>
    private IEnumerable<string> ImagesUnder(string dir, int depth = 0)
    {
        foreach (var f in ImagesIn(dir)) yield return f;
        if (depth > 6) yield break;
        string[] subs;
        // en línea: las subcarpetas que dice su índice (en el disco no existen)
        if (OnlineLibrary.IsOnline(dir))
            subs = OnlineLibrary.SubfoldersOf(dir)
                .Where(s => !ArtFolders.Contains(Path.GetFileName(s).ToLowerInvariant()))
                .OrderBy(s => s, NaturalComparer.Instance)
                .ToArray();
        else try
        {
            subs = Directory.EnumerateDirectories(dir)
                .Where(s => (new DirectoryInfo(s).Attributes & (FileAttributes.Hidden | FileAttributes.System)) == 0)
                .Where(s => !ArtFolders.Contains(Path.GetFileName(s).ToLowerInvariant()))
                .OrderBy(s => s, NaturalComparer.Instance)
                .ToArray();
        }
        catch
        {
            yield break;
        }
        foreach (var sub in subs)
            foreach (var f in ImagesUnder(sub, depth + 1))
                yield return f;
    }

    /// <summary>
    /// Portada de una canción. Si su carpeta tiene imagen (o carátula elegida), esa: el álbum de siempre. Si no, la incrustada
    /// en la propia canción, para que en una carpeta de canciones sueltas cada una lleve la suya. Si la canción está solo
    /// en la nube o no trae imagen, la incrustada en otra de <paramref name="siblings"/> del mismo álbum que esté en el PC.
    /// </summary>
    /// <param name="deepImages">Mirar también imágenes de subcarpetas (cabecera de la página de un álbum).</param>
    /// <param name="priority">Lo que el usuario está mirando (cabecera de página, canción actual): no espera a la cola.</param>
    public async Task<BitmapSource?> GetSongCoverAsync(Song song, IEnumerable<Song> siblings, int size, bool allowDownload = true, bool priority = false, bool deepImages = false)
    {
        if (priority) return await Task.Run(() => SongCover(song, siblings, size, allowDownload, deepImages));
        var gate = GateFor(song.Path);
        await gate.WaitAsync();
        try
        {
            return await Task.Run(() => SongCover(song, siblings, size, allowDownload, deepImages));
        }
        finally
        {
            gate.Release();
        }
    }

    /// <summary>La incrustada en esta canción y nada más (null si no trae o está solo en la nube).</summary>
    public async Task<BitmapSource?> GetEmbeddedCoverAsync(Song song, int size, bool priority = false)
    {
        if (song.IsCloud) return null;
        if (priority) return await Task.Run(() => EmbeddedCover(song, size));
        var gate = GateFor(song.Path);
        await gate.WaitAsync();
        try
        {
            return await Task.Run(() => EmbeddedCover(song, size));
        }
        finally
        {
            gate.Release();
        }
    }

    /// <summary>Bytes de la portada de una canción para los controles multimedia de Windows (imagen de la carpeta o incrustada).</summary>
    public byte[]? CoverBytes(Song song)
    {
        try
        {
            if (FindCoverFile(song.Directory) is { } file) return OnlineLibrary.IsOnline(file) ? OnlineLibrary.CoverBytes(file, embedded: false) : File.ReadAllBytes(file);
        }
        catch
        {
            // imagen ilegible: se prueba la incrustada
        }
        return song.IsCloud ? null : OnlineLibrary.IsOnline(song.Path) ? OnlineLibrary.CoverBytes(song.Path, embedded: true) : MetadataReader.ReadPicture(song.Path);
    }

    private BitmapSource? SongCover(Song song, IEnumerable<Song> siblings, int size, bool allowDownload, bool deepImages)
    {
        var dir = song.Directory;
        if (CustomFor(dir) is { } custom && LoadFile(custom, size) is { } chosen) return chosen;
        if (FirstImage(deepImages ? ImagesUnder(dir) : ImagesIn(dir), size, allowDownload) is { } img) return img;
        var sameAlbum = siblings.Where(s => s != song && string.Equals(s.Album.Trim(), song.Album.Trim(), StringComparison.OrdinalIgnoreCase));
        foreach (var s in new[] { song }.Concat(sameAlbum).Where(s => !s.IsCloud).Take(MaxEmbeddedAttempts))
            if (EmbeddedCover(s, size) is { } embedded) return embedded;
        return FirstImage(HiddenImagesIn(dir), size, allowDownload, MaxImageAttempts);
    }

    private BitmapSource? FirstImage(IEnumerable<string> files, int size, bool allowDownload, int maxAttempts = MaxImageAttempts)
    {
        int attempts = 0;
        foreach (var file in files)
        {
            if (!allowDownload && OneDriveService.IsCloudOnly(file)) continue;
            if (LoadFile(file, size) is { } img) return img;
            if (++attempts >= maxAttempts) break;
        }
        return null;
    }

    /// <summary>Portada de una carpeta: imagen interna válida o, si no hay, la incrustada del primer disco.</summary>
    public async Task<BitmapSource?> GetFolderCoverAsync(string dir, IEnumerable<Song> songsUnder, int size, bool allowDownload = true, bool priority = false)
    {
        if (priority) return await Task.Run(() => FolderCover(dir, songsUnder, size, allowDownload, recurse: true));
        var gate = GateFor(dir);
        await gate.WaitAsync();
        try
        {
            return await Task.Run(() => FolderCover(dir, songsUnder, size, allowDownload, recurse: true));
        }
        finally
        {
            gate.Release();
        }
    }

    private BitmapSource? FolderCover(string dir, IEnumerable<Song> songs, int size, bool allowDownload, bool recurse)
    {
        var key = $"folder:{dir}|{size}|{recurse}";
        if (Recall(key, size, out var cached) && cached != null) return cached;

        // 0. la carátula que eligió el usuario para esta carpeta
        if (CustomFor(dir) is { } custom && LoadFile(custom, size) is { } chosen)
        {
            Remember(key, chosen, size);
            return chosen;
        }

        BitmapSource? img = null;
        int attempts = 0;
        foreach (var file in recurse ? ImagesUnder(dir) : ImagesIn(dir))
        {
            if (!allowDownload && OneDriveService.IsCloudOnly(file)) continue;
            img = LoadFile(file, size);
            if (img != null || ++attempts >= MaxImageAttempts) break;
        }

        if (img == null)
        {
            // Portada incrustada: solo de canciones que ya estén en el dispositivo (leer una de la nube la descargaría).
            foreach (var song in songs.Where(s => !s.IsCloud).Take(MaxEmbeddedAttempts))
            {
                img = EmbeddedCover(song, size);
                if (img != null) break;
            }
        }

        if (img == null)
        {
            // último recurso: las miniaturas ocultas de Windows (mejor eso que nada)
            foreach (var file in HiddenImagesIn(dir))
            {
                if (!allowDownload && OneDriveService.IsCloudOnly(file)) continue;
                img = LoadFile(file, size);
                if (img != null) break;
            }
        }

        if (img != null) Remember(key, img, size);
        return img;
    }

    private BitmapSource? EmbeddedCover(Song song, int size)
    {
        var key = $"embedded:{song.Path}|{size}"; // por canción: en una carpeta de sueltas cada una trae la suya
        if (Recall(key, size, out var cached)) return cached;
        // en línea: la guardada en el disco si ya se bajó una vez (si no, se baja y se guarda)
        var bytes = OnlineLibrary.IsOnline(song.Path) ? OnlineLibrary.CoverBytes(song.Path, embedded: true) : MetadataReader.ReadPicture(song.Path);
        var img = bytes != null ? Decode(new MemoryStream(bytes), size) : null;
        if (img != null) Remember(key, img, size); // si falla, se puede probar con otra canción del mismo álbum
        return img;
    }

    private BitmapSource? LoadFile(string path, int size)
    {
        var key = $"file:{path}|{size}";
        if (Recall(key, size, out var cached)) return cached;
        BitmapSource? img = null;
        try
        {
            var bytes = OnlineLibrary.IsOnline(path) ? OnlineLibrary.CoverBytes(path, embedded: false) : File.ReadAllBytes(path);
            if (bytes != null) img = Decode(new MemoryStream(bytes), size);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return null; // cogida por otro programa o a medio copiar: no se da por mala, se prueba otra vez la próxima
        }
        catch
        {
            // imagen ilegible
        }
        Remember(key, img, size);
        return img;
    }

    private static BitmapSource? Decode(Stream stream, int size)
    {
        try
        {
            var bi = new BitmapImage();
            bi.BeginInit();
            bi.CacheOption = BitmapCacheOption.OnLoad;
            bi.CreateOptions = BitmapCreateOptions.IgnoreColorProfile;
            bi.StreamSource = stream;
            bi.DecodePixelWidth = size;
            bi.EndInit();
            bi.Freeze();
            return bi.PixelWidth > 0 ? bi : null;
        }
        catch
        {
            return null;
        }
    }
}
