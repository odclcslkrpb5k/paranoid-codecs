/* The CCITT conformance reference (crates/ccitt/tests/conformance.rs): libtiff's fax codec, on
 * bare fax data.
 *
 *   fax encode COMPRESSION OPTIONS FILLORDER WIDTH HEIGHT   packed rows in, fax data out
 *   fax decode COMPRESSION OPTIONS FILLORDER WIDTH HEIGHT   fax data in, packed rows out
 *
 * COMPRESSION is TIFF's (2: modified Huffman, 3: Group 3, 4: Group 4), OPTIONS its Group3Options
 * (1: two-dimensional, 4: end-of-line codes ending on whole bytes), FILLORDER 1 or 2. Rows are 1
 * for black, most significant bit first whatever FILLORDER (PhotometricInterpretation 0,
 * WhiteIsZero): libtiff's fax codec turns the data's bits, never the rows'.
 *
 * The data goes through a TIFF file of one strip in the working directory's place, made and
 * removed here. Exit status 0 on success, 2 when libtiff reports an error or a warning. Test
 * code: it runs in the build container, compiled by the test, on data the tests write only. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <tiffio.h>
#include <unistd.h>

static int complaints = 0;
static void complain(const char *module, const char *format, va_list args) {
  complaints++;
  fprintf(stderr, "%s: ", module ? module : "libtiff");
  vfprintf(stderr, format, args);
  fputc('\n', stderr);
}

static TIFF *open_tiff(const char *path, const char *mode) {
  TIFF *tiff = TIFFOpen(path, mode);
  if (!tiff) exit(3);
  return tiff;
}

int main(int argc, char **argv) {
  if (argc != 7) return 3;
  int encode = strcmp(argv[1], "encode") == 0;
  int compression = atoi(argv[2]), order = atoi(argv[4]);
  uint32_t options = (uint32_t)atoi(argv[3]);
  uint32_t width = (uint32_t)atoi(argv[5]), height = (uint32_t)atoi(argv[6]);
  TIFFSetErrorHandler(complain);
  TIFFSetWarningHandler(complain);

  size_t rows_size = (size_t)((width + 7) / 8) * height;
  size_t room = rows_size * 8 + (size_t)height * 64 + 4096, size = 0;
  unsigned char *in = calloc(1, room), *out = calloc(1, room);
  if (!in || !out) return 3;
  size = fread(in, 1, room, stdin);

  char path[] = "/tmp/fax-XXXXXX";
  int fd = mkstemp(path);
  if (fd < 0) return 3;
  close(fd);
  TIFF *tiff = open_tiff(path, "w");
  TIFFSetField(tiff, TIFFTAG_IMAGEWIDTH, width);
  TIFFSetField(tiff, TIFFTAG_IMAGELENGTH, height);
  TIFFSetField(tiff, TIFFTAG_BITSPERSAMPLE, 1);
  TIFFSetField(tiff, TIFFTAG_SAMPLESPERPIXEL, 1);
  TIFFSetField(tiff, TIFFTAG_ROWSPERSTRIP, height);
  TIFFSetField(tiff, TIFFTAG_PHOTOMETRIC, PHOTOMETRIC_MINISWHITE);
  TIFFSetField(tiff, TIFFTAG_COMPRESSION, compression);
  TIFFSetField(tiff, TIFFTAG_FILLORDER, order);
  if (compression == 3) TIFFSetField(tiff, TIFFTAG_GROUP3OPTIONS, options);
  tmsize_t done;
  if (encode) {
    done = TIFFWriteEncodedStrip(tiff, 0, in, (tmsize_t)rows_size);
  } else {
    done = TIFFWriteRawStrip(tiff, 0, in, (tmsize_t)size);
  }
  TIFFClose(tiff);
  if (done >= 0) {
    tiff = open_tiff(path, "r");
    if (encode) {
      done = TIFFReadRawStrip(tiff, 0, out, (tmsize_t)room);
    } else {
      done = TIFFReadEncodedStrip(tiff, 0, out, (tmsize_t)rows_size);
    }
    TIFFClose(tiff);
  }
  unlink(path);
  if (done > 0) fwrite(out, 1, (size_t)done, stdout);
  if (fflush(stdout) != 0) return 3;
  return done < 0 || complaints ? 2 : 0;
}
