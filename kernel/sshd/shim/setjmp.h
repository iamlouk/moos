/* moosk sshd shim: setjmp.h (unused by the compiled file set; placeholders) */
#ifndef SHIM_SETJMP_H
#define SHIM_SETJMP_H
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
