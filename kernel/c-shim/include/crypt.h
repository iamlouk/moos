/* moosk c-shim: crypt.h — see shim.cc: "$moosk$<pw>" pseudo-hash */
#ifndef MOOSK_CSHIM_CRYPT_H
#define MOOSK_CSHIM_CRYPT_H
#ifdef __cplusplus
extern "C" {
#endif
char *crypt(const char *key, const char *salt);
#ifdef __cplusplus
}
#endif
#endif
