#include <common.h>
#include "bearssl.h"
#include "inner.h"

static void print_hex(const unsigned char *buf, size_t len) {
    static const char hex[] = "0123456789abcdef";
    for (size_t i = 0; i < len; i++) {
        uart_putc(hex[(buf[i] >> 4) & 0xF]);
        uart_putc(hex[buf[i] & 0xF]);
    }
}

__attribute__((noinline))
static void test_hashes(void) {
    uart_puts("step1: hashes\n");
    const char *msg = "The quick brown fox jumps over the lazy dog";
    size_t msg_len = strlen(msg);
    unsigned char out[64];
    unsigned char st_buf[128];
    uint64_t cnt;

    // 1. MD5
    br_md5_context md5_ctx;
    br_md5_init(&md5_ctx);
    br_md5_update(&md5_ctx, msg, msg_len);
    cnt = br_md5_state(&md5_ctx, st_buf);
    br_md5_set_state(&md5_ctx, st_buf, cnt);
    br_md5_out(&md5_ctx, out);
    uart_puts("md5: ");
    print_hex(out, 16);
    uart_putc('\n');

    // 2. SHA1
    br_sha1_context sha1_ctx;
    br_sha1_init(&sha1_ctx);
    br_sha1_update(&sha1_ctx, msg, msg_len);
    cnt = br_sha1_state(&sha1_ctx, st_buf);
    br_sha1_set_state(&sha1_ctx, st_buf, cnt);
    br_sha1_out(&sha1_ctx, out);
    uart_puts("sha1: ");
    print_hex(out, 20);
    uart_putc('\n');

    // 3. SHA224
    br_sha224_context sha224_ctx;
    br_sha224_init(&sha224_ctx);
    br_sha224_update(&sha224_ctx, msg, msg_len);
    cnt = br_sha224_state(&sha224_ctx, st_buf);
    br_sha224_set_state(&sha224_ctx, st_buf, cnt);
    br_sha224_out(&sha224_ctx, out);
    uart_puts("sha224: ");
    print_hex(out, 28);
    uart_putc('\n');

    // 4. SHA256
    br_sha256_context sha256_ctx;
    br_sha256_init(&sha256_ctx);
    br_sha256_update(&sha256_ctx, msg, msg_len);
    br_sha256_out(&sha256_ctx, out);
    uart_puts("sha256: ");
    print_hex(out, 32);
    uart_putc('\n');

    // 5. SHA384
    br_sha384_context sha384_ctx;
    br_sha384_init(&sha384_ctx);
    br_sha384_update(&sha384_ctx, msg, msg_len);
    cnt = br_sha384_state(&sha384_ctx, st_buf);
    br_sha384_set_state(&sha384_ctx, st_buf, cnt);
    br_sha384_out(&sha384_ctx, out);
    uart_puts("sha384: ");
    print_hex(out, 48);
    uart_putc('\n');

    // 6. SHA512
    br_sha512_context sha512_ctx;
    br_sha512_init(&sha512_ctx);
    br_sha512_update(&sha512_ctx, msg, msg_len);
    br_sha512_out(&sha512_ctx, out);
    uart_puts("sha512: ");
    print_hex(out, 64);
    uart_putc('\n');

    // 7. MD5SHA1
    br_md5sha1_context md5sha1_ctx;
    br_md5sha1_init(&md5sha1_ctx);
    br_md5sha1_update(&md5sha1_ctx, msg, msg_len);
    cnt = br_md5sha1_state(&md5sha1_ctx, st_buf);
    br_md5sha1_set_state(&md5sha1_ctx, st_buf, cnt);
    br_md5sha1_out(&md5sha1_ctx, out);
    uart_puts("md5sha1: ");
    print_hex(out, 36);
    uart_putc('\n');

    // 8. Multihash
    br_multihash_context mhc;
    br_multihash_zero(&mhc);
    br_multihash_setimpl(&mhc, br_sha256_ID, &br_sha256_vtable);
    br_multihash_init(&mhc);
    br_multihash_update(&mhc, msg, msg_len);
    size_t mlen = br_multihash_out(&mhc, br_sha256_ID, out);
    uart_puts("multihash: ");
    print_hex(out, mlen);
    uart_putc('\n');

    // 9. GHASH
    unsigned char gh_y[16] = {0};
    unsigned char gh_h[16] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16};
    unsigned char gh_data[16] = "0123456789abcdef";
    br_ghash_ctmul32(gh_y, gh_h, gh_data, 16);
    br_ghash_ctmul(gh_y, gh_h, gh_data, 16);
    br_ghash_ctmul64(gh_y, gh_h, gh_data, 16);
    uart_puts("ghash: ");
    print_hex(gh_y, 16);
    uart_putc('\n');

    // 10. MGF1 & digest metadata
    unsigned char mgf_out[16] = {0};
    br_mgf1_xor(mgf_out, 16, &br_sha256_vtable, "seed", 4);
    size_t dsz = br_digest_size_by_ID(br_sha256_ID);
    size_t oid_len;
    const unsigned char *oid = br_digest_OID(br_sha256_ID, &oid_len);
    (void)oid;
    (void)dsz;
}

__attribute__((noinline))
static void test_ciphers(void) {
    uart_puts("step2: ciphers\n");
    unsigned char key16[16] = "0123456789abcdef";
    unsigned char key32[32] = "0123456789abcdef0123456789abcdef";
    unsigned char iv16[16] = "fedcba9876543210";
    unsigned char iv8[8] = "12345678";
    unsigned char buf[32];

    // --- AES Big ---
    br_aes_big_cbcenc_keys bc_enc;
    br_aes_big_cbcdec_keys bc_dec;
    br_aes_big_ctr_keys bc_ctr;
    br_aes_big_ctrcbc_keys bc_ctrcbc;
    br_aes_big_cbcenc_init(&bc_enc, key16, 16);
    br_aes_big_cbcdec_init(&bc_dec, key16, 16);
    br_aes_big_ctr_init(&bc_ctr, key16, 16);
    br_aes_big_ctrcbc_init(&bc_ctrcbc, key16, 16);

    memcpy(buf, "SampleTextForAESBigBlock32Bytes!", 32);
    unsigned char iv_tmp[16];
    memcpy(iv_tmp, iv16, 16);
    br_aes_big_cbcenc_run(&bc_enc, iv_tmp, buf, 32);
    memcpy(iv_tmp, iv16, 16);
    br_aes_big_cbcdec_run(&bc_dec, iv_tmp, buf, 32);
    uint32_t cc = 0;
    br_aes_big_ctr_run(&bc_ctr, iv_tmp, cc, buf, 32);
    br_aes_big_ctrcbc_ctr(&bc_ctrcbc, iv_tmp, buf, 32);
    unsigned char cbcmac[16] = {0};
    br_aes_big_ctrcbc_mac(&bc_ctrcbc, cbcmac, buf, 32);
    br_aes_big_ctrcbc_encrypt(&bc_ctrcbc, iv_tmp, cbcmac, buf, 32);
    br_aes_big_ctrcbc_decrypt(&bc_ctrcbc, iv_tmp, cbcmac, buf, 32);
    br_aes_big_encrypt(10, bc_enc.skey, buf);
    br_aes_big_decrypt(10, bc_dec.skey, buf);

    // --- AES Small ---
    br_aes_small_cbcenc_keys sm_enc;
    br_aes_small_cbcdec_keys sm_dec;
    br_aes_small_ctr_keys sm_ctr;
    br_aes_small_ctrcbc_keys sm_ctrcbc;
    br_aes_small_cbcenc_init(&sm_enc, key16, 16);
    br_aes_small_cbcdec_init(&sm_dec, key16, 16);
    br_aes_small_ctr_init(&sm_ctr, key16, 16);
    br_aes_small_ctrcbc_init(&sm_ctrcbc, key16, 16);
    memcpy(iv_tmp, iv16, 16);
    br_aes_small_cbcenc_run(&sm_enc, iv_tmp, buf, 32);
    memcpy(iv_tmp, iv16, 16);
    br_aes_small_cbcdec_run(&sm_dec, iv_tmp, buf, 32);
    br_aes_small_ctr_run(&sm_ctr, iv_tmp, cc, buf, 32);
    br_aes_small_ctrcbc_ctr(&sm_ctrcbc, iv_tmp, buf, 32);
    br_aes_small_ctrcbc_mac(&sm_ctrcbc, cbcmac, buf, 32);
    br_aes_small_ctrcbc_encrypt(&sm_ctrcbc, iv_tmp, cbcmac, buf, 32);
    br_aes_small_ctrcbc_decrypt(&sm_ctrcbc, iv_tmp, cbcmac, buf, 32);
    br_aes_small_encrypt(10, sm_enc.skey, buf);
    br_aes_small_decrypt(10, sm_dec.skey, buf);

    // --- AES CT ---
    br_aes_ct_cbcenc_keys ct_enc;
    br_aes_ct_cbcdec_keys ct_dec;
    br_aes_ct_ctr_keys ct_ctr;
    br_aes_ct_ctrcbc_keys ct_ctrcbc;
    br_aes_ct_cbcenc_init(&ct_enc, key16, 16);
    br_aes_ct_cbcdec_init(&ct_dec, key16, 16);
    br_aes_ct_ctr_init(&ct_ctr, key16, 16);
    br_aes_ct_ctrcbc_init(&ct_ctrcbc, key16, 16);
    memcpy(iv_tmp, iv16, 16);
    br_aes_ct_cbcenc_run(&ct_enc, iv_tmp, buf, 32);
    memcpy(iv_tmp, iv16, 16);
    br_aes_ct_cbcdec_run(&ct_dec, iv_tmp, buf, 32);
    br_aes_ct_ctr_run(&ct_ctr, iv_tmp, cc, buf, 32);
    br_aes_ct_ctrcbc_ctr(&ct_ctrcbc, iv_tmp, buf, 32);
    br_aes_ct_ctrcbc_mac(&ct_ctrcbc, cbcmac, buf, 32);
    br_aes_ct_ctrcbc_encrypt(&ct_ctrcbc, iv_tmp, cbcmac, buf, 32);
    br_aes_ct_ctrcbc_decrypt(&ct_ctrcbc, iv_tmp, cbcmac, buf, 32);

    // --- AES CT64 ---
    br_aes_ct64_cbcenc_keys ct64_enc;
    br_aes_ct64_cbcdec_keys ct64_dec;
    br_aes_ct64_ctr_keys ct64_ctr;
    br_aes_ct64_ctrcbc_keys ct64_ctrcbc;
    br_aes_ct64_cbcenc_init(&ct64_enc, key16, 16);
    br_aes_ct64_cbcdec_init(&ct64_dec, key16, 16);
    br_aes_ct64_ctr_init(&ct64_ctr, key16, 16);
    br_aes_ct64_ctrcbc_init(&ct64_ctrcbc, key16, 16);
    memcpy(iv_tmp, iv16, 16);
    br_aes_ct64_cbcenc_run(&ct64_enc, iv_tmp, buf, 32);
    memcpy(iv_tmp, iv16, 16);
    br_aes_ct64_cbcdec_run(&ct64_dec, iv_tmp, buf, 32);
    br_aes_ct64_ctr_run(&ct64_ctr, iv_tmp, cc, buf, 32);
    br_aes_ct64_ctrcbc_ctr(&ct64_ctrcbc, iv_tmp, buf, 32);
    br_aes_ct64_ctrcbc_mac(&ct64_ctrcbc, cbcmac, buf, 32);
    br_aes_ct64_ctrcbc_encrypt(&ct64_ctrcbc, iv_tmp, cbcmac, buf, 32);
    br_aes_ct64_ctrcbc_decrypt(&ct64_ctrcbc, iv_tmp, cbcmac, buf, 32);

    // --- DES CT & Tab ---
    br_des_ct_cbcenc_keys des_ct_enc;
    br_des_ct_cbcdec_keys des_ct_dec;
    br_des_ct_cbcenc_init(&des_ct_enc, key16, 16);
    br_des_ct_cbcdec_init(&des_ct_dec, key16, 16);
    unsigned char iv_des[8];
    memcpy(iv_des, iv8, 8);
    br_des_ct_cbcenc_run(&des_ct_enc, iv_des, buf, 16);
    memcpy(iv_des, iv8, 8);
    br_des_ct_cbcdec_run(&des_ct_dec, iv_des, buf, 16);

    br_des_tab_cbcenc_keys des_tab_enc;
    br_des_tab_cbcdec_keys des_tab_dec;
    br_des_tab_cbcenc_init(&des_tab_enc, key16, 16);
    br_des_tab_cbcdec_init(&des_tab_dec, key16, 16);
    memcpy(iv_des, iv8, 8);
    br_des_tab_cbcenc_run(&des_tab_enc, iv_des, buf, 16);
    memcpy(iv_des, iv8, 8);
    br_des_tab_cbcdec_run(&des_tab_dec, iv_des, buf, 16);

    // --- ChaCha20 ---
    uint32_t chacha_iv[3] = {1, 2, 3};
    br_chacha20_ct_run(key32, chacha_iv, 0, buf, 32);

    // --- Poly1305 ---
    unsigned char poly_key[32] = "0123456789abcdef0123456789abcdef";
    unsigned char poly_iv[16] = "1234567812345678";
    unsigned char poly_tag[16];
    br_poly1305_ctmul_run(poly_key, poly_iv, buf, 32, NULL, 0, poly_tag, br_chacha20_ct_run, 1);
    br_poly1305_ctmul32_run(poly_key, poly_iv, buf, 32, NULL, 0, poly_tag, br_chacha20_ct_run, 1);

    uart_puts("ciphers: ok\n");
}

__attribute__((noinline))
static void test_aead_and_mac(void) {
    uart_puts("step3: aead & mac\n");
    unsigned char key[16] = "SecretKey1234567";
    unsigned char iv[12] = "123456789012";
    unsigned char aad[16] = "AdditionalData16";
    unsigned char buf[32] = "PayloadMessageToAuthenticate0123";
    unsigned char tag[16];

    // 1. HMAC
    br_hmac_key_context hmac_kc;
    br_hmac_context hmac_ctx;
    br_hmac_key_init(&hmac_kc, &br_sha256_vtable, key, 16);
    br_hmac_init(&hmac_ctx, &hmac_kc, 0);
    br_hmac_update(&hmac_ctx, buf, 32);
    br_hmac_out(&hmac_ctx, tag);
    br_hmac_init(&hmac_ctx, &hmac_kc, 0);
    br_hmac_update(&hmac_ctx, buf, 32);
    br_hmac_outCT(&hmac_ctx, buf, 32, 16, 32, tag);

    // 2. GCM
    br_gcm_context gcm_ctx;
    br_aes_ct_ctr_keys aes_ctr;
    br_aes_ct_ctr_init(&aes_ctr, key, 16);
    br_gcm_init(&gcm_ctx, &aes_ctr.vtable, br_ghash_ctmul32);
    br_gcm_reset(&gcm_ctx, iv, 12);
    br_gcm_aad_inject(&gcm_ctx, aad, 16);
    br_gcm_flip(&gcm_ctx);
    br_gcm_run(&gcm_ctx, 1, buf, 32);
    br_gcm_get_tag(&gcm_ctx, tag);
    br_gcm_check_tag(&gcm_ctx, tag);
    br_gcm_get_tag_trunc(&gcm_ctx, tag, 8);
    br_gcm_check_tag_trunc(&gcm_ctx, tag, 8);

    // 3. CCM
    br_ccm_context ccm_ctx;
    br_aes_ct_ctrcbc_keys aes_ctrcbc;
    br_aes_ct_ctrcbc_init(&aes_ctrcbc, key, 16);
    br_ccm_init(&ccm_ctx, &aes_ctrcbc.vtable);
    br_ccm_reset(&ccm_ctx, iv, 12, 16, 32, 16);
    br_ccm_aad_inject(&ccm_ctx, aad, 16);
    br_ccm_flip(&ccm_ctx);
    br_ccm_run(&ccm_ctx, 1, buf, 32);
    br_ccm_get_tag(&ccm_ctx, tag);
    br_ccm_check_tag(&ccm_ctx, tag);

    // 4. EAX
    br_eax_context eax_ctx;
    br_eax_init(&eax_ctx, &aes_ctrcbc.vtable);
    br_eax_state eax_st;
    br_eax_capture(&eax_ctx, &eax_st);
    br_eax_reset(&eax_ctx, iv, 12);
    br_eax_aad_inject(&eax_ctx, aad, 16);
    br_eax_flip(&eax_ctx);
    br_eax_run(&eax_ctx, 1, buf, 32);
    br_eax_get_tag(&eax_ctx, tag);
    br_eax_check_tag(&eax_ctx, tag);
    br_eax_get_tag_trunc(&eax_ctx, tag, 8);
    br_eax_check_tag_trunc(&eax_ctx, tag, 8);
    br_eax_reset_pre_aad(&eax_ctx, &eax_st, iv, 12);
    br_eax_reset_post_aad(&eax_ctx, &eax_st, iv, 12);

    uart_puts("aead & mac: ok\n");
}

__attribute__((noinline))
static void test_kdf_and_drbg(void) {
    uart_puts("step4: kdf & drbg\n");
    unsigned char out[32];

    // HKDF
    br_hkdf_context hkdf_ctx;
    br_hkdf_init(&hkdf_ctx, &br_sha256_vtable, "salt", 4);
    br_hkdf_inject(&hkdf_ctx, "ikm", 3);
    br_hkdf_flip(&hkdf_ctx);
    br_hkdf_produce(&hkdf_ctx, "info", 4, out, 32);

    // SHAKE
    br_shake_context shake_ctx;
    br_shake_init(&shake_ctx, 128);
    br_shake_inject(&shake_ctx, "shake_input", 11);
    br_shake_flip(&shake_ctx);
    br_shake_produce(&shake_ctx, out, 32);

    // HMAC DRBG
    br_hmac_drbg_context hdrbg;
    br_hmac_drbg_init(&hdrbg, &br_sha256_vtable, "seed", 4);
    br_hmac_drbg_update(&hdrbg, "add", 3);
    br_hmac_drbg_generate(&hdrbg, out, 32);

    // AESCTR DRBG
    br_aesctr_drbg_context adrbg;
    br_aesctr_drbg_init(&adrbg, &br_aes_ct_ctr_vtable, "0123456789abcdef0123456789abcdef", 32);
    br_aesctr_drbg_update(&adrbg, "entropy", 7);
    br_aesctr_drbg_generate(&adrbg, out, 32);

    uart_puts("kdf & drbg: ok\n");
}

__attribute__((noinline))
static void test_bignum_and_rsa(void) {
    uart_puts("step5: bignum & rsa\n");

    // Test i31 operations on 128-bit numbers (5 limbs of 31 bits)
    uint32_t a[10] = {0}, b[10] = {0}, m[10] = {0}, d[10] = {0};
    unsigned char raw_a[16] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16};
    unsigned char raw_m[16] = {0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
                               0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFD};

    br_i31_decode(a, raw_a, 16);
    br_i31_decode(b, raw_a, 16);
    br_i31_decode(m, raw_m, 16);
    br_i31_decode_mod(d, raw_a, 16, m);
    br_i31_decode_reduce(d, raw_a, 16, m);

    br_i31_add(a, b, 1);
    br_i31_sub(a, b, 1);
    br_i31_rshift(a, 2);
    uint32_t z = br_i31_iszero(a);
    (void)z;
    size_t blen = br_i31_bit_length(a, 5);
    (void)blen;

    uint32_t m0i = br_i31_ninv31(m[1]);
    br_i31_to_monty(a, m);
    br_i31_montymul(d, a, b, m, m0i);
    br_i31_from_monty(d, m, m0i);
    br_i31_muladd_small(a, 5, m);
    br_i31_mulacc(d, a, b);

    unsigned char out_bytes[32];
    br_i31_encode(out_bytes, 16, a);

    // RSA operations
    unsigned char hash_val[32] = "HashValForPaddingTest32BytesLong";
    unsigned char sig_buf[128] = {0};

    br_rsa_public_key pk;
    pk.n = raw_m;
    pk.nlen = 16;
    pk.e = (unsigned char *)"\x03";
    pk.elen = 1;

    size_t oid_len;
    const unsigned char *oid = br_digest_OID(br_sha256_ID, &oid_len);
    br_rsa_pkcs1_sig_pad(oid, hash_val, 32, 128, sig_buf);
    unsigned char unpad_hash[64];
    br_rsa_pkcs1_sig_unpad(sig_buf, 16, oid, 32, unpad_hash);

    br_hmac_drbg_context h_drbg;
    br_hmac_drbg_init(&h_drbg, &br_sha256_vtable, "seed", 4);
    const br_prng_class *rng = h_drbg.vtable;

    br_rsa_pss_sig_pad(&rng, &br_sha256_vtable, &br_sha256_vtable, hash_val, 32, 128, sig_buf);
    br_rsa_pss_sig_unpad(&br_sha256_vtable, &br_sha256_vtable, hash_val, 32, &pk, sig_buf);

    br_rsa_oaep_pad(&rng, &br_sha256_vtable, "param", 5, &pk, sig_buf, 32, "hello", 5);
    size_t oaep_len = 32;
    br_rsa_oaep_unpad(&br_sha256_vtable, "param", 5, sig_buf, &oaep_len);

    unsigned char rsa_x[16] = {1, 2, 3};
    br_rsa_i31_public(rsa_x, 16, &pk);
    br_rsa_i31_pkcs1_vrfy(rsa_x, 16, oid, 32, &pk, out_bytes);

    uart_puts("bignum & rsa: ok\n");
}

__attribute__((noinline))
static void test_codec(void) {
    uart_puts("step6: codec\n");

    unsigned char buf[64];
    uint16_t v16 = 0x1234;
    uint32_t v32 = 0x12345678;
    uint64_t v64 = 0x123456789ABCDEF0ULL;

    br_range_enc16be(buf, &v16, 1);
    br_range_enc16le(buf, &v16, 1);
    br_range_dec16be(&v16, 1, buf);
    br_range_dec16le(&v16, 1, buf);

    br_range_enc32be(buf, &v32, 1);
    br_range_enc32le(buf, &v32, 1);
    br_range_dec32be(&v32, 1, buf);
    br_range_dec32le(&v32, 1, buf);

    br_range_enc64be(buf, &v64, 1);
    br_range_enc64le(buf, &v64, 1);
    br_range_dec64be(&v64, 1, buf);
    br_range_dec64le(&v64, 1, buf);

    br_ccopy(1, buf, buf + 16, 16);

    // PEM encode
    char pem_dest[128];
    size_t pem_len = br_pem_encode(pem_dest, "TEST", 4, "TEST BANNER", 0);

    // PEM decode
    br_pem_decoder_context pem_dec;
    br_pem_decoder_init(&pem_dec);
    br_pem_decoder_push(&pem_dec, pem_dest, pem_len);
    int ev = br_pem_decoder_event(&pem_dec);
    (void)ev;

    uart_puts("codec: ok\n");
}

void _start(void) {
    uart_puts("starting BearSSL guest suite\n");
    test_hashes();
    test_ciphers();
    test_aead_and_mac();
    test_kdf_and_drbg();
    test_bignum_and_rsa();
    test_codec();
    uart_puts("all BearSSL tests completed successfully\n");
    exit(0);
}
