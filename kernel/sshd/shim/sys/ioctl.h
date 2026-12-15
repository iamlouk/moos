/* moosk sshd shim: sys/ioctl.h */
#ifndef SHIM_SYS_IOCTL_H
#define SHIM_SYS_IOCTL_H
#ifdef __cplusplus
extern "C" {
#endif
int ioctl(int fd, unsigned long request, ...);
#define TIOCGWINSZ 0x5413
#define TIOCSWINSZ 0x5414
struct winsize {
  unsigned short ws_row, ws_col, ws_xpixel, ws_ypixel;
};
#ifdef __cplusplus
}
#endif
#endif
