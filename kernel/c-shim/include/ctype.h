/* moosk c-shim: ctype.h */
#ifndef MOOSK_CMOOSK_CSHIM_CTYPE_H
#define MOOSK_CMOOSK_CSHIM_CTYPE_H
#ifdef __cplusplus
extern "C" {
#endif
int isalpha(int);
int isdigit(int);
int isalnum(int);
int isspace(int);
int isupper(int);
int islower(int);
int isprint(int);
int ispunct(int);
int isxdigit(int);
int iscntrl(int);
int tolower(int);
int toupper(int);
#ifdef __cplusplus
}
#endif
#endif
