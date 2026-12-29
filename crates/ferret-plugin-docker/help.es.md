# Docker

Los servicios de un proyecto de Docker Compose, sin abrir una terminal.

## Primeros pasos

1. Abre la carpeta del proyecto, la que tiene `compose.yml` o `docker-compose.yml`.
2. Haz clic derecho en un sitio vacío y elige **Docker: servicios**. También está en la barra de herramientas y en el menú del archivo.

## Qué ves

Cada servicio con su estado, la dirección para abrirlo desde este equipo y su imagen.

| Marca | Significado |
|---|---|
| ● | En marcha |
| … | Iniciando, reiniciándose o en pausa |
| × | Ha fallado, o está en marcha pero dice que no está bien |
| ○ | Detenido, o nunca iniciado |

Los botones **inician**, **detienen** y **reinician** todo el proyecto, y **Registros** muestra las últimas líneas de todos sus servicios. **Cuánto consumen** dice el procesador, la memoria, la red y el disco de cada uno en ese momento.

Si hay varios servicios, debajo sale cada uno con su botón **Solo este**, para iniciarlo, detenerlo, reiniciarlo o leer lo que escribe sin tocar los demás.

## En Mi PC

La tarjeta **Docker** dice qué proyectos tienen algo en marcha, en cualquier carpeta, y cuántos de sus servicios: `●` todos, `…` solo algunos, `×` alguno no está bien. Se actualiza cada minuto.

## Conviene saber

- Necesita Docker con Compose, y que tu usuario pueda usarlo. Si no, el plugin te dice qué hacer.
- **Si no tienes Docker pero sí Podman**, usa Podman, con `podman-compose` o Docker Compose. En Linux, pon en marcha su servicio una vez: `systemctl --user enable --now podman.socket`.
- **Iniciar** descarga las imágenes que falten, y puede tardar minutos. Ejecuta lo que diga el proyecto: inicia solo los de confianza.
- **Detener** no borra nada: los contenedores y sus datos siguen ahí.
