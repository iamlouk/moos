/* guest app: hello world via moosk syscalls */
#include <moosk/syscall.h>

static const char msg[] = "hello world\n";

void _start(void) {
  moosk_write(1, msg, sizeof(msg) - 1);
  moosk_exit();
}
