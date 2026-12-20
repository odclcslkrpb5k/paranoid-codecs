/* The PNG conformance reference (crates/png/tests/conformance.rs): decodes the PNG on standard
 * input with libpng as paranoid-png promises to, with png_set_expand (palettes to RGB, grey of
 * fewer than 8 bits to 8, tRNS to alpha) and png_set_strip_16 (16-bit samples to their high
 * byte), and writes "width height channels\n" then the samples, row by row.
 *
 * Exit status 0 on success, 2 when libpng reports an error. Test code: it runs in the build
 * container, compiled by the test, on images the tests write and on committed fixtures only. */
#include <png.h>
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>

int main(void) {
  png_structp png = png_create_read_struct(PNG_LIBPNG_VER_STRING, NULL, NULL, NULL);
  png_infop info = png ? png_create_info_struct(png) : NULL;
  if (!info) return 3;
  /* Volatile: changed between setjmp and a longjmp back to it. */
  png_bytep *volatile rows = NULL;
  png_bytep volatile data = NULL;
  if (setjmp(png_jmpbuf(png))) {
    free(rows);
    free(data);
    png_destroy_read_struct(&png, &info, NULL);
    return 2;
  }
  png_init_io(png, stdin);
  png_read_info(png, info);
  png_set_expand(png);
  png_set_strip_16(png);
  png_set_interlace_handling(png);
  png_read_update_info(png, info);
  png_uint_32 width = png_get_image_width(png, info);
  png_uint_32 height = png_get_image_height(png, info);
  int channels = png_get_channels(png, info);
  size_t stride = png_get_rowbytes(png, info);
  data = calloc(height, stride);
  rows = calloc(height, sizeof *rows);
  if (!data || !rows) return 3;
  for (png_uint_32 y = 0; y < height; y++) rows[y] = data + (size_t)y * stride;
  png_read_image(png, rows);
  png_read_end(png, NULL);
  printf("%u %u %d\n", (unsigned)width, (unsigned)height, channels);
  fwrite(data, stride, height, stdout);
  free(rows);
  free(data);
  png_destroy_read_struct(&png, &info, NULL);
  return fflush(stdout) == 0 ? 0 : 3;
}
