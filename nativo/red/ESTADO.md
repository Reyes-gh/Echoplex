# Estado de `red`

Todo lo pedido está portado, sin avisos, y las 35 pruebas pasan.

- Pruebas: `src/pruebas` (servidor y tubería de Discord falsos). `src/pruebas/oro.json` sale del C#: se regenera con
  `<banco>\oro-red\regenerar.sh` (los casos, en `oro\casos.py`).
- Fuera de este crate: Subsonic y TailscaleNode (usarán `httplite`); OneDriveService (anclar y liberar archivos del disco).
- Al unir con `datos`: `Song`, `OnlineSource` y `Accounts` son los tipos mínimos de aquí.
- Al publicar: el actualizador de las versiones .NET exige un `Echoplex.dll` con su versión dentro del zip. La primera versión
  nativa tiene que llevar uno, o no se instalará sola.
