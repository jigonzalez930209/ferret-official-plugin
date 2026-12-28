# Imágenes de disco

Mira dentro de la imagen de un disco y saca sus archivos, sin montarla y sin ser administrador.

## Qué ves

- **El tamaño del disco** y cuánto ocupa el archivo.
- **Si sirve para arrancar equipos**: nuevos (UEFI) o antiguos (BIOS).
- **Sus particiones**, el sistema de cada una y lo que hay en su primera carpeta.
- De una imagen de Windows (`.wim`), qué versiones de Windows instala.

## Sacar los archivos

Haz clic derecho en la imagen y elige **Sacar los archivos de la imagen**. Van a una carpeta nueva junto a ella, con una carpeta para cada partición. La imagen nunca se cambia.

## Conviene saber

- Discos ópticos (`.iso`), tarjetas y memorias (`.img`) y los discos de las máquinas virtuales: `.vhd` y `.vhdx` (Hyper-V), `.qcow2` (QEMU) y `.vmdk` (VMware, VirtualBox).
- Saca archivos de ISO 9660, UDF, FAT, NTFS y ext2, ext3 y ext4. A otros sistemas les pone nombre, pero no los lee.
- Los enlaces se omiten, y también las partes cifradas.
- Cierra antes la máquina virtual: mientras está encendida, su disco está a medio escribir.
- Un disco que solo tiene lo que cambió de otro (una instantánea) no se puede leer solo.
