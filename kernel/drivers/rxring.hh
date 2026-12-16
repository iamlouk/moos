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
  /* bytes the producer had to throw away because the consumer was behind.
   * The producer is an irq handler and cannot block, so overflow is
   * unavoidable — but it must never be silent: a dropped byte is a
   * mangled command line, which is exactly the kind of flake that is
   * impossible to diagnose after the fact. */
  volatile unsigned drops;

  void init(volatile char *buf_, unsigned cap_) {
    buf = buf_;
    cap = cap_;
    head = 0;
    tail = 0;
    drops = 0;
  }

  void push(char c) {
    unsigned next = (head + 1) % cap;
    if (next != tail) {
      buf[head] = c;
      head = next;
    } else {
      drops = drops + 1;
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

  /* no room for another byte: an rx isr must stop draining here, because a
   * producer that refills its fifo while we drain would keep it looping */
  bool full(void) const { return (head + 1) % cap == tail; }
};

} /* namespace hal */
} /* namespace moos */
#endif /* RXRING_HH */
