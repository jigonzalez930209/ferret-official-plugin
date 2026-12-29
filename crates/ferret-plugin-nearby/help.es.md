# Dispositivos cercanos

Envía archivos a un móvil o a otro ordenador de la misma red, y los recibe, sin cables y sin internet.

## Primeros pasos

Con un móvil que no tiene nada instalado:

1. Haz clic derecho en los archivos que quieras llevarte, o en un espacio vacío, y elige **Recibir o compartir con un código QR…**
2. Si lo pide, pulsa **Activar «Recibir archivos»**. Si Ferret dice que el cortafuegos no deja entrar a los demás, pulsa **Dejarlos entrar**.
3. Lee el código con la cámara del móvil.

En él se abre una página para llevarte esos archivos, y para enviar fotos o archivos a este ordenador.

## Con LocalSend

[LocalSend](https://localsend.org) es gratuito, para Android, iPhone, Windows, macOS y Linux. Va cifrado.

- **Para enviar**: abre LocalSend en el otro dispositivo, haz clic derecho en los archivos en Ferret y elige **Enviar a un dispositivo cercano…** Pulsa **Enviar** junto al dispositivo, y acepta en el otro.
- **Para recibir**: activa **Recibir archivos**, en **Ajustes › Complementos** o escribiendo su nombre en la paleta de comandos. Este ordenador aparece en el LocalSend de los demás.

## Al recibir

- **Te pregunta cada vez**: quién es, qué envía y cuánto ocupa. No se guarda nada hasta que aceptas.
- Los archivos van a **Descargas**. Ninguno se reemplaza: un nombre repetido lleva un número.
- Mientras llegan ves cuánto falta, con un botón para cancelar. Al terminar, otro te lleva a ellos.
- Está apagado hasta que lo activas. Mientras está activo se ve en la barra de abajo, con un botón para pararlo.

## Si no entra nada

- **El cortafuegos** es la causa habitual: este ordenador puede enviar, pero no le llega nada. Ferret 0.40 lo avisa y ofrece abrirlo. A mano, deja entrar el puerto 53317, TCP y UDP, desde tu propia red. Con `ufw`: `sudo ufw allow from 192.168.0.0/16 to any port 53317`
- **Ver lo que ha pasado**, en la ventana del código, dice quién ha llegado a este ordenador y por qué falló algo.
- Si LocalSend también está abierto en este ordenador, tiene él el puerto habitual. Ciérralo.
- Acepta mientras el móvil sigue esperando, con la pantalla encendida.

## Si no aparece ningún dispositivo

- LocalSend tiene que estar abierto y en pantalla: los móviles duermen lo que está en segundo plano.
- Algunas redes de invitados o de oficina no dejan que los dispositivos se vean entre sí.
- **Por su dirección…** es para uno que no aparece. LocalSend muestra su dirección con el botón (i).
- **Enviar con su PIN**, si el otro dispositivo pide uno.

## Conviene saber

- La página del código QR va **sin cifrar**, porque los navegadores no se fían de un ordenador de casa. Solo puede abrirla quien tenga el código, durante una hora o hasta que hagas otro para otros archivos. En una red ajena, usa LocalSend.
- Con LocalSend, lo que envías va solo al dispositivo que elegiste: si otro ocupa su dirección, no se envía nada.
- Los demás ven el nombre de este ordenador.
- Las carpetas van con lo que tienen dentro. Los enlaces no se envían.
- Para recibir hace falta Ferret 0.33 o más nuevo. Para ver el dibujo del código, el 0.35; antes, te da la dirección para escribirla.
