/* moosk c-shim: arpa/inet.h */
#ifndef MOOSK_CSHIM_ARPA_INET_H
#define MOOSK_CSHIM_ARPA_INET_H
#ifdef __cplusplus
extern "C" {
#endif
#include <netinet/in.h>
#include <sys/socket.h>
const char *inet_ntoa(struct in_addr a);
int inet_pton(int af, const char *src, void *dst);
int inet_aton(const char *src, struct in_addr *dst);
#ifdef __cplusplus
}
#endif
#endif
