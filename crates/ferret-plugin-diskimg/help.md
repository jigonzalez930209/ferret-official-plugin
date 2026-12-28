# Disk Images

Look inside the image of a disk, and take its files out, without mounting it and without being an administrator.

## What you see

- **How large the disk is**, and how much of that the file takes.
- **Whether computers can start with it**: new ones (UEFI) or old ones (BIOS).
- **Its partitions**, their systems and what is in the first folder of each one.
- Of a Windows image (`.wim`), which versions of Windows it installs.

## Taking the files out

Right-click the image and choose **Take Files Out of the Image**. They go to a new folder next to it, with one folder for each partition. The image is never changed.

## Good to know

- Discs (`.iso`), cards and sticks (`.img`) and the disks of virtual machines: `.vhd` and `.vhdx` (Hyper-V), `.qcow2` (QEMU) and `.vmdk` (VMware, VirtualBox).
- It takes files out of ISO 9660, UDF, FAT, NTFS and ext2, ext3 and ext4. It names other systems, but does not read them.
- Links are left out, and so are the parts that are encrypted.
- Close the virtual machine first: while it is on, its disk is half written.
- A disk that only has what changed from another one (a snapshot) cannot be read alone.
