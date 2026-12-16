/* moosk c-shim: termios.h (no ttys in the moosk port) */
#ifndef MOOSK_CSHIM_TERMIOS_H
#define MOOSK_CSHIM_TERMIOS_H
#ifdef __cplusplus
extern "C" {
#endif
typedef unsigned int tcflag_t;
#define IGNPAR 0x4
#define PARMRK 0x8
#define INPCK 0x10
#define ISTRIP 0x20
#define INLCR 0x40
#define IGNCR 0x80
#define ICRNL 0x100
#define IXON 0x400
#define IXANY 0x800
#define IXOFF 0x1000
#define VINTR 0
#define VQUIT 1
#define VERASE 2
#define VKILL 3
#define VEOF 4
#define VEOL 5
#define VSTART 6
#define VSTOP 7
#define VSUSP 8
#define ISIG 0x1
#define ICANON 0x2
#define ECHO 0x8
#define ECHOE 0x10
#define ECHOK 0x20
#define ECHONL 0x40
#define NOFLSH 0x80
#define TOSTOP 0x100
#define IEXTEN 0x8000
#define OPOST 0x1
#define ONLCR 0x2
#define CS7 0x30
#define CS8 0x60
#define PARENB 0x1000
#define PARODD 0x2000
#define NCCS 32
struct termios {
  tcflag_t c_iflag, c_oflag, c_cflag, c_lflag;
  char c_cc[NCCS];
};
#define TCSANOW 0
int tcgetattr(int fd, struct termios *t);
int tcsetattr(int fd, int action, const struct termios *t);
#ifdef __cplusplus
}
#endif
#endif
