#!/usr/bin/env bash
# Makes the images of disks again, in the folder given: disks.sh <folder>
#
# It needs mtools, dosfstools, e2fsprogs, ntfs-3g, genisoimage, qemu-utils, wimtools and fdisk,
# and no administrator. In a container:
#   docker run --rm -v "$PWD:/to" <image with them> bash /to/disks.sh /to
set -euo pipefail
out=$(cd "$1" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
mkdir -p "files/Carpeta ñ/dentro"
printf 'The kiwi is green\n' >files/kiwi.txt
printf 'melon' >"files/Carpeta ñ/dentro/Un nombre bastante largo para un archivo.txt"
# Something with every byte that does not get smaller.
python3 -c 'import random; random.seed(7); open("files/large.bin","wb").write(random.randbytes(30_000))'

# A floppy disk.
truncate -s 1440K floppy
mkfs.vfat -n KIWI floppy >/dev/null
export MTOOLS_SKIP_CHECK=1
LC_ALL=C.UTF-8 mcopy -i floppy -s files/* ::
cp floppy "$out/sample.img"

# A disc with ISO 9660, Joliet, Rock Ridge and UDF, that old and new computers start with.
ln -s kiwi.txt files/link
printf 'boot' >files/boot.bin
genisoimage -quiet -V KIWI -J -r -udf -b boot.bin -no-emul-boot -boot-load-size 4 \
    -eltorito-alt-boot -e kiwi.txt -no-emul-boot -input-charset utf-8 -o "$out/sample.iso" files
genisoimage -quiet -V KIWI -J -r -input-charset utf-8 -o "$out/plain.iso" files

# A disk with three parts: FAT, ext4 and NTFS.
truncate -s 1M fat && truncate -s 2M ext && truncate -s 2M nt
mkfs.vfat -n START fat >/dev/null
LC_ALL=C.UTF-8 mcopy -i fat files/kiwi.txt ::
mke2fs -q -t ext4 -L ROOT -d files ext
mkntfs -q -F -Q -L DATA -s 512 -p 0 -H 0 -S 0 nt 2>/dev/null
ntfscp -q nt files/kiwi.txt kiwi.txt
ntfscp -q nt files/large.bin "largo ñ.bin"
truncate -s 8M disk
sfdisk -q disk <<'T'
label: gpt
start=2048, size=2048, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"
start=4096, size=4096, type=L, name="linux"
start=8192, size=4096, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name="datos"
T
dd if=fat of=disk bs=1M seek=1 conv=notrunc status=none
dd if=ext of=disk bs=1M seek=2 conv=notrunc status=none
dd if=nt of=disk bs=1M seek=4 conv=notrunc status=none
qemu-img convert -f raw -O qcow2 -c disk "$out/sample.qcow2"
qemu-img convert -f raw -O qcow2 -o cluster_size=4k disk "$out/plain.qcow2"
qemu-img convert -f raw -O vpc -o subformat=dynamic,force_size=on disk "$out/sample.vhd"
qemu-img convert -f raw -O vpc -o subformat=fixed,force_size=on floppy "$out/fixed.vhd"
qemu-img convert -f raw -O vhdx -o block_size=1M disk "$out/sample.vhdx"
qemu-img convert -f raw -O vmdk -o subformat=streamOptimized disk "$out/sample.vmdk"
qemu-img convert -f raw -O vmdk disk "$out/plain.vmdk"
qemu-img create -q -f qcow2 -b "$out/sample.qcow2" -F qcow2 "$out/changes.qcow2"
qemu-img rebase -q -u -f qcow2 -b sample.qcow2 -F qcow2 "$out/changes.qcow2"

wimcapture files "$out/sample.wim" "Kiwi 11" "The green one" --no-acls >/dev/null
