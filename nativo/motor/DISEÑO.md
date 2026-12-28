# Motor de la interfaz

El diseño sigue siendo el de `*.xaml` de la raíz: el motor lo lee y lo coloca con las reglas de WPF. Así el aspecto no se copia a ojo, y
se comprueba píxel a píxel pintando el mismo XAML con los mismos datos en WPF y aquí.

Solo se implementa lo que Echoplex usa: unas 60 piezas (paneles, `Border`, `TextBlock`, botones, `Slider`, `ScrollViewer`, listas…),
estilos, plantillas, disparadores, animaciones, `Binding` con 8 convertidores y `StaticResource`/`DynamicResource`.

| Fichero | Qué hace |
|---|---|
| `xaml.rs`, `valor.rs` | El archivo → nodos con las extensiones `{…}` ya partidas; valores y su lectura desde texto |
| `arbol.rs` | Elementos en una lista con ids. Estilos, plantillas, disparadores y enlaces. `trait Modelo`: al cambiar algo, solo se tocan los elementos enlazados a eso |
| `base.xaml` | Lo que WPF trae de serie y el diseño no pone (plantillas de `TextBox`, separador de menú…) |
| `rapido.rs` | Tablas con una mezcla barata: las claves son números propios, no hace falta una segura |
| `medir.rs` | Medir y colocar, como WPF. Solo la rama que cambia |
| `listas.rs` | Listas y rejillas: solo existen las filas que se ven, y se reaprovechan al bajar |
| `fotos.rs` | Imágenes: se decodifican en otros hilos al tamaño al que se ven, primero las últimas pedidas |
| `pintar.rs`, `trazo.rs`, `efectos.rs` | Direct2D: solo el trozo que cambia; formas; giros, sombras (guardadas por forma) y desenfoques |
| `propios.rs` | Vinilo, portada borrosa, barras, onda y aurora (de `dibujos`), cada uno a su ritmo |
| `luces.rs` | La zona de la aurora ya pintada, para no repetirla en cada paso |
| `anima.rs` | Guiones: qué se mueve, de dónde a dónde, cuánto y con qué curva. Los del diseño y los del programa |
| `gestos.rs` | Las animaciones que lanza el programa: cambio de página, destello, tarjetas, saludo, volteo, Ajustes |
| `entrada.rs` | Ratón, teclado, foco, arrastres, desplazar, escribir (cajas de `escribir`, con IME) |
| `globos.rs` | Menús, ayudas y `Popup`, cada uno en su ventanita; se crea al abrir y se suelta al cerrar |
| `ventana.rs` | La ventana, la tarjeta y el bucle. En reposo, el hilo está parado |

Un valor sale de, por este orden: animado, puesto por el programa, disparador de la plantilla, local, disparador del estilo, disparador de la
propia plantilla, estilo, `base.xaml`, heredado.

## Reglas de WPF que no están en su documentación

- El redondeo a píxel es relativo al padre, con los medios al par. Las columnas de `Grid` también se redondean.
- Lo que ocupa varias columnas y una es `*` no ensancha las `Auto` (si el ancho es finito).
- Lo que no cabe en su sitio se recorta. `Path` con `Uniform` se encaja sin escalar el grosor de la línea.
- Un `Run` vacío no ocupa, pero da el alto de línea de su letra.
- Un `Separator` dentro de un menú usa `MenuItem.SeparatorStyleKey`, no el estilo del tema.
- El radio de un desenfoque o una sombra son tres desviaciones de Direct2D. Un efecto cuenta píxeles de la imagen, no sus ppp.
- Texto: ClearType con gamma 2,1 y contraste 0,9, `NATURAL_SYMMETRIC`.
- El fondo de un `Border` se encaja en lo de dentro del borde: importa con imágenes y degradados.
- `LineHeight`: por defecto el hueco de más va debajo y el alto nunca baja del natural; con `BlockLineHeight`, el alto justo y la línea base
  en proporción.
- Una `OpacityMask` sin su imagen no deja ver nada.
- Tiempos: ayuda a 1000 ms (100 entre dos seguidas), submenú a 400, aparecer 150, botón que repite a 500 y luego cada 33.

## Animaciones sin gastar

Lo que se mueve entero y borroso (una página que entra) se pinta una vez aparte y luego solo se desenfoca y se mueve, a la mitad o la cuarta
parte de resolución según el radio; la opacidad va en el mismo paso, sin capa. La página que se va es una foto a mitad de resolución.
Nunca se pinta más deprisa que la pantalla, y lo muy lento (el sol del saludo) va a 10 por segundo.

La aurora se mueve detrás de casi toda la ventana. Con tarjeta, y tras 3 pasos en los que solo se ha movido ella, su zona se guarda pintada
una vez sin luces y otra con cada luz lisa por todas partes; cada paso combina esas imágenes con la forma de cada luz. Sale lo mismo que
pintándolo todo (como mucho 2 niveles de 255), también con ClearType. Lo que cambia se pinta encima como siempre y, si se queda quieto
0,7 s, vuelve a las imágenes; si cambia más del 15 % de la zona, se sueltan. Las imágenes empiezan en la esquina de la ventana: con otro
origen, alguna letra cae en el píxel de al lado.

Cada elemento recuerda lo que ocupa con todo lo de dentro (`abarca`), así que al pintar un trozo se saltan las ramas que no lo tocan. Lo
borroso, pequeño y quieto por dentro (el halo del sol) se emborrona una vez, aunque él gire.

Lo que se repite a menos de 60 por segundo (barras, luces, sol) va a la vez, en múltiplos de un treintavo de segundo (`anima::compas`): con
un reloj cada uno, la ventana se pintaba una vez por cada uno. `Arbol::delante` es la vista completa: mientras se ve, lo que se mueve sin fin
detrás se para y luego sigue desde ahí, y si es opaca no se pinta lo que tapa.

`Clip` es aquí solo un número: el radio de las esquinas a las que se recorta (en C# lo pone el código al cambiar de tamaño). Lo usa la tarjeta
de lo que suena; todo lo de dentro menos lo último se guarda ya pintado mientras no cambie, porque el vinilo gira encima.

| Ventana de 2560×1393, 8 segundos | Antes | Ahora |
|---|---|---|
| Inicio, sin sonar | ~475 ms de procesador | 141 ms |
| Una carpeta, sonando | 453 ms | 141 ms |
| Inicio, sonando, con el vinilo girando en su tarjeta | 828 ms | 453 ms |
| Vista completa, sonando | 594 ms | 156 ms |

PC flojos: tarjeta → nivel 9_1 → WARP (procesador). Sin tarjeta, la aurora casi parada y sin desenfoques en vivo. Si la tarjeta
desaparece, se crea todo otra vez. Escondida se suelta todo lo gráfico. Las imágenes, decodificadas al tamaño al que se ven.

Medido con un prototipo, ventana de 2560×1400 con 32 portadas (memoria propia): con tarjeta 64 MB y ~150 fps bajando; nivel 9_1, 63 MB y
~106 fps; sin tarjeta, 16 MB y 47 fps. Escondida, 25 MB (3 sin tarjeta). La misma vista en WPF, 385 MB.

## Estado

Comparado con WPF (mismo XAML y mismos datos): la ventana principal a cuatro tamaños (226-230 piezas), las 13 plantillas de página, Ajustes, el
mini reproductor, el diálogo, la lista inteligente y el panel de volumen. Todo queda en el mismo sitio, salvo el orden en que se cuentan
algunas piezas y 6 rejillas de la lista inteligente con otro alto y el texto en su sitio.

| Ventana principal, 1440×900, compilación final | Tarjeta | Procesador |
|---|---|---|
| Abrir | 505 ms | 94 ms |
| Pasar el ratón | 0,5 ms | 1,2 ms |
| Cambiar de tamaño | 2,2 ms | 5,1 ms |
| Recalcular y pintar todo | 1,5 ms | 5,4 ms |
| Memoria privada al abrir | 64 MB | 17 MB |
| Escondida, tras usarla | 39-45 MB | 22-24 MB |

| Animación, 1200×760 | Tarjeta | Procesador |
|---|---|---|
| Cambiar de página | 158-162 fps | 29-80 fps |
| Entrada de tarjetas | 161 fps | 79-96 fps |
| Destello de la portada | 162-166 fps | 110-139 fps |
| Ajustes, saludo, desplazamiento suave | 144-163 fps | 102-159 fps |

Pintar solo lo que cambia da los mismos píxeles que pintarlo todo.

Falta: accesibilidad (UI Automation), arrastrar y soltar, `SizeChanged`/`Loaded`/`IsVisibleChanged` y montar la aplicación (`app`). Un texto
con letra normal tras un `Run` más grueso sale 2 px más ancho que en WPF, que ahí pierde el kerning.
