# Git

La historia de tu proyecto, sus ramas y lo que has cambiado, sin la terminal.

## Primeros pasos

1. Abre una carpeta que esté en un repositorio. Cada archivo muestra su **estado** junto al nombre.
2. Haz clic derecho en el espacio vacío y elige **Git: ramas e historial** para ver el grafo.
3. La primera vez que cambie algo, Ferret pide permiso. Basta con responder una vez.

## Qué significan las letras

| Marca | Significado |
|---|---|
| `M` | Modificado: lo has cambiado |
| `A` | Añadido: listo para el próximo commit |
| `U` | Nuevo: Git todavía no lo sigue |
| `R` | Renombrado |
| `!` | Conflicto: dos cambios chocan y tienes que elegir |
| Un punto en una carpeta | Algo de dentro ha cambiado |

## Guardar tu trabajo

1. Selecciona los archivos y elige **Git: preparar**.
2. En el espacio vacío, elige **Confirmar (commit)…** y escribe qué has hecho. Para confirmar solo algunos archivos, selecciónalos y elige **Git: confirmar solo esto…**
3. **Enviar (push)** lo manda al servidor. **Traer (pull)** trae lo que hicieron los demás.

## El grafo

- Cada rama conserva su **carril y su color**.
- Haz **clic** en un commit para ver sus archivos, y **clic derecho** para lo que puedes hacer con él.
- Haz **doble clic** en el nombre de una rama para cambiar a ella.
- **Clic derecho en el nombre de una rama** y **Comparar** para ver qué tiene que no tengas en la actual.
- La búsqueda encuentra commits por su texto.

## Preguntar por un archivo

Haz clic derecho en un archivo para **Git: ver cambios**, **Git: historial** y **Git: quién cambió cada línea**.

## Si algo va mal

- **Tienes cambios y no puedes cambiar de rama**: haz un commit, o usa **Guardar cambios aparte** y después **Recuperar lo guardado**. Si has guardado varias cosas, **Elegir qué recuperar** las enseña con sus archivos.
- **Una fusión tiene conflictos**: elige **Resolver los conflictos** sobre el grafo. Cada archivo marcado con `!` muestra lo que cambió cada lado, y te quedas con uno, o lo abres, lo corriges y eliges **Ya lo he corregido**. Cuando no quede ninguno, **Terminar** hace el commit. **Abortar** lo deja como estaba antes.
- **No puede iniciar sesión**: nunca pide contraseñas. Usa una clave SSH en el agente, o el gestor de credenciales de Git.

## Tu trabajo está seguro

- No hay envío forzado, y nada descarta commits. Solo se pueden borrar ramas ya fusionadas.
- Un repositorio puede indicar programas propios que se ejecutan. Antes de cambiarlo, los muestra y pregunta si **confías** en él.
- Necesita Git 2.31 o posterior, y Ferret 0.24 o posterior para el grafo y las acciones.
