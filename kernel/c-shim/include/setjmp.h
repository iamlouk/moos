/* moosk c-shim: setjmp.h (unused by the compiled file set; placeholders) */
#ifndef MOOSK_CSHIM_SETJMP_H
#define MOOSK_CSHIM_SETJMP_H
#ifdef __cplusplus
extern "C" {
#endif
typedef int jmp_buf[16];
int setjmp(jmp_buf env);
void longjmp(jmp_buf env, int val);
#ifdef __cplusplus
}
#endif
#endif
