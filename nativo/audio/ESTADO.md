# Estado del port del motor de audio

- [x] Decodificar: Media Foundation cargado a mano (en Windows N avisa y sigue), FLAC/MP3 con symphonia, WAV propio, orígenes con corte
- [x] Ecualizador, sonoridad y normalización, BPM, forma de onda, codificador MP3: idénticos bit a bit a la versión en C#
- [x] Salida WASAPI (`dispositivo.rs`), anillo sin cerrojos (`nucleo.rs`), hilos lector y de audio (`salida.rs`)
- [x] Reproductor (`reproductor.rs`) y controles multimedia (`controles.rs`)

| Qué | Cómo se comprueba |
|---|---|
| Contra el C# | `cargo run --release --example comprobar -- <banco>\sonidos <banco>\oro-audio\salida [windows\|sin-windows]` |
| Reproductor con tarjeta simulada | `cargo test --release` |
| Tarjeta de verdad, sin que se oiga | `cargo run --release --example sonar -- <banco>\sonidos 20` (0: solo la exclusiva) |

Falta: el remuestreador de `SubsonicTranscode` (lo necesitará `movil`; no estaba en el encargo).

El programa final tiene que copiar de aquí `.cargo/config.toml` y los `[profile.release]` de `Cargo.toml`.
