/* Shared single-producer (irq) / single-consumer (task) byte ring,
 * used by the uart drivers and virtio-serial for host input. */
#ifndef RXRING_HH
#define RXRING_HH

#include <stdint.h>
namespace moos {
namespace hal {

struct rxring {
  volatile char *buf;
  unsigned cap;
  volatile unsigned head, tail;

  void init(volatile char *buf_, unsigned cap_) {
    buf = buf_;
    cap = cap_;
    head = 0;
    tail = 0;
  }

  void push(char c) {
    unsigned next = (head + 1) % cap;
    if (next != tail) { /* drop on overflow */
      buf[head] = c;
      head = next;
    }
  }

  int pop(void) {
    if (tail == head)
      return -1;
    char c = buf[tail];
    tail = (tail + 1) % cap;
    return (unsigned char)c;
  }

  bool pending(void) const { return tail != head; }
};

} /* namespace hal */
} /* namespace moos */
#endif /* RXRING_HH */
