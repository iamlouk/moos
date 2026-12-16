/* moosk c-shim: netinet/in.h */
#ifndef MOOSK_CSHIM_NETINET_IN_H
#define MOOSK_CSHIM_NETINET_IN_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/socket.h>
#include <stdint.h>
#define INADDR_ANY 0
#define INADDR_LOOPBACK 0x7f000001
uint16_t htons(uint16_t v);
uint16_t ntohs(uint16_t v);
uint32_t htonl(uint32_t v);
uint32_t ntohl(uint32_t v);
#ifdef __cplusplus
}
#endif
#endif
