# Microscope Images

See the images of a microscope without opening its program.

## What you see

- **Atomic force microscopes** of Bruker, Veeco and Digital Instruments: numbered files (`.000` to `.999`) and `.spm`. Height, phase and every other channel, with their units, the size of the scan and the roughness.
- **Confocal and fluorescence**: OME-TIFF, ImageJ and the `.lsm` and `.czi` of Zeiss. The channels put together in their colors and each one by itself, the heights and the moments.
- **Astronomy**: `.fits` and `.fts`. Their pictures, with what is faint brightened, the object, telescope, filter and date, and the columns of their tables.
- **Any other `.tif`**: 16 and 32 bits, real numbers and files with many images.

## Good to know

- Dark images are made brighter so that they can be seen. A photo of 8 bits keeps its colors.
- In a height image, the tilt of the sample and the jumps between lines are taken away. The scale is the one chosen in the microscope; when it leaves out most of the sample, a wider one is used.
- The roughness is that of the whole image shown, particles included.
- Of a file with many images, 24 are shown, from all along the file.
- Force curves and the files of other makers (`.lif`, `.nd2`) cannot be shown yet. Of a `.czi`, the pictures without compression, with zstd and in JPEG XR are read. Compressed FITS pictures cannot be shown yet. With several scenes, each one is shown, with the details of the first.
- Your files are only read, never changed.
