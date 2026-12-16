/* moosk c-shim: syslog.h — maps to the kernel log */
#ifndef MOOSK_CSHIM_SYSLOG_H
#define MOOSK_CSHIM_SYSLOG_H
#ifdef __cplusplus
extern "C" {
#endif
#include <stdarg.h>
#define LOG_PID 0x01
#define LOG_AUTH 32
#define LOG_DAEMON 24
#define LOG_EMERG 0
#define LOG_ALERT 1
#define LOG_CRIT 2
#define LOG_ERR 3
#define LOG_WARNING 4
#define LOG_NOTICE 5
#define LOG_INFO 6
#define LOG_DEBUG 7
void openlog(const char *ident, int option, int facility);
void syslog(int priority, const char *format, ...);
void vsyslog(int priority, const char *format, va_list ap);
void closelog(void);
#ifdef __cplusplus
}
#endif
#endif
