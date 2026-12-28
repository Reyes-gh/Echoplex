# union_echoplex

Une `datos`, `audio`, `red` y `movil` en una biblioteca sin ventana. La app crea una `Casa`, le da órdenes y recibe `Aviso`s.

## Uso

```rust
let casa = Casa::abrir(Opciones::nuevas((2, 1, 0)), move |aviso| { /* apuntar qué ha cambiado y despertar a la ventana */ })?;
casa.sonar("folder:::todo", None);               // también playlist:, album:, artist:, genre:, favorites, history, recent
casa.reproductor().siguiente();                  // órdenes sueltas al reproductor
casa.cambiar_ajustes(|a| a.volume = 0.5);        // guarda y aplica lo que cambie
let b = casa.biblioteca();                       // una foto: pintar con ella y soltarla
casa.cambiar_usuario(|u, _| u.crear_playlist("Nueva", [], None));
casa.cerrar();                                   // o soltarla: guarda y para todo
```

- Ninguna orden espera al disco ni a la red. Las que sí (`letra`, `portada`, `imagen`, `subir_caratulas`, `direccion_fuera`) son para un hilo de fondo: `casa.nucleo()` da un `Arc` para llevárselo. No guardar ese `Arc` ni el del reproductor después de cerrar.
- Los avisos llegan desde otros hilos: el cierre no debe bloquear ni llamar a `cerrar`.
- Volumen, aleatorio, etc.: por `cambiar_ajustes` o por el reproductor, pero siempre por el mismo sitio. Al cerrar se guarda lo que tenga el reproductor.
- Las canciones son números (`u32`) que valen hasta el siguiente `Aviso::Biblioteca`, que trae la tabla de cambios. Los `Id` del reproductor llevan dentro de qué biblioteca son: `nucleo.cancion_de(id)`.
- El `Cargo.toml` y `.cargo/config.toml` de la app tienen que llevar los mismos perfiles que este.

## Dónde está cada cosa

| Archivo | Qué |
|---|---|
| `casa.rs` | Abrir, cerrar, ajustes, sonar, reescanear, carpetas en línea, Tailscale |
| `nucleo.rs` | Lo compartido: biblioteca, etiquetas, guardar |
| `musica.rs` | Lo que pide y cuenta el reproductor: volumen, escuchas, Discord, listas |
| `linea.rs` | Carpetas en línea para los datos y el reproductor |
| `tempo.rs` | BPM de Deezer y calculado (`bpm-local.json`) |
| `cuentas.rs` | Last.fm y ListenBrainz |
| `movil.rs`, `portadas.rs`, `imagenes.rs` | El servidor del móvil, sus carátulas y mosaicos |
| `remuestreo.rs` | Remuestreador de Windows para el MP3 |

## Hilos

En reposo no hay ninguno propio: solo el del reproductor y los de `red` y `movil` que estén encendidos. Guardar (45 s después del primer cambio), leer etiquetas, calcular BPM y reescanear usan hilos que se van al acabar.

## Falta

- Vigilar las carpetas (FileSystemWatcher): la app, o esto, tiene que llamar a `reescanear`.
- La forma de onda del reproductor (`audio::onda`) y las actualizaciones (`red::UpdateService`): no están unidas.
- El paquete fuera de casa anticuado no se renueva solo al abrir.

## Pruebas

`cargo test`: usa una biblioteca inventada y servicios falsos en 127.0.0.1. `examples/reposo.rs` mide el reposo y `examples/remuestrear.rs` saca el PCM para compararlo con el C# (`<banco>\oro-union`). `reposo` no arranca sin `ECHOPLEX_DATA` y su `settings.json`.
