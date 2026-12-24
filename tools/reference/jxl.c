// The reference of paranoid-jxl's tests: libjxl.
//   cc jxl.c -ljxl; jxl [light | all] < FILE > OUT
// OUT is a line of numbers: width, height, colours, whether there is alpha, bits a sample, how often it plays (-1: it does not
// move), the brightest there is (candelas a square metre), and the bytes of the profile (0: its colours are not given by one).
// Then the profile; then the first picture, turned and with straight alpha, as floats: red, green, blue, alpha and black in
// turn, 1 for those there are none of. `light`: colours as light for the red, green and blue of sRGB, where libjxl can.
// `all`: every picture, each after a float that is for how many milliseconds it is shown.
#include <jxl/color_encoding.h>
#include <jxl/decode.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(x) \
    do { \
        if ((x) != JXL_DEC_SUCCESS) { \
            fprintf(stderr, "failed: %s\n", #x); \
            return 1; \
        } \
    } while (0)

int main(int argc, char **argv) {
    int light = argc > 1 && !strcmp(argv[1], "light"), all = argc > 1 && !strcmp(argv[1], "all"), begun = 0;
    size_t len = 0, room = 1 << 16, got;
    uint8_t *data = malloc(room);
    while (data && (got = fread(data + len, 1, room - len, stdin)) > 0) {
        len += got;
        if (len == room) data = realloc(data, room *= 2);
    }
    if (!data) return 1;

    JxlDecoder *dec = JxlDecoderCreate(NULL);
    CHECK(JxlDecoderSubscribeEvents(dec, JXL_DEC_BASIC_INFO | JXL_DEC_COLOR_ENCODING | JXL_DEC_FRAME | JXL_DEC_FULL_IMAGE));
    CHECK(JxlDecoderSetUnpremultiplyAlpha(dec, JXL_TRUE));
    CHECK(JxlDecoderSetInput(dec, data, len));
    JxlDecoderCloseInput(dec);

    JxlBasicInfo info;
    JxlPixelFormat rgba = {4, JXL_TYPE_FLOAT, JXL_NATIVE_ENDIAN, 0}, one = rgba;
    one.num_channels = 1;
    size_t profile = 0, pixels = 0, size = 0;
    uint8_t *icc = NULL;
    float *own = NULL, *black = NULL, time = 0;
    for (;;) {
        JxlDecoderStatus status = JxlDecoderProcessInput(dec);
        if (status == JXL_DEC_BASIC_INFO) {
            CHECK(JxlDecoderGetBasicInfo(dec, &info));
            pixels = (size_t)info.xsize * info.ysize;
        } else if (status == JXL_DEC_COLOR_ENCODING) {
            JxlColorEncoding known;
            JxlColorProfileTarget as = JXL_COLOR_PROFILE_TARGET_ORIGINAL;
            if (JxlDecoderGetColorAsEncodedProfile(dec, as, &known) != JXL_DEC_SUCCESS) {
                CHECK(JxlDecoderGetICCProfileSize(dec, as, &profile));
                icc = malloc(profile);
                CHECK(JxlDecoderGetColorAsICCProfile(dec, as, icc, profile));
            }
            if (light) {
                known = (JxlColorEncoding){.color_space = info.num_color_channels == 1 ? JXL_COLOR_SPACE_GRAY : JXL_COLOR_SPACE_RGB,
                                           .white_point = JXL_WHITE_POINT_D65,
                                           .primaries = JXL_PRIMARIES_SRGB,
                                           .transfer_function = JXL_TRANSFER_FUNCTION_LINEAR,
                                           .rendering_intent = JXL_RENDERING_INTENT_RELATIVE};
                CHECK(JxlDecoderSetPreferredColorProfile(dec, &known));
            }
        } else if (status == JXL_DEC_FRAME) {
            JxlFrameHeader frame;
            CHECK(JxlDecoderGetFrameHeader(dec, &frame));
            if (info.have_animation)
                time = (float)(frame.duration * 1000.0 * info.animation.tps_denominator / info.animation.tps_numerator);
        } else if (status == JXL_DEC_NEED_IMAGE_OUT_BUFFER) {
            CHECK(JxlDecoderImageOutBufferSize(dec, &rgba, &size));
            own = malloc(size);
            CHECK(JxlDecoderSetImageOutBuffer(dec, &rgba, own, size));
            for (uint32_t i = 0; i < info.num_extra_channels; i++) {
                JxlExtraChannelInfo extra;
                CHECK(JxlDecoderGetExtraChannelInfo(dec, i, &extra));
                if (extra.type != JXL_CHANNEL_BLACK) continue;
                CHECK(JxlDecoderExtraChannelBufferSize(dec, &one, &size, i));
                black = malloc(size);
                CHECK(JxlDecoderSetExtraChannelBuffer(dec, &one, black, size, i));
            }
        } else if (status == JXL_DEC_FULL_IMAGE) {
            if (!begun) {
                printf("%u %u %u %d %u %d %.0f %zu\n", info.xsize, info.ysize, info.num_color_channels, info.alpha_bits > 0,
                       info.bits_per_sample, info.have_animation ? (int)info.animation.num_loops : -1, info.intensity_target,
                       profile);
                if (profile) fwrite(icc, 1, profile, stdout);
            }
            begun = 1;
            if (all) fwrite(&time, sizeof time, 1, stdout);
            for (size_t i = 0; i < pixels; i++) {
                float white = 1;
                fwrite(own + 4 * i, sizeof(float), 4, stdout);
                fwrite(black ? black + i : &white, sizeof(float), 1, stdout);
            }
            if (!all) break;
            free(own);
            free(black);
            own = black = NULL;
        } else if (status == JXL_DEC_SUCCESS && begun) {
            break;
        } else {
            fprintf(stderr, "status %d\n", status);
            return 1;
        }
    }
    return fclose(stdout) != 0;
}
