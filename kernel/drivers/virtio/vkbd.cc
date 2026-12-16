/* virtio-keyboard (virtio-input, devid 18): queue 0 = eventq (device
 * writes struct virtio_input_event, we post writable buffers and refill in
 * the isr), queue 1 = statusq (unused, init only). EV_KEY press events are
 * decoded to bytes (arrows as ESC [ A/B/C/D) and pushed into the boot
 * console rx ring via con_rx_push, so shell line editing, user/snake and
 * wasm apps all see keyboard input. See linux virtio_input.h /
 * input-event-codes.h. */
#include <stdbool.h>
#include <stdint.h>

#include "config.hh"
#include "console.hh"
#include "drivers/virtio/virtio.hh"
#include "hal.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "trap.hh"
#include "vkbd.hh"

namespace moos {
namespace hal {
namespace virtio_kbd {

#define VIRTIO_DEVID_INPUT 18

#define EV_SYN 0x00
#define EV_KEY 0x01

#define KEY_RELEASE 0
#define KEY_PRESS 1

struct virtio_input_event {
  uint16_t type;  /* le */
  uint16_t code;  /* le */
  uint32_t value; /* le */
} __attribute__((packed));

/* events per posted buffer / linux keycodes below this are mapped */
#define N_EVENTS cfg::virtio_kbd_events
#define KEYMAP_SIZE cfg::virtio_kbd_keymap
#define KEY_ARROW_FIRST 103 /* KEY_UP */
#define KEY_ARROW_LAST 108  /* KEY_DOWN */

/* linux keycodes (input-event-codes.h) -> ascii, 0 = unmapped;
 * arrows handled separately in key_bytes() */
static const char keymap[KEYMAP_SIZE] = {
    [1] = 27, /* ESC */
    [2] = '1',   [3] = '2',  [4] = '3',   [5] = '4',  [6] = '5',
    [7] = '6',   [8] = '7',  [9] = '8',   [10] = '9', [11] = '0',
    [12] = '-',  [13] = '=', [14] = 0x7f, /* BACKSPACE */
    [15] = '\t',                          /* TAB */
    [16] = 'q',  [17] = 'w', [18] = 'e',  [19] = 'r', [20] = 't',
    [21] = 'y',  [22] = 'u', [23] = 'i',  [24] = 'o', [25] = 'p',
    [26] = '[',  [27] = ']', [28] = '\n', /* ENTER */
    [30] = 'a',  [31] = 's', [32] = 'd',  [33] = 'f', [34] = 'g',
    [35] = 'h',  [36] = 'j', [37] = 'k',  [38] = 'l', [39] = ';',
    [40] = '\'', [41] = '`', [43] = '\\', [44] = 'z', [45] = 'x',
    [46] = 'c',  [47] = 'v', [48] = 'b',  [49] = 'n', [50] = 'm',
    [51] = ',',  [52] = '.', [53] = '/',  [57] = ' ', /* SPACE */
};

static struct virtio::virtio_dev dev;
static struct virtio::virtio_loc loc;
static struct virtio::virtqueue eventq, statusq;
static struct virtio_input_event evbuf[N_EVENTS] __attribute__((aligned(8)));
static bool ready;
static unsigned n_events, n_arrows;
static struct virtio_input_event last_key; /* last EV_KEY (not SYN) */

/* decode one EV_KEY press to 1..3 bytes (arrows = ESC [ X); returns count */
static int key_bytes(uint16_t code, char out[3]) {
  switch (code) {
  case 103: /* KEY_UP */
    out[0] = 27;
    out[1] = '[';
    out[2] = 'A';
    return 3;
  case 108: /* KEY_DOWN */
    out[0] = 27;
    out[1] = '[';
    out[2] = 'B';
    return 3;
  case 106: /* KEY_RIGHT */
    out[0] = 27;
    out[1] = '[';
    out[2] = 'C';
    return 3;
  case 105: /* KEY_LEFT */
    out[0] = 27;
    out[1] = '[';
    out[2] = 'D';
    return 3;
  default:
    break;
  }
  if (code < KEYMAP_SIZE && keymap[code]) {
    out[0] = keymap[code];
    return 1;
  }
  return 0;
}

static void vkbd_drain(void) {
  struct console *con = console_boot();
  while (eventq.used->idx != eventq.last_used) {
    volatile struct virtio::virtq_used_elem *e =
        &eventq.used->ring[eventq.last_used % eventq.size];
    /* one posted descriptor = one event slot (QEMU pops one buffer per
     * event, flushing on EV_SYN — a single big buffer always reports
     * queue-full and drops the batch) */
    uint32_t id = e->id;
    if (id >= N_EVENTS) { /* corrupt id from the device: drop, don't repost */
      eventq.last_used++;
      continue;
    }
    /* one descriptor = one event slot: never parse more events than the
     * posted buffer can hold */
    uint32_t n = e->len / sizeof(struct virtio_input_event);
    if (n > 1)
      n = 1;
    for (uint32_t i = 0; i < n; i++) {
      struct virtio_input_event ev = evbuf[id];
      n_events++;
      if (ev.type == EV_KEY) {
        last_key = ev;
        if (ev.value == KEY_PRESS && ev.code >= KEY_ARROW_FIRST &&
            ev.code <= KEY_ARROW_LAST)
          n_arrows++;
      }
      if (ev.type == EV_KEY && ev.value == KEY_PRESS) {
        char out[3] = {0, 0, 0};
        int k = key_bytes(ev.code, out);
        for (int j = 0; j < k; j++)
          con_rx_push(con, out[j]);
        /* echo what was pressed (e.g. from the QEMU GUI window) to serial */
        pr_dbg("kbd: press code %u -> %d byte(s) %02x %02x %02x\n", ev.code, k,
               (unsigned char)out[0], (unsigned char)out[1],
               (unsigned char)out[2]);
      }
    }
    eventq.last_used++;
    /* repost this descriptor */
    eventq.avail->ring[eventq.avail->idx % eventq.size] = (uint16_t)id;
    {
      volatile uint16_t *idx = &eventq.avail->idx;
      *idx = *idx + 1;
    }
    virtio::virtio_notify(&eventq);
  }
}

static void vkbd_isr(void) {
  /* ACK FIRST, ALWAYS: level-triggered line, an unacked irq re-raises
   * forever (interrupt storm, livelock) — see vserial.cc */
  if (!dev.trans->int_ack(&dev, 1))
    return;
  if (!ready)
    return;
  vkbd_drain();
}

int vkbd_init(void) {
  if (ready)
    return 0;
  if (virtio::virtio_find(VIRTIO_DEVID_INPUT, &loc))
    return -1;
  if (virtio::virtio_dev_init(&dev, &loc, VIRTIO_F_VERSION_1))
    return -1;
  if (virtio::virtio_queue_init(&dev, 0, &eventq, N_EVENTS) ||
      virtio::virtio_queue_init(&dev, 1, &statusq, 2))
    return -1;

  trap_irq_register(loc.irq, vkbd_isr);
  irq_enable(loc.irq);

  /* post one buffer per event slot, capped at the actual queue size */
  unsigned npost = N_EVENTS < eventq.size ? N_EVENTS : eventq.size;
  for (unsigned i = 0; i < npost; i++) {
    eventq.desc[i].addr = (uintptr_t)&evbuf[i];
    eventq.desc[i].len = sizeof(evbuf[i]);
    eventq.desc[i].flags = VQ_DESC_F_WRITE;
    eventq.desc[i].next = 0;
    eventq.avail->ring[i] = (uint16_t)i;
  }
  eventq.avail->idx = (uint16_t)npost;
  hal_fence_i();
  virtio::virtio_notify(&eventq);

  ready = true;
  return 0;
}

SHELL_CMD("kbd", "virtio-keyboard: event count + last event",
          [](struct console *con, int, const moosk::strref *) {
            if (!ready) {
              sh_printf(con, "moosk: kbd: no virtio-keyboard device\n");
              return 1;
            }
            sh_printf(
                con,
                "moosk: kbd: %u events, %u arrows, last key code %u value %u\n",
                n_events, n_arrows, last_key.code, last_key.value);
            return 0;
          });

} /* namespace virtio_kbd */
} /* namespace hal */
} /* namespace moos */
