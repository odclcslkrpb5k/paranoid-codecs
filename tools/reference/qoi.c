/* The QOI conformance reference (crates/qoi/tests/conformance.rs): the format's own encoder and decoder.
 *   qoi decode            a QOI on standard input: "WIDTH HEIGHT CHANNELS SPACE\n", then the pixels
 *   qoi encode W H C S    pixels on standard input: the QOI
 * Exit status 0 on success, 2 when it is refused. Test code: it runs in the build container, on files the
 * tests make. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define QOI_IMPLEMENTATION
#define QOI_NO_STDIO
#include "/opt/qoi/qoi.h"

int main(int count, char **words) {
  size_t size = 0, room = 1 << 20;
  unsigned char *data = malloc(room);
  if (!data) return 3;
  for (size_t got; (got = fread(data + size, 1, room - size, stdin)) > 0;) {
    size += got;
    if (size == room && !(data = realloc(data, room *= 2))) return 3;
  }
  qoi_desc desc;
  if (count == 6 && strcmp(words[1], "encode") == 0) {
    desc.width = (unsigned)atoi(words[2]);
    desc.height = (unsigned)atoi(words[3]);
    desc.channels = (unsigned char)atoi(words[4]);
    desc.colorspace = (unsigned char)atoi(words[5]);
    int len = 0;
    void *out = qoi_encode(data, &desc, &len);
    if (!out) return 2;
    fwrite(out, 1, (size_t)len, stdout);
  } else {
    void *out = qoi_decode(data, (int)size, &desc, 0);
    if (!out) return 2;
    printf("%u %u %d %d\n", desc.width, desc.height, desc.channels, desc.colorspace);
    fwrite(out, desc.channels, (size_t)desc.width * desc.height, stdout);
  }
  return fflush(stdout) == 0 ? 0 : 3;
}
