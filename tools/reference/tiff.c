/* The TIFF conformance reference (crates/tiff/tests/conformance.rs): libtiff.
 *
 *   tiff write KEY=VALUE...   samples in, a TIFF out
 *   tiff read                 a TIFF in; "width height\n" and its RGBA out, top left first, as
 *                             TIFFReadRGBAImageOriented gives them (colours multiplied by alpha)
 *
 * write's samples are the page's, row by row, packed as TIFF packs them (16-bit ones in this
 * machine's order), all samples of a pixel together; libtiff puts them into strips or tiles,
 * planes, compression and byte order. Keys: width height bits samples photometric compression
 * predictor planar tile (its side) rows (a strip's) order (FillOrder) extra (ExtraSamples)
 * h v (chroma subsampling, with compression 7 only) options (T4Options) mode (TIFFOpen's, "wb"
 * for big-endian, "w8" for BigTIFF). The palette, when photometric is 3, is a fixed one.
 *
 * Exit status 0 on success, 2 when libtiff reports an error. Test code: it runs in the build
 * container, compiled by the test, on files the tests make only. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <tiffio.h>
#include <unistd.h>

static int errors = 0;
static void on_error(const char *module, const char *format, va_list args) {
  errors++;
  fprintf(stderr, "%s: ", module ? module : "libtiff");
  vfprintf(stderr, format, args);
  fputc('\n', stderr);
}

static int argument(int argc, char **argv, const char *key, int otherwise) {
  size_t length = strlen(key);
  for (int i = 2; i < argc; i++)
    if (!strncmp(argv[i], key, length) && argv[i][length] == '=') return atoi(argv[i] + length + 1);
  return otherwise;
}

static unsigned char *all_input(size_t *size) {
  size_t room = 1 << 20;
  unsigned char *in = malloc(room);
  size_t got;
  *size = 0;
  while (in && (got = fread(in + *size, 1, room - *size, stdin)) > 0) {
    *size += got;
    if (*size == room) in = realloc(in, room *= 2);
  }
  if (!in) exit(3);
  return in;
}

/* Sample s of pixel x of a packed row of samples of `bits` bits. */
static unsigned get(const unsigned char *row, size_t i, int bits) {
  if (bits == 16) return ((const uint16_t *)(const void *)row)[i];
  size_t at = i * (size_t)bits;
  return (row[at / 8] >> (8 - bits - (int)(at % 8))) & ((1u << bits) - 1);
}
static void put(unsigned char *row, size_t i, int bits, unsigned v) {
  if (bits == 16) {
    ((uint16_t *)(void *)row)[i] = (uint16_t)v;
    return;
  }
  size_t at = i * (size_t)bits;
  row[at / 8] |= (unsigned char)(v << (8 - bits - (int)(at % 8)));
}

int main(int argc, char **argv) {
  if (argc < 2) return 3;
  TIFFSetErrorHandler(on_error);
  TIFFSetWarningHandler(NULL);
  size_t size;
  unsigned char *in = all_input(&size);
  char path[] = "/tmp/tiff-XXXXXX";
  int fd = mkstemp(path);
  if (fd < 0) return 3;

  if (!strcmp(argv[1], "read")) {
    if (write(fd, in, size) != (ssize_t)size) return 3;
    close(fd);
    TIFF *tiff = TIFFOpen(path, "r");
    unlink(path);
    if (!tiff) return 2;
    uint32_t w = 0, h = 0;
    TIFFGetField(tiff, TIFFTAG_IMAGEWIDTH, &w);
    TIFFGetField(tiff, TIFFTAG_IMAGELENGTH, &h);
    uint32_t *rgba = calloc((size_t)w * h, 4);
    if (!rgba) return 3;
    if (!TIFFReadRGBAImageOriented(tiff, w, h, rgba, ORIENTATION_TOPLEFT, 0) || errors) return 2;
    printf("%u %u\n", w, h);
    fwrite(rgba, 4, (size_t)w * h, stdout);
    return fflush(stdout) == 0 ? 0 : 3;
  }

  close(fd);
#define KEY(name, otherwise) int name = argument(argc, argv, #name, otherwise)
  KEY(width, 0); KEY(height, 0); KEY(bits, 8); KEY(samples, 1); KEY(photometric, 1);
  KEY(compression, 1); KEY(predictor, 1); KEY(planar, 1); KEY(tile, 0); KEY(rows, 0);
  KEY(order, 1); KEY(extra, -1); KEY(h, 1); KEY(v, 1); KEY(options, 0);
  const char *mode = "wl";
  for (int i = 2; i < argc; i++)
    if (!strncmp(argv[i], "mode=", 5)) mode = argv[i] + 5;
  TIFF *tiff = TIFFOpen(path, mode);
  if (!tiff) return 3;
  TIFFSetField(tiff, TIFFTAG_IMAGEWIDTH, width);
  TIFFSetField(tiff, TIFFTAG_IMAGELENGTH, height);
  TIFFSetField(tiff, TIFFTAG_BITSPERSAMPLE, bits);
  TIFFSetField(tiff, TIFFTAG_SAMPLESPERPIXEL, samples);
  TIFFSetField(tiff, TIFFTAG_COMPRESSION, compression);
  TIFFSetField(tiff, TIFFTAG_PHOTOMETRIC, photometric);
  TIFFSetField(tiff, TIFFTAG_PLANARCONFIG, planar);
  TIFFSetField(tiff, TIFFTAG_FILLORDER, order);
  TIFFSetField(tiff, TIFFTAG_ORIENTATION, ORIENTATION_TOPLEFT);
  if (extra >= 0) {
    uint16_t kinds[1] = {(uint16_t)extra};
    TIFFSetField(tiff, TIFFTAG_EXTRASAMPLES, 1, kinds);
  }
  if (compression == 3) TIFFSetField(tiff, TIFFTAG_GROUP3OPTIONS, options);
  if (compression == 5 || compression == 8) TIFFSetField(tiff, TIFFTAG_PREDICTOR, predictor);
  if (compression == 7) {
    TIFFSetField(tiff, TIFFTAG_JPEGQUALITY, 90);
    if (photometric == 6) {
      TIFFSetField(tiff, TIFFTAG_YCBCRSUBSAMPLING, h, v);
      TIFFSetField(tiff, TIFFTAG_JPEGCOLORMODE, JPEGCOLORMODE_RGB);
    }
  }
  if (photometric == 3) {
    size_t n = (size_t)1 << bits;
    uint16_t *map = calloc(n * 3, 2);
    if (!map) return 3;
    for (size_t i = 0; i < n; i++) {
      map[i] = (uint16_t)(i * 65535 / (n - 1));
      map[n + i] = (uint16_t)(65535 - i * 40503 % 65536);
      map[2 * n + i] = (uint16_t)(i * 25173 % 65536);
    }
    TIFFSetField(tiff, TIFFTAG_COLORMAP, map, map + n, map + 2 * n);
  }
  int planes = planar == 2 ? samples : 1, each = planar == 2 ? 1 : samples;
  size_t in_stride = ((size_t)width * (size_t)samples * (size_t)bits + 7) / 8;
  int cw = tile ? tile : width, ch = tile ? tile : (rows ? rows : height);
  if (tile) {
    TIFFSetField(tiff, TIFFTAG_TILEWIDTH, tile);
    TIFFSetField(tiff, TIFFTAG_TILELENGTH, tile);
  } else {
    TIFFSetField(tiff, TIFFTAG_ROWSPERSTRIP, ch);
  }
  size_t stride = ((size_t)cw * (size_t)each * (size_t)bits + 7) / 8;
  uint32_t n = 0;
  for (int p = 0; p < planes; p++)
    for (int y = 0; y < height; y += ch)
      for (int x = 0; x < width; x += cw, n++) {
        int here = tile || y + ch <= height ? ch : height - y;
        unsigned char *buffer = calloc((size_t)ch, stride);
        if (!buffer) return 3;
        for (int r = 0; r < here && y + r < height; r++)
          for (int c = 0; c < cw && x + c < width; c++)
            for (int s = 0; s < each; s++) {
              const unsigned char *row = in + (size_t)(y + r) * in_stride;
              size_t from = (size_t)(x + c) * (size_t)samples + (size_t)(planar == 2 ? p : s);
              put(buffer + (size_t)r * stride, (size_t)c * (size_t)each + (size_t)s, bits,
                  get(row, from, bits));
            }
        tmsize_t bytes = (tmsize_t)((size_t)here * stride);
        tmsize_t done = tile ? TIFFWriteEncodedTile(tiff, n, buffer, bytes)
                             : TIFFWriteEncodedStrip(tiff, n, buffer, bytes);
        if (done < 0) errors++;
        free(buffer);
      }
  TIFFClose(tiff);
  FILE *file = fopen(path, "rb");
  unlink(path);
  if (!file) return 3;
  static char chunk[65536];
  size_t got;
  while ((got = fread(chunk, 1, sizeof chunk, file)) > 0) fwrite(chunk, 1, got, stdout);
  return fflush(stdout) != 0 ? 3 : errors ? 2 : 0;
}
