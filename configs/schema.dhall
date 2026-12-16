-- schema.dhall — the typed shape every configs/<target>.dhall is checked
-- against; arbitrary key/value pairs live in `extra`.
let KeyValue = { key : Text, value : Text }
let ArchDts = (./dts-types.dhall).ArchDts
in { toolchain :
     { linux : Text
     , clang_format : Text
     , clang_format_version : Text
     , dhallx_format : Text
     , host_cxx : Text
     , rust :
       { cargo : Text
       , rustc : Text
       , target : Text
       , fmt_version : Text
       , fmt_toolchain : Text
       }
     }
   , build : { opt : Text, debug : Bool }
   , arch : Text
   , archflags : List Text
   , ldarchflags : List Text
   , qemu :
     { binary : Text
     , mem : Text
     , smp : Natural
     , flags : List Text
     , kernelArgs : List Text
     , vserialflags : List Text
     }
   -- per-driver link switches, each mapping to specific sources
   , drivers :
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
-- Knob inventory (dhallx --format hoists comments to the end of the file).
--
-- sched/net are runtime knobs (kernel/config.cc rt_table), retunable via
-- CONFIG_SET; every `limits` knob is a compile-time MOOSK_CFG_<GROUP>_<NAME>
-- macro plus a moosk_cfg_static[] row, read through cfg:: in kernel/config.hh.
--
-- sched.tick_hz — scheduler tick rate in Hz
-- sched.stall_ms — a task running this long without yielding gets a dump
-- net.tcp_wait_ms — shell op wait budget for tcp connect/send/recv
-- net.tcp_timeout_ms — connect/retransmit deadline in ms (0 = never)
-- net.tcp_keepalive_ms — keep-alive probe interval in ms (0 = off)
-- net.arp_ms / ping_ms / udp_ms — shell op wait budgets in ms
-- net.engine_max_wait_ms — cap on one net-task engine timer wait
-- net.engine_idle_wait_ms — net-task wait when the engine has no timers
-- limits.fs.pipe_size — pipe ring size in bytes
-- limits.fs.p9_msize — requested 9p msize, also sizes the static tbuf/rbuf
-- limits.fs.p9_chunk — 9p max bytes per read/write
-- limits.fs.p9_last_fid — 9p fid table size (fids P9_FIRST_FID..this)
-- limits.fs.max_mounts — VFS mount table size
-- limits.fs.max_fds — per-task fd table size (VFS_NOFILE)
-- limits.fs.sh_name_cap — one readdir entry name buffer (shell `ls`)
-- limits.fs.sh_iobuf — shell `cat` chunk / write text buffer
-- limits.fs.rename_chunk — VFS rename path chunk
-- limits.sched.futex_buckets — futex waitq hash buckets
-- limits.sched.task_stack_kib — kernel task stack size in KiB
-- limits.sched.js_task_stack_kib — run-js (QuickJS) stack in KiB
-- limits.sched.min_task_stack_kib — smallest stack a task may request
-- limits.sched.snap_max — scheduler dump snapshot capacity
-- limits.sched.env_min_cap — first per-task env table size
-- limits.elf.phdr_max — program header cap per loaded ELF
-- limits.elf.rd_chunk — ELF image read chunk
-- limits.elf.ustack_pas_max — user stack physical-area entries per load
-- limits.elf.lpage_max — user pages a single load may map
-- limits.elf.argv_max — argv words a loaded ELF may get
-- limits.syscall.kpoll_max_ents — kpoll event array cap
-- limits.syscall.ustack_pages — user stack pages mapped per task
-- limits.syscall.spawn_argv_max — argv words a spawned task may get
-- limits.mm.arena_pages — physical arena pages the heap maps up front
-- limits.mm.max_reserved — reserved (device) memory ranges the mm tracks
-- limits.mm.heap_top_max — heap top names kept for the `heap top` command
-- limits.dtb.max_nodes / max_props / max_depth — flattened-DT parse caps
-- limits.printk.defer_n / defer_len — IRQ-context deferred print ring
-- limits.wasm.max_args — wasm argv entries (WASM_MAX_ARGS)
-- limits.wasm.max_arg_len — max length of one wasm arg
-- limits.wasm.max_file_fds — open fds a wasm task may hold
-- limits.wasm.max_socket_fds — open sockets a wasm task may hold
-- limits.wasm.sock_wait_ms — sock_recv/sock_send wait budget
-- limits.shell.line_max — shell input line buffer
-- limits.shell.max_args — max words per shell command line
-- limits.net.rx_bufs / tx_bufs — virtio-net rx/tx frame buffers
-- limits.net.arp_cache — ARP cache entries (also read by the Rust stack)
-- limits.net.tx_pending — frames the net layer queues for the device
-- limits.net.lb_pending — loopback frames queued for our own mac
-- limits.net.recv_buf — `net tcp recv` buffer
-- limits.con.rx_ring / buf_size — vserial rx ring entries / bytes per buffer
-- limits.con.uart_rx_ring — UART (PL011/16550a) rx ring entries
-- limits.con.nconsoles — console slots
-- limits.rng.pool / bufs / buf_size — entropy pool, posted buffers, bytes
-- limits.virtio.irq_devs — virtio devices per irq dispatch slot
-- limits.virtio.blk_queue / gpu_queue — virtqueue size requested per device
-- limits.virtio.kbd_events — events per posted key buffer
-- limits.virtio.kbd_keymap — linux keycodes below this are mapped
--
-- kernel.shell2 — spawn the interactive second shell.
-- dev is the structured device tree configs/dts.dhall renders to dts text;
-- dev.uart addresses/sizes are hex-written Naturals and irq is the typed cell
-- list (PLIC [n], GIC [t n f]); dev.chosen_props adds /chosen string props.
