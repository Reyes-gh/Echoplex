# Estado de `datos`

Portado entero (Models, Services de datos y la lógica pura de los ViewModels). Sin interfaz, sin red, sin hilos propios.

## Comprobar contra el C#

Oro: `<banco>\oro` (consola C# que carga la Echoplex.dll de verdad). `comparar.sh <sueltos|mixta|opt>` compara; `oro.exe datos <salida>`
con `ECHOPLEX_DATA` rehace la salida del C#; `<banco>\etiquetas\mixta.py` rehace la biblioteca rara (1.775 canciones). Los ejemplos
no arrancan sin `ECHOPLEX_DATA` con un `settings.json`: si no, leerían la música de verdad de quien los lanza.

| Qué | Diferencias |
|---|---|
| canciones, catálogo, búsqueda, inicio y resumen, listas y M3U, salud, portadas, temas, paleta, puntos de búsqueda, formato | 0 |
| páginas | solo las dos primeras de abajo |
| letras, filtro, etiquetas | las de abajo |

## Diferencias a propósito

- «Toda tu música»: encima de cada carpeta va su camino desde la carpeta de música; el C# lo saca respecto a la carpeta desde la que se abrió el programa.
- Un álbum cuya carpeta queda fuera de la biblioteca (la carpeta de música es el propio «CD 1») se encuentra; en C# no.
- Letra con una marca de tiempo en cifras no latinas: C# falla y se queda sin letra; aquí se ignora la marca.
- Filtro en tailandés e hindi: encuentra también media sílaba (C# no), así que sale mientras se escribe.
- Etiquetas: 28 archivos de 1.177, por fallos de TagLibSharp o dañados a propósito.
- Títulos con «½»: el orden de Windows se contradice con ellos y cada algoritmo da uno distinto.
- Portada de un .ogg, .opus o .wma de 0 bytes en «Álbumes sin carátula»: aquí cuenta; en C#, TagLibSharp falla y se la salta.

## Para quien lo usa

- `Biblioteca::version()` dice cuándo rehacer catálogos y `Buscador`. Los ids de canción valen hasta la siguiente `Carga::Nueva` (`ahora` da los nuevos).
- `Cola` solo dice qué etiqueta toca leer: el hilo lo pone la app. Conviene juntar los avisos cada 400 ms.
- Los iconos los pone la app según `Clase`, `Tipo` o el nombre de la propiedad.
- Una playlist inteligente se refresca con `listas::refrescar` antes de abrirla o tocarla.

## Falta

- Bitrate, frecuencia, bits y canales del panel Detalles: el lector no los da.
- Sin comparar con el C#: `onedrive` (mantener o liberar archivos), buscar el `.lrc` en el disco, `ultima_sesion`.
- `en_linea` está probado con una nube de mentira, no con la de `red`.
