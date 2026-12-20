/* The GIF conformance reference (crates/gif/tests/conformance.rs): reads the GIF on standard input
 * with giflib's DGifSlurp (which de-interlaces) and writes, for each image, a line
 *   "image LEFT TOP WIDTH HEIGHT INTERLACED COLOURS TRANSPARENT DELAY DISPOSAL\n"
 * (COLOURS the entries of the palette it uses, local or global, 0 for none; TRANSPARENT -1 for
 * none), then the palette's bytes, then its WIDTH * HEIGHT indices; and first a line
 *   "screen WIDTH HEIGHT BACKGROUND IMAGES LOOPS\n" (LOOPS -1 without a NETSCAPE2.0 block).
 *
 * Exit status 0 on success, 2 when giflib reports an error. Test code: it runs in the build
 * container, compiled by the test, on images the tests write only. */
#include <gif_lib.h>
#include <stdio.h>
#include <string.h>

static int loops(const ExtensionBlock *blocks, int count) {
  for (int i = 0; i + 1 < count; i++) {
    const ExtensionBlock *b = &blocks[i];
    if (b->Function == APPLICATION_EXT_FUNC_CODE && b->ByteCount == 11 &&
        (memcmp(b->Bytes, "NETSCAPE2.0", 11) == 0 || memcmp(b->Bytes, "ANIMEXTS1.0", 11) == 0)) {
      const ExtensionBlock *d = &blocks[i + 1];
      if (d->ByteCount == 3 && d->Bytes[0] == 1) return d->Bytes[1] | (d->Bytes[2] << 8);
    }
  }
  return -1;
}

int main(void) {
  int error = 0;
  GifFileType *gif = DGifOpenFileHandle(0, &error);
  if (!gif) return 2;
  if (DGifSlurp(gif) != GIF_OK) {
    DGifCloseFile(gif, &error);
    return 2;
  }
  int loop = gif->ImageCount > 0 ? loops(gif->SavedImages[0].ExtensionBlocks,
                                         gif->SavedImages[0].ExtensionBlockCount)
                                 : -1;
  if (loop < 0) loop = loops(gif->ExtensionBlocks, gif->ExtensionBlockCount);
  printf("screen %d %d %d %d %d\n", gif->SWidth, gif->SHeight, gif->SBackGroundColor,
         gif->ImageCount, loop);
  for (int i = 0; i < gif->ImageCount; i++) {
    SavedImage *image = &gif->SavedImages[i];
    GifImageDesc *d = &image->ImageDesc;
    ColorMapObject *map = d->ColorMap ? d->ColorMap : gif->SColorMap;
    GraphicsControlBlock gcb = {0, false, 0, NO_TRANSPARENT_COLOR};
    DGifSavedExtensionToGCB(gif, i, &gcb);
    int colours = map ? map->ColorCount : 0;
    printf("image %d %d %d %d %d %d %d %d %d\n", d->Left, d->Top, d->Width, d->Height,
           d->Interlace ? 1 : 0, colours, gcb.TransparentColor, gcb.DelayTime,
           gcb.DisposalMode);
    for (int c = 0; c < colours; c++) {
      putchar(map->Colors[c].Red);
      putchar(map->Colors[c].Green);
      putchar(map->Colors[c].Blue);
    }
    fwrite(image->RasterBits, 1, (size_t)d->Width * (size_t)d->Height, stdout);
  }
  DGifCloseFile(gif, &error);
  return fflush(stdout) == 0 ? 0 : 3;
}
