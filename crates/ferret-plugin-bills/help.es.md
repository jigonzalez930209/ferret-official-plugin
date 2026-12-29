# Facturas electrónicas

Una factura electrónica es un archivo para ordenadores. Aquí la lees como una factura, con comprobación sin conexión de su firma digital.

## Qué ves

Selecciona el archivo: quién la envía, quién la recibe, identificadores Peppol y referencias de pedido, cada concepto, los impuestos, lo que hay que pagar y si su firma digital sigue íntegra.

Si la factura va dentro de un PDF (Factur-X / ZUGFeRD), haz clic derecho y elige **Facturas electrónicas…**

## Muchas facturas y resumen fiscal

1. Selecciona todos los archivos de factura (`.xml`, `.xsig`, `.pdf`).
2. Haz clic derecho y elige **Facturas electrónicas…** para ver el **Resumen fiscal** agrupado por moneda (base neta, impuestos, retenciones, total neto descontando rectificativas y número de facturas firmadas).
3. Pulsa **Guardar como tabla de Excel** para guardar un libro con tres hojas: **Facturas**, **Líneas** y **Resumen**.

## Cuáles conoce

| Región | Formato |
|---|---|
| España | Facturae (`.xml`, `.xsig`, XAdES) |
| Europa | Peppol BIS Billing 3.0, XRechnung, UBL 2.1, CII |
| Francia, Alemania | Factur-X y ZUGFeRD, dentro de un PDF |
| Italia | FatturaPA (`.xml`) |
| Polonia | KSeF |
| México | CFDI 3.3 / 4.0 (sello y timbre SAT) |
| Colombia, Perú y otros con UBL | UBL 2.1 (incluido `AttachedDocument`) |

## Firmas digitales

- Las firmas **XMLDSig y XAdES** (RSA y ECDSA) y la huella del documento se verifican sin conexión frente al certificado X.509 incrustado: si se alteró un importe o un carácter después de firmar, Ferret avisa al instante.
- Una firma correcta dice que nada cambió desde que se firmó, no quién firmó: cualquiera puede hacer un certificado con cualquier nombre. Ferret no comprueba que el certificado sea de confianza ni si está revocado, ni el estado de la factura en Hacienda, porque el complemento no usa internet.
- **Firmada, sin comprobar** significa que la firma es de un tipo que este complemento no conoce, o que no cubre toda la factura.
- De un **CFDI** mexicano 3.3 o 4.0 se comprueba el sello del emisor, también con los complementos del SAT. De uno más antiguo, o con un complemento de terceros, solo que el sello, el timbre y el certificado van juntos.
- Cualquier otro XML que no sea una factura pasa al siguiente visor de XML.
