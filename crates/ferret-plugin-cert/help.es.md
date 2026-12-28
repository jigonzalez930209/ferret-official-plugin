# Certificados

Selecciona un certificado o una clave pública y mira de quién es y si todavía vale, sin escribir ningún comando.

## Qué ves

- **Para quién es** y **quién lo firmó**.
- **Desde cuándo y hasta cuándo** es válido. Si le quedan menos de 30 días, te avisa.
- **Para qué sirve**, y si su clave ya es demasiado débil.
- Su **huella**, para compararla con la que te dieron.

Un archivo con varios certificados, como una cadena, muestra cada uno: los 20 primeros.

## Qué abre

| Archivo | Qué es |
|---|---|
| `.pem`, `.crt`, `.cer`, `.der` | Certificados |
| `.csr` | Lo que se envía para pedir uno |
| `.crl` | Una lista de los que ya no valen |
| `.p12`, `.pfx` | Un certificado con su clave. Si tiene contraseña, haz clic derecho y elige **Abrir con su contraseña…** |
| `.pub` | Claves públicas de SSH |
| `.asc`, `.gpg`, `.pgp` | Claves públicas de OpenPGP |

## Conviene saber

- **Las claves privadas no se muestran nunca**, aunque el archivo tenga una.
- Solo lee el archivo. No comprueba en internet si un certificado fue anulado.
- `.pem` y `.der` guardan lo mismo de dos formas, como texto y como bytes. Sirven los dos.
