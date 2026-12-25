/* The conformance reference of paranoid-hevc: libde265, on a stream (each unit after 0 0 1) on standard input: for its first
 * picture "WIDTH HEIGHT DEPTH LAYOUT\n" (layout 0 grey, 1 4:2:0, 2 4:2:2, 3 4:4:4), then its planes, a byte a sample or two (the
 * lower first). The argument is which filters are on, of 1 (along edges) and 2 (offsets). Test code: it runs in the
 * build container, on files the tests make. */
#include <libde265/de265.h>
#include <stdio.h>
#include <stdlib.h>

int main(int argc, char **argv) {
  const int filters = argc > 1 ? atoi(argv[1]) : 3;
  size_t size = 0, room = 1 << 20;
  unsigned char *all = malloc(room);
  if (!all) return 3;
  for (size_t got; (got = fread(all + size, 1, room - size, stdin)) > 0;) {
    size += got;
    if (size == room && !(all = realloc(all, room *= 2))) return 3;
  }
  de265_decoder_context *context = de265_new_decoder();
  de265_set_parameter_bool(context, DE265_DECODER_PARAM_DISABLE_DEBLOCKING, !(filters & 1));
  de265_set_parameter_bool(context, DE265_DECODER_PARAM_DISABLE_SAO, !(filters & 2));
  if (!de265_isOK(de265_push_data(context, all, (int)size, 0, NULL))) return 2;
  if (!de265_isOK(de265_flush_data(context))) return 2;
  /* (It does not say that it is done, or go on, until the picture is taken.) */
  const struct de265_image *picture = NULL;
  for (int more = 1; more && !picture;) {
    const de265_error got = de265_decode(context, &more);
    if (!de265_isOK(got)) {
      fprintf(stderr, "%s\n", de265_get_error_text(got));
      return 2;
    }
    picture = de265_get_next_picture(context);
  }
  const de265_error warned = de265_get_warning(context);
  if (warned != DE265_OK) {
    fprintf(stderr, "%s\n", de265_get_error_text(warned));
    return 2;
  }
  if (!picture) return 2;
  const int layout = de265_get_chroma_format(picture), depth = de265_get_bits_per_pixel(picture, 0);
  printf("%d %d %d %d\n", de265_get_image_width(picture, 0), de265_get_image_height(picture, 0), depth, layout);
  for (int plane = 0; plane < (layout == de265_chroma_mono ? 1 : 3); plane++) {
    int stride;
    const unsigned char *row = de265_get_image_plane(picture, plane, &stride);
    const size_t bytes = de265_get_bits_per_pixel(picture, plane) > 8 ? 2 : 1;
    for (int i = 0; i < de265_get_image_height(picture, plane); i++, row += stride)
      fwrite(row, bytes, (size_t)de265_get_image_width(picture, plane), stdout);
  }
  return fflush(stdout) == 0 ? 0 : 3;
}
