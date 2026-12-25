# Optimización y revisión de fallos

Seguimiento de las ramas `optimizacion-2.0.4` (publicada) y `ligero-2.0.5` (sin commit y sin subir). Objetivo: que todo vaya fluido y sin fallos **con el mismo aspecto**.

## Cómo se mide

Ventana real fuera de la pantalla, con una biblioteca falsa de 12.000 canciones (1.000 discos) y una copia de los datos
(`ECHOPLEX_DATA`). «Parón» es lo que tarda la interfaz en atender una entrada mientras trabaja. A 60 Hz un fotograma son
16,7 ms; a 144 Hz, 6,9 ms. El banco no forma parte del repositorio.

## Medidas

| Qué | 2.0.3 | 2.0.4 |
|---|---|---|
| Buscar: hasta ver resultados | 230-330 ms | 100-190 ms |
| Buscar: parón | hasta 291 ms | hasta 66 ms |
| Escribir en el buscador: parón máximo | 187 ms | 41-59 ms |
| Filtrar 12.000 canciones: parón por tecla | media 87, máx. 124 ms | media 40-67, máx. 55-87 ms; en caliente, media 24 ms |
| Ordenar 12.000 canciones: hasta verlas | media 116, máx. 159 ms | media 72-93, máx. 83-107 ms (el cálculo no para la ventana) |
| Bajar por «Toda la música» | media 16-29 ms por paso | media 6-13 ms |
| Redimensionar | media 3-7 ms; buscador 16 ms | media 3-8 ms; buscador 13 ms |
| Arranque | ~1,7 s | ~1,6 s |

Redimensionar casi no baja: una ventana vacía ya cuesta 8-9 ms por paso, que es lo que tarda WPF en rehacer su superficie.
Varían un 20-30 % entre pasadas.

## Decisiones

- **Nativo**: Echoplex sigue en WPF, que ya es una interfaz nativa de Windows (dibuja con Direct3D). `NativeAOT`, el ejecutable
  sin .NET, no admite WPF; exigiría reescribir toda la interfaz. Lo que sí se hace: `publish.ps1` compila `Echoplex.dll` a código
  nativo x64 (ReadyToRun). Gana unos 80 ms de arranque y cuesta 2 MB. Las librerías recortadas con ILLink se quedan fuera, porque
  ILLink quita ese código.
- **`TieredPGO` apagado** (`Echoplex.csproj`): medir cada método para afinarlo después duplicaba los parones de los primeros usos.
- **Buscar, filtrar y ordenar fuera del hilo de la interfaz**. Lo que llega tarde se descarta (número de versión). Los resultados
  se pintan por partes, de arriba abajo, y la fila de una canción se aprovecha para la siguiente (`SearchPage.SetResults`).
- **Una canción que no ha cambiado es el mismo objeto `Song` tras un reescaneo** (`LibraryService.Load`): la cola, las páginas y
  Atrás siguen valiendo.
- **Etiquetas**: `Song.TagVersion` sube al cambiar cualquiera; de ella dependen las cachés de álbumes y artistas.
- **Imágenes pesadas** (mosaicos, desenfoque al redimensionar) en `RenderThread`, con los mismos dibujos de siempre.
- Descartado: pasar a Avalonia y detectar la ventana tapada (decisiones anteriores).

## Fallos arreglados

### Biblioteca, páginas y datos
- [x] Tras un reescaneo, la página abierta y las de Atrás seguían con canciones viejas; ahora se rehacen y conservan filtro y orden.
- [x] Editar las etiquetas de un archivo con otro programa no se notaba hasta reescanear.
- [x] Una portada nueva, cambiada o quitada no se veía hasta reiniciar.
- [x] Un fallo pasajero al leer (red, archivo en uso) se apuntaba como «sin etiquetas» para siempre.
- [x] `settings.json` o `userdata.json` dañados o en uso: se cargaba todo vacío y se guardaba encima. Ahora se aparta el dañado
      (`.danado`), se usa la última copia buena y nunca se guarda sobre algo que no se pudo leer.
- [x] Un guardado viejo que terminaba tarde podía pisar a otro más nuevo.
- [x] Playlist inteligente de una carpeta desconectada: se llenaba con toda la biblioteca.
- [x] Playlist inteligente al azar con límite: se barajaba cada vez que se miraba.
- [x] Una tarjeta de álbum creada antes de leer sus etiquetas no abría nada.
- [x] Las carpetas en línea de *Tu resumen* no se abrían.
- [x] Un error al leer la carpeta al arrancar dejaba «Cargando…» para siempre; una unidad de red apagada paraba la ventana.
- [x] Las miniaturas se guardaban en memoria sin límite (ahora, 160 MB).
- [x] El buscador solo miraba la primera aparición de una palabra: encuentra lo mismo, pero ordena mejor.

### Red e integraciones
- [x] Editar una playlist desde el móvil borraba canciones que no tocaba si la lista tenía ausentes.
- [x] «Esconder en la bandeja» dejaba de funcionar si `TaskbarCreated` llegaba con el icono puesto.
- [x] Extraer, cambiar o quitar el paquete de Tailscale, y cerrarlo, congelaba la interfaz.
- [x] La limpieza de actualizaciones borraba cualquier `*.old` bajo la carpeta del programa (ahora, solo los de su lista).
- [x] Carátulas del móvil ausentes o antiguas hasta reiniciar.
- [x] Las búsquedas del móvil recorrían toda la biblioteca en el hilo de la interfaz.
- [x] Dos guardados a la vez de `scrobbles.json` se pisaban; Last.fm con 403 o 429 sin JSON descartaba las escuchas.
- [x] Un enlace de OneDrive caído se reintentaba en cada petición y frenaba a los demás.
- [x] Un límite del servidor se apuntaba como «no hay carátula en internet».
- [x] Letras `.lrc` en UTF-16 o ANSI salían mal; un `.lrc` vacío tapaba la letra incrustada.

### Audio
- [x] Pulsar reproducir varias veces seguidas podía dejar dos salidas sonando; pausar mientras se abría el dispositivo no paraba.
- [x] Con la red parada, cambiar de canción, saltar, cancelar la siguiente o cerrar dejaba la ventana esperando.
- [x] Una conexión muerta sin aviso dejaba la canción en línea callada para siempre (ahora se corta y se reabre).
- [x] Un salto durante la carga se perdía; elegir otra canción tras un error te la cambiaba al poco.
- [x] Al enlazar dos canciones, el volumen igualado de una se aplicaba a la otra; el fundido tenía picos.
- [x] Los archivos de más de dos canales no sonaban en modo normal; en 5.1 el volumen se medía mal.
- [x] «Repetir todo»: no se podía elegir en la cola una canción de antes de la actual.
- [x] El móvil podía expulsar de memoria la canción en línea que sonaba en el PC.
- [x] Guardados simultáneos de `loudness.json` y `bpm-local.json`; BPM equivocado en títulos que son solo signos.
- [x] Calcular el BPM de una canción en línea podía cortar la que sonaba: Windows decodifica todo con pocos hilos, y uno esperaba a la
      red. Ahora se espera antes de decodificar (`DownloadedStream.WaitAhead`).

Orden de cerrojos en `AudioOutput`: `_deviceLock` → `_lock` → los de `RemoteFile`. La interfaz no pide nunca los dos primeros.

### Encontrados al revisar estos mismos cambios
- [x] Al editar etiquetas, la canción desaparecía de su álbum o género abierto; ahora entra con las nuevas y la página sigue al álbum.
- [x] Cambiar a «al azar» las reglas de una playlist inteligente no la volvía a sortear.
- [x] Atrás tras un reescaneo abría la página bajada; un clic mientras se filtraba podía reproducir otra canción.
- [x] La portada de dentro de un archivo editado seguía siendo la vieja.
- [x] Con una unidad entera como carpeta de música, los avisos de escritura podían reescanear sin parar.

## Pendiente o sin comprobar

- Sin probar con hardware real: modo bit a bit (exclusivo), desconectar los cascos mientras suena y canciones reales de OneDrive o Drive.
- Las canciones 5.1 ya medidas conservan su volumen antiguo, y los BPM equivocados ya guardados no se corrigen.
- Abrir la siguiente canción en línea con la red parada aún puede frenar un momento el decodificador de Windows.
- Icono de la bandeja al reiniciarse el Explorador, OneDrive con un enlace caído real y descarga real del paquete de Tailscale:
  compilados, no probados en vivo.
- Con «repetir una» solo se apunta la primera escucha: no se ha tocado, puede ser a propósito.
- `getLyrics` del móvil sigue buscando por toda la biblioteca en el hilo de la interfaz.
- ListenBrainz con un 403 sigue descartando la tanda.

## Comprobado al final

- Versión publicada con `publish.ps1 -Zip` (recortada y en código nativo, 1,8 MB): arranca y pasa las medidas.
- 12 capturas contra la 2.0.3: 11 idénticas píxel a píxel. La duodécima muestra lo mismo desplazado unos píxeles, porque la lista
  estima de otra forma la altura de lo que aún no se ha dibujado.
- 40 búsquedas: los mismos resultados que la 2.0.3; en 5 cambia el orden, a propósito.
- Bancos de audio, red, reescaneos, etiquetas, portadas y datos dañados o en uso: sin fallos.
- No visto en vivo: animaciones y transiciones (las capturas se hacen con ellas apagadas), los demás temas y Neoplex.

## Arranque por fases

Versión publicada, con marcas de tiempo en una copia, archivos ya en la caché de Windows, sin red. Biblioteca de 6.858
canciones, casi todas en línea (1.425 con «~» en la ruta). Mediana de 9 arranques: ventana a los ~0,95 s y biblioteca pintada a los ~1,87 s.

| Fase | ms |
|---|---|
| Windows y .NET hasta `Main` | 132 |
| Recursos y tema | 57 |
| Modelo (`MainViewModel`); 65 son los índices en línea | 156 |
| `MainWindow.xaml` | 252 |
| Resto hasta la primera imagen | ~350 |
| `metadata.json` y `userdata.json` (en parte, a la vez que lo anterior) | 113 |
| Recorrer la biblioteca | 403 |
| Preparar Inicio (casi todo, ordenar los álbumes) | 84 |
| Pintar Inicio | 350 |

Arreglos aplicados, medidos en la copia y sumados uno a uno (mediana de 9, alternando las pasadas):

| | Ventana | Biblioteca |
|---|---|---|
| Como ahora | 1032 | 1934 |
| No usar `Path.GetRelativePath` en `LibraryService` (con «~» en la ruta pregunta al disco por cada canción) | 976 | 1616 |
| Ordenar primero las carpetas y luego las canciones | 965 | 1515 |
| Dibujar las sombras y el brillo de `Vinyl` en `RenderThread` | 908 | 1486 |

Descartado: cargar los datos a la vez que se crea la ventana. La ventana sale unos 600 ms más tarde y el total no baja.

Aplicados en `LibraryService.Relative`, `LibraryService.InFolderOrder` y `Vinyl.Prepare`. Comparado con lo de antes en las dos
bibliotecas: mismas canciones, orden, álbumes y carpetas; las tres imágenes del vinilo, iguales byte a byte. Repetida la medida con
el PC ocupado por otros programas: biblioteca de 3.508 a 2.267 ms.

## Consumo al reproducir

FLAC local con ruido y volumen a cero, 12.000 canciones de prueba, después de abrir las páginas principales:

| | CPU (de un núcleo) | RAM | Privada |
|---|---|---|---|
| Sonando, ventana a la vista | 2,7 % | 320 MB | 238 MB |
| Sonando, en la bandeja | 0,4 % | 314 MB | 233 MB |
| Igual, tras una recogida completa de .NET | 0,4 % | 287 MB | 205 MB |

En una sesión real en la bandeja, en pausa: 0 % de CPU, 603 MB de RAM (755 privada), con 310 MB en el montón de .NET y solo 118 en uso.
Nadie los recoge porque, en reposo, .NET no tiene motivo para hacerlo. Una ventana WPF vacía
ya ocupa 101 MB de RAM (75 privada).

Lo hecho: a los 5 s de dejar de verse la ventana, y al cambiar de canción o pausar mientras no se ve, `MainWindow.Rest` suelta las
portadas de lo que no está en pantalla (`MainViewModel.ReleaseCovers`, `CoverService.Rest`) y `LightMode.GiveBackMemory` devuelve la
memoria de .NET. Con 1.000 discos y varias páginas recorridas (privada): 311 MB a la vista, 216 en la bandeja sonando, 180 en pausa.

Cómo se recoge (con 200 MB sin usar y 116 en uso):

| | Privada después | Pausa mayor |
|---|---|---|
| Recogida de fondo sola | casi no baja | 1 ms |
| Completa, con o sin compactar | casi no baja | 50-78 ms |
| Agresiva | 248 MB | 93-126 ms |
| 2 × (de fondo + 25 pequeñas) | 282 MB | 14 ms |

El sonido entregado a Windows solo cubre 83 ms: la agresiva se usa en silencio y, sonando, la de pasos cortos. Durante ella el
sonido entregado no bajó de 83 ms. Descartado por no servir: `HeapCompact` y
`EmptyWorkingSet`, que solo baja la cifra del Administrador de tareas.

Sin medir: canciones en línea y una sesión real larga con esta versión.

## Memoria de vídeo y carátulas (2.0.5)

En una sesión real con la ventana maximizada y minimizada después: 636 MB de memoria privada, de ellos 344 de vídeo y 165 de .NET. El
banco no lo enseñaba porque WPF no reserva esa memoria si la ventana está entera fuera de la pantalla: tiene que tocar un monitor.

| Ventana de 2560×1400, zoom 1,1 (privada) | 2.0.4 | 2.0.5 |
|---|---|---|
| Minimizada, sonando | 338 MB (149 de vídeo) | 159 MB (0 de vídeo) |
| Minimizada, en pausa | sin medir | 136 MB (0 de vídeo) |

Sesión real, minimizada a los pocos minutos de abrir: 632 → 231 MB privada, 441 → 334 de RAM, 344 → 0 de vídeo; CPU 0,02 % del PC.
Sin medir: una sesión de horas.

- **Vídeo** (`MainWindow.ReleaseGraphics`): WPF solo suelta esa memoria al pasar **todo el proceso** a dibujar por software y preparar
  fotogramas; pasar solo la ventana, plegar el contenido o preparar fotogramas sin cambiar de modo no suelta nada. Con la ventana
  escondida no prepara ninguno: se le piden 20 en otra de un píxel, transparente y sin foco. Llega a cero a los 12 s de esconderla,
  también en la cuarta vuelta. `RestoreGraphics` vuelve a la tarjeta al regresar. Leído en la pantalla:
  desde minimizada se ve a los 0,2 s, igual que en la 2.0.4 (es la animación de Windows); desde la bandeja, a los 0,13 s en vez de 0,02.
  Volver pintando por software y pasar luego a la tarjeta no lo mejora. Ojo al medir: `PrintWindow` devuelve la ventana vacía si no
  asoma ningún píxel en un monitor (el borde invisible no cuenta).
  No se hace con el mini reproductor abierto, ni en otro escritorio, con la sesión bloqueada o la pantalla apagada si la ventana
  sigue abierta.
- **Carátulas en línea** (`OnlineLibrary.ForgetBytes`): las originales se quedaban en memoria (hasta 48 MB) aunque ya se leen del disco.
  Es la explicación más probable de los 63 MB de objetos grandes de la sesión real; no se ha vuelto a medir en una.
- **Carátulas para el móvil** (`SubsonicServer`): tope de 16 MB además del de 500.

Probado y descartado: `GCConserveMemory` y `GCgen0size` (170-172 MB con y sin ellos); la aurora a 15 fotogramas (la diferencia de CPU no
sale del ruido). La biblioteca de 12.000 canciones ocupa unos 11 MB en .NET: recortarla no compensa. Sin tocar: la canción en línea que
suena se guarda entera en memoria a propósito (saltar atrás sin bajarla otra vez y aguantar cortes de red).
