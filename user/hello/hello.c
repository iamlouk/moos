/* guest app: hello world via moos syscalls + libmoosk helpers */
#include <moosk/syscall.h>

#include "moosk.h"

static const char msg[] = "hello world\n";

void _start(void) {
  moosk_write(1, msg, strlen(msg));
  moosk_exit();
}
