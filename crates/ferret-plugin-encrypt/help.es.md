# Cifrar con contraseña

Guarda archivos y carpetas bajo una contraseña, para enviarlos o tenerlos en cualquier sitio.

## Primeros pasos

1. Selecciona un archivo, una carpeta o varias cosas.
2. Haz clic derecho y elige **Cifrar con contraseña…**
3. Escribe una contraseña de 8 caracteres o más. Mejor varias palabras seguidas, que además se recuerdan bien.

Al lado aparece un archivo nuevo que termina en `.age`. Para abrirlo, haz clic derecho en él y elige **Abrir con su contraseña…**

## Verlo sin abrirlo

**Ver qué hay dentro…** pide la contraseña y muestra la lista de archivos, sin guardar nada.

## Para alguien, sin decirle una contraseña

1. Pídele su **clave pública**: empieza por `age1` o `ssh-ed25519`. Mucha gente tiene una en `.ssh/id_ed25519.pub`.
2. Haz clic derecho en el archivo, elige **Cifrar para alguien…** y pégala. Añade también la tuya, con una coma, si quieres poder abrirlo.

Solo lo abre quien tiene la clave privada, con **Abrir con mi clave…**

## Conviene saber

- **Si olvidas la contraseña, nadie puede abrir el archivo.** Ni Ferret ni nadie la guarda.
- **El original sigue ahí, sin contraseña.** Bórralo tú si no lo quieres, después de comprobar que el nuevo se abre.
- Una carpeta, o varias cosas, van juntas en un ZIP. Los enlaces que contengan no se incluyen.
- La contraseña se ve mientras la escribes.
- Es el formato abierto [age](https://age-encryption.org): quien reciba el archivo puede abrirlo con otros programas, sin Ferret.
- El nombre del archivo no se oculta, solo lo que hay dentro.
