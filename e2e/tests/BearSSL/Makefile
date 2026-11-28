COMMON_DIR := ../../common
COMMON_MODE ?= guest
CC := ../../../scripts/clang-sseocb
CFLAGS := -IBearSSL/inc -IBearSSL/src -Wno-unused-function

GUEST_SOURCES := guest.c \
    BearSSL/src/hash/dig_oid.c \
    BearSSL/src/hash/dig_size.c \
    BearSSL/src/hash/ghash_ctmul.c \
    BearSSL/src/hash/ghash_ctmul32.c \
    BearSSL/src/hash/ghash_ctmul64.c \
    BearSSL/src/hash/md5.c \
    BearSSL/src/hash/md5sha1.c \
    BearSSL/src/hash/mgf1.c \
    BearSSL/src/hash/multihash.c \
    BearSSL/src/hash/sha1.c \
    BearSSL/src/hash/sha2big.c \
    BearSSL/src/hash/sha2small.c \
    BearSSL/src/mac/hmac.c \
    BearSSL/src/mac/hmac_ct.c \
    BearSSL/src/kdf/hkdf.c \
    BearSSL/src/kdf/shake.c \
    BearSSL/src/rand/aesctr_drbg.c \
    BearSSL/src/rand/hmac_drbg.c \
    BearSSL/src/aead/ccm.c \
    BearSSL/src/aead/eax.c \
    BearSSL/src/aead/gcm.c \
    BearSSL/src/codec/ccopy.c \
    BearSSL/src/codec/dec16be.c \
    BearSSL/src/codec/dec16le.c \
    BearSSL/src/codec/dec32be.c \
    BearSSL/src/codec/dec32le.c \
    BearSSL/src/codec/dec64be.c \
    BearSSL/src/codec/dec64le.c \
    BearSSL/src/codec/enc16be.c \
    BearSSL/src/codec/enc16le.c \
    BearSSL/src/codec/enc32be.c \
    BearSSL/src/codec/enc32le.c \
    BearSSL/src/codec/enc64be.c \
    BearSSL/src/codec/enc64le.c \
    BearSSL/src/codec/pemdec.c \
    BearSSL/src/codec/pemenc.c \
    BearSSL/src/symcipher/aes_big_cbcdec.c \
    BearSSL/src/symcipher/aes_big_cbcenc.c \
    BearSSL/src/symcipher/aes_big_ctr.c \
    BearSSL/src/symcipher/aes_big_ctrcbc.c \
    BearSSL/src/symcipher/aes_big_dec.c \
    BearSSL/src/symcipher/aes_big_enc.c \
    BearSSL/src/symcipher/aes_common.c \
    BearSSL/src/symcipher/aes_ct.c \
    BearSSL/src/symcipher/aes_ct64.c \
    BearSSL/src/symcipher/aes_ct64_cbcdec.c \
    BearSSL/src/symcipher/aes_ct64_cbcenc.c \
    BearSSL/src/symcipher/aes_ct64_ctr.c \
    BearSSL/src/symcipher/aes_ct64_ctrcbc.c \
    BearSSL/src/symcipher/aes_ct64_dec.c \
    BearSSL/src/symcipher/aes_ct64_enc.c \
    BearSSL/src/symcipher/aes_ct_cbcdec.c \
    BearSSL/src/symcipher/aes_ct_cbcenc.c \
    BearSSL/src/symcipher/aes_ct_ctr.c \
    BearSSL/src/symcipher/aes_ct_ctrcbc.c \
    BearSSL/src/symcipher/aes_ct_dec.c \
    BearSSL/src/symcipher/aes_ct_enc.c \
    BearSSL/src/symcipher/aes_small_cbcdec.c \
    BearSSL/src/symcipher/aes_small_cbcenc.c \
    BearSSL/src/symcipher/aes_small_ctr.c \
    BearSSL/src/symcipher/aes_small_ctrcbc.c \
    BearSSL/src/symcipher/aes_small_dec.c \
    BearSSL/src/symcipher/aes_small_enc.c \
    BearSSL/src/symcipher/chacha20_ct.c \
    BearSSL/src/symcipher/des_ct.c \
    BearSSL/src/symcipher/des_ct_cbcdec.c \
    BearSSL/src/symcipher/des_ct_cbcenc.c \
    BearSSL/src/symcipher/des_support.c \
    BearSSL/src/symcipher/des_tab.c \
    BearSSL/src/symcipher/des_tab_cbcdec.c \
    BearSSL/src/symcipher/des_tab_cbcenc.c \
    BearSSL/src/symcipher/poly1305_ctmul.c \
    BearSSL/src/symcipher/poly1305_ctmul32.c \
    BearSSL/src/int/i31_add.c \
    BearSSL/src/int/i31_bitlen.c \
    BearSSL/src/int/i31_decmod.c \
    BearSSL/src/int/i31_decode.c \
    BearSSL/src/int/i31_decred.c \
    BearSSL/src/int/i31_encode.c \
    BearSSL/src/int/i31_fmont.c \
    BearSSL/src/int/i31_iszero.c \
    BearSSL/src/int/i31_moddiv.c \
    BearSSL/src/int/i31_modpow.c \
    BearSSL/src/int/i31_modpow2.c \
    BearSSL/src/int/i31_montmul.c \
    BearSSL/src/int/i31_mulacc.c \
    BearSSL/src/int/i31_muladd.c \
    BearSSL/src/int/i31_ninv31.c \
    BearSSL/src/int/i31_reduce.c \
    BearSSL/src/int/i31_rshift.c \
    BearSSL/src/int/i31_sub.c \
    BearSSL/src/int/i31_tmont.c \
    BearSSL/src/int/i32_div32.c \
    BearSSL/src/rsa/rsa_i31_keygen.c \
    BearSSL/src/rsa/rsa_i31_keygen_inner.c \
    BearSSL/src/rsa/rsa_i31_modulus.c \
    BearSSL/src/rsa/rsa_i31_oaep_decrypt.c \
    BearSSL/src/rsa/rsa_i31_oaep_encrypt.c \
    BearSSL/src/rsa/rsa_i31_pkcs1_sign.c \
    BearSSL/src/rsa/rsa_i31_pkcs1_vrfy.c \
    BearSSL/src/rsa/rsa_i31_priv.c \
    BearSSL/src/rsa/rsa_i31_privexp.c \
    BearSSL/src/rsa/rsa_i31_pss_sign.c \
    BearSSL/src/rsa/rsa_i31_pss_vrfy.c \
    BearSSL/src/rsa/rsa_i31_pub.c \
    BearSSL/src/rsa/rsa_i31_pubexp.c \
    BearSSL/src/rsa/rsa_oaep_pad.c \
    BearSSL/src/rsa/rsa_oaep_unpad.c \
    BearSSL/src/rsa/rsa_pkcs1_sig_pad.c \
    BearSSL/src/rsa/rsa_pkcs1_sig_unpad.c \
    BearSSL/src/rsa/rsa_pss_sig_pad.c \
    BearSSL/src/rsa/rsa_pss_sig_unpad.c

NATIVE_SOURCES := $(wildcard native.c)
COMMON_SOURCES := $(wildcard $(COMMON_DIR)/*.c)

GUEST_OBJS := $(patsubst %.c,artifacts/%.guest.o,$(GUEST_SOURCES))
NATIVE_OBJS := $(patsubst %.c,artifacts/%.native.o,$(NATIVE_SOURCES))
COMMON_OBJS := $(patsubst $(COMMON_DIR)/%.c,artifacts/common/%.o,$(COMMON_SOURCES))

ifeq ($(COMMON_MODE),guest)
GUEST_MERGE_INPUTS := $(GUEST_OBJS) artifacts/common.o
NATIVE_MERGE_INPUTS := $(NATIVE_OBJS)
else
GUEST_MERGE_INPUTS := $(GUEST_OBJS)
NATIVE_MERGE_INPUTS := $(NATIVE_OBJS) artifacts/common.o
endif

TARGETS := artifacts/guest.o
ifneq ($(strip $(NATIVE_MERGE_INPUTS)),)
TARGETS += artifacts/guest-native.o
endif

.PHONY: all common clean

all: $(TARGETS)

common: artifacts/common.o

artifacts/common/%.o: $(COMMON_DIR)/%.c
	@mkdir -p $(dir $@)
	$(CC) $(COMMON_MODE) $(CFLAGS) -I$(COMMON_DIR) -I. -c $< -o $@

artifacts/common.o: $(COMMON_OBJS)
	@mkdir -p artifacts
	$(CC) $(COMMON_MODE)-merge $(CFLAGS) $^ -o $@

artifacts/%.guest.o: %.c
	@mkdir -p $(dir $@)
	$(CC) guest $(CFLAGS) -I$(COMMON_DIR) -I. -c $< -o $@

artifacts/%.native.o: %.c
	@mkdir -p $(dir $@)
	$(CC) native $(CFLAGS) -I$(COMMON_DIR) -I. -c $< -o $@

artifacts/guest.o: $(GUEST_MERGE_INPUTS)
	@mkdir -p artifacts
	$(CC) guest-merge $(CFLAGS) $(GUEST_MERGE_INPUTS) -o $@

artifacts/guest-native.o: $(NATIVE_MERGE_INPUTS)
	@mkdir -p artifacts
	$(CC) native-merge $(CFLAGS) $(NATIVE_MERGE_INPUTS) -o $@

clean:
	rm -rf artifacts
