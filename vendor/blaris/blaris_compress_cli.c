#define BLARIS_COMPRESS
#include <blaris.h>
#include <stdio.h>
#include <stdlib.h>

int main(int argc, char** argv) {
    if (argc != 3) {
        fprintf(stderr, "Usage: %s <input.bin> <output.bin>\n", argv[0]);
        return 1;
    }

    const char* in_path = argv[1];
    const char* out_path = argv[2];

    FILE* fin = fopen(in_path, "rb");
    if (!fin) {
        perror("fopen input");
        return 1;
    }
    if (fseek(fin, 0, SEEK_END) != 0) {
        perror("fseek");
        fclose(fin);
        return 1;
    }
    long fsize = ftell(fin);
    if (fsize < 0) {
        perror("ftell");
        fclose(fin);
        return 1;
    }
    rewind(fin);

    size_t in_len = (size_t)fsize;
    uint8_t* in_buf = (uint8_t*)malloc(in_len > 0 ? in_len : 1);
    if (!in_buf) {
        fprintf(stderr, "Out of memory reading input\n");
        fclose(fin);
        return 1;
    }
    if (in_len > 0 && fread(in_buf, 1, in_len, fin) != in_len) {
        perror("fread");
        free(in_buf);
        fclose(fin);
        return 1;
    }
    fclose(fin);

    size_t out_cap = blaris_compress_bound(in_len);
    uint8_t* out_buf = (uint8_t*)malloc(out_cap > 0 ? out_cap : 1);
    if (!out_buf) {
        fprintf(stderr, "Out of memory allocating output buffer\n");
        free(in_buf);
        return 1;
    }

    size_t out_len = out_cap;
    if (blaris_compress(in_buf, in_len, out_buf, &out_len) != 0) {
        fprintf(stderr, "blaris_compress failed\n");
        free(out_buf);
        free(in_buf);
        return 1;
    }

    FILE* fout = fopen(out_path, "wb");
    if (!fout) {
        perror("fopen output");
        free(out_buf);
        free(in_buf);
        return 1;
    }
    if (out_len > 0 && fwrite(out_buf, 1, out_len, fout) != out_len) {
        perror("fwrite");
        fclose(fout);
        free(out_buf);
        free(in_buf);
        return 1;
    }
    fclose(fout);

    double pct = in_len == 0 ? 100.0 : ((double)out_len / (double)in_len) * 100.0;
    printf("Blaris compressed '%s' (%zu bytes) -> '%s' (%zu bytes, %.2f%%, spread_log=%d)\n",
           in_path, in_len, out_path, out_len, pct, BLARIS_CHECKPOINTS_SPREAD_LOG);

    free(out_buf);
    free(in_buf);
    return 0;
}
