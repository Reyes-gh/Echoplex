using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Globalization;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using Echoplex.Models;
using Echoplex.Services;

namespace Echoplex.ViewModels;

public sealed partial class MainViewModel : ObservableObject
{
    private static readonly CultureInfo Es = CultureInfo.GetCultureInfo("es-ES");

    private readonly Dispatcher _ui;
    private readonly MetadataCache _cache;
    private readonly MetadataWorker _worker;
    private readonly OnlineBpmService _bpm;
    private readonly LocalBpmService _localBpm;
    private readonly Stack<PageBase> _back = new();
    private readonly Stack<PageBase> _forward = new();
    private readonly DispatcherTimer _searchTimer;
    private readonly DispatcherTimer _saveTimer;
    private readonly DispatcherTimer _toastTimer;
    private readonly DispatcherTimer _sleepTimer;
    private readonly Random _rng = new();
    private FolderNode? _selectedNode;
    private readonly List<FolderNode> _activeNodes = new();
    private DateTime _sleepEnd;
    private int _coverVersion;
    private int _lyricsVersion;
    private int _infoVersion;
    private SearchPage? _pendingSearch;

    public MainViewModel(Dispatcher ui)
    {
        _ui = ui;
        Settings = SettingsStore.Load();
        _cache = new MetadataCache(Path.Combine(SettingsStore.DataDirectory, "metadata.json"));
        OnlineLibrary.Load(Settings.OnlineSources);
        RemoteFile.Trace = OnlineLog.Write; // tiempos de las carpetas en línea, en online.log
        Library = new LibraryService(WithOnline(Settings.MusicRoots));
        Covers.SetCustomCovers(CustomCoverMap());
        UserData = new UserDataService();

        Player = new PlayerService(ui)
        {
            Volume = Settings.Volume,
            Shuffle = Settings.Shuffle,
            Repeat = (RepeatMode)Math.Clamp(Settings.Repeat, 0, 2),
            AutoRadio = Settings.AutoRadio,
            ExclusiveDeviceId = Settings.ExclusiveDeviceId,
            ExclusiveMode = Settings.ExclusiveMode,
        };
        Player.Notice += text => ShowToast(text, 7);
        Player.CoverProvider = Covers.CoverBytes;
        Player.RadioProvider = (seed, context) => BuildRadio(seed, context, 25);
        Player.PropertyChanged += OnPlayerPropertyChanged;
        Player.SongOpened += OnSongOpened;
        Player.ContextStarted += OnContextStarted;
        Player.Listened += (s, sec) => UserData.RecordListen(s, sec);
        Player.PlayCounted += s => UserData.RecordPlay(s);
        InitNormalization();
        InitWaveform();
        InitScrobbling();

        Discord = new DiscordPresence(Covers.CoverBytes)
        {
            Show = Settings.DiscordShow,
            ShowPlayState = Settings.DiscordPlayState,
            UploadCommand = Settings.DiscordUploadCommand,
            ManualCovers = DiscordManualCovers,
        };
        Discord.StatusChanged += text => _ui.BeginInvoke(() => DiscordStatus = text);
        Discord.Enabled = Settings.DiscordPresence;

        _worker = new MetadataWorker(_cache, ui);
        _worker.Updated += () => (CurrentPage as SongListPage)?.RefreshProperties();
        _bpm = new OnlineBpmService(ui);
        _worker.Updated += _bpm.Wake; // con etiquetas nuevas puede saberse que alguna no trae el BPM
        _localBpm = new LocalBpmService(ui);
        _worker.Updated += _localBpm.Wake;
        Player.BpmMeasured += (path, estimate) =>
        {
            if (Library.Find(path) is { } song) _localBpm.Measured(song, estimate);
        };
        Player.SongOpened += _localBpm.Started; // las de carpetas en línea: el BPM según se bajan
        InitRemote(); // después del lector de etiquetas: el servidor rehace su índice cuando llegan
        _cloudTimer = new DispatcherTimer(TimeSpan.FromMilliseconds(300), DispatcherPriority.Background,
            (s, e) => { ((DispatcherTimer)s!).Stop(); UpdateCloudFolders(); }, ui);
        _cloudTimer.Stop();
        Song.CloudStateChanged += () => { if (!_cloudTimer.IsEnabled) _cloudTimer.Start(); };
        _attributesTimer = new DispatcherTimer(TimeSpan.FromSeconds(1), DispatcherPriority.Background,
            (s, e) => { ((DispatcherTimer)s!).Stop(); _ = RecheckCloudAsync(); }, ui);
        _attributesTimer.Stop();

        _showRightPanel = Settings.ShowRightPanel;
        _rightTab = Settings.RightPanelTab is "queue" or "lyrics" or "info" ? Settings.RightPanelTab : "queue";
        _isDark = Themes.Get(Settings.Theme).IsDark;
        _animationsOn = Settings.Animations;

        _searchTimer = new DispatcherTimer(TimeSpan.FromMilliseconds(90), DispatcherPriority.Normal,
            (s, e) => { ((DispatcherTimer)s!).Stop(); if (_pendingSearch != null) RunSearch(_pendingSearch); }, ui);
        _searchTimer.Stop();
        // prioridad normal: con la de fondo, las animaciones (pantalla completa, fondos animados) podían retrasarlo
        // indefinidamente y lo escuchado solo se guardaba al cerrar
        _saveTimer = new DispatcherTimer(TimeSpan.FromSeconds(45), DispatcherPriority.Normal, (s, e) =>
        {
            UserData.SaveInBackground();
            Task.Run(_cache.Save);
        }, ui);
        _saveTimer.Stop();
        _toastTimer = new DispatcherTimer(TimeSpan.FromSeconds(2.6), DispatcherPriority.Normal,
            (s, e) => { ((DispatcherTimer)s!).Stop(); Toast = null; }, ui);
        _toastTimer.Stop();
        _sleepTimer = new DispatcherTimer(TimeSpan.FromSeconds(1), DispatcherPriority.Normal, (s, e) => SleepTick(), ui);
        _sleepTimer.Stop();
        ApplyEq(); // el ecualizador guardado suena desde la primera canción
    }

    public AppSettings Settings { get; }
    public LibraryService Library { get; }
    public PlayerService Player { get; }
    public DiscordPresence Discord { get; }
    public UserDataService UserData { get; }
    public CoverService Covers { get; } = new();
    public ObservableCollection<FolderNode> Folders { get; } = new();
    public ObservableCollection<Playlist> Playlists => UserData.Playlists;
    public ObservableCollection<LyricLine> Lyrics { get; } = new();
    public ObservableCollection<PropertyItem> InfoItems { get; } = new();
    public bool IsSyncingTree { get; private set; }

    public event Action? ThemeChanged;

    [ObservableProperty] private PageBase? _currentPage;
    [ObservableProperty] private bool _isLoading = true;
    [ObservableProperty] private string _statusText = "Cargando tu biblioteca…";
    [ObservableProperty] private bool _showRightPanel;
    [ObservableProperty] private string _rightTab;
    [ObservableProperty] private BitmapSource? _nowPlayingCover;
    [ObservableProperty] private bool _canGoBack;
    [ObservableProperty] private bool _canGoForward;
    [ObservableProperty] private int _songCount;
    [ObservableProperty] private string _activeNav = "home";
    [ObservableProperty] private string? _toast;
    [ObservableProperty] private string? _sleepText;
    [ObservableProperty] private bool _isDark;
    [ObservableProperty] private bool _animationsOn;
    /// <summary>Panel derecho estrecho: en Detalles, el valor va debajo de la etiqueta.</summary>
    [ObservableProperty] private bool _detailsCompact;
    [ObservableProperty] private bool _hasLyrics;
    [ObservableProperty] private bool _lyricsSynced;
    [ObservableProperty] private LyricLine? _activeLyric;
    [ObservableProperty] private int _galleryColumns = 5;

    public bool QueueTabActive => ShowRightPanel && RightTab == "queue";
    public bool LyricsTabActive => ShowRightPanel && RightTab == "lyrics";
    public bool InfoTabActive => ShowRightPanel && RightTab == "info";
    public bool SleepActive => SleepText != null;

    partial void OnShowRightPanelChanged(bool value)
    {
        Settings.ShowRightPanel = value;
        NotifyTabs();
    }

    partial void OnRightTabChanged(string value)
    {
        Settings.RightPanelTab = value;
        NotifyTabs();
    }

    partial void OnSleepTextChanged(string? value) => OnPropertyChanged(nameof(SleepActive));

    private void NotifyTabs()
    {
        OnPropertyChanged(nameof(QueueTabActive));
        OnPropertyChanged(nameof(LyricsTabActive));
        OnPropertyChanged(nameof(InfoTabActive));
    }

    /// <summary>Abre el panel derecho en una pestaña, o lo cierra si ya estaba en ella.</summary>
    public void ToggleRightTab(string tab)
    {
        if (ShowRightPanel && RightTab == tab) ShowRightPanel = false;
        else
        {
            RightTab = tab;
            ShowRightPanel = true;
        }
    }
    public int TileColumns => GalleryColumns >= 5 ? 4 : 2;

    partial void OnGalleryColumnsChanged(int value)
    {
        (CurrentPage as GalleryPage)?.SetColumns(value);
        OnPropertyChanged(nameof(TileColumns));
    }

    // ======================================================================
    // Arranque / cierre
    // ======================================================================

    public async Task InitializeAsync()
    {
        await Task.Run(() =>
        {
            _cache.Load();
            UserData.Load();
        });
        UserData.PopulatePlaylists();
        OnPropertyChanged(nameof(Playlists));
        if (UserData.Unreadable || SettingsStore.Unreadable)
            ShowToast("Otro programa tiene cogidos tus datos y no se han podido leer. Reinicia Echoplex: lo que cambies ahora no se guardará.", 20);
        _saveTimer.Start();

        // fuera del hilo de la interfaz: con una unidad de red apagada, Windows tarda muchos segundos en contestar
        var roots = Library.Roots;
        if (!await Task.Run(() => roots.Any(r => OnlineLibrary.IsOnlineRoot(r) || Directory.Exists(r))))
        {
            NeedsFolder = true;
            StatusText = Library.Roots.Count == 0
                ? "Elige la carpeta donde tienes tu música."
                : "No se encuentra tu carpeta de música:\n" + string.Join("\n", Library.Roots);
            return;
        }

        try
        {
            await Task.Run(() => Library.Load(_cache));
        }
        catch (Exception ex)
        {
            // p. ej. un disco que se desconecta a medias: antes se quedaba en «Cargando…» para siempre
            NeedsFolder = true;
            StatusText = "No se pudo leer la carpeta:\n" + ex.Message;
            return;
        }
        OnLibraryLoaded(resetNavigation: true, previousCount: -1);
        RestoreLastSession();
        // las carpetas en línea salen ya con su índice guardado; aquí se mira si han cambiado
        if (OnlineLibrary.Sources.Count > 0) _ = RefreshOnlineFoldersAsync(announce: false);
    }

    // ======================================================================
    // Actualizaciones (GitHub Releases, al abrir la app)
    // ======================================================================

    public string VersionText => $"Echoplex {UpdateService.CurrentVersion}";

    [ObservableProperty] private string? _updateStatus;
    [ObservableProperty] private bool _isCheckingUpdates;
    /// <summary>Versión nueva disponible (muestra el aviso con Actualizar / Omitir / Ahora no); nada se instala solo.</summary>
    [ObservableProperty] private string? _updateAvailable;
    [ObservableProperty] private bool _isInstallingUpdate;
    private ReleaseInfo? _pendingRelease;

    public UpdateService Updates { get; set; } = new();

    public bool AutoUpdate
    {
        get => Settings.AutoUpdate;
        set
        {
            if (Settings.AutoUpdate == value) return;
            Settings.AutoUpdate = value;
            SettingsStore.Save(Settings);
            OnPropertyChanged();
        }
    }

    /// <summary>Al abrir: si está activado, mira si hay versión nueva y, si la hay, avisa (no descarga ni instala).</summary>
    public async Task CheckForUpdatesOnStartupAsync()
    {
        if (!Settings.AutoUpdate) return;
        await Task.Delay(TimeSpan.FromSeconds(4)); // que la biblioteca cargue antes
        await CheckForUpdatesAsync(manual: false);
    }

    /// <param name="manual">Desde «Buscar ahora»: también avisa de una versión omitida y de que ya está al día.</param>
    public async Task CheckForUpdatesAsync(bool manual)
    {
        if (IsCheckingUpdates || IsInstallingUpdate) return;
        IsCheckingUpdates = true;
        UpdateStatus = "Buscando actualizaciones…";
        var result = await Task.Run(() => Updates.CheckAsync());
        IsCheckingUpdates = false;
        UpdateStatus = result.Message;
        switch (result.State)
        {
            case UpdateState.Available when result.Release is { } release:
                var version = release.Version.ToString();
                if (!manual && Settings.SkippedVersion == version)
                {
                    UpdateStatus = $"Echoplex {version} disponible (omitida)";
                    break;
                }
                _pendingRelease = release;
                UpdateAvailable = version;
                break;
            case UpdateState.Failed when manual:
                // sin conexión al abrir no se avisa
                ShowToast(result.Message, 8);
                break;
            case UpdateState.UpToDate when manual:
                ShowToast(result.Message, 4);
                break;
        }
    }

    /// <summary>Actualizar: descarga, comprueba, instala y reinicia (guardando cola y posición, como al cerrar).</summary>
    public async Task InstallUpdateAsync()
    {
        if (_pendingRelease is not { } release || IsInstallingUpdate) return;
        IsInstallingUpdate = true;
        UpdateStatus = $"Descargando Echoplex {release.Version}…";
        ShowToast(UpdateStatus, 4);
        var result = await Task.Run(() => Updates.InstallAsync(release));
        IsInstallingUpdate = false;
        UpdateStatus = result.Message;
        if (result.State == UpdateState.Installed)
        {
            Settings.SkippedVersion = null;
            RestartToUpdate();
        }
        else ShowToast(result.Message, 8);
    }

    /// <summary>Omitir esta versión: no se vuelve a avisar de ella (sí de la siguiente; «Buscar ahora» la muestra igual).</summary>
    public void SkipUpdate()
    {
        if (UpdateAvailable == null) return;
        Settings.SkippedVersion = UpdateAvailable;
        SettingsStore.Save(Settings);
        UpdateStatus = $"Echoplex {UpdateAvailable} omitida: no volverá a avisar de esta versión";
        ShowToast(UpdateStatus, 4);
        UpdateAvailable = null;
        _pendingRelease = null;
    }

    /// <summary>Ahora no: se oculta el aviso hasta la próxima vez que se abra Echoplex.</summary>
    public void DismissUpdate() => UpdateAvailable = null;

    /// <summary>Lo pide la ventana: cierra guardando todo y arranca la versión nueva.</summary>
    public event Action? RestartRequested;

    public void RestartToUpdate() => RestartRequested?.Invoke();

    // ======================================================================
    // Carpetas de música: añadir/quitar en caliente, reescaneo y vigilancia
    // ======================================================================

    /// <summary>Carpetas de música configuradas (para Ajustes).</summary>
    public ObservableCollection<MusicFolderItem> MusicFolders { get; } = new();

    [ObservableProperty] private bool _isScanning;
    [ObservableProperty] private bool _needsFolder;

    private bool _workerStarted;
    private bool _rescanPending;
    private readonly List<FileSystemWatcher> _watchers = new();
    private DispatcherTimer? _rescanTimer;
    private readonly DispatcherTimer _cloudTimer;
    private readonly DispatcherTimer _attributesTimer;
    // canciones a las que les cambiaron los atributos (OneDrive las descargó o liberó espacio): se miran juntas
    private readonly HashSet<string> _attributesPending = new(StringComparer.OrdinalIgnoreCase);

    private static readonly HashSet<string> IgnoredExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".jpg", ".jpeg", ".png", ".bmp", ".gif", ".webp", ".tif", ".tiff", ".lrc", ".log", ".cue", ".txt", ".nfo",
        ".tmp", ".db", ".ini", ".m3u", ".m3u8", ".url", ".sfk", ".afpk", ".torrent", ".md", ".py", ".sqlite",
        ".zip", ".rar", ".7z", ".iso", ".xml", ".pdf", ".accurip", ".sfv", ".md5",
    };

    /// <summary>Añade una carpeta de música y recarga todo sin reiniciar.</summary>
    public async Task AddMusicRootAsync(string path)
    {
        if (!Directory.Exists(path))
        {
            ShowToast("Esa carpeta no existe", 4);
            return;
        }
        path = LibraryService.Normalize(path);
        if (Library.Roots.Any(r => Eq(r, path) || LibraryService.IsUnder(path, r)))
        {
            ShowToast("Esa carpeta ya está en tu biblioteca", 4);
            return;
        }
        var inside = Library.Roots.Where(r => LibraryService.IsUnder(r, path)).ToList();
        var roots = Library.Roots.Except(inside).Append(path).ToList();
        int before = Library.Songs.Count;
        if (await ApplyMusicRootsAsync(roots))
        {
            int added = SongCount - before;
            ShowToast(inside.Count > 0 ? $"Carpeta añadida (incluye {inside.Count} que ya tenías): {SongCount:N0} canciones"
                : added > 0 ? $"Carpeta añadida: {added:N0} canciones más" : "Carpeta añadida, pero no tiene canciones", 5);
        }
    }

    /// <summary>Quita una carpeta de la biblioteca (no borra nada del disco).</summary>
    public async Task RemoveMusicRootAsync(string path)
    {
        if (OnlineLibrary.SourceOf(path) is { } online)
        {
            await RemoveOnlineFolderAsync(online.Id);
            return;
        }
        var roots = Library.Roots.Where(r => !Eq(r, path)).ToList();
        if (roots.Count == Library.Roots.Count) return;
        if (await ApplyMusicRootsAsync(roots)) ShowToast($"Carpeta quitada de la biblioteca: {FolderName(path)}", 4);
    }

    private async Task<bool> ApplyMusicRootsAsync(List<string> roots)
    {
        // en los ajustes, solo las del disco: las en línea van en OnlineSources
        Settings.MusicRoots = roots.Where(r => !OnlineLibrary.IsOnline(r)).ToList();
        SettingsStore.Save(Settings);
        Covers.ClearCache();
        _fileAlbums.Clear();
        if (roots.Count == 0)
        {
            Library.Load(_cache, roots);
            UpdateTree();
            RefreshMusicFolders();
            SongCount = 0;
            CurrentPage = null;
            IsLoading = true;
            NeedsFolder = true;
            StatusText = "Elige la carpeta donde tienes tu música.";
            return true;
        }
        return await ReloadLibraryAsync(roots, reset: true);
    }

    private void RefreshMusicFolders()
    {
        MusicFolders.Clear();
        // si existe lo dice el recorrido que se acaba de hacer (preguntárselo al disco aquí paraba la ventana con uno de red apagado)
        var present = new HashSet<string>(Library.PresentRoots, StringComparer.OrdinalIgnoreCase);
        foreach (var r in Library.Roots.Where(r => !OnlineLibrary.IsOnline(r)))
            MusicFolders.Add(new MusicFolderItem(r, present.Contains(r), Library.GetCount(r)));
        RefreshOnlineFolders();
    }

    /// <summary>Vuelve a leer la carpeta de música (canciones nuevas, borradas o movidas).</summary>
    public async Task RescanAsync(bool announce)
    {
        if (IsLoading) return;
        int before = Library.Songs.Count;
        _fileAlbums.Clear();
        if (announce) Covers.ClearCache(); // pedido a mano: también las portadas, por si han cambiado
        if (!await ReloadLibraryAsync(null, reset: false) || !announce && before == SongCount) return;
        int diff = SongCount - before;
        ShowToast(diff == 0 ? "La biblioteca ya estaba al día"
            : diff > 0 ? $"Biblioteca actualizada: {diff} canciones nuevas"
            : $"Biblioteca actualizada: {-diff} canciones menos", 4);
    }

    private async Task<bool> ReloadLibraryAsync(List<string>? newRoots, bool reset)
    {
        if (IsScanning)
        {
            _rescanPending = true;
            return false;
        }
        IsScanning = true;
        if (reset)
        {
            IsLoading = true;
            NeedsFolder = false;
            StatusText = "Cargando tu biblioteca…";
            CurrentPage = null;
        }
        LibraryService.LoadResult result;
        try
        {
            result = await Task.Run(() => Library.Load(_cache, newRoots));
        }
        catch (Exception ex)
        {
            IsScanning = false;
            if (reset)
            {
                NeedsFolder = true;
                StatusText = "No se pudo leer la carpeta:\n" + ex.Message;
            }
            else
            {
                ShowToast("No se pudo leer la carpeta: " + ex.Message, 6);
            }
            return false;
        }
        // sin cambios (p. ej. un archivo que no es música): ni el árbol ni la página se tocan
        foreach (var (song, cloud) in result.Cloud) song.IsCloud = cloud;
        if (result.Changed || reset) OnLibraryLoaded(reset, 0);
        else
        {
            if (result.Cloud.Count > 0) (CurrentPage as SongListPage)?.RefreshProperties();
            StartWatcher(); // como tras cualquier reescaneo: si uno dejó de vigilar (p. ej. tras un error), vuelve
        }
        IsScanning = false;
        if (_rescanPending)
        {
            _rescanPending = false;
            ScheduleRescan();
        }
        return true;
    }

    private void OnLibraryLoaded(bool resetNavigation, int previousCount)
    {
        _server?.Invalidate();
        foreach (var path in UserData.Favorites)
            if (Library.Find(path) is { } s) s.IsFavorite = true;
        ApplyTitleModes(refreshPage: false);

        // una raíz por carpeta de música, cada una con sus subcarpetas
        UpdateTree();
        RefreshAllSmart();
        SongCount = Library.Songs.Count;
        RefreshMusicFolders();

        if (_workerStarted) _worker.Reset(Library.Songs);
        else
        {
            _worker.Start(Library.Songs);
            _workerStarted = true;
        }
        _bpm.Start(Library.Songs, Settings.BpmFromDeezer && BpmColumnVisible);
        _localBpm.Start(Library.Songs, Settings.BpmFromAudio && BpmColumnVisible);
        Player.Remap(Library.Find);
        _localBpm.Remap(Library.Find);
        UpdateActiveContext();
        StartWatcher();

        if (Library.Songs.Count == 0)
        {
            // carpeta vacía (p. ej. la carpeta Música de Windows la primera vez): pantalla de "añade tu carpeta"
            CurrentPage = null;
            NeedsFolder = true;
            IsLoading = true;
            StatusText = Library.PresentRoots.Count == 0
                ? "Elige la carpeta donde tienes tu música."
                : "No hay canciones en " + string.Join(", ", Library.PresentRoots.Select(Path.GetFileName)) + ".\nAñade la carpeta donde tienes tu música.";
            return;
        }

        NeedsFolder = false;
        IsLoading = false;
        if (resetNavigation || CurrentPage == null)
        {
            _back.Clear();
            _forward.Clear();
            Navigate(BuildHome(), addHistory: false);
        }
        else
        {
            RefreshCurrentPage();
        }
    }

    /// <summary>Tras un reescaneo, rehace la página visible con los datos nuevos (sin volver arriba: ver <see cref="KeepingScroll"/>).</summary>
    private void RefreshCurrentPage()
    {
        KeepingScroll = true;
        try { RebuildPage(CurrentPage); }
        finally { KeepingScroll = false; }
    }

    /// <summary>Vuelve a hacer una página con las canciones que hay ahora (la enseña <see cref="ReplacePage"/>).</summary>
    private void RebuildPage(PageBase? page)
    {
        // sus etiquetas pueden haber cambiado de nombre el álbum, el artista o el género: se sigue a sus canciones
        Song? One() => (page as SongListPage)?.Songs.Select(s => Library.Find(s.Path)).FirstOrDefault(s => s != null);
        switch (page)
        {
            case SongListPage { Kind: ListKind.Folder, FolderPath: { } folder }:
                if (Library.HasFolder(folder)) OpenFolder(folder, replace: true);
                else ReplacePage(BuildHome());
                break;
            case SongListPage { Kind: ListKind.Favorites }:
                OpenFavorites(replace: true);
                break;
            case SongListPage { Kind: ListKind.Playlist, Playlist: { } playlist }:
                OpenPlaylist(playlist, replace: true);
                break;
            case SongListPage { Kind: ListKind.Album, AlbumKey: { } album }:
                if (Library.GetAlbum(album) == null && One() is { } moved) album = LibraryService.AlbumKey(moved);
                if (Library.GetAlbum(album) != null) OpenAlbum(album, replace: true);
                else ReplacePage(BuildHome());
                break;
            case SongListPage { Kind: ListKind.Artist, ArtistName: { } artist }:
                if (Library.SongsByArtist(artist).Count == 0 && One() is { } renamed) artist = renamed.ArtistKey;
                if (Library.SongsByArtist(artist).Count > 0) OpenArtist(artist, replace: true);
                else ReplacePage(BuildHome());
                break;
            case SongListPage { Kind: ListKind.Genre, Title: var genre }:
                if (Library.SongsByGenre(genre).Count == 0 && One() is { Genre.Length: > 0 } other) genre = other.Genre;
                if (Library.SongsByGenre(genre).Count > 0) OpenGenre(genre, replace: true);
                else ReplacePage(BuildHome());
                break;
            case SongListPage { Kind: ListKind.History }:
                OpenHistory(replace: true);
                break;
            case SongListPage { Kind: ListKind.Recent }:
                OpenRecent(replace: true);
                break;
            case HomePage:
                ReplacePage(BuildHome());
                break;
        }
    }

    /// <summary>La página se está rehaciendo por un reescaneo: la vista se queda por donde iba en vez de volver arriba.</summary>
    public bool KeepingScroll { get; private set; }

    private volatile bool _watcherFailed;
    private volatile bool _watchWrites = true;

    private void StartWatcher()
    {
        // ya vigila esas carpetas y sin fallos: rehacerlo perdería lo que pase entremedias
        var watched = Library.PresentRoots.Where(r => !OnlineLibrary.IsOnline(r)).ToList();
        if (_rescanTimer != null && !_watcherFailed && _watchers.Select(w => w.Path).SequenceEqual(watched, StringComparer.OrdinalIgnoreCase)) return;
        _watcherFailed = false;
        foreach (var old in _watchers) old.Dispose();
        _watchers.Clear();
        if (_rescanTimer == null)
        {
            _rescanTimer = new DispatcherTimer(TimeSpan.FromSeconds(4), DispatcherPriority.Background,
                (s, e) => { ((DispatcherTimer)s!).Stop(); _ = RescanAsync(announce: false); }, _ui);
            _rescanTimer.Stop();
        }
        foreach (var root in watched)
        {
            try
            {
                var w = new FileSystemWatcher(root)
                {
                    IncludeSubdirectories = true,
                    NotifyFilter = NotifyFilters.FileName | NotifyFilters.DirectoryName | NotifyFilters.Attributes
                                   | (_watchWrites ? NotifyFilters.LastWrite | NotifyFilters.Size : 0), // editar las etiquetas en el sitio
                    InternalBufferSize = 64 * 1024,
                };
                w.Created += (s, e) => OnFileSystemEvent(e.FullPath);
                w.Deleted += (s, e) => OnFileSystemEvent(e.FullPath);
                w.Renamed += (s, e) =>
                {
                    if (CoverService.IsImage(Path.GetExtension(e.OldFullPath))) ForgetCovers(e.OldFullPath);
                    OnFileSystemEvent(e.FullPath);
                };
                w.Changed += (s, e) => OnFileChanged(e.FullPath);
                w.Error += (s, e) =>
                {
                    // demasiados avisos (una unidad entera donde escriben otros programas): sin los de escritura, o se
                    // reescanearía una y otra vez
                    if (e.GetException() is InternalBufferOverflowException) _watchWrites = false;
                    _watcherFailed = true;
                    _ui.BeginInvoke(ScheduleRescan);
                };
                w.EnableRaisingEvents = true;
                _watchers.Add(w);
            }
            catch
            {
                // sin vigilancia en esta carpeta: queda el botón de reescanear
            }
        }
    }

    private void OnFileSystemEvent(string path)
    {
        var name = Path.GetFileName(path);
        if (name.StartsWith('~') || name.StartsWith('.')) return;
        var ext = Path.GetExtension(path);
        if (CoverService.IsImage(ext)) ForgetCovers(path);
        // audio, o algo sin extensión conocida (probablemente una carpeta): hay que reescanear
        if (!LibraryService.AudioExtensions.Contains(ext) && IgnoredExtensions.Contains(ext)) return;
        if (InHiddenFolder(path)) return;
        _ui.BeginInvoke(ScheduleRescan);
    }

    /// <summary>
    /// Dentro de una carpeta oculta o de sistema (con una unidad entera como carpeta de música: System Volume
    /// Information, $RECYCLE.BIN…): el escaneo no entra en ellas, así que lo que pase ahí no cambia la biblioteca.
    /// </summary>
    private bool InHiddenFolder(string path)
    {
        if (Library.RootOf(path) is not { } root) return false;
        for (var dir = path; dir != null && dir.Length > root.Length; dir = Path.GetDirectoryName(dir))
        {
            try
            {
                if ((File.GetAttributes(dir) & (FileAttributes.Hidden | FileAttributes.System)) != 0) return true;
            }
            catch
            {
                // ya no existe (lo borrado) o no se puede leer: se mira su carpeta
            }
        }
        return false;
    }

    /// <summary>
    /// Una imagen nueva, cambiada o quitada: la próxima vez que haga falta la portada de su carpeta se vuelve a mirar (antes
    /// no salía hasta reiniciar). Los avisos llegan de otro hilo, y la memoria de portadas lo admite.
    /// </summary>
    private void ForgetCovers(string image)
    {
        if (Path.GetDirectoryName(image) is not { } dir) return;
        Covers.Forget(dir);
        _ui.BeginInvoke(() => _server?.Invalidate());
    }

    /// <summary>
    /// A una canción le cambiaron los atributos: OneDrive la descargó o liberó espacio (también desde el Explorador); o la
    /// ha cambiado otro programa (sus etiquetas, por ejemplo). Se juntan y se miran a la vez un segundo después.
    /// </summary>
    private void OnFileChanged(string path)
    {
        if (CoverService.IsImage(Path.GetExtension(path)))
        {
            ForgetCovers(path);
            return;
        }
        if (!LibraryService.AudioExtensions.Contains(Path.GetExtension(path))) return;
        lock (_attributesPending)
            if (!_attributesPending.Add(path) || _attributesPending.Count > 1) return;
        _ui.BeginInvoke(() => { if (!_attributesTimer.IsEnabled) _attributesTimer.Start(); });
    }

    private async Task RecheckCloudAsync()
    {
        List<string> paths;
        lock (_attributesPending)
        {
            paths = _attributesPending.ToList();
            _attributesPending.Clear();
        }
        var states = await Task.Run(() => paths.Select(p =>
        {
            try
            {
                var f = new FileInfo(p);
                return (path: p, cloud: (bool?)LibraryService.IsCloudOnly(f.Attributes), length: f.Length, modified: f.LastWriteTimeUtc.Ticks);
            }
            catch { return (path: p, cloud: (bool?)null, length: 0L, modified: 0L); } // ya no está: lo arregla el reescaneo
        }).ToList());
        bool changed = false;
        foreach (var (path, cloud, length, modified) in states)
        {
            if (cloud is not { } c || Library.Find(path) is not { } song) continue;
            if (song.Length != length || song.LastWriteTicks != modified)
            {
                Covers.Forget(song.Directory); // la portada de dentro también puede ser otra
                ScheduleRescan(); // y hay que leer sus etiquetas
            }
            if (song.IsCloud == c) continue;
            song.IsCloud = c;
            changed = true;
        }
        if (changed) (CurrentPage as SongListPage)?.RefreshProperties();
    }

    private long _rescanAsked;

    private void ScheduleRescan()
    {
        if (_rescanTimer == null) return;
        // espera a que acaben los cambios, pero no más de medio minuto (una copia larga no puede retrasarlo sin fin)
        if (!_rescanTimer.IsEnabled) _rescanAsked = Environment.TickCount64;
        else if (Environment.TickCount64 - _rescanAsked > 30_000) return;
        _rescanTimer.Stop();
        _rescanTimer.Start();
    }

    /// <summary>Guarda ajustes y datos sin cerrar nada (Windows se apaga o cierra la sesión: no hay Closing).</summary>
    public void SaveNow()
    {
        Settings.Volume = Player.Volume;
        Settings.LastSong = Player.Current?.Path;
        Settings.LastContext = Player.ContextId;
        SettingsStore.Save(Settings);
        UserData.Save(force: true);
    }

    public void Shutdown()
    {
        Settings.Volume = Player.Volume;
        Settings.Shuffle = Player.Shuffle;
        Settings.Repeat = (int)Player.Repeat;
        Settings.AutoRadio = Player.AutoRadio;
        Settings.ExclusiveMode = Player.ExclusiveMode;
        Settings.ExclusiveDeviceId = Player.ExclusiveDeviceId;
        Settings.LastSong = Player.Current?.Path;
        Settings.LastContext = Player.ContextId;
        SettingsStore.Save(Settings);
        UserData.Save(force: true);
        _cache.Save();
        _analyzer.Stop();
        LoudnessStore.Save();
        foreach (var w in _watchers) w.Dispose();
        Discord.Dispose();
        Scrobbler.Dispose();
        _server?.Dispose();
        Player.Dispose();
    }

    private FolderNode BuildNode(string path, FolderNode? parent)
    {
        var name = parent == null ? LibraryService.RootName(path) : Path.GetFileName(path) is { Length: > 0 } n ? n : path;
        var node = new FolderNode(name, path, Library.GetCount(path), parent)
        {
            IsDisconnected = parent == null && !OnlineLibrary.IsConnected(path),
        };
        foreach (var child in Library.GetChildren(path)) node.Children.Add(BuildNode(child, node));
        return node;
    }

    /// <summary>
    /// Pone el árbol al día sobre el que ya hay: entran las carpetas nuevas, salen las que ya no están y las demás se
    /// quedan como estaban (desplegadas, seleccionadas, con su miniatura). Vaciarlo y rehacerlo plegaba todo y hacía
    /// saltar el panel lateral arriba en cada reescaneo.
    /// </summary>
    private void UpdateTree()
    {
        MergeNodes(Folders, Library.PresentRoots, null);
        if (_selectedNode != null && FindNode(_selectedNode.Path) != _selectedNode) _selectedNode = null;
        UpdateCloudFolders();
    }

    // con mayúsculas: una carpeta renombrada solo en mayúsculas es otra (sale con su nombre nuevo)
    private void MergeNodes(ObservableCollection<FolderNode> nodes, IReadOnlyList<string> paths, FolderNode? parent)
    {
        var wanted = new HashSet<string>(paths, StringComparer.Ordinal);
        for (int i = nodes.Count - 1; i >= 0; i--)
            if (!wanted.Contains(nodes[i].Path)) nodes.RemoveAt(i);
        for (int i = 0; i < paths.Count; i++)
        {
            int at = -1;
            for (int j = i; j < nodes.Count; j++)
                if (string.Equals(nodes[j].Path, paths[i], StringComparison.Ordinal)) { at = j; break; }
            if (at < 0)
            {
                var node = BuildNode(paths[i], parent);
                if (parent == null) node.IsExpanded = true; // cada carpeta de música, abierta
                nodes.Insert(i, node);
                continue;
            }
            if (at != i) nodes.Move(at, i);
            nodes[i].Count = Library.GetCount(paths[i]);
            if (parent == null) nodes[i].IsDisconnected = !OnlineLibrary.IsConnected(paths[i]);
            MergeNodes(nodes[i].Children, Library.GetChildren(paths[i]), nodes[i]);
        }
    }

    private void RestoreLastSession()
    {
        if (Settings.LastSong is not { } last || Library.Find(last) is not { } song) return;
        var ctx = Settings.LastContext;
        var songs = ctx != null ? SongsForContext(ctx) : null;
        if (songs == null || !songs.Contains(song))
        {
            ctx = "folder:" + song.Directory;
            songs = Library.SongsUnder(song.Directory);
        }
        int idx = songs.IndexOf(song);
        if (idx >= 0) Player.Prepare(ctx!, ContextName(ctx!), songs, idx);
    }

    // ======================================================================
    // Navegación
    // ======================================================================

    private void Navigate(PageBase page, bool addHistory = true)
    {
        (page as SongListPage)?.EnsureBuilt();
        page.MadeWith = Library.Songs;
        if (addHistory && CurrentPage != null)
        {
            _back.Push(CurrentPage);
            _forward.Clear();
        }
        CurrentPage = page;
        OnPageChanged();
    }

    private void ReplacePage(PageBase page)
    {
        if (_renewing != null)
        {
            // la de Atrás o Adelante, rehecha antes de enseñarla
            if (page is SongListPage fresh) fresh.LookLike(_renewing);
            _renewed = page;
            return;
        }
        if (KeepingScroll && page is SongListPage now && CurrentPage is SongListPage before) now.LookLike(before);
        (page as SongListPage)?.EnsureBuilt();
        page.MadeWith = Library.Songs;
        _replacingPage = true;
        CurrentPage = page;
        _replacingPage = false;
        OnPageChanged();
    }

    private bool _replacingPage;

    /// <summary>
    /// Se lanza justo antes de cambiar de página (la vista captura la que se va para la transición).
    /// El segundo argumento indica un refresco de la misma página, que no se anima.
    /// </summary>
    public event Action<PageBase?, bool>? PageChanging;

    partial void OnCurrentPageChanging(PageBase? value) => PageChanging?.Invoke(value, _replacingPage);

    private void OnPageChanged()
    {
        SyncTopSearch();
        CanGoBack = _back.Count > 0;
        CanGoForward = _forward.Count > 0;
        foreach (var p in Playlists) p.IsSelected = false;

        switch (CurrentPage)
        {
            case SongListPage p:
                _worker.Prioritize(p.Songs);
                _bpm.Prioritize(p.Songs);
                p.RefreshProperties();
                if (p.FolderPath != null) SyncTree(p.FolderPath); else ClearTreeSelection();
                if (p.Playlist != null) p.Playlist.IsSelected = true;
                ActiveNav = p.Kind switch
                {
                    ListKind.Favorites => "favorites",
                    ListKind.History => "history",
                    ListKind.Recent => "recent",
                    ListKind.Artist => "artists",
                    ListKind.Album => "albums",
                    ListKind.Genre => "genres",
                    ListKind.Search => "search",
                    ListKind.Health => "stats",
                    _ => "",
                };
                break;
            case GalleryPage g:
                ClearTreeSelection();
                g.SetColumns(GalleryColumns);
                ActiveNav = g.Title switch { "Artistas" => "artists", "Carpetas" => "folders", _ => "albums" };
                break;
            case SearchPage:
                ClearTreeSelection();
                ActiveNav = "search";
                break;
            case StatsPage:
            case HealthPage:
                ClearTreeSelection();
                ActiveNav = "stats";
                break;
            default:
                ClearTreeSelection();
                ActiveNav = "home";
                break;
        }
        UpdatePagePlaying();
    }

    public void GoBack()
    {
        if (_back.Count == 0) return;
        if (CurrentPage != null) _forward.Push(CurrentPage);
        CurrentPage = UpToDate(_back.Pop());
        OnPageChanged();
    }

    public void GoForward()
    {
        if (_forward.Count == 0) return;
        if (CurrentPage != null) _back.Push(CurrentPage);
        CurrentPage = UpToDate(_forward.Pop());
        OnPageChanged();
    }

    private SongListPage? _renewing;
    private PageBase? _renewed;

    /// <summary>Si se vuelve a una página de antes de un reescaneo, la misma hecha con las canciones que hay ahora.</summary>
    private PageBase UpToDate(PageBase page)
    {
        if (page is not SongListPage { MadeWith: { } songs } old || ReferenceEquals(songs, Library.Songs)) return page;
        _renewing = old;
        try
        {
            RebuildPage(old);
            var now = _renewed ?? page;
            (now as SongListPage)?.EnsureBuilt();
            now.MadeWith = Library.Songs;
            return now;
        }
        finally
        {
            _renewing = null;
            _renewed = null;
        }
    }

    public void GoHome()
    {
        if (!IsLoading) Navigate(BuildHome());
    }

    public void OpenFolder(string path, bool replace = false)
    {
        if (IsLoading) return;
        if (!replace && CurrentPage is SongListPage cur && Eq(cur.FolderPath, path))
        {
            SyncTree(path);
            return;
        }
        var all = FolderSongs(path);
        var children = Library.GetChildren(path);
        bool hasChildren = children.Count > 0;
        int discs = all.Select(s => s.Directory).Distinct(StringComparer.OrdinalIgnoreCase).Count();
        bool isAll = Eq(path, LibraryService.AllKey);
        bool isRoot = Library.IsRoot(path);
        var props = new List<PropertyItem>
        {
            new("", "Tipo", isAll ? "Biblioteca" : isRoot ? "Carpeta de música" : "Carpeta"),
            new("", "Ubicación", isAll ? $"{Library.PresentRoots.Count} carpetas de música" : isRoot ? OnlineLibrary.SourceOf(path)?.Url ?? path : Library.DisplayPath(path)),
        };
        if (hasChildren) props.Add(new PropertyItem("", "Discos", discs.ToString()));
        var online = isRoot && OnlineLibrary.IsOnlineRoot(path) ? OnlineLibrary.SourceOf(path) : null;
        var page = new SongListPage("folder:" + path, ListKind.Folder, all)
        {
            OnlineId = online?.Id,
            IsConnected = online?.Enabled ?? true,
            Description = online is { Enabled: false }
                ? "Desconectada: sus canciones no se ven ni suenan y no se le pide nada a la nube. Pulsa el mundo para conectarla."
                : null,
            Title = FolderName(path),
            Glyph = isAll || isRoot ?"" : "",
            Breadcrumb = isAll ? "Carpetas" : "Carpetas / " + Library.DisplayPath(path),
            FolderPath = path,
            GroupByFolder = hasChildren,
            GroupRoot = path,
            BaseProperties = props,
            FileNamesOn = !isAll && UsesFileNames(path),
            FavoritesOnly = !isAll && FolderFavoritesOnly,
            CoverFolder = isAll ? null : path,
        };
        if (replace) ReplacePage(page); else Navigate(page);
        _ = LoadFolderCoverAsync(page, path, children, all.FirstOrDefault());
    }

    /// <summary>«Solo favoritas» en las carpetas (el interruptor de su página): vale para todas hasta que se apague.</summary>
    public bool FolderFavoritesOnly => Settings.FolderFavoritesOnly;

    /// <summary>Desde el interruptor de la página de una carpeta: la rehace con el modo nuevo.</summary>
    public void SetFolderFavoritesOnly(bool on)
    {
        if (Settings.FolderFavoritesOnly != on)
        {
            Settings.FolderFavoritesOnly = on;
            SettingsStore.Save(Settings);
            OnPropertyChanged(nameof(FolderFavoritesOnly));
        }
        if (CurrentPage is SongListPage { Kind: ListKind.Folder, IsRealFolder: true, FolderPath: { } path }) OpenFolder(path, replace: true);
    }

    /// <summary>
    /// Lo que se ve y suena de una carpeta (con sus subcarpetas): con «Solo favoritas», solo sus favoritas. Toda tu
    /// música va siempre entera.
    /// </summary>
    private List<Song> FolderSongs(string path)
    {
        var all = Library.SongsUnder(path);
        return FolderFavoritesOnly && !Eq(path, LibraryService.AllKey) ? all.FindAll(s => s.IsFavorite) : all;
    }

    public void OpenPlaylist(Playlist pl, bool replace = false)
    {
        RefreshSmart(pl);
        var page = new SongListPage(pl.ContextId, ListKind.Playlist, Library.Resolve(pl.Songs))
        {
            Title = pl.Name,
            Glyph = "",
            Breadcrumb = "Playlists / " + pl.Name,
            Playlist = pl,
            BaseProperties =
            {
                new PropertyItem("", "Tipo", "Playlist"),
                new PropertyItem("", "Creada", pl.Created.ToString("d 'de' MMMM 'de' yyyy", Es)),
            },
        };
        if (pl.Smart is { } rules) page.BaseProperties.Add(new PropertyItem("\uE945", "Reglas", rules.Describe()));
        if (replace) ReplacePage(page); else Navigate(page);
        _ = LoadPlaylistCoverAsync(page, pl);
    }

    private async Task LoadPlaylistCoverAsync(SongListPage page, Playlist pl) => page.Cover = await PlaylistArtAsync(pl, 600, allowDownload: true, priority: true);

    /// <summary>
    /// Portada de una playlist: con canciones de varios álbumes, un mosaico con sus carátulas distintas (2 o 3 en franjas
    /// diagonales, 4 en cuadrícula), como las carpetas; con un solo álbum, su carátula.
    /// </summary>
    public async Task<BitmapSource?> PlaylistArtAsync(Playlist pl, int size, bool allowDownload, bool priority)
    {
        var reps = Library.Resolve(pl.Songs)
            .GroupBy(LibraryService.AlbumKey, StringComparer.OrdinalIgnoreCase)
            .Select(g => g.First())
            .Take(12)
            .ToList();
        var imgs = new List<BitmapSource>();
        var prints = new List<byte[]>();
        foreach (var song in reps)
        {
            var img = await SongCoverAsync(song, size, allowDownload, priority);
            if (img == null) continue;
            var print = await Task.Run(() => Fingerprint(img));
            if (prints.Any(p => SameArt(p, print))) continue; // dos ediciones con la misma carátula cuentan como una
            imgs.Add(img);
            prints.Add(print);
            if (imgs.Count == 4) break;
        }
        return imgs.Count switch
        {
            0 => null,
            1 => imgs[0],
            _ => await RenderThread.Run(() => Mosaic(imgs, size)),
        };
    }

    public void OpenFavorites(bool replace = false)
    {
        var page = new SongListPage("favorites", ListKind.Favorites, Library.Resolve(UserData.Favorites))
        {
            Title = "Favoritas",
            Glyph = "",
            Breadcrumb = "Favoritas",
            Description = "Las canciones que has marcado con el corazón.",
            BaseProperties = { new PropertyItem("", "Tipo", "Colección") },
        };
        if (replace) ReplacePage(page); else Navigate(page);
    }

    public void OpenHistory(bool replace = false)
    {
        var entries = UserData.History.Take(500).Select(h => (song: Library.Find(h.P), h.At)).Where(x => x.song != null).ToList();
        var page = new SongListPage("history", ListKind.History, entries.Select(x => x.song!).ToList(), entries.Select(x => (string?)RelativeTime(x.At)).ToList())
        {
            Title = "Historial",
            Glyph = "",
            Breadcrumb = "Historial",
            Description = "Lo último que has escuchado (cuenta a partir de 30 segundos).",
            ExtraHeader = "Escuchada",
            BaseProperties = { new PropertyItem("", "Tipo", "Historial") },
        };
        if (replace) ReplacePage(page); else Navigate(page);
    }

    public void OpenRecent(bool replace = false)
    {
        var songs = Library.Songs.OrderByDescending(s => s.CreatedTicks).Take(300).ToList();
        var page = new SongListPage("recent", ListKind.Recent, songs,
            songs.Select(s => (string?)new DateTime(s.CreatedTicks, DateTimeKind.Utc).ToLocalTime().ToString("d MMM yyyy", Es)).ToList())
        {
            Title = "Añadidas recientemente",
            Glyph = "",
            Breadcrumb = "Añadidas recientemente",
            Description = "Las 300 canciones que llegaron más tarde a tu carpeta de música.",
            ExtraHeader = "Añadida",
            BaseProperties = { new PropertyItem("", "Tipo", "Colección") },
        };
        if (replace) ReplacePage(page); else Navigate(page);
    }

    /// <summary>
    /// Un artista: su discografía de la más antigua a la más nueva (por el año de las etiquetas; los discos sin año, al
    /// final), cada disco en su orden de discos y pistas. En la cabecera, sus años y sus géneros principales.
    /// </summary>
    public void OpenArtist(string name, bool replace = false)
    {
        var own = Library.SongsByArtist(name);
        var mine = new HashSet<Song>(own);
        var discs = own.GroupBy(LibraryService.AlbumKey)
            .Select(g =>
            {
                // en el orden del álbum (discos y pistas), solo las de este artista
                var ordered = Library.GetAlbum(g.Key) is { } album ? album.Songs.Where(mine.Contains).ToList() : g.ToList();
                if (ordered.Count == 0) ordered = g.ToList();
                uint year = ordered.Where(s => s.Year > 0).GroupBy(s => s.Year).OrderByDescending(y => y.Count()).Select(y => y.Key).FirstOrDefault();
                return (songs: ordered, year);
            })
            .OrderBy(d => d.year == 0 ? uint.MaxValue : d.year)
            .ThenBy(d => d.songs[0].Album, NaturalComparer.Instance)
            .ToList();
        var songs = discs.SelectMany(d => d.songs).ToList();
        var albums = discs.Select(d => d.songs[0]).ToList();
        var years = discs.Where(d => d.year > 0).Select(d => d.year).ToList();
        var genres = songs.Where(s => s.Genre.Length > 0).GroupBy(s => s.Genre, StringComparer.OrdinalIgnoreCase)
            .OrderByDescending(g => g.Count()).Take(3).Select(g => g.First().Genre).ToList();
        var page = new SongListPage("artist:" + name, ListKind.Artist, songs)
        {
            Title = name,
            Glyph = "",
            Breadcrumb = "Artistas / " + name,
            ArtistName = name,
            GroupByFolder = true,
            GroupTitleFromAlbum = true,
            BaseProperties =
            {
                new PropertyItem("", "Tipo", "Artista"),
                new PropertyItem("", "Álbumes", albums.Count.ToString()),
            },
        };
        if (years.Count > 0)
            page.BaseProperties.Add(new PropertyItem("\uE787", "Años", years.Min() == years.Max() ? years.Min().ToString() : $"{years.Min()} – {years.Max()}"));
        if (genres.Count > 0) page.BaseProperties.Add(new PropertyItem("\uE8D6", "Géneros", string.Join(", ", genres)));
        if (replace) ReplacePage(page); else Navigate(page);
        _ = LoadPageCoverAsync(page, null, songs.FirstOrDefault());
    }

    public void OpenAlbum(string key, bool replace = false)
    {
        var album = Library.GetAlbum(key);
        if (album == null) return;
        var page = new SongListPage("album:" + key, ListKind.Album, album.Songs)
        {
            Title = album.Name,
            Glyph = "",
            Breadcrumb = "Álbumes / " + album.Name,
            AlbumKey = key,
            FolderPath = null,
            CoverFolder = album.Directory,
            BaseProperties =
            {
                new PropertyItem("", "Tipo", "Álbum"),
                new PropertyItem("", "Artista", album.Artist),
                new PropertyItem("", "Carpeta", Library.DisplayPath(album.Directory)),
            },
        };
        if (replace) ReplacePage(page); else Navigate(page);
        _ = LoadPageCoverAsync(page, album.Directory, album.Songs.FirstOrDefault());
    }

    public void OpenArtists()
    {
        var cards = Library.GetArtists()
            .Select(a => new CardVm(CardKind.Artist, a.Name, a.Name, a.Songs.Count == 1 ? "1 canción" : $"{a.Songs.Count} canciones", "") { Song = a.Songs[0] })
            .ToList();
        Navigate(new GalleryPage(cards) { Title = "Artistas", Glyph = "", Breadcrumb = "Artistas" });
    }

    /// <summary>Explorar → Carpetas: galería con las carpetas de primer nivel de cada carpeta de música, por nombre.</summary>
    public void OpenFolders()
    {
        if (IsLoading) return;
        var cards = Library.PresentRoots
            .SelectMany(Library.GetChildren)
            .OrderBy(p => Path.GetFileName(p) ?? p, NaturalComparer.Instance)
            .Select(FolderCard)
            .ToList();
        Navigate(new GalleryPage(cards) { Title = "Carpetas", Glyph = "", Breadcrumb = "Carpetas" });
    }

    /// <summary>Explorar → Géneros: un recuadro por género de las etiquetas, con su número de canciones.</summary>
    public void OpenGenres()
    {
        if (IsLoading) return;
        var cards = Library.GetGenres()
            .Select(g => new CardVm(CardKind.Genre, g.Name, g.Name, g.Songs.Count == 1 ? "1 canción" : $"{g.Songs.Count:N0} canciones", "")
            {
                Song = g.Songs.GroupBy(LibraryService.AlbumKey).OrderByDescending(a => a.Count()).First().First(), // la carátula de su álbum más grande
            })
            .ToList();
        Navigate(new GalleryPage(cards) { Title = "Géneros", Glyph = "", Breadcrumb = "Géneros" });
    }

    /// <summary>Un género: sus canciones, por álbumes (cada uno en su orden de discos y pistas).</summary>
    private List<Song> GenreSongs(string name) => Library.SongsByGenre(name)
        .GroupBy(LibraryService.AlbumKey)
        .OrderBy(g => g.First().ArtistKey, NaturalComparer.Instance).ThenBy(g => g.First().Year).ThenBy(g => g.First().Album, NaturalComparer.Instance)
        .SelectMany(g => Library.GetAlbum(g.Key) is { } a ? a.Songs.Where(s => string.Equals(s.Genre, name, StringComparison.OrdinalIgnoreCase)) : g)
        .ToList();

    public void OpenGenre(string name, bool replace = false)
    {
        if (IsLoading) return;
        var songs = GenreSongs(name);
        var page = new SongListPage("genre:" + name, ListKind.Genre, songs)
        {
            Title = name,
            Glyph = "",
            Breadcrumb = "Géneros / " + name,
            GroupByFolder = true,
            GroupTitleFromAlbum = true,
            BaseProperties =
            {
                new PropertyItem("", "Tipo", "Género"),
                new PropertyItem("", "Artistas", songs.Select(s => s.ArtistKey).Distinct(StringComparer.OrdinalIgnoreCase).Count().ToString()),
                new PropertyItem("", "Álbumes", songs.Select(LibraryService.AlbumKey).Distinct(StringComparer.OrdinalIgnoreCase).Count().ToString()),
            },
        };
        if (replace) ReplacePage(page); else Navigate(page);
        _ = LoadPageCoverAsync(page, null, songs.FirstOrDefault());
    }

    public void OpenAlbums()
    {
        var cards = Library.GetAlbums()
            .Select(a => new CardVm(CardKind.Album, a.Key, a.Name, a.Artist, "") { Song = a.Songs[0] })
            .ToList();
        Navigate(new GalleryPage(cards) { Title = "Álbumes", Glyph = "", Breadcrumb = "Álbumes" });
    }

    public void OpenSearch()
    {
        if (IsLoading || CurrentPage is SearchPage) return;
        var page = new SearchPage { Title = "Buscar", Glyph = "", Breadcrumb = "Buscar" };
        page.PropertyChanged += (s, e) =>
        {
            if (e.PropertyName != nameof(SearchPage.Query)) return;
            _pendingSearch = page;
            _searchTimer.Stop();
            _searchTimer.Start();
        };
        Navigate(page);
    }

    public void OpenStats()
    {
        if (IsLoading) return;
        var stats = UserData.Stats;
        var played = stats.Where(kv => kv.Value.Count > 0)
            .Select(kv => (song: Library.Find(kv.Key), st: kv.Value))
            .Where(x => x.song != null).ToList();

        double total = stats.Values.Sum(s => s.Seconds);
        var from = DateTime.Today.AddDays(-29);
        double month = UserData.Daily.Where(d => DateTime.TryParse(d.Key, out var day) && day >= from).Sum(d => d.Value);

        var topSongs = played.OrderByDescending(x => x.st.Count).ThenByDescending(x => x.st.Seconds).Take(10)
            .Select((x, i) => new RankItem(i + 1, x.song!.Title, x.song.Artist, Plays(x.st.Count), x.song, null)).ToList();
        var topArtists = played.GroupBy(x => x.song!.PrimaryArtist, StringComparer.OrdinalIgnoreCase)
            .Select(g => (name: g.First().song!.PrimaryArtist, count: g.Sum(x => x.st.Count), secs: g.Sum(x => x.st.Seconds)))
            .OrderByDescending(x => x.count).Take(10)
            .Select((x, i) => new RankItem(i + 1, x.name, FormatDuration(x.secs), Plays(x.count), null, x.name)).ToList();
        var topFolders = played.Where(x => x.song!.TopFolderPath.Length > 0).GroupBy(x => x.song!.TopFolderPath, StringComparer.OrdinalIgnoreCase)
            .Select(g => (path: g.Key, count: g.Sum(x => x.st.Count)))
            .OrderByDescending(x => x.count).Take(10)
            .Select((x, i) => new RankItem(i + 1, Path.GetFileName(x.path), "Carpeta", Plays(x.count), null, x.path)).ToList();

        var days = Enumerable.Range(0, 14).Select(i => DateTime.Today.AddDays(i - 13)).ToList();
        var minutes = days.Select(d => UserData.Daily.GetValueOrDefault(d.ToString("yyyy-MM-dd")) / 60).ToList();
        double max = Math.Max(1, minutes.Max());
        var bars = days.Select((d, i) => new BarItem(d.ToString("ddd", Es)[..2], Math.Max(2, minutes[i] / max * 120),
            $"{d.ToString("dddd d MMM", Es)}: {Math.Round(minutes[i])} min")).ToList();

        Navigate(new StatsPage
        {
            Title = "Tu resumen",
            Glyph = "",
            Breadcrumb = "Resumen",
            TotalTime = FormatDuration(total),
            MonthTime = FormatDuration(month),
            PlayCount = stats.Values.Sum(s => s.Count).ToString("N0", Es),
            DistinctSongs = played.Count.ToString("N0", Es),
            TopSongs = topSongs,
            TopArtists = topArtists,
            TopFolders = topFolders,
            Days = bars,
        });
    }

    public void OpenCard(CardVm card)
    {
        switch (card.Kind)
        {
            case CardKind.Folder: OpenFolder(card.Key); break;
            case CardKind.AllMusic: OpenFolder(LibraryService.AllKey); break;
            case CardKind.Album: OpenAlbum(AlbumKeyOf(card)); break;
            case CardKind.Artist: OpenArtist(card.Key); break;
            case CardKind.Genre: OpenGenre(card.Key); break;
            case CardKind.Favorites: OpenFavorites(); break;
            case CardKind.History: OpenHistory(); break;
            case CardKind.Recent: OpenRecent(); break;
            case CardKind.Playlist:
                if (Playlists.FirstOrDefault(p => p.Id == card.Key) is { } pl) OpenPlaylist(pl);
                break;
            case CardKind.Song:
                if (card.Song != null) OpenAlbum(LibraryService.AlbumKey(card.Song));
                break;
        }
    }

    /// <summary>
    /// El álbum de una tarjeta. Su clave lleva el nombre, que cambia al leer las etiquetas (antes es el de la carpeta): una
    /// tarjeta de antes no encontraba su álbum y no hacía nada al pulsarla.
    /// </summary>
    private string AlbumKeyOf(CardVm card) =>
        Library.GetAlbum(card.Key) == null && card.Song != null ? LibraryService.AlbumKey(card.Song) : card.Key;

    public void OpenRank(RankItem item)
    {
        if (item.Song != null) OpenAlbum(LibraryService.AlbumKey(item.Song));
        else if (item.Key != null && Library.HasFolder(item.Key)) OpenFolder(item.Key);
        else if (item.Key != null) OpenArtist(item.Key);
    }

    private async Task LoadPageCoverAsync(SongListPage page, string? dir, Song? first)
    {
        // la cabecera de la página abierta tiene prioridad sobre las miniaturas en cola
        // un álbum: la imagen de su carpeta o la incrustada en sus canciones (no la de otro álbum de la misma carpeta)
        page.Cover = first == null ? null
            : dir != null ? await Covers.GetSongCoverAsync(first, page.Songs, 600, priority: true, deepImages: true)
            : await SongCoverAsync(first, 600, priority: true);
    }

    private async Task LoadFolderCoverAsync(SongListPage page, string path, IReadOnlyList<string> children, Song? first) =>
        // desconectada no tiene álbumes de los que sacar el mosaico: el icono de siempre en vez de una imagen suelta
        page.Cover = page.IsConnected ? await FolderArtAsync(path, 600, allowDownload: true, priority: true) : null;

    /// <summary>
    /// Portada de una carpeta. Si tiene imagen propia, esa. Si no, y tiene varias subcarpetas, un mosaico con
    /// sus portadas distintas: 2 o 3 en franjas diagonales, 4 o más en cuadrícula 2×2 (no pasa de 4).
    /// </summary>
    private async Task<BitmapSource?> FolderArtAsync(string path, int size, bool allowDownload, bool priority)
    {
        var children = Library.GetChildren(path);
        // la raíz de una carpeta en línea es una colección entera: una imagen suelta en ella no es «su portada» (salvo que la
        // elijas tú); lleva el mosaico de sus álbumes
        bool collection = OnlineLibrary.IsOnlineRoot(path) && !Covers.HasCustomCover(path);
        if (children.Count < 2 || !collection && await Task.Run(() => Covers.FindCoverFile(path)) != null)
            return await LooseSongsArtAsync(path, size, priority) ?? await Covers.GetFolderCoverAsync(path, Library.SongsUnder(path), size, allowDownload, priority);

        var imgs = new List<BitmapSource>();
        var prints = new List<byte[]>();
        foreach (var child in children.Take(12))
        {
            var img = await Covers.GetFolderCoverAsync(child, Library.SongsUnder(child), size, allowDownload, priority);
            if (img == null) continue;
            var print = await Task.Run(() => Fingerprint(img));
            if (prints.Any(p => SameArt(p, print))) continue; // Disc 1 y Disc 2 con la misma carátula cuentan como una
            imgs.Add(img);
            prints.Add(print);
            if (imgs.Count == 4) break;
        }
        return imgs.Count switch
        {
            0 => await Covers.GetFolderCoverAsync(path, Library.SongsUnder(path), size, allowDownload, priority),
            1 => imgs[0],
            _ => await RenderThread.Run(() => Mosaic(imgs, size)),
        };
    }

    /// <summary>Álbum leído del archivo para las mezclas de carátulas (cada canción se lee una vez).</summary>
    private readonly System.Collections.Concurrent.ConcurrentDictionary<string, string> _fileAlbums = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// Carpeta de canciones sueltas (sin imagen propia y con canciones de varios álbumes): mosaico con las carátulas
    /// incrustadas distintas, como el de las carpetas con discos. null si no es el caso: un álbum normal, aunque no tenga
    /// folder.jpg, tiene todas sus canciones con el mismo álbum y sigue usando su carátula de siempre.
    /// </summary>
    private async Task<BitmapSource?> LooseSongsArtAsync(string dir, int size, bool priority)
    {
        var local = Library.SongsIn(dir).Where(s => !s.IsCloud).Take(12).ToList();
        if (local.Count < 2 || await Task.Run(() => Covers.FindCoverFile(dir)) != null) return null;
        // una por álbum, en el orden de la carpeta. Mientras no se leen las etiquetas, el álbum provisional es el nombre de la
        // carpeta: en ese caso se mira en el archivo (si no, la miniatura de una carpeta recién añadida se quedaría sin mosaico).
        // Con las etiquetas ya leídas (o en la caché) no se vuelve a abrir nada, aunque el álbum se llame como la carpeta; y las
        // de carpetas en línea nunca se leen aquí (sería bajarlas de la nube solo para esto: ya las leerá la lectura de etiquetas)
        var folderName = Path.GetFileName(dir);
        var albums = await Task.Run(() => local.Select(s => s.MetadataLoaded || OnlineLibrary.IsOnline(s.Path) ? s.Album
            : _fileAlbums.GetOrAdd(s.Path, p => MetadataReader.Read(p)?.B is { } b && !string.IsNullOrWhiteSpace(b) ? b : folderName)).ToList());
        var reps = local.Select((s, i) => (s, album: albums[i].Trim().ToLowerInvariant()))
            .GroupBy(x => x.album).Select(g => g.First().s).Take(12).ToList();
        if (reps.Count < 2) return null;

        var imgs = new List<BitmapSource>();
        var prints = new List<byte[]>();
        foreach (var song in reps)
        {
            var img = await Covers.GetEmbeddedCoverAsync(song, size, priority);
            if (img == null) continue;
            var print = await Task.Run(() => Fingerprint(img));
            if (prints.Any(p => SameArt(p, print))) continue;
            imgs.Add(img);
            prints.Add(print);
            if (imgs.Count == 4) break;
        }
        return imgs.Count < 2 ? null : await RenderThread.Run(() => Mosaic(imgs, size));
    }

    /// <summary>Huella de 8×8 en grises para reconocer carátulas repetidas aunque vengan de archivos distintos.</summary>
    private static byte[] Fingerprint(BitmapSource img)
    {
        var small = new TransformedBitmap(img, new System.Windows.Media.ScaleTransform(8.0 / img.PixelWidth, 8.0 / img.PixelHeight));
        var gray = new FormatConvertedBitmap(small, System.Windows.Media.PixelFormats.Gray8, null, 0);
        int w = gray.PixelWidth, h = gray.PixelHeight;
        var px = new byte[w * h];
        gray.CopyPixels(px, w, 0);
        return px;
    }

    private static bool SameArt(byte[] a, byte[] b) =>
        a.Length == b.Length && a.Zip(b, (x, y) => Math.Abs(x - y)).Average() < 14;

    /// <summary>Mosaico cuadrado: 2 o 3 portadas en franjas diagonales con una línea entre ellas, 4 en cuadrícula.</summary>
    private static BitmapSource Mosaic(IList<BitmapSource> imgs, int size)
    {
        double s = size;
        var full = new System.Windows.Rect(0, 0, s, s);
        System.Windows.Media.ImageBrush Brush(BitmapSource img) => new(img) { Stretch = System.Windows.Media.Stretch.UniformToFill };
        var dv = new System.Windows.Media.DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            if (imgs.Count >= 4)
            {
                double half = s / 2;
                for (int i = 0; i < 4; i++)
                    dc.DrawRectangle(Brush(imgs[i]), null, new System.Windows.Rect(i % 2 * half, i / 2 * half, half, half));
            }
            else
            {
                // cortes a 45° (rectas x + y = c, de arriba-derecha a abajo-izquierda) que dejan franjas de igual superficie
                double t = s * Math.Sqrt(2.0 / 3.0);
                var cuts = imgs.Count == 2 ? new[] { s } : new[] { t, 2 * s - t };
                double from = 0;
                for (int i = 0; i < imgs.Count; i++)
                {
                    double to = i < cuts.Length ? cuts[i] : 2 * s;
                    dc.PushClip(Band(from, to, s));
                    dc.DrawRectangle(Brush(imgs[i]), null, full);
                    dc.Pop();
                    from = to;
                }
                var pen = new System.Windows.Media.Pen(new System.Windows.Media.SolidColorBrush(System.Windows.Media.Color.FromArgb(235, 255, 255, 255)),
                    s < 128 ? s / 21 : s / 110); // en miniatura (árbol) más gruesa, para que se vea a 22 px
                foreach (var c in cuts)
                {
                    var (a, b) = c <= s
                        ? (new System.Windows.Point(c, 0), new System.Windows.Point(0, c))
                        : (new System.Windows.Point(s, c - s), new System.Windows.Point(c - s, s));
                    dc.DrawLine(pen, a, b);
                }
            }
        }
        var bmp = new RenderTargetBitmap(size, size, 96, 96, System.Windows.Media.PixelFormats.Pbgra32);
        bmp.Render(dv);
        bmp.Freeze();
        return bmp;
    }

    /// <summary>La parte del cuadrado entre las rectas x + y = from y x + y = to.</summary>
    private static System.Windows.Media.Geometry Band(double from, double to, double s)
    {
        const double m = 10000;
        var strip = new System.Windows.Media.StreamGeometry();
        using (var g = strip.Open())
        {
            g.BeginFigure(new System.Windows.Point(from + m, -m), true, true);
            g.LineTo(new System.Windows.Point(to + m, -m), false, false);
            g.LineTo(new System.Windows.Point(-m, to + m), false, false);
            g.LineTo(new System.Windows.Point(-m, from + m), false, false);
        }
        return new System.Windows.Media.CombinedGeometry(System.Windows.Media.GeometryCombineMode.Intersect,
            new System.Windows.Media.RectangleGeometry(new System.Windows.Rect(0, 0, s, s)), strip);
    }

    public async void EnsureGroupCover(GroupHeader group)
    {
        if (group.CoverRequested) return;
        group.CoverRequested = true;
        group.Cover = await LooseSongsArtAsync(group.Directory, 200, priority: false) ?? await Covers.GetFolderCoverAsync(group.Directory, group.Songs, 200);
    }

    public void PlayGroup(GroupHeader group, bool shuffle = false)
    {
        var id = "folder:" + group.Directory;
        if (!shuffle && Player.ContextId == id && Player.Current != null)
        {
            Player.TogglePlayPause();
            return;
        }
        if (shuffle) Player.Shuffle = true;
        Player.PlayContext(id, group.Title, group.Songs, -1);
    }

    public async void EnsureNodeCover(FolderNode node)
    {
        if (node.CoverRequested || node.IsRoot) return;
        node.CoverRequested = true;
        // Misma regla que la cabecera: imagen propia, o mosaico de sus discos (diagonal / cuadrícula), o la del primer disco.
        node.Cover = await FolderArtAsync(node.Path, 64, allowDownload: true, priority: false);
    }

    /// <summary>
    /// Portada de una canción: la imagen de su carpeta o, si no hay, la incrustada en ella. Si está solo en la nube, la
    /// incrustada en otra del mismo álbum que sí esté en el PC (leer una de la nube la descargaría entera).
    /// </summary>
    private Task<BitmapSource?> SongCoverAsync(Song song, int size, bool allowDownload = true, bool priority = false) =>
        Covers.GetSongCoverAsync(song, Library.SongsIn(song.Directory), size, allowDownload, priority);

    /// <summary>
    /// Con la ventana sin ver: suelta las portadas de lo que no está en pantalla (las otras páginas del historial y lo que
    /// quedó fuera al desplazarse). Cada una se vuelve a pedir al aparecer, como la primera vez.
    /// </summary>
    public void ReleaseCovers(HashSet<object> onScreen)
    {
        foreach (var page in _back.Concat(_forward).Append(CurrentPage))
            foreach (var item in page?.Covered ?? Array.Empty<IHasCover>())
            {
                if (item.Cover == null || onScreen.Contains(item)) continue;
                item.CoverRequested = false;
                item.Cover = null;
            }
        Covers.Rest();
    }

    public async void EnsureCover(CardVm card)
    {
        if (card.CoverRequested) return;
        card.CoverRequested = true;
        card.Cover = card.Kind switch
        {
            CardKind.Folder => await FolderArtAsync(card.Key, 300, card.AllowDownload, priority: false),
            CardKind.Playlist => Playlists.FirstOrDefault(p => p.Id == card.Key) is { Songs.Count: > 0 } pl
                ? await PlaylistArtAsync(pl, 300, allowDownload: false, priority: false) : null,
            _ when card.Song != null => await SongCoverAsync(card.Song, 300, allowDownload: false),
            _ => null,
        };
    }

    // ======================================================================
    // Inicio
    // ======================================================================

    private HomePage BuildHome()
    {
        var hour = DateTime.Now.Hour;
        var greeting = hour < 6 ? "Buenas noches" : hour < 13 ? "Buenos días" : hour < 21 ? "Buenas tardes" : "Buenas noches";

        var quick = new List<CardVm>
        {
            new(CardKind.Favorites, "favorites", "Favoritas", $"{UserData.Favorites.Count} canciones", ""),
            new(CardKind.AllMusic, LibraryService.AllKey,"Toda tu música", $"{Library.Songs.Count:N0} canciones", ""),
            new(CardKind.History, "history", "Historial", "Lo último que escuchaste", ""),
            new(CardKind.Recent, "recent", "Añadidas recientemente", "Novedades en tu carpeta", ""),
        };

        var sections = new List<HomeSection>();
        // con «Mostrar solo locales», fuera lo que está entero en la nube (y cada sección se rellena con lo siguiente)
        bool onlyLocal = OnlyLocalFolders;

        var recent = Settings.RecentContexts.Select(ContextCard).Where(c => c != null && (!onlyLocal || HasLocal(c))).Cast<CardVm>().Take(12).ToList();
        if (recent.Count > 0) sections.Add(new HomeSection("Reproducido recientemente", recent));

        var top = UserData.Stats.Where(kv => kv.Value.Count > 0)
            .OrderByDescending(kv => kv.Value.Count).ThenByDescending(kv => kv.Value.Seconds)
            .Select(kv => Library.Find(kv.Key)).Where(s => s != null && !(onlyLocal && s.IsCloud)).Take(12)
            .Select(s => new CardVm(CardKind.Song, s!.Path, s.Title, s.Artist, "") { Song = s }).ToList();
        if (top.Count > 0) sections.Add(new HomeSection("Tus más escuchadas", top));

        if (Playlists.Count > 0)
            sections.Add(new HomeSection("Tus playlists", Playlists.Select(PlaylistCard).ToList()));

        var albums = Library.GetAlbums();
        if (onlyLocal) albums = albums.Where(a => a.Songs.Any(s => !s.IsCloud)).ToList();
        var newest = albums.OrderByDescending(a => a.Songs.Max(s => s.CreatedTicks)).Take(12)
            .Select(AlbumCard).ToList();
        if (newest.Count > 0) sections.Add(new HomeSection("Añadido recientemente", newest));

        var daily = new Random(DateTime.Today.DayOfYear + DateTime.Today.Year * 400);
        var rediscover = albums.OrderBy(_ => daily.Next()).Take(12).Select(AlbumCard).ToList();
        if (rediscover.Count > 0) sections.Add(new HomeSection("Redescubre", rediscover));

        var folders = Library.PresentRoots.SelectMany(Library.GetChildren)
            .Where(p => !onlyLocal || FindNode(p) is not { IsCloudOnly: true }).Select(FolderCard).ToList();
        if (folders.Count > 0) sections.Add(new HomeSection("Carpetas", folders));

        return new HomePage
        {
            Title = "Inicio",
            Glyph = "",
            Breadcrumb = "Inicio",
            Greeting = greeting,
            IsNight = hour < 6 || hour >= 21,
            GreetingGlyph = hour < 6 || hour >= 21 ? "\uE708" : "\uE706",
            DateText = Capitalize(DateTime.Now.ToString("dddd, d 'de' MMMM", Es)),
            QuickLinks = quick,
            Sections = sections,
        };
    }

    private CardVm FolderCard(string path) => FolderCard(path, false);

    private CardVm FolderCard(string path, bool allowDownload)
    {
        int n = Library.GetCount(path);
        int sub = Library.GetChildren(path).Count;
        var songs = n == 1 ? "1 canción" : $"{n:N0} canciones";
        return new CardVm(CardKind.Folder, path, FolderName(path), sub > 0 ? $"{(sub == 1 ? "1 carpeta" : $"{sub} carpetas")} · {songs}" : songs) { AllowDownload = allowDownload };
    }

    private static CardVm AlbumCard(AlbumInfo a) => new(CardKind.Album, a.Key, a.Name, a.Artist, "") { Song = a.Songs[0] };

    private static CardVm PlaylistCard(Playlist p) => new(CardKind.Playlist, p.Id, p.Name, p.CountText, "");

    /// <summary>
    /// Algo de lo que hay detrás de la tarjeta está en el dispositivo (para «Mostrar solo locales»). Carpetas, como en el
    /// árbol; playlists, favoritas y toda tu música salen siempre.
    /// </summary>
    private bool HasLocal(CardVm card) => card.Kind switch
    {
        CardKind.Song => card.Song is not { IsCloud: true },
        CardKind.Folder => FindNode(card.Key) is not { IsCloudOnly: true },
        CardKind.Album => Library.GetAlbum(card.Key) is not { } album || album.Songs.Any(s => !s.IsCloud),
        CardKind.Artist => Library.SongsByArtist(card.Key).Any(s => !s.IsCloud),
        _ => true,
    };

    private CardVm? ContextCard(string id)
    {
        var (kind, key) = SplitContext(id);
        switch (kind)
        {
            case "folder" when Library.HasFolder(key):
                return Eq(key, LibraryService.AllKey)
                    ? new CardVm(CardKind.AllMusic, key, "Toda tu música", $"{Library.Songs.Count:N0} canciones", "")
                    : FolderCard(key);
            case "playlist":
                return Playlists.FirstOrDefault(p => p.Id == key) is { } pl ? PlaylistCard(pl) : null;
            case "album":
                return Library.GetAlbum(key) is { } a ? AlbumCard(a) : null;
            case "artist":
                var songs = Library.SongsByArtist(key);
                return songs.Count > 0 ? new CardVm(CardKind.Artist, key, key, "Artista", "") { Song = songs[0] } : null;
            case "favorites":
                return new CardVm(CardKind.Favorites, "favorites", "Favoritas", $"{UserData.Favorites.Count} canciones", "");
            default:
                return null;
        }
    }

    // ======================================================================
    // Búsqueda
    // ======================================================================

    private int _searchNumber;

    /// <summary>Lo encontrado, de más a menos parecido, aún sin tarjetas.</summary>
    private sealed record SearchFound(List<Song> Songs, List<ArtistInfo> Artists, List<AlbumInfo> Albums, List<FolderNode> Folders, List<Playlist> Playlists);

    /// <summary>
    /// Busca en otro hilo (la interfaz sigue atendiendo lo que escribes) y, si mientras tanto se ha escrito algo más, lo
    /// encontrado se descarta.
    /// </summary>
    private async void RunSearch(SearchPage page)
    {
        int number = ++_searchNumber;
        var q = page.Query.Trim();
        if (q.Length == 0)
        {
            page.SetResults(new(), 0, new(), new(), new(), new());
            return;
        }
        // perdona acentos, signos y erratas, y ordena por lo bien que encaja (ver SearchQuery)
        var folderNodes = Folders.SelectMany(r => r.Descendants()).ToList();
        var playlists = Playlists.ToList();
        var found = await Task.Run(() => Search(new SearchQuery(q), folderNodes, playlists, number));
        if (found == null || number != _searchNumber) return;
        var songs = found.Songs;
        var rows = songs.Take(30).Select((s, i) => new SongRow(s, i, null)).ToList();
        var artists = found.Artists
            .Select(a => new CardVm(CardKind.Artist, a.Name, a.Name, $"{a.Songs.Count} canciones", "") { Song = a.Songs[0] }).ToList();
        var albums = found.Albums.Select(AlbumCard).ToList();
        var folders = found.Folders.Select(n => FolderCard(n.Path)).ToList();
        var pls = found.Playlists.Select(PlaylistCard).ToList();
        _searchResults = songs;
        page.SetResults(rows, songs.Count, artists, albums, folders, pls);
    }

    /// <summary>null si entretanto se ha pedido otra búsqueda (<paramref name="number"/> ya no es la última).</summary>
    private SearchFound? Search(SearchQuery query, List<FolderNode> folders, List<Playlist> playlists, int number)
    {
        List<T>? Ranked<T>(List<T> items, Func<T, double> score)
        {
            var hits = new List<(T Item, int Index, double Score)>();
            for (int i = 0; i < items.Count; i++)
            {
                if ((i & 1023) == 0 && number != Volatile.Read(ref _searchNumber)) return null;
                if (score(items[i]) is > 0 and var s) hits.Add((items[i], i, s));
            }
            hits.Sort((a, b) => a.Score != b.Score ? b.Score.CompareTo(a.Score) : a.Index.CompareTo(b.Index));
            return hits.ConvertAll(h => h.Item);
        }

        var songs = Ranked(Library.Songs, s =>
        {
            var f = s.SearchTexts;
            return query.ScoreFolded((f[0], 3), (f[1], 2), (f[2], 1.5), (f[3], 1), (f[4], 0.8));
        });
        if (songs == null) return null;
        var artists = Ranked(Library.GetArtists(), a => query.Score((a.Name, 1)));
        var albums = Ranked(Library.GetAlbums(), a => query.Score((a.Name, 2), (a.Artist, 1)));
        var nodes = Ranked(folders, n => query.Score((n.Name, 1)));
        var lists = Ranked(playlists, p => query.Score((p.Name, 1)));
        if (artists == null || albums == null || nodes == null || lists == null) return null;
        return new SearchFound(songs, artists.Take(10).ToList(), albums.Take(10).ToList(), nodes.Take(12).ToList(), lists);
    }

    private List<Song> _searchResults = new();



    public void OpenAllSearchSongs(SearchPage page)
    {
        var q = page.Query.Trim();
        Navigate(new SongListPage("search:" + q, ListKind.Search, _searchResults.ToList())
        {
            Title = $"«{q}»",
            Glyph = "",
            Breadcrumb = "Buscar / Canciones",
            BaseProperties = { new PropertyItem("", "Tipo", "Resultados de búsqueda") },
        });
    }

    // ======================================================================
    // Reproducción
    // ======================================================================

    public void PlayPage(SongListPage page)
    {
        if (Player.ContextId == page.Id && Player.Current != null)
        {
            Player.TogglePlayPause();
            return;
        }
        Player.PlayContext(page.Id, page.Title, page.PlayAll ?? page.Visible, -1);
    }

    public void ShufflePage(SongListPage page)
    {
        Player.Shuffle = true;
        Player.PlayContext(page.Id, page.Title, page.PlayAll ?? page.Visible, -1);
    }

    public void PlayRow(SongListPage page, SongRow row)
    {
        if (row.Song.IsCurrent && Player.ContextId == page.Id)
        {
            Player.TogglePlayPause();
            return;
        }
        // la fila puede ser de la lista de antes (se acaba de escribir en el filtro o de cambiar el orden): se busca su canción
        var list = page.Visible;
        int index = row.Index < list.Count && list[row.Index] == row.Song ? row.Index : list.IndexOf(row.Song);
        if (index < 0) (list, index) = (new List<Song> { row.Song }, 0);
        Player.PlayContext(page.Id, page.Title, list, index);
    }

    public void PlaySearchRow(SearchPage page, SongRow row)
    {
        var list = page.Songs.Select(r => r.Song).ToList();
        Player.PlayContext("search:" + page.Query.Trim(), $"Búsqueda «{page.Query.Trim()}»", list, row.Index);
    }

    public void PlaySong(Song song)
    {
        if (song.IsCurrent) { Player.TogglePlayPause(); return; }
        var songs = Library.SongsUnder(song.Directory);
        Player.PlayContext("folder:" + song.Directory, FolderName(song.Directory), songs, Math.Max(0, songs.IndexOf(song)));
    }

    public void PlayFolder(string path, bool shuffle = false) => PlayContextId("folder:" + path, shuffle);

    public void PlayCard(CardVm card, bool shuffle = false)
    {
        if (card.Kind == CardKind.Song && card.Song != null) { PlaySong(card.Song); return; }
        var id = card.Kind switch
        {
            CardKind.Folder or CardKind.AllMusic => "folder:" + card.Key,
            CardKind.Album => "album:" + AlbumKeyOf(card),
            CardKind.Artist => "artist:" + card.Key,
            CardKind.Genre => "genre:" + card.Key,
            CardKind.Playlist => "playlist:" + card.Key,
            CardKind.Favorites => "favorites",
            CardKind.History => "history",
            CardKind.Recent => "recent",
            _ => null,
        };
        if (id != null) PlayContextId(id, shuffle);
    }

    public void PlayContextId(string id, bool shuffle = false)
    {
        if (IsLoading) return;
        if (!shuffle && Player.ContextId == id && Player.Current != null)
        {
            Player.TogglePlayPause();
            return;
        }
        var songs = SongsForContext(id);
        if (songs == null || songs.Count == 0) return;
        if (shuffle) Player.Shuffle = true;
        Player.PlayContext(id, ContextName(id), songs, -1);
    }

    public void TogglePlay()
    {
        if (Player.Current != null) Player.TogglePlayPause();
        else if (CurrentPage is SongListPage p && !p.IsEmpty) PlayPage(p);
        else if (!IsLoading) PlayFolder(LibraryService.AllKey);
    }

    public void StartRadio(Song seed)
    {
        var list = new List<Song> { seed };
        list.AddRange(BuildRadio(seed, list, 40));
        Player.PlayContext("radio:" + seed.Path, $"Radio · {seed.Title}", list, 0);
        ShowToast($"Radio de «{seed.Title}»");
    }

    /// <summary>Canciones "parecidas": mismo artista, misma carpeta principal y algo al azar.</summary>
    private List<Song> BuildRadio(Song seed, IReadOnlyCollection<Song> exclude, int count)
    {
        var skip = new HashSet<Song>(exclude);
        foreach (var h in UserData.History.Take(40))
            if (Library.Find(h.P) is { } s) skip.Add(s);

        List<Song> Pick(IEnumerable<Song> src, int n) => src.Where(s => !skip.Contains(s)).OrderBy(_ => _rng.Next()).Take(n).ToList();

        var result = new List<Song>();
        void Add(IEnumerable<Song> items)
        {
            foreach (var s in items) { if (skip.Add(s)) result.Add(s); }
        }
        Add(Pick(Library.SongsByArtist(seed.PrimaryArtist), count / 3));
        if (seed.TopFolder.Length > 0)
            Add(Pick(Library.Songs.Where(s => string.Equals(s.TopFolder, seed.TopFolder, StringComparison.OrdinalIgnoreCase)), count / 3));
        var favs = Library.Resolve(UserData.Favorites);
        Add(Pick(favs, count / 6));
        Add(Pick(Library.Songs, count - result.Count));
        return result.OrderBy(_ => _rng.Next()).ToList();
    }

    public void Enqueue(IList<Song> songs)
    {
        Player.Enqueue(songs);
        ShowToast(songs.Count == 1 ? "Añadida a la cola" : $"{songs.Count} canciones añadidas a la cola");
    }

    public void PlayNext(IList<Song> songs)
    {
        Player.PlayNext(songs);
        ShowToast(songs.Count == 1 ? "Sonará a continuación" : $"{songs.Count} canciones sonarán a continuación");
    }

    private void OnContextStarted(string id)
    {
        var (kind, _) = SplitContext(id);
        if (kind is not ("folder" or "playlist" or "album" or "artist" or "favorites")) return;
        Settings.RecentContexts.Remove(id);
        Settings.RecentContexts.Insert(0, id);
        if (Settings.RecentContexts.Count > 16) Settings.RecentContexts.RemoveRange(16, Settings.RecentContexts.Count - 16);
    }

    private void OnSongOpened(Song song)
    {
        if (song.IsCloud || !song.MetadataLoaded)
            _worker.ReadNow(song, () =>
            {
                Player.RefreshSmtc();
                if (Player.Current != song) return;
                _ = LoadNowPlayingCoverAsync(song);
                _ = LoadLyricsAsync(song);
                _ = LoadInfoAsync(song);
            });
    }

    private void OnPlayerPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(PlayerService.Current):
                if (Player.Current is { } song)
                {
                    _ = LoadNowPlayingCoverAsync(song);
                    _ = LoadLyricsAsync(song);
                    _ = LoadInfoAsync(song);
                }
                else
                {
                    NowPlayingCover = null;
                    NowPlayingFormat = null;
                }
                OnPropertyChanged(nameof(ShowNowPlayingCard));
                UpdateActiveContext(); // el camino iluminado en el árbol sigue a la canción
                WatchDiscordSong(Player.Current);
                PushDiscord();
                break;
            case nameof(PlayerService.IsPlaying):
                UpdatePagePlaying();
                PushDiscord();
                break;
            case nameof(PlayerService.ContextId):
                UpdatePagePlaying();
                UpdateActiveContext();
                break;
            case nameof(PlayerService.Position):
                if (!Away) UpdateActiveLyric(); // la línea que suena solo sirve para verse: al volver se pone al día
                PushDiscord();
                break;
            case nameof(PlayerService.Duration):
                PushDiscord();
                break;
            case nameof(PlayerService.StopAfterCurrent):
                if (!Player.StopAfterCurrent && SleepText == "Al acabar la canción") SleepText = null;
                break;
        }
    }

    private async Task LoadNowPlayingCoverAsync(Song song)
    {
        int ver = ++_coverVersion;
        var img = await SongCoverAsync(song, 640, priority: true);
        if (ver == _coverVersion) NowPlayingCover = img;
    }

    private void UpdatePagePlaying()
    {
        if (CurrentPage is SongListPage p) p.IsThisPlaying = Player.IsPlaying && Player.ContextId == p.Id;
    }

    /// <summary>
    /// Playlist activa y, en el árbol, el camino hasta la carpeta de la canción que suena: se iluminan todas
    /// las carpetas padre y la propia carpeta lleva el altavoz.
    /// </summary>
    private void UpdateActiveContext()
    {
        foreach (var n in _activeNodes)
        {
            n.IsActive = false;
            n.IsPlayingHere = false;
            n.ShowsBars = false;
            n.PropertyChanged -= OnActiveNodeChanged;
        }
        _activeNodes.Clear();
        foreach (var p in Playlists) p.IsActive = p.ContextId == Player.ContextId;
        if (Player.Current is not { } song) return;
        var dir = song.Directory;
        var node = RootNodeFor(dir);
        while (node != null)
        {
            node.IsActive = true;
            node.PropertyChanged += OnActiveNodeChanged; // al plegar o desplegar, las barritas cambian de carpeta
            _activeNodes.Add(node);
            if (Eq(node.Path, dir))
            {
                node.IsPlayingHere = true;
                break;
            }
            node = ChildToward(node, dir);
        }
        UpdateBarsNode();
    }

    private void OnActiveNodeChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(FolderNode.IsExpanded)) UpdateBarsNode();
    }

    /// <summary>
    /// Las barritas van en la carpeta más honda del camino que se ve: se baja desde la raíz mientras la carpeta
    /// esté desplegada (con «Música» plegada, en «Música»; con todo abierto, en la carpeta de la canción).
    /// </summary>
    private void UpdateBarsNode()
    {
        FolderNode? target = null;
        foreach (var n in _activeNodes) // de la raíz a la carpeta de la canción
        {
            target = n;
            if (!n.IsExpanded) break;
        }
        foreach (var n in _activeNodes) n.ShowsBars = n == target;
    }

    // ======================================================================
    // Letras y detalles
    // ======================================================================

    /// <summary>Estado de la búsqueda en internet ("Buscando…", "Instrumental", "No se encontró…"), o null.</summary>
    [ObservableProperty] private string? _lyricsStatus;
    /// <summary>La letra visible viene de LRCLIB (se muestra la procedencia).</summary>
    [ObservableProperty] private bool _lyricsFromOnline;
    /// <summary>LRCLIB no dio la letra (o no se pudo conectar): se ofrece «Reintentar búsqueda».</summary>
    [ObservableProperty] private bool _canRetryLyrics;
    /// <summary>Explicación del botón de información junto a «Reintentar búsqueda» (la espera de 7 días).</summary>
    [ObservableProperty] private string? _lyricsRetryInfo;

    /// <summary>«Reintentar búsqueda»: olvida que LRCLIB no la tenía y pregunta ya, sin esperar a que pasen los 7 días.</summary>
    public async Task RetryOnlineLyricsAsync()
    {
        if (Player.Current is not { } song || !Settings.OnlineLyrics) return;
        OnlineLyricsService.Forget(song);
        await LoadLyricsAsync(song);
    }

    /// <summary>Buscar en Deezer el BPM de las canciones que no lo traen en sus etiquetas. Activado de serie.</summary>
    public bool OnlineBpm
    {
        get => Settings.BpmFromDeezer;
        set
        {
            if (Settings.BpmFromDeezer == value) return;
            Settings.BpmFromDeezer = value;
            SettingsStore.Save(Settings);
            OnPropertyChanged();
            ApplyBpmEnabled();
        }
    }

    private bool _bpmColumnVisible;

    /// <summary>
    /// ¿Se ve la columna BPM? (lo dice la ventana; viene oculta). El BPM solo se usa en ella: oculta, no se pregunta a
    /// Deezer ni se calcula nada, ni en segundo plano ni mientras suena.
    /// </summary>
    public bool BpmColumnVisible
    {
        get => _bpmColumnVisible;
        set
        {
            if (_bpmColumnVisible == value) return;
            _bpmColumnVisible = value;
            ApplyBpmEnabled();
        }
    }

    /// <summary>Enciende o apaga la búsqueda en Deezer y el cálculo (cada uno con su ajuste, y solo con la columna a la vista).</summary>
    private void ApplyBpmEnabled()
    {
        bool deezer = Settings.BpmFromDeezer && BpmColumnVisible, audio = Settings.BpmFromAudio && BpmColumnVisible;
        if (_bpm.Enabled != deezer) _bpm.Enabled = deezer; // apagado: deja de preguntar y quita lo que vino de Deezer
        if (_localBpm.Enabled != audio) _localBpm.Enabled = audio; // apagado: deja de analizar y quita lo calculado
        Player.WantsBpm = audio ? _localBpm.Wants : null;
        if (deezer && CurrentPage is SongListPage p) _bpm.Prioritize(p.Songs);
    }

    /// <summary>Calcular el BPM escuchando el audio de las canciones que no lo traen en sus etiquetas. Activado de serie.</summary>
    /// <summary>
    /// Modo ligero: la ventana no se ve (lo decide MainWindow) y el ajuste está puesto. Lo que solo sirve para verse no se
    /// calcula (la línea de la letra que suena, las animaciones de las filas); al volver se pone todo al día de golpe.
    /// </summary>
    [ObservableProperty] private bool _away;

    partial void OnAwayChanged(bool value)
    {
        if (!value) UpdateActiveLyric();
    }

    /// <summary>Modo ligero con la ventana sin ver (activado de serie).</summary>
    public bool LightWhenAway
    {
        get => Settings.LightWhenAway;
        set
        {
            if (Settings.LightWhenAway == value) return;
            Settings.LightWhenAway = value;
            SettingsStore.Save(Settings);
            OnPropertyChanged();
        }
    }

    public bool AudioBpm
    {
        get => Settings.BpmFromAudio;
        set
        {
            if (Settings.BpmFromAudio == value) return;
            Settings.BpmFromAudio = value;
            SettingsStore.Save(Settings);
            OnPropertyChanged();
            ApplyBpmEnabled();
        }
    }

    /// <summary>Buscar en LRCLIB las letras que no estén en los archivos. Desactivado de serie.</summary>
    public bool OnlineLyrics
    {
        get => Settings.OnlineLyrics;
        set
        {
            if (Settings.OnlineLyrics == value) return;
            Settings.OnlineLyrics = value;
            SettingsStore.Save(Settings);
            OnPropertyChanged();
            if (!value) CanRetryLyrics = false;
            // al activarlo se busca ya la letra de lo que suena; al desactivarlo se quita la de internet
            if (Player.Current is { } song && (value ? !HasLyrics : LyricsFromOnline)) _ = LoadLyricsAsync(song);
        }
    }

    // ======================================================================
    // Discord
    // ======================================================================

    /// <summary>Conexión con Discord, subidas de carátulas… (para Ajustes).</summary>
    [ObservableProperty] private string _discordStatus = "";

    public bool DiscordEnabled
    {
        get => Settings.DiscordPresence;
        set
        {
            if (Settings.DiscordPresence == value) return;
            Settings.DiscordPresence = value;
            SettingsStore.Save(Settings);
            Discord.Enabled = value;
            OnPropertyChanged();
        }
    }

    /// <summary>Lo que sale en la lista de miembros tras «Escuchando a»: ver <see cref="DiscordPresence.ShowArtist"/> y compañía.</summary>
    public string DiscordShow
    {
        get => Settings.DiscordShow;
        set
        {
            if (Settings.DiscordShow == value) return;
            Settings.DiscordShow = value;
            SettingsStore.Save(Settings);
            Discord.Show = value;
            OnPropertyChanged();
        }
    }

    /// <summary>Icono de sonando / en pausa sobre la carátula en Discord.</summary>
    public bool DiscordPlayState
    {
        get => Settings.DiscordPlayState;
        set
        {
            if (Settings.DiscordPlayState == value) return;
            Settings.DiscordPlayState = value;
            SettingsStore.Save(Settings);
            Discord.ShowPlayState = value;
            OnPropertyChanged();
        }
    }

    /// <summary>
    /// Carátulas manuales con el programa de subida; si no, se buscan en internet. Sin elegir aún, sigue en manual quien ya
    /// tenía un programa puesto.
    /// </summary>
    public bool DiscordManualCovers
    {
        get => Settings.DiscordManualCovers ?? !string.IsNullOrWhiteSpace(Settings.DiscordUploadCommand);
        set
        {
            if (Settings.DiscordManualCovers == value) return;
            Settings.DiscordManualCovers = value;
            SettingsStore.Save(Settings);
            Discord.ManualCovers = value;
            OnPropertyChanged();
        }
    }

    public string? DiscordUploadCommand
    {
        get => Settings.DiscordUploadCommand;
        set
        {
            value = string.IsNullOrWhiteSpace(value) ? null : value.Trim();
            if (Settings.DiscordUploadCommand == value) return;
            Settings.DiscordUploadCommand = value;
            SettingsStore.Save(Settings);
            Discord.UploadCommand = value;
            OnPropertyChanged();
        }
    }

    private Song? _discordSong;

    /// <summary>Si cambian los datos de la canción que suena (se leen al abrirla, o título ↔ nombre de archivo), Discord también.</summary>
    private void WatchDiscordSong(Song? song)
    {
        if (_discordSong == song) return;
        if (_discordSong != null) _discordSong.PropertyChanged -= OnDiscordSongChanged;
        _discordSong = song;
        if (song != null) song.PropertyChanged += OnDiscordSongChanged;
    }

    private void OnDiscordSongChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(Song.Title) or nameof(Song.Artist) or nameof(Song.Album)) PushDiscord();
    }

    private void PushDiscord() => Discord.Update(Player.Current is { } s
        ? new NowPlaying(s, s.Title, s.Artist, s.Album, Player.IsPlaying, Player.Position, Player.Duration)
        : null);

    /// <summary>Se puede forzar la subida de carátulas: Discord activado, carátulas manuales y con programa de subida.</summary>
    public bool CanRefreshDiscordCovers => Settings.DiscordPresence && Discord.CanUpload;

    /// <summary>
    /// Actualizar carátula en Discord: la imagen que ves ahora se vuelve a mandar al programa de subida y su URL nueva
    /// sustituye a la que había en el JSON local (también a la que venía de foo_discord_rich).
    /// </summary>
    public async Task RefreshDiscordCoversAsync(IReadOnlyList<Song> songs)
    {
        if (songs.Count == 0) return;
        var albums = songs.Select(s => s.Album.Trim()).Where(a => a.Length > 0).Distinct(StringComparer.OrdinalIgnoreCase).Take(2).ToList();
        var name = albums.Count == 1 ? $" de «{albums[0]}»" : "";
        ShowToast($"Subiendo la carátula{name} a Discord…", 120);
        var (uploaded, failed) = await Discord.RefreshCoversAsync(songs);
        ShowToast(failed > 0
            ? uploaded > 0 ? $"{uploaded} carátulas subidas y {failed} fallaron (detalles en discord.log)" : "No se pudo subir la carátula (detalles en discord.log)"
            : uploaded == 0 ? "No hay carátula que subir"
            : uploaded == 1 ? $"Carátula{name} actualizada en Discord" : $"{uploaded} carátulas actualizadas en Discord", 6);
    }

    /// <summary>Canciones de una tarjeta de álbum, carpeta o canción (para actualizar su carátula en Discord).</summary>
    public IReadOnlyList<Song> SongsOfCard(CardVm card) => card.Kind switch
    {
        CardKind.Song when card.Song != null => new List<Song> { card.Song },
        CardKind.Album => SongsForContext("album:" + card.Key) ?? new List<Song>(),
        CardKind.Folder => SongsForContext("folder:" + card.Key) ?? new List<Song>(),
        _ => new List<Song>(),
    };

    /// <summary>
    /// Desfase de la letra de la canción que suena, en segundos: positivo = la letra va antes (para letras que llegan
    /// tarde), negativo = después. Se guarda por canción.
    /// </summary>
    [ObservableProperty, NotifyPropertyChangedFor(nameof(LyricsOffsetText), nameof(HasLyricsOffset))] private double _lyricsOffset;

    public bool HasLyricsOffset => Math.Abs(LyricsOffset) >= 0.005;

    public string LyricsOffsetText => !HasLyricsOffset
        ? "0,0 s"
        : (LyricsOffset > 0 ? "+" : "−") + Math.Abs(LyricsOffset).ToString("0.0", Es) + " s";

    partial void OnLyricsOffsetChanged(double value) => UpdateActiveLyric();

    public void NudgeLyricsOffset(double seconds) => SetLyricsOffset(LyricsOffset + seconds);

    public void SetLyricsOffset(double seconds)
    {
        if (Player.Current is not { } song) return;
        LyricsOffset = Math.Round(Math.Clamp(seconds, -30, 30), 2);
        Settings.LyricOffsets ??= new Dictionary<string, double>(StringComparer.OrdinalIgnoreCase);
        if (Math.Abs(LyricsOffset) < 0.005) Settings.LyricOffsets.Remove(song.Path);
        else Settings.LyricOffsets[song.Path] = LyricsOffset;
        SettingsStore.Save(Settings);
    }

    private async Task LoadLyricsAsync(Song song)
    {
        int ver = ++_lyricsVersion;
        CanRetryLyrics = false;
        LyricsOffset = Settings.LyricOffsets?.GetValueOrDefault(song.Path) ?? 0;
        var lines = await Task.Run(() => LyricsService.Load(song));
        if (ver != _lyricsVersion) return;
        ShowLyrics(lines, online: false);
        LyricsStatus = null;
        if (lines is { Count: > 0 } || !Settings.OnlineLyrics)
        {
            PrefetchNextLyrics();
            return;
        }

        // 3. si el usuario lo permite, LRCLIB (con caché local)
        LyricsStatus = "Buscando la letra en LRCLIB…";
        var found = await OnlineLyricsService.FindAsync(song);
        if (ver != _lyricsVersion) return;
        if (found.Text != null)
        {
            ShowLyrics(LyricsService.Parse(found.Text), online: true);
            LyricsStatus = null;
            // en LRCLIB hay entradas con la letra de otra versión de la canción: se puede pedir otra vez
            LyricsRetryInfo = "Si la letra de LRCLIB no es la de esta versión de la canción (la de otro álbum, más corta o más larga), " +
                              "este botón olvida la guardada y la busca otra vez.";
            CanRetryLyrics = true;
        }
        else
        {
            LyricsStatus = found.Error ?? (found.Instrumental ? "Instrumental según LRCLIB" : "LRCLIB tampoco tiene la letra de esta canción");
            // sin letra: se puede volver a preguntar ya, sin esperar a que acabe la espera de 7 días
            var next = found.Error == null ? OnlineLyricsService.NextLookup(song) : null;
            // el mismo texto en la descripción emergente del botón (i) y en el aviso que abre al pulsarlo
            LyricsRetryInfo = "A veces, al buscar la letra y no encontrarla, se guarda vacía y no se vuelve a intentar hasta dentro de 7 días. " +
                              "Con este botón se vuelve a buscar al momento.";
            CanRetryLyrics = found.Error != null || next != null;
        }
        PrefetchNextLyrics();
    }

    /// <summary>
    /// Busca ya en LRCLIB la letra de la siguiente canción, si no trae la suya, y queda guardada: al empezar sale al
    /// momento en vez de tras los segundos que tarda la búsqueda. Después de la actual, para no quitarle velocidad.
    /// </summary>
    private void PrefetchNextLyrics()
    {
        if (!Settings.OnlineLyrics || Player.Upcoming is not { } next || next == Player.Current || !next.MetadataLoaded) return;
        _ = Task.Run(async () =>
        {
            try
            {
                if (LyricsService.Load(next) is not { Count: > 0 }) await OnlineLyricsService.FindAsync(next);
            }
            catch
            {
                // se buscará al empezar
            }
        });
    }

    private void ShowLyrics(List<LyricEntry>? lines, bool online)
    {
        Lyrics.Clear();
        ActiveLyric = null;
        if (lines != null)
            foreach (var l in lines) Lyrics.Add(new LyricLine(l.Time, l.Text));
        HasLyrics = Lyrics.Count > 0;
        LyricsSynced = Lyrics.Count > 0 && Lyrics[0].Time != null;
        LyricsFromOnline = online && HasLyrics;
    }

    private void UpdateActiveLyric()
    {
        if (!LyricsSynced || Lyrics.Count == 0) return;
        var pos = TimeSpan.FromSeconds(Player.Position + 0.25 + LyricsOffset);
        int lo = 0, hi = Lyrics.Count - 1, found = -1;
        while (lo <= hi)
        {
            int mid = (lo + hi) / 2;
            if (Lyrics[mid].Time <= pos) { found = mid; lo = mid + 1; } else hi = mid - 1;
        }
        var active = found >= 0 ? Lyrics[found] : null;
        if (active == ActiveLyric) return;
        if (ActiveLyric != null) ActiveLyric.IsActive = false;
        for (int i = 0; i < Lyrics.Count; i++) Lyrics[i].IsPast = i < found;
        if (active != null) active.IsActive = true;
        ActiveLyric = active;
    }

    private async Task LoadInfoAsync(Song song)
    {
        int ver = ++_infoVersion;
        var tech = await Task.Run(() =>
        {
            if (song.IsCloud) return null;
            try
            {
                using var f = MetadataReader.Open(song.Path);
                var p = f.Properties;
                return new[]
                {
                    p.AudioBitrate > 0 ? $"{p.AudioBitrate} kbps" : null,
                    p.AudioSampleRate > 0 ? $"{p.AudioSampleRate / 1000.0:0.#} kHz" : null,
                    p.BitsPerSample > 0 ? $"{p.BitsPerSample} bits" : null,
                    p.AudioChannels > 0 ? (p.AudioChannels == 1 ? "Mono" : p.AudioChannels == 2 ? "Estéreo" : $"{p.AudioChannels} canales") : null,
                };
            }
            catch
            {
                return null;
            }
        });
        if (ver != _infoVersion) return;

        // para el vinilo de Inicio (Neoplex): formato · bits (o bitrate) · frecuencia
        NowPlayingFormat = string.Join(" · ", new[] { song.Format, tech?[2] ?? tech?[0], tech?[1] }.Where(t => !string.IsNullOrWhiteSpace(t)));
        InfoItems.Clear();
        void Add(string glyph, string label, string? value)
        {
            if (!string.IsNullOrWhiteSpace(value)) InfoItems.Add(new PropertyItem(glyph, label, value));
        }
        Add("", "Título", song.Title);
        Add("", "Artista", song.Artist);
        Add("", "Álbum", song.Album);
        Add("", "Pista", song.TrackNumber > 0 ? song.TrackNumber.ToString() : null);
        Add("", "Duración", song.DurationText);
        Add("", "Formato", song.Format);
        if (tech != null)
        {
            Add("", "Bitrate", tech[0]);
            Add("", "Frecuencia", tech[1]);
            Add("", "Profundidad", tech[2]);
            Add("", "Canales", tech[3]);
        }
        Add("", "Tamaño", $"{song.Length / 1048576.0:0.0} MB");
        Add(song.IsCloud ? "" : "", "Disponibilidad", song.IsCloud ? "Solo en OneDrive" : "En este dispositivo");
        var st = UserData.GetStat(song.Path);
        Add("", "Reproducciones", st != null ? st.Count.ToString() : "0");
        if (st?.Last is { } last && last > DateTime.MinValue) Add("", "Última vez", RelativeTime(last));
        Add("", "Añadida", new DateTime(song.CreatedTicks, DateTimeKind.Utc).ToLocalTime().ToString("d MMM yyyy", Es));
        Add("", "Ubicación", song.RelativePath);
        if (OnlineLibrary.SourceOf(song.Path) is { } online) Add("\uE774", "En línea", $"{online.Name} (se escucha desde la nube)");
    }

    // ======================================================================
    // Favoritas y playlists
    // ======================================================================

    public void ToggleFavorite(Song song)
    {
        bool value = !song.IsFavorite;
        UserData.SetFavorite(song, value);
        ShowToast(value ? "Añadida a Favoritas" : "Quitada de Favoritas");
    }

    public void SetFavorite(IList<Song> songs, bool value)
    {
        foreach (var s in songs) UserData.SetFavorite(s, value);
        ShowToast(value ? $"{songs.Count} añadidas a Favoritas" : $"{songs.Count} quitadas de Favoritas");
    }

    public Playlist CreatePlaylist(string name, IList<Song>? songs = null)
    {
        var p = UserData.CreatePlaylist(name, songs);
        ShowToast($"Playlist «{name}» creada");
        return p;
    }

    public void RenamePlaylist(Playlist p, string name)
    {
        UserData.RenamePlaylist(p, name);
        if (CurrentPage is SongListPage { Playlist: { } cur } && cur == p) OpenPlaylist(p, replace: true);
    }

    public void DeletePlaylist(Playlist p)
    {
        UserData.DeletePlaylist(p);
        Settings.RecentContexts.Remove(p.ContextId);
        if (CurrentPage is SongListPage { Playlist: { } cur } && cur == p) GoHome();
        ShowToast($"Playlist «{p.Name}» eliminada");
    }

    /// <summary>Las canciones de una playlist; las inteligentes, rehechas antes con lo que dan ahora sus reglas.</summary>
    private List<Song> ResolveFresh(Playlist p)
    {
        RefreshSmart(p);
        return Library.Resolve(p.Songs);
    }

    private bool BlockSmart(Playlist p)
    {
        if (!p.IsSmart) return false;
        ShowToast($"«{p.Name}» es inteligente: sus canciones las eligen sus reglas (clic derecho → Editar reglas)", 5);
        return true;
    }

    public void AddToPlaylist(Playlist p, IList<Song> songs)
    {
        if (BlockSmart(p)) return;
        int added = UserData.AddToPlaylist(p, songs);
        ShowToast(added == 0 ? $"Ya estaba en «{p.Name}»" : added == 1 ? $"Añadida a «{p.Name}»" : $"{added} canciones añadidas a «{p.Name}»");
    }

    public void RemoveFromPlaylist(Playlist p, IList<Song> songs)
    {
        if (BlockSmart(p)) return;
        UserData.RemoveFromPlaylist(p, songs);
        if (CurrentPage is SongListPage { Playlist: { } cur } && cur == p) OpenPlaylist(p, replace: true);
    }

    public void MoveInPlaylist(Playlist p, Song song, int delta)
    {
        if (BlockSmart(p)) return;
        UserData.MoveInPlaylist(p, song, delta);
        if (CurrentPage is SongListPage { Playlist: { } cur } && cur == p) OpenPlaylist(p, replace: true);
    }

    // ======================================================================
    // Descargas (OneDrive)
    // ======================================================================

    public (int cloud, long bytes) CloudSummary(IList<Song> songs) =>
        (songs.Count(s => s.IsCloud), songs.Where(s => s.IsCloud).Sum(s => s.Length));

    /// <summary>Canciones del disco (las de carpetas en línea no se descargan ni se liberan: se escuchan desde la nube).</summary>
    public static List<Song> LocalOnly(IEnumerable<Song> songs) => songs.Where(s => !OnlineLibrary.IsOnline(s.Path)).ToList();

    public void SetKeepOffline(IList<Song> songs, string? folder, bool keep)
    {
        var list = LocalOnly(songs);
        if (folder != null && OnlineLibrary.IsOnline(folder)) folder = null;
        Task.Run(() =>
        {
            if (folder != null) OneDriveService.SetKeepOffline(folder, keep);
            foreach (var s in list) OneDriveService.SetKeepOffline(s.Path, keep);
        });
        ShowToast(keep ? $"Descargando {list.Count(s => s.IsCloud)} canciones de OneDrive…" : "Liberando espacio: quedarán solo en OneDrive");
        WatchCloudState(list, targetCloud: !keep);
    }

    private void WatchCloudState(List<Song> songs, bool targetCloud)
    {
        int ticks = 0;
        var timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
        timer.Tick += async (s, e) =>
        {
            // una comprobación cada vez: si una tarda más de 3 s (miles de archivos), no empieza otra encima
            timer.Stop();
            ticks++;
            bool done = true;
            try
            {
                var states = await Task.Run(() => songs.Select(x => OneDriveService.IsCloudOnly(x.Path)).ToList());
                for (int i = 0; i < songs.Count; i++)
                {
                    songs[i].IsCloud = states[i];
                    if (states[i] != targetCloud) done = false;
                }
                (CurrentPage as SongListPage)?.RefreshProperties();
            }
            catch
            {
                done = false; // se vuelve a mirar en el siguiente tic
            }
            if (!done && ticks <= 400) timer.Start();
        };
        timer.Start();
    }

    // ======================================================================
    // Temporizador, tema, avisos
    // ======================================================================

    public void SetSleep(int minutes)
    {
        _sleepTimer.Stop();
        Player.StopAfterCurrent = false;
        SleepText = null;
        if (minutes == 0)
        {
            ShowToast("Temporizador desactivado");
        }
        else if (minutes < 0)
        {
            Player.StopAfterCurrent = true;
            SleepText = "Al acabar la canción";
            ShowToast("Se parará al acabar la canción");
        }
        else
        {
            _sleepEnd = DateTime.Now.AddMinutes(minutes);
            _sleepTimer.Start();
            SleepTick();
            ShowToast($"Se parará dentro de {minutes} min");
        }
    }

    private void SleepTick()
    {
        var left = _sleepEnd - DateTime.Now;
        if (left <= TimeSpan.Zero)
        {
            _sleepTimer.Stop();
            SleepText = null;
            Player.Pause();
            return;
        }
        SleepText = left.TotalHours >= 1 ? left.ToString(@"h\:mm\:ss") : left.ToString(@"m\:ss");
    }

    /// <summary>Interruptor claro/oscuro: vuelve al último tema oscuro (o claro) elegido.</summary>
    public void ToggleTheme() => SetTheme(IsDark ? Settings.LightTheme : Settings.DarkTheme);

    public string ThemeKey => Settings.Theme;

    public void SetTheme(string key)
    {
        var theme = Themes.Get(key);
        Settings.Theme = theme.Key;
        if (theme.IsDark) Settings.DarkTheme = theme.Key; else Settings.LightTheme = theme.Key;
        IsDark = theme.IsDark;
        App.ApplyTheme(theme.Key);
        SettingsStore.Save(Settings);
        OnPropertyChanged(nameof(ThemeKey));
        ThemeChanged?.Invoke();
    }

    // ======================================================================
    // Carátulas personalizadas (se guardan en %LocalAppData%\Echoplex\covers, nunca en la carpeta de música)
    // ======================================================================

    private static string CustomCoversDir => Path.Combine(SettingsStore.DataDirectory, "covers");

    /// <summary>Carpeta → ruta completa de su carátula personalizada.</summary>
    private Dictionary<string, string> CustomCoverMap() =>
        (Settings.CustomCovers ?? new()).ToDictionary(kv => kv.Key, kv => Path.Combine(CustomCoversDir, kv.Value), StringComparer.OrdinalIgnoreCase);

    public bool HasCustomCover(string folder) => Covers.HasCustomCover(folder);

    /// <summary>Pone <paramref name="imageFile"/> como carátula de la carpeta (se copia a la carpeta de datos de Echoplex).</summary>
    public async Task SetCustomCoverAsync(string folder, string imageFile)
    {
        string? stored = null;
        try
        {
            stored = await Task.Run(() =>
            {
                // que sea una imagen que se pueda leer
                var probe = new BitmapImage();
                probe.BeginInit();
                probe.CacheOption = BitmapCacheOption.OnLoad;
                probe.StreamSource = new MemoryStream(File.ReadAllBytes(imageFile));
                probe.DecodePixelWidth = 16;
                probe.EndInit();

                Directory.CreateDirectory(CustomCoversDir);
                var id = Convert.ToHexString(System.Security.Cryptography.SHA1.HashData(System.Text.Encoding.UTF8.GetBytes(folder.ToLowerInvariant())))[..16];
                // nombre nuevo cada vez: así no se reutiliza una versión antigua en caché
                var name = $"{id}-{DateTime.UtcNow.Ticks}{Path.GetExtension(imageFile).ToLowerInvariant()}";
                File.Copy(imageFile, Path.Combine(CustomCoversDir, name));
                return name;
            });
        }
        catch (Exception ex)
        {
            ShowToast("No se pudo usar esa imagen: " + ex.Message, 5);
            return;
        }
        var map = Settings.CustomCovers is { } m ? new Dictionary<string, string>(m, StringComparer.OrdinalIgnoreCase) : new(StringComparer.OrdinalIgnoreCase);
        if (map.TryGetValue(folder, out var old)) TryDelete(Path.Combine(CustomCoversDir, old));
        map[folder] = stored;
        Settings.CustomCovers = map;
        SettingsStore.Save(Settings);
        Covers.SetCustomCovers(CustomCoverMap());
        RefreshCoversFor(folder);
        ShowToast($"Carátula de «{Path.GetFileName(folder)}» cambiada");
    }

    /// <summary>Quita la carátula personalizada: vuelve la que encuentre Echoplex (imagen de la carpeta, incrustada…).</summary>
    public void ClearCustomCover(string folder)
    {
        if (Settings.CustomCovers is not { } m) return;
        var map = new Dictionary<string, string>(m, StringComparer.OrdinalIgnoreCase);
        if (!map.Remove(folder, out var old)) return;
        TryDelete(Path.Combine(CustomCoversDir, old));
        Settings.CustomCovers = map.Count > 0 ? map : null;
        SettingsStore.Save(Settings);
        Covers.SetCustomCovers(CustomCoverMap());
        RefreshCoversFor(folder);
        ShowToast($"«{Path.GetFileName(folder)}» vuelve a su carátula original");
    }

    private static void TryDelete(string file)
    {
        try { File.Delete(file); } catch { /* no crítico */ }
    }

    /// <summary>Tras cambiar una carátula: la página visible, el árbol (la carpeta y sus padres, por los mosaicos) y lo que suena.</summary>
    private void RefreshCoversFor(string folder)
    {
        switch (CurrentPage)
        {
            case SongListPage { Kind: ListKind.Album, AlbumKey: { } album }:
                OpenAlbum(album, replace: true);
                break;
            case SongListPage { FolderPath: { } path }:
                OpenFolder(path, replace: true);
                break;
        }
        for (var node = FindNode(folder); node != null; node = node.Parent)
        {
            node.CoverRequested = false;
            node.Cover = null;
            EnsureNodeCover(node);
        }
        if (Player.Current is { } song) _ = LoadNowPlayingCoverAsync(song);
    }

    /// <summary>La X esconde Echoplex en la bandeja en vez de cerrarlo (Ajustes → Otros).</summary>
    public bool CloseToTray
    {
        get => Settings.CloseToTray;
        set
        {
            if (Settings.CloseToTray == value) return;
            Settings.CloseToTray = value;
            SettingsStore.Save(Settings);
            OnPropertyChanged();
        }
    }

    /// <summary>Portada en grande en la cabecera de las páginas: se queda activada (en todas) hasta otro clic.</summary>
    public bool ShowBigCover
    {
        get => Settings.ShowBigCover;
        set
        {
            if (Settings.ShowBigCover == value) return;
            Settings.ShowBigCover = value;
            SettingsStore.Save(Settings);
            OnPropertyChanged();
        }
    }

    // ======================================================================
    // Títulos: nombre del archivo o metadatos (ajuste general + excepciones por carpeta)
    // ======================================================================

    /// <summary>Ajuste general: nombre del archivo en lugar del título de los metadatos (y orden por él).</summary>
    public bool PreferFileName
    {
        get => Settings.PreferFileName;
        set
        {
            if (Settings.PreferFileName == value) return;
            Settings.PreferFileName = value;
            SettingsStore.Save(Settings);
            ApplyTitleModes(refreshPage: true);
            OnPropertyChanged();
            ShowToast(value ? "Títulos: nombre del archivo" : "Títulos: metadatos");
        }
    }

    private Dictionary<string, bool> FolderModes =>
        Settings.FolderFileNames is { } d ? new Dictionary<string, bool>(d, StringComparer.OrdinalIgnoreCase) : new(StringComparer.OrdinalIgnoreCase);

    /// <summary>¿Esta carpeta usa nombres de fichero? La carpeta más cercana hacia arriba con ajuste propio manda; si no, el general.</summary>
    public bool UsesFileNames(string folder) => Resolve(folder, FolderModes);

    private bool Resolve(string folder, Dictionary<string, bool> modes)
    {
        for (var dir = folder; !string.IsNullOrEmpty(dir); dir = Path.GetDirectoryName(dir))
            if (modes.TryGetValue(dir, out var on)) return on;
        return Settings.PreferFileName;
    }

    /// <summary>La carpeta tiene su propio ajuste (no hereda).</summary>
    public bool HasOwnFileNameMode(string folder) => FolderModes.ContainsKey(folder);

    /// <summary>Fija el modo de una carpeta; sus subcarpetas la siguen (se quitan sus excepciones).</summary>
    public void SetFolderFileNames(string folder, bool on)
    {
        var modes = FolderModes;
        foreach (var k in modes.Keys.Where(k => LibraryService.IsUnder(k, folder)).ToList()) modes.Remove(k);
        modes[folder] = on;
        Settings.FolderFileNames = modes;
        SettingsStore.Save(Settings);
        ApplyTitleModes(refreshPage: true);
        ShowToast($"{FolderName(folder)}: {(on ? "nombres de fichero" : "metadatos")}");
    }

    /// <summary>Quita el ajuste propio de la carpeta: vuelve a seguir a su carpeta padre o al ajuste general.</summary>
    public void ClearFolderFileNames(string folder)
    {
        var modes = FolderModes;
        if (!modes.Remove(folder)) return;
        Settings.FolderFileNames = modes.Count > 0 ? modes : null;
        SettingsStore.Save(Settings);
        ApplyTitleModes(refreshPage: true);
        ShowToast($"{Path.GetFileName(folder)}: sigue el ajuste general");
    }

    /// <summary>Recalcula el modo de título de cada canción (y rehace la página visible si se pide).</summary>
    private void ApplyTitleModes(bool refreshPage)
    {
        var modes = FolderModes;
        var byDir = new Dictionary<string, bool>(StringComparer.OrdinalIgnoreCase);
        foreach (var s in Library.Songs)
        {
            if (!byDir.TryGetValue(s.Directory, out var on)) byDir[s.Directory] = on = Resolve(s.Directory, modes);
            s.SetUseFileName(on);
        }
        if (!refreshPage) return;
        switch (CurrentPage)
        {
            case SongListPage { Kind: ListKind.Album, AlbumKey: { } album }:
                OpenAlbum(album, replace: true);
                break;
            case SongListPage page:
                if (page.FolderPath is { } f && !Eq(f, LibraryService.AllKey)) page.FileNamesOn = UsesFileNames(f);
                page.Rebuild();
                break;
        }
    }

    public void ToggleAnimations()
    {
        AnimationsOn = !AnimationsOn;
        Settings.Animations = AnimationsOn;
        SettingsStore.Save(Settings);
        ShowToast(AnimationsOn ? "Animaciones activadas" : "Animaciones desactivadas");
    }

    public void ShowToast(string text, double seconds = 2.6)
    {
        Toast = text;
        _toastTimer.Stop();
        _toastTimer.Interval = TimeSpan.FromSeconds(seconds);
        _toastTimer.Start();
    }

    /// <summary>Activa la salida bit a bit por un dispositivo (null = desactivarla) y lo guarda.</summary>
    public void SetExclusiveOutput(string? deviceId)
    {
        if (deviceId == null)
        {
            Player.ExclusiveMode = false;
            ShowToast("Salida bit a bit desactivada");
        }
        else
        {
            Player.ExclusiveDeviceId = deviceId;
            Player.ExclusiveMode = true;
        }
        Settings.ExclusiveMode = Player.ExclusiveMode;
        Settings.ExclusiveDeviceId = Player.ExclusiveDeviceId;
        SettingsStore.Save(Settings);
    }


    // ======================================================================
    // Árbol de carpetas
    // ======================================================================

    /// <summary>La raíz del árbol que contiene esta ruta (también si la carpeta de música es una unidad entera, "E:\").</summary>
    private FolderNode? RootNodeFor(string path) =>
        Folders.FirstOrDefault(r => Eq(r.Path, path) || LibraryService.IsUnder(path, r.Path));

    /// <summary>La subcarpeta de este nodo que es o contiene esta ruta.</summary>
    private static FolderNode? ChildToward(FolderNode node, string path) =>
        node.Children.FirstOrDefault(c => Eq(c.Path, path) || LibraryService.IsUnder(path, c.Path));

    private FolderNode? FindNode(string path)
    {
        var node = RootNodeFor(path);
        while (node != null && !Eq(node.Path, path))
            node = ChildToward(node, path);
        return node;
    }

    private void SyncTree(string path)
    {
        IsSyncingTree = true;
        try
        {
            var node = RootNodeFor(path);
            while (node != null && !Eq(node.Path, path))
            {
                node.IsExpanded = true;
                node = ChildToward(node, path);
            }
            if (node == null) return;
            if (_selectedNode != null && _selectedNode != node) _selectedNode.IsSelected = false;
            node.IsSelected = true;
            _selectedNode = node;
        }
        finally
        {
            IsSyncingTree = false;
        }
    }

    private void ClearTreeSelection()
    {
        if (_selectedNode == null) return;
        IsSyncingTree = true;
        _selectedNode.IsSelected = false;
        IsSyncingTree = false;
        _selectedNode = null;
    }

    /// <summary>Hay alguna carpeta entera en la nube (si no, el interruptor «Mostrar solo locales» no hace nada y no sale).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowLocalFilter))]
    private bool _hasCloudFolders;

    public bool ShowLocalFilter => HasCloudFolders || OnlyLocalFolders;

    /// <summary>«Mostrar solo locales»: el árbol y el Inicio ocultan lo que está entero en la nube.</summary>
    public bool OnlyLocalFolders
    {
        get => Settings.OnlyLocalFolders;
        set
        {
            if (Settings.OnlyLocalFolders == value) return;
            Settings.OnlyLocalFolders = value;
            SettingsStore.Save(Settings);
            OnPropertyChanged();
            OnPropertyChanged(nameof(ShowLocalFilter));
            UpdateCloudFolders();
            if (CurrentPage is HomePage) RefreshCurrentPage(); // sin volver arriba
        }
    }

    /// <summary>
    /// Qué carpetas del árbol están enteras en la nube (todas sus canciones solo en OneDrive, sin descargar): llevan la
    /// nube y, con «Mostrar solo locales», se ocultan. Se rehace al reescanear y cada vez que una canción se descarga o
    /// libera espacio.
    /// </summary>
    private void UpdateCloudFolders()
    {
        var local = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var s in Library.Songs)
            if (!s.IsCloud) local.Add(s.Directory);
        bool any = false, onlyLocal = OnlyLocalFolders;
        foreach (var root in Folders) Mark(root);
        HasCloudFolders = any;

        // devuelve si dentro (en ella o en sus subcarpetas) hay alguna canción en el dispositivo
        bool Mark(FolderNode node)
        {
            bool hasLocal = local.Contains(node.Path);
            foreach (var child in node.Children) hasLocal |= Mark(child);
            node.IsCloudOnly = !hasLocal && node.Count > 0;
            node.IsFilteredOut = onlyLocal && node.IsCloudOnly;
            any |= node.IsCloudOnly;
            return hasLocal;
        }
    }

    // ======================================================================
    // Utilidades
    // ======================================================================

    public List<Song>? SongsForContext(string id)
    {
        var (kind, key) = SplitContext(id);
        return kind switch
        {
            "folder" when Library.HasFolder(key) => FolderSongs(key),
            "playlist" => Playlists.FirstOrDefault(p => p.Id == key) is { } pl ? ResolveFresh(pl) : null,
            "album" => Library.GetAlbum(key)?.Songs,
            "artist" => Library.SongsByArtist(key),
            "genre" => GenreSongs(key),
            "favorites" => Library.Resolve(UserData.Favorites),
            "history" => Library.Resolve(UserData.History.Take(500).Select(h => h.P)),
            "recent" => Library.Songs.OrderByDescending(s => s.CreatedTicks).Take(300).ToList(),
            _ => null,
        };
    }

    private string ContextName(string id)
    {
        var (kind, key) = SplitContext(id);
        return kind switch
        {
            "folder" => FolderName(key),
            "playlist" => Playlists.FirstOrDefault(p => p.Id == key)?.Name ?? "Playlist",
            "album" => Library.GetAlbum(key)?.Name ?? "Álbum",
            "artist" => key,
            "genre" => key,
            "favorites" => "Favoritas",
            "history" => "Historial",
            "recent" => "Añadidas recientemente",
            _ => "Cola",
        };
    }

    private static (string kind, string key) SplitContext(string id)
    {
        int i = id.IndexOf(':');
        return i < 0 ? (id, "") : (id[..i], id[(i + 1)..]);
    }

    private string FolderName(string path) => Eq(path, LibraryService.AllKey) ? "Toda tu música"
        : Library.IsRoot(path) ? LibraryService.RootName(path) : Path.GetFileName(path) is { Length: > 0 } n ? n : path;

    private static string Capitalize(string s) => s.Length == 0 ? s : char.ToUpper(s[0], Es) + s[1..];

    private static string Plays(int n) => n == 1 ? "1 reproducción" : $"{n} reproducciones";

    public static string FormatDuration(double seconds)
    {
        var t = TimeSpan.FromSeconds(seconds);
        if (t.TotalHours >= 1) return $"{(int)t.TotalHours} h {t.Minutes} min";
        if (t.TotalMinutes >= 1) return $"{t.Minutes} min";
        return $"{t.Seconds} s";
    }

    private static string RelativeTime(DateTime at)
    {
        var d = DateTime.Now - at;
        if (d.TotalMinutes < 1) return "ahora mismo";
        if (d.TotalMinutes < 60) return $"hace {(int)d.TotalMinutes} min";
        if (d.TotalHours < 24 && at.Date == DateTime.Today) return $"hace {(int)d.TotalHours} h";
        if (at.Date == DateTime.Today.AddDays(-1)) return "ayer, " + at.ToString("HH:mm");
        if (d.TotalDays < 7) return at.ToString("dddd, HH:mm", Es);
        return at.ToString("d MMM yyyy", Es);
    }

    private static bool Eq(string? a, string? b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);
}
