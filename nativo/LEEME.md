# Echoplex nativo

Reescritura de Echoplex para Windows en Rust, con Direct2D y DirectWrite. Mismo aspecto, mismos datos y mismas funciones que la
versión en C# (que sigue en la raíz del repositorio), con mucha menos memoria y arranque más rápido.

## Piezas

Cada una es un crate suelto, con su propio `Cargo.lock`, y solo depende de las de su derecha.

| Carpeta | Qué es | Depende de |
|---|---|---|
| `datos` | Canciones, etiquetas, biblioteca, ajustes, playlists, búsqueda, letras `.lrc` | — |
| `audio` | Decodificar, WASAPI, ecualizador, sonoridad, BPM, forma de onda, MP3 | — |
| `red` | HTTP, carpetas en línea, carátulas, letras, Last.fm, ListenBrainz, Discord, actualizaciones | — |
| `movil` | Servidor Subsonic y el paquete de fuera de casa | `red` |
| `union` | Lo que junta red, móvil, audio y datos: lo que suena, en línea, Last.fm, Discord y el servidor | `datos`, `audio`, `red`, `movil` |
| `dibujos` | Vinilo, portada borrosa, barras, onda, aurora y los números de las transiciones | — |
| `escribir` | Cajas de texto: cursor, selección, deshacer, portapapeles, IME | — |
| `motor` | Lee el diseño XAML, lo coloca con las reglas de WPF y lo pinta con Direct2D | `dibujos`, `escribir` |
| `app` | La ventana: los datos que enseña el diseño y lo que hace cada botón | todas |

## Requisitos (para todas)

- **PC flojos primero**: Windows 10 x64 de cualquier edición, 2 núcleos lentos, 2-4 GB de RAM, disco mecánico, gráfica vieja o ninguna.
  Sin instalar nada: ni .NET ni Visual C++ (`+crt-static`). Nada de AVX sin comprobar antes que el procesador lo tiene.
- Lo que falte en el PC (códec, tarjeta, servicio, red, permiso) se avisa y se sigue; nunca se cierra el programa. Sin `unwrap` ni
  `expect` sobre nada que venga de fuera: disco, red, etiquetas, Windows.
- **Mismos archivos** de `%LocalAppData%\Echoplex` (o la carpeta de `ECHOPLEX_DATA`): lo que escribe una versión lo lee la otra, y lo
  que no se conozca se conserva al guardar. Escritura a un temporal y cambio de nombre, como en C#.
- Memoria: nada de cargar un archivo entero si basta un trozo; cadenas repetidas (artista, álbum, carpeta), una sola vez.
- Pocos hilos y dormidos: en reposo, 0 % de procesador. Sin sondeos si Windows puede avisar.
- Pocas dependencias, y sin motores asíncronos (tokio y parecidos).
- Comentarios en español, explicando el porqué. Nada de nombres, rutas ni canciones reales de nadie en código ni pruebas.
