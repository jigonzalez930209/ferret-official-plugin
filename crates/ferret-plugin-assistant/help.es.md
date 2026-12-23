# Asistente de IA local

Resume documentos, responde preguntas sobre ellos y propone nombres y carpetas, con un modelo de lenguaje que funciona en este ordenador. Tus documentos no se envían a nadie.

## Primeros pasos

1. Instala [Ollama](https://ollama.com/download), que es gratuito.
2. En una terminal, descarga un modelo: `ollama pull qwen3:8b`, o `ollama pull qwen3:4b` para un ordenador con menos memoria. Un modelo ocupa varios gigabytes.
3. Haz clic derecho en un documento y elige **Resumir**.

Si ya usas LM Studio o llama.cpp, pon en marcha su servidor local y el plugin lo encuentra.

## Qué ves

- **Resumir**: qué es el documento, y sus puntos principales.
- **Preguntar sobre él…**: escribe una pregunta, y busca la respuesta en el documento.
- **Proponer nombres**: un nombre para cada archivo, según lo que dice. Útil para `scan0001.pdf`.
- **Proponer cómo organizarla**, en una carpeta: subcarpetas para sus archivos sueltos, según sus nombres.
- **Otro modelo**, si tienes varios.

## Nada cambia sin tu sí

Los nombres y las carpetas son una propuesta. Ferret muestra la lista, quitas la marca de lo que no te guste, y solo cambia cuando pulsas **Hacer los cambios**. <kbd>Ctrl</kbd>+<kbd>Z</kbd> lo deshace.

## Conviene saber

- **Se puede equivocar**, y decirlo muy seguro. Comprueba en el documento lo que importe. Los modelos más grandes se equivocan menos.
- Lee texto, Word, LibreOffice, PowerPoint, Excel, PDF y páginas web. No ve imágenes ni escaneos: léelos antes con **Texto en imágenes**.
- Un documento largo se lee por partes y tarda más. De uno larguísimo, solo se lee el principio.
- La primera vez es más lenta: hay que poner el modelo en la memoria.
- Pide permiso para usar la red porque así se llega al modelo, pero solo habla con este ordenador (127.0.0.1). No usa los modelos en la nube de Ollama.
