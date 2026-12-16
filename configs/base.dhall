-- base.dhall — shared defaults for all targets. Per-target configs merge
-- over this with `//` (Dhall record combine = inheritance/specialization).
let Schema = ./schema.dhall
let ArchDts = (./dts-types.dhall).ArchDts
let base : Schema =
      { toolchain =
        { linux = "../linux"
        , clang_format = "/opt/homebrew/opt/llvm/bin/clang-format"
        , clang_format_version = "21.1.0"
        , dhallx_format = "e0d3755"
        , host_cxx = "/opt/homebrew/opt/llvm/bin/clang++"
        , rust =
          -- pinned reference version (2026-12-15, determinism round): fmt-check
          -- compares `clang-format --version` against it and skips with a clear
          -- message on mismatch, e.g. when Homebrew bumps llvm. Install it e.g.
          -- via `pip install clang-format==21.1.0` to actually run the check.
          -- dhallx @ e0d3755 (2026-11-30) last formatted the committed dhall
          -- files; when the in-tree dhallx moves past it, fmt-check-dhall skips
          -- with a message instead of failing on formatter drift
          { cargo = "cargo"
          , rustc = "rustc"
          , target = ""
          , fmt_version = "1.8.0"
          }
        }
      , build = { opt = "O2", debug = True }
      , arch = "unset"
      , archflags = [] : List Text
      , ldarchflags = [] : List Text
      , qemu =
        -- pinned reference rustfmt version (2026-12-15, determinism round);
        -- install a matching toolchain (rustup) to actually run the check
        { binary = "qemu"
        , mem = "128M"
        , smp = 1
        , flags = [] : List Text
        , kernelArgs = [] : List Text
        , vserialflags = [] : List Text
        }
      , drivers =
        { uart_ns16550a = True
        , uart_ns16550a_pio = False
        , uart_pl011 = False
        , uart_host_console = False
        , hostfs = False
        , virtio = True
        , virtio_mmio = True
        , virtio_pci = False
        , vserial = True
        , vrng = True
        , p9 = True
        , block = True
        , virtio_blk = True
        , rust_fs = True
        , gpu = False
        , kbd = False
        , net = False
        }
      , sched = { tick_hz = 100, stall_ms = 5000 }
      , net =
        { tcp_wait_ms = 5000
        , tcp_timeout_ms = 0
        , tcp_keepalive_ms = 0
        , arp_ms = 2000
        , ping_ms = 2000
        , udp_ms = 1000
        , engine_max_wait_ms = 1000
        , engine_idle_wait_ms = 60000
        }
      , kernel = { shell2 = False }
      , limits =
        { fs =
          { pipe_size = 4096
          , p9_msize = 524288
          , p9_chunk = 2048
          , p9_last_fid = 255
          , max_mounts = 4
          , max_fds = 8
          , sh_name_cap = 256
          , sh_iobuf = 512
          , rename_chunk = 4096
          }
        , sched =
          { futex_buckets = 64
          , task_stack_kib = 16
          , js_task_stack_kib = 512
          , min_task_stack_kib = 4
          , snap_max = 64
          , env_min_cap = 4
          }
        , elf =
          { phdr_max = 64
          , rd_chunk = 1024
          , ustack_pas_max = 8
          , lpage_max = 4096
          , argv_max = 32
          }
        , syscall = { kpoll_max_ents = 64, ustack_pages = 4, spawn_argv_max = 32 }
        , mm = { arena_pages = 1024, max_reserved = 4, heap_top_max = 16 }
        , dtb = { max_nodes = 128, max_props = 640, max_depth = 16 }
        , printk = { defer_n = 8, defer_len = 120 }
        , wasm =
          { max_args = 9
          , max_arg_len = 128
          , max_file_fds = 8
          , max_socket_fds = 4
          , sock_wait_ms = 5000
          }
        , shell = { line_max = 256, max_args = 16 }
        , net =
          { rx_bufs = 8
          , tx_bufs = 4
          , arp_cache = 8
          , tx_pending = 8
          , lb_pending = 4
          , recv_buf = 512
          }
        , con =
          { rx_ring = 1024, buf_size = 512, uart_rx_ring = 256, nconsoles = 2 }
        , rng = { pool = 4096, bufs = 8, buf_size = 512 }
        , virtio =
          { irq_devs = 4
          , blk_queue = 32
          , gpu_queue = 32
          , kbd_events = 64
          , kbd_keymap = 128
          }
        }
      , dev =
        { archdts =
          ArchDts.X86_64
            { cpu_address_cells = 2, cpus = [] : List (./dts-types.dhall).Cpu }
        , model = "moos,virt"
        , memory_base = 2147483648
        , memory_size = 134217728
        , uart =
          { compatible = "ns16550a"
          , base = 268435456
          , size = 256
          , irq = [10]
          , clock = 3686400
          }
        , virtio = [] : List { base : Natural, size : Natural, irq : List Natural }
        , earlycon = Some "sbi"
        , stdout = "/uart@10000000"
        , chosen_props = [] : List { key : Text, value : Text }
        }
      , extra = [] : List { key : Text, value : Text }
      }
in base
