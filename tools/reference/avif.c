// The reference of paranoid-avif's tests: libavif, with its own way from light and colours to red, green and blue.
//   cc avif.c -lavif; avif < FILE > OUT; avif film < FILE > OUT
// A line: width, height, depth, whether it is grey, whether it has alpha, quarters of a turn, mirror's axis or -1,
// the eight numbers of the part to be seen or eight of 0, primaries, transfer, matrix, whether levels are full, how
// long its profile is; and then red, green, blue and alpha of each pixel, 8 bits, neither cut nor turned.
// Of a film: a line with how many pictures it has and how often it plays again; then for each how many milliseconds it is
// shown, and the same as above.
#include <avif/avif.h>
#include <stdio.h>
#include <stdlib.h>

static int print(const avifImage *image) {
    int has_clap = !!(image->transformFlags & AVIF_TRANSFORM_CLAP);
    const avifCleanApertureBox *c = &image->clap;
    printf("%u %u %u %d %d %d %d", image->width, image->height, image->depth, image->yuvFormat == AVIF_PIXEL_FORMAT_YUV400,
           image->alphaPlane != NULL, image->transformFlags & AVIF_TRANSFORM_IROT ? image->irot.angle : 0,
           image->transformFlags & AVIF_TRANSFORM_IMIR ? image->imir.axis : -1);
    const uint32_t part[8] = { c->widthN, c->widthD, c->heightN, c->heightD, c->horizOffN, c->horizOffD, c->vertOffN, c->vertOffD };
    for (int i = 0; i < 8; i++) printf(" %u", has_clap ? part[i] : 0);
    printf(" %d %d %d %d %zu\n", image->colorPrimaries, image->transferCharacteristics, image->matrixCoefficients,
           image->yuvRange == AVIF_RANGE_FULL, image->icc.size);
    avifRGBImage rgb;
    avifRGBImageSetDefaults(&rgb, image);
    rgb.depth = 8;
    rgb.format = AVIF_RGB_FORMAT_RGBA;
    rgb.avoidLibYUV = AVIF_TRUE;
    rgb.chromaUpsampling = AVIF_CHROMA_UPSAMPLING_BILINEAR;
    if (avifRGBImageAllocatePixels(&rgb) != AVIF_RESULT_OK) return 3;
    const avifResult result = avifImageYUVToRGB(image, &rgb);
    if (result != AVIF_RESULT_OK) {
        fprintf(stderr, "%s\n", avifResultToString(result));
        return 1;
    }
    for (uint32_t y = 0; y < rgb.height; y++) fwrite(rgb.pixels + (size_t)y * rgb.rowBytes, 1, (size_t)rgb.width * 4, stdout);
    avifRGBImageFreePixels(&rgb);
    return 0;
}

int main(int argc, char **argv) {
    size_t len = 0, room = 1 << 20;
    unsigned char *data = malloc(room);
    for (size_t n; data && (n = fread(data + len, 1, room - len, stdin)) > 0;) {
        len += n;
        if (len == room) data = realloc(data, room *= 2);
    }
    if (!data) return 3;
    avifDecoder *decoder = avifDecoderCreate();
    avifImage *image = avifImageCreateEmpty();
    decoder->strictFlags = AVIF_STRICT_DISABLED;
    if (argc > 1) {
        if (avifDecoderSetSource(decoder, AVIF_DECODER_SOURCE_TRACKS) != AVIF_RESULT_OK || avifDecoderSetIOMemory(decoder, data, len) != AVIF_RESULT_OK ||
            avifDecoderParse(decoder) != AVIF_RESULT_OK) return 1;
        printf("%d %d\n", decoder->imageCount, decoder->repetitionCount);
        while (avifDecoderNextImage(decoder) == AVIF_RESULT_OK) {
            printf("%d ", (int)(decoder->imageTiming.duration * 1000 + 0.5));
            const int failed = print(decoder->image);
            if (failed) return failed;
        }
        return 0;
    }
    avifResult result = avifDecoderReadMemory(decoder, image, data, len);
    if (result != AVIF_RESULT_OK) {
        fprintf(stderr, "%s\n", avifResultToString(result));
        return 1;
    }
    return print(image);
}
