/* The conformance reference of paranoid-av1: dav1d, on the units of frames on standard input:
 * for each shown "WIDTH HEIGHT DEPTH LAYOUT\n", then its planes, a byte a sample or two (the lower first). The argument is which
 * filters are on, of 1 (along edges), 2 (along lines), 4 (mending) and 8 (grain). Test code: it runs in the build
 * container, on files the tests make. */
#include <dav1d/dav1d.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void print(const Dav1dPicture *picture) {
  const int layout = picture->p.layout, bytes = picture->p.bpc > 8 ? 2 : 1;
  printf("%d %d %d %d\n", picture->p.w, picture->p.h, picture->p.bpc, layout);
  for (int plane = 0; plane < (layout == DAV1D_PIXEL_LAYOUT_I400 ? 1 : 3); plane++) {
    const int x = plane && layout != DAV1D_PIXEL_LAYOUT_I444, y = plane && layout == DAV1D_PIXEL_LAYOUT_I420;
    const unsigned char *row = picture->data[plane];
    for (int i = 0; i < (picture->p.h + y) >> y; i++, row += picture->stride[plane != 0])
      fwrite(row, (size_t)bytes, (size_t)((picture->p.w + x) >> x), stdout);
  }
}

int main(int argc, char **argv) {
  const int filters = argc > 1 ? atoi(argv[1]) : 15;
  size_t size = 0, room = 1 << 20;
  unsigned char *all = malloc(room);
  if (!all) return 3;
  for (size_t got; (got = fread(all + size, 1, room - size, stdin)) > 0;) {
    size += got;
    if (size == room && !(all = realloc(all, room *= 2))) return 3;
  }
  Dav1dSettings settings;
  dav1d_default_settings(&settings);
  settings.n_threads = 1;
  settings.max_frame_delay = 1;
  settings.apply_grain = (filters & 8) != 0;
  settings.inloop_filters = (enum Dav1dInloopFilterType)(filters & 7);
  settings.logger.callback = NULL;
  Dav1dContext *context;
  if (dav1d_open(&context, &settings) < 0) return 3;
  Dav1dData data;
  unsigned char *own = dav1d_data_create(&data, size);
  if (!own) return 3;
  memcpy(own, all, size);
  Dav1dPicture picture;
  memset(&picture, 0, sizeof picture);
  /* (What it has not taken yet it takes once a picture is taken from it.) */
  int count = 0;
  for (;;) {
    const int got = dav1d_get_picture(context, &picture);
    if (got == 0) {
      print(&picture);
      dav1d_picture_unref(&picture);
      count++;
    } else if (got != DAV1D_ERR(EAGAIN)) {
      return 2;
    } else if (data.sz == 0) {
      break;
    }
    if (data.sz > 0) {
      const int sent = dav1d_send_data(context, &data);
      if (sent < 0 && sent != DAV1D_ERR(EAGAIN)) return 2;
    }
  }
  return count > 0 && fflush(stdout) == 0 ? 0 : 3;
}
