# Subtítulos y transcripción

Escribe lo que se dice en un vídeo o en una grabación. Escucha en este ordenador: tus archivos no se envían a ningún sitio.

## Primeros pasos

1. Necesita **FFmpeg**, un programa gratuito. Si falta, el plugin te dice cómo instalarlo.
2. Haz clic derecho en un vídeo o una grabación y elige **Crear subtítulos**, **Escribir lo que se dice** o **Subtítulos en inglés**.
3. La primera vez, elige el modelo que escucha. Se descarga una sola vez y se queda en este ordenador.
4. Un panel muestra cuánto lleva, con un botón **Cancelar**. Puedes seguir usando Ferret.

## Qué ves

- **Crear subtítulos** guarda un `.srt` junto al vídeo, con el mismo nombre: casi todos los reproductores lo muestran solos.
- **Escribir lo que se dice** guarda un `.txt`, en párrafos.
- **Subtítulos en inglés** traduce lo que se dice, desde cualquier idioma, y guarda un `.en.srt`.
- Una ventana muestra el texto y el idioma que ha oído. **Otro modelo** lo repite con uno distinto.

## Los modelos

- **Equilibrado** (181 MB): bueno para casi todo.
- **El mejor** (547 MB): el que menos se equivoca. No traduce.
- **Rápido** (57 MB) y **El más pequeño** (31 MB): para voces claras, o un ordenador antiguo.

Son los de [whisper.cpp](https://github.com/ggml-org/whisper.cpp), descargados de Hugging Face y comprobados. Al desinstalar el plugin se borran.

## Conviene saber

- **Puede oír mal**, sobre todo nombres, números, personas que hablan a la vez y silencios largos. Léelo antes de usarlo.
- No dice quién habla.
- Una hora puede tardar desde unos minutos hasta más de una hora, según el modelo y el ordenador.
- El ordenador necesita un procesador de 2013 o posterior (con AVX2).
- No reemplaza nada: si el archivo ya existe, el nuevo lleva un número.
