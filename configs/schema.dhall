-- schema.dhall — fixed, typed structure of a moosk target configuration.
-- Every configs/<target>.dhall is type-checked against this (via a
-- `: ./schema.dhall` annotation), so the shape below is the contract.
-- Arbitrary key/value pairs live in `extra` (also the shape of the
-- per-task env-like config namespace).
let KeyValue = { key : Text, value : Text }
let ArchDts = (./dts-types.dhall).ArchDts
in
   { toolchain :
     { linux : Text
     , clang_format : Text
     , clang_format_version : Text
     , dhallx_format : Text
     , host_cxx : Text
     , rust : { cargo : Text, rustc : Text, target : Text, fmt_version : Text }
     }
   , build : { opt : Text, debug : Bool }
   , arch : Text
   , archflags : List Text
   , ldarchflags : List Text
   , qemu :
     -- exact version string of the pinned clang-format (see base.dhall).
     -- `make fmt-check`/`make fmt` run only when the clang_format binary
     -- reports exactly this version; otherwise they print a clear message
     -- and skip, so a Homebrew bump cannot silently change the canonical
     -- formatting of the tree.
     -- short commit of the dhallx source whose `--format` output is
     -- canonical for the committed dhall files (fmt-check-dhall skips with
     -- a message when the in-tree dhallx has moved past it)
     -- pinned rustfmt version (same verify-and-skip rule as
     -- clang_format_version): fmt-check-rust runs only when
     -- `cargo fmt --version` reports exactly this version
     -- clang-format is NOT part of the LLVM build tree we use for the
     -- compiler (it is a separate Homebrew formula), so it gets its own
     -- path instead of being derived from LLVM_BINDIR.
     -- Host C++ driver for the tests/moosk header tests. Must be the
     -- clang++ spelling: the driver picks C++ mode (and links libc++)
     -- from argv[0], so plain `clang` leaves operator new undefined.
     -- Rust toolchain for the wasm/ crate: cargo/rustc binaries plus the
     -- nostd target triple used when building the rlib for the kernel
     -- ("" = host default, used for the host CLI tool)
     { binary : Text
     , mem : Text
     , smp : Natural
     , flags : List Text
     , kernelArgs : List Text
     , vserialflags : List Text
     }
   , drivers :
     -- machine/device flags, one argv element each; -smp and -m are
     -- rendered from the fields above, and the image arguments live in
     -- kernelArgs so the interactive targets can vary them
     -- the arguments that point QEMU at the built image; `$(BUILD)` is
     -- substituted with the variant's build dir by duild and left alone
     -- by make (which expands it itself)
     -- the interactive second shell (virtconsole on a host socket)
     -- fine-grained, per-driver link switches (each maps to specific sources)
     { uart_ns16550a : Bool
     , uart_ns16550a_pio : Bool
     , uart_pl011 : Bool
     , uart_host_console : Bool
     , hostfs : Bool
     , virtio : Bool
     , virtio_mmio : Bool
     , virtio_pci : Bool
     , vserial : Bool
     , vrng : Bool
     , p9 : Bool
     , block : Bool
     , virtio_blk : Bool
     , rust_fs : Bool
     , gpu : Bool
     , kbd : Bool
     , net : Bool
     }
   , sched : { tick_hz : Natural, stall_ms : Natural }
   , net :
     { tcp_wait_ms : Natural
     , tcp_timeout_ms : Natural
     , tcp_keepalive_ms : Natural
     , arp_ms : Natural
     , ping_ms : Natural
     , udp_ms : Natural
     , engine_max_wait_ms : Natural
     , engine_idle_wait_ms : Natural
     }
   , kernel : { shell2 : Bool }
   , limits :
     { fs :
       { pipe_size : Natural
       , p9_msize : Natural
       , p9_chunk : Natural
       , p9_last_fid : Natural
       , max_mounts : Natural
       , max_fds : Natural
       , sh_name_cap : Natural
       , sh_iobuf : Natural
       , rename_chunk : Natural
       }
     , sched :
       { futex_buckets : Natural
       , task_stack_kib : Natural
       , js_task_stack_kib : Natural
       , min_task_stack_kib : Natural
       , snap_max : Natural
       , env_min_cap : Natural
       }
     , elf :
       { phdr_max : Natural
       , rd_chunk : Natural
       , ustack_pas_max : Natural
       , lpage_max : Natural
       , argv_max : Natural
       }
     , syscall :
       { kpoll_max_ents : Natural
       , ustack_pages : Natural
       , spawn_argv_max : Natural
       }
     , mm :
       { arena_pages : Natural, max_reserved : Natural, heap_top_max : Natural }
     , dtb : { max_nodes : Natural, max_props : Natural, max_depth : Natural }
     , printk : { defer_n : Natural, defer_len : Natural }
     , wasm :
       { max_args : Natural
       , max_arg_len : Natural
       , max_file_fds : Natural
       , max_socket_fds : Natural
       , sock_wait_ms : Natural
       }
     , shell : { line_max : Natural, max_args : Natural }
     , net :
       { rx_bufs : Natural
       , tx_bufs : Natural
       , arp_cache : Natural
       , tx_pending : Natural
       , lb_pending : Natural
       , recv_buf : Natural
       }
     , con :
       { rx_ring : Natural
       , buf_size : Natural
       , uart_rx_ring : Natural
       , nconsoles : Natural
       }
     , rng : { pool : Natural, bufs : Natural, buf_size : Natural }
     , virtio :
       { irq_devs : Natural
       , blk_queue : Natural
       , gpu_queue : Natural
       , kbd_events : Natural
       , kbd_keymap : Natural
       }
     }
   , dev :
     { archdts : ArchDts
     , model : Text
     , memory_base : Natural
     , memory_size : Natural
     , uart :
       { compatible : Text
       , base : Natural
       , size : Natural
       , irq : List Natural
       , clock : Natural
       }
     , virtio : List { base : Natural, size : Natural, irq : List Natural }
     , earlycon : Optional Text
     , stdout : Text
     , chosen_props : List KeyValue
     }
   , extra : List KeyValue
   }
-- Doc block (dhallx --format hoists every comment to the end of the file,
-- so the knob inventory lives here rather than inline).
--
-- sched: kernel runtime scheduler defaults (runtime knobs, see
-- kernel/config.cc rt_table; CONFIG_SET can retune them at run time).
--   tick_hz — scheduler tick rate in Hz
--   stall_ms — stall watchdog threshold in ms: a task that runs this long
--     without yielding or blocking gets a scheduler dump (debug builds)
-- net: kernel net stack defaults (runtime knobs, same table).
--   tcp_wait_ms — shell op wait budget for tcp connect/send/recv
--   tcp_timeout_ms — smoltcp socket timeout: connect give-up and unacked
--     retransmission deadline in ms (0 = never give up)
--   tcp_keepalive_ms — TCP keep-alive probe interval in ms (0 = off)
--   arp_ms / ping_ms / udp_ms — shell op wait budgets in ms
--   engine_max_wait_ms — cap on one net-task engine timer wait
--   engine_idle_wait_ms — net-task wait when the engine has no timers
--
-- limits: compile-time resource caps, grouped by subsystem. Each knob is
-- emitted into config.def as MOOSK_CFG_<GROUP>_<NAME> plus one row of the
-- moosk_cfg_static[] table, so it is visible (read-only) via the `config`
-- shell cmd / CONFIG_GET; consumers adopt it via the cfg:: constexprs in
-- kernel/config.hh. Docs are per group, in field order.
--   fs.pipe_size — pipe ring size in bytes
--   fs.p9_msize — requested 9p msize; also sizes the static tbuf/rbuf
--   fs.p9_chunk — 9p max bytes per read/write
--   fs.p9_last_fid — 9p fid table size (fids P9_FIRST_FID..this)
--   fs.max_mounts — VFS mount table size
--   fs.max_fds — per-task fd table size (VFS_NOFILE)
--   fs.sh_name_cap — one readdir entry name buffer (shell `ls`)
--   fs.sh_iobuf — shell `cat` chunk / write text buffer
--   fs.rename_chunk — VFS rename path chunk
--   sched.futex_buckets — futex waitq hash buckets
--   sched.task_stack_kib — kernel task stack size in KiB
--   sched.js_task_stack_kib — run-js (QuickJS) stack in KiB, bigger so deep
--     JS recursion fits (per-task stack, see task_create_sized)
--   sched.min_task_stack_kib — smallest stack a task may request
--   sched.snap_max — scheduler dump snapshot capacity (tasks/ready entries)
--   sched.env_min_cap — first per-task env table size (doubles from there)
--   elf.phdr_max — program header cap per loaded ELF
--   elf.rd_chunk — ELF image read chunk (VFS backends cap reads)
--   elf.ustack_pas_max — user stack physical-area entries per load
--   elf.lpage_max — user pages a single load may map (16 MiB at 4 KiB)
--   elf.argv_max — argv words a loaded ELF may get
--   syscall.kpoll_max_ents — kpoll event array cap
--   syscall.ustack_pages — user stack pages mapped per task
--   syscall.spawn_argv_max — argv words a spawned task may get
--   mm.arena_pages — physical arena pages the heap maps up front
--   mm.max_reserved — reserved (device) memory ranges the mm tracks
--   mm.heap_top_max — heap top names kept for the `heap top` command
--   dtb.max_nodes / max_props / max_depth — flattened-DT parse table caps
--   printk.defer_n / defer_len — IRQ-context deferred print ring: slots and
--     bytes per slot
--   wasm.max_args — wasm argv entries (WASM_MAX_ARGS)
--   wasm.max_arg_len — max length of one wasm arg
--   wasm.max_file_fds — open fds a wasm task may hold
--   wasm.max_socket_fds — open sockets a wasm task may hold
--   wasm.sock_wait_ms — sock_recv/sock_send wait budget
--   shell.line_max — shell input line buffer
--   shell.max_args — max words per shell command line
--   net.rx_bufs — virtio-net permanently posted rx buffers
--   net.tx_bufs — virtio-net tx frame buffers
--   net.arp_cache — ARP cache entries (also read by the Rust stack crate)
--   net.tx_pending — frames the net layer queues for the device
--   net.lb_pending — loopback frames queued for our own mac
--   net.recv_buf — `net tcp recv` buffer
--   con.rx_ring — vserial rx ring entries
--   con.buf_size — vserial buffer size in bytes
--   con.uart_rx_ring — UART (PL011/16550a) rx ring entries
--   con.nconsoles — console slots
--   rng.pool — entropy pool ring capacity
--   rng.bufs — posted buffers max
--   rng.buf_size — bytes per posted buffer
--   virtio.irq_devs — virtio devices per irq dispatch slot
--   virtio.blk_queue / gpu_queue — virtqueue size requested per device
--   virtio.kbd_events — events per posted key buffer
--   virtio.kbd_keymap — linux keycodes below this are mapped
--
-- drivers: fine-grained per-driver link switches (each maps to sources).
-- kernel.shell2 — spawn the interactive second shell.
-- dev: structured device tree (rendered to dts text by configs/dts.dhall).
--   archdts — arch-specific dts scaffolding (cpus, interrupt controller)
--   uart — addresses/sizes are Naturals written as hex literals (dhallx 0x..
--     extension); irq is the typed cell list (PLIC: [n], GIC: [t n f])
--   virtio — virtio-mmio transports (empty on x86: virtio-pci there)
--   chosen_props — extra /chosen string properties (key = property name),
--     e.g. the CI variant's moosk,ci-wasm; rendered by configs/dts.dhall
-- toolchain: see configs/base.dhall for the pinned values.
