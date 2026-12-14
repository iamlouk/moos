;; WASI preview 2 host-call coverage (wasi2.rs) driven through the serve
;; protocol, under BOTH backends. Module names carry the wasip2 interface
;; names with the @0.2.0 suffix (one import also without the suffix, to
;; pin the accepted spellings). The host CLI backend serves: stdio fds
;; 0/1/2, empty args/environ, real clock, /dev/urandom, and path-open over
;; the host FS rooted at $MOOS_WASM_P2_ROOT (the .test creates fix.txt in
;; %t.p2).
;; errno values asserted below: SUCCESS=0 EBADF=8 EFAULT=21 ENOSYS=52
;; ENOENT=44. "wasi2-ok\n" = w a s i 2 - o k \n: "wasi"=0x69736177,
;; "2-ok"=0x6b6f2d32.
(module
  (import "wasi:cli/stdio@0.2.0" "stdin" (func $stdin (result i32)))
  (import "wasi:cli/stdio@0.2.0" "stdout" (func $stdout (result i32)))
  (import "wasi:cli/stdio@0.2.0" "stderr" (func $stderr (result i32)))
  (import "wasi:cli/stdio" "stderr" (func $stderr2 (result i32)))
  (import "wasi:cli/args@0.2.0" "args-sizes-get" (func $asz (param i32 i32) (result i32)))
  (import "wasi:cli/args@0.2.0" "args-get" (func $agt (param i32 i32) (result i32)))
  (import "wasi:cli/environ@0.2.0" "environ-sizes-get" (func $esz (param i32 i32) (result i32)))
  (import "wasi:clocks/wall-clock@0.2.0" "now" (func $wallnow (result i64)))
  (import "wasi:clocks/wall-clock@0.2.0" "resolution" (func $wallres (result i64)))
  (import "wasi:clocks/monotonic-clock@0.2.0" "now" (func $mononow (result i64)))
  (import "wasi:random/random@0.2.0" "get-random-bytes" (func $rndb (param i32 i32) (result i32)))
  (import "wasi:random/random@0.2.0" "get-random-u64" (func $rndu (result i64)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-close" (func $fd_close (param i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "mystery" (func $mystery (result i32)))
  (memory (export "mem") 1)
  ;; iovec {base=64, len=3} at 0; "hi!" at 64; iovec for reads at 8
  (data (i32.const 0) "\40\00\00\00\03\00\00\00")
  (data (i32.const 64) "hi!")
  ;; paths: "fix.txt" at 300, "nope.txt" at 320; read buffer at 200
  (data (i32.const 300) "fix.txt")
  (data (i32.const 320) "nope.txt")
  ;; stdout() -> 1, stderr() -> 2, versioned and unversioned module names
  (func (export "stdin") (result i32) (call $stdin))
  (func (export "stdout") (result i32) (call $stdout))
  (func (export "stderr") (result i32) (call $stderr))
  (func (export "stderr2") (result i32) (call $stderr2))
  ;; args/environ (empty on the host CLI): errno 0, argc/bufsz 0
  (func (export "asz") (result i32) (call $asz (i32.const 48) (i32.const 52)))
  (func (export "argc") (result i32)
    (drop (call $asz (i32.const 48) (i32.const 52))) (i32.load (i32.const 48)))
  (func (export "asz-bytes") (result i32)
    (drop (call $asz (i32.const 48) (i32.const 52))) (i32.load (i32.const 52)))
  (func (export "esz") (result i32) (call $esz (i32.const 48) (i32.const 52)))
  ;; clocks: now() nonzero (real clock), resolution() = 1 ms = 1000000 ns
  (func (export "wallnow-nz") (result i32) (i64.ne (call $wallnow) (i64.const 0)))
  (func (export "wallres") (result i64) (call $wallres))
  (func (export "mononow-nz") (result i32) (i64.ne (call $mononow) (i64.const 0)))
  ;; random: get-random-bytes errno 0, OOB pointer EFAULT; u64 just runs
  (func (export "rndb") (result i32) (call $rndb (i32.const 40) (i32.const 8)))
  (func (export "rndb-badptr") (result i32) (call $rndb (i32.const 65530) (i32.const 8)))
  (func (export "rndu") (result i64) (call $rndu))
  (func (export "rndu-drop") (drop (call $rndu)))
  ;; fd-write to stderr (fd 2): errno + nwritten
  (func (export "wr") (result i32)
    (call $fd_write (i32.const 2) (i32.const 0) (i32.const 1) (i32.const 16)))
  (func (export "wr-n") (result i32)
    (drop (call $fd_write (i32.const 2) (i32.const 0) (i32.const 1) (i32.const 16)))
    (i32.load (i32.const 16)))
  (func (export "wr-badptr") (result i32)
    (i32.store (i32.const 24) (i32.const 0))
    (i32.store (i32.const 28) (i32.const 100000))
    (call $fd_write (i32.const 2) (i32.const 24) (i32.const 1) (i32.const 16)))
  ;; path-open("fix.txt") via preopen fd 3, rights = FD_READ (1<<1)
  (func (export "open") (result i32)
    (call $path_open (i32.const 3) (i32.const 0) (i32.const 300) (i32.const 7)
      (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 100)))
  (func (export "openfd") (result i32) (i32.load (i32.const 100)))
  ;; fd-read 8 bytes at 200 on the fd from "open"
  (func (export "rd") (result i32)
    (i32.store (i32.const 8) (i32.const 200))
    (i32.store (i32.const 12) (i32.const 8))
    (call $fd_read (i32.load (i32.const 100)) (i32.const 8) (i32.const 1) (i32.const 104)))
  (func (export "nread") (result i32) (i32.load (i32.const 104)))
  (func (export "data0") (result i32) (i32.load (i32.const 200)))
  (func (export "data1") (result i32) (i32.load (i32.const 204)))
  ;; fd-seek SET 4, then read 4 more bytes
  (func (export "seek") (result i32)
    (call $fd_seek (i32.load (i32.const 100)) (i64.const 4) (i32.const 0) (i32.const 108)))
  (func (export "seekpos") (result i64) (i64.load (i32.const 108)))
  (func (export "rd2") (result i32)
    (i32.store (i32.const 12) (i32.const 4))
    (call $fd_read (i32.load (i32.const 100)) (i32.const 8) (i32.const 1) (i32.const 104)))
  (func (export "data2") (result i32) (i32.load (i32.const 200)))
  ;; path-open("nope.txt") -> ENOENT, bad dir fd -> EBADF
  (func (export "open-noent") (result i32)
    (call $path_open (i32.const 3) (i32.const 0) (i32.const 320) (i32.const 8)
      (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 100)))
  (func (export "open-baddir") (result i32)
    (call $path_open (i32.const 9) (i32.const 0) (i32.const 300) (i32.const 7)
      (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 100)))
  ;; fd-read on a bad fd -> EBADF
  (func (export "rd-badfd") (result i32)
    (call $fd_read (i32.const 99) (i32.const 8) (i32.const 1) (i32.const 104)))
  ;; fd-close the opened fd, then closing again -> EBADF
  (func (export "close") (result i32) (call $fd_close (i32.load (i32.const 100))))
  (func (export "close-again") (result i32) (call $fd_close (i32.load (i32.const 100))))
  ;; unknown function in a known p2 module -> ENOSYS
  (func (export "mystery") (result i32) (call $mystery))
)
(assert_return (invoke "stdin") (i32.const 0))
(assert_return (invoke "stdout") (i32.const 1))
(assert_return (invoke "stderr") (i32.const 2))
(assert_return (invoke "stderr2") (i32.const 2))
(assert_return (invoke "asz") (i32.const 0))
(assert_return (invoke "argc") (i32.const 0))
(assert_return (invoke "asz-bytes") (i32.const 0))
(assert_return (invoke "esz") (i32.const 0))
(assert_return (invoke "wallnow-nz") (i32.const 1))
(assert_return (invoke "wallres") (i64.const 1000000))
(assert_return (invoke "mononow-nz") (i32.const 1))
(assert_return (invoke "rndb") (i32.const 0))
(assert_return (invoke "rndb-badptr") (i32.const 21))
(assert_return (invoke "rndu-drop"))
(assert_return (invoke "wr") (i32.const 0))
(assert_return (invoke "wr-n") (i32.const 3))
(assert_return (invoke "wr-badptr") (i32.const 21))
(assert_return (invoke "open") (i32.const 0))
(assert_return (invoke "openfd") (i32.const 4))
(assert_return (invoke "rd") (i32.const 0))
(assert_return (invoke "nread") (i32.const 8))
(assert_return (invoke "data0") (i32.const 1769169271)) ;; "wasi"
(assert_return (invoke "data1") (i32.const 1802448178)) ;; "2-ok"
(assert_return (invoke "seek") (i32.const 0))
(assert_return (invoke "seekpos") (i64.const 4))
(assert_return (invoke "rd2") (i32.const 0))
(assert_return (invoke "data2") (i32.const 1802448178)) ;; "2-ok" after seek
(assert_return (invoke "open-noent") (i32.const 44))
(assert_return (invoke "open-baddir") (i32.const 8))
(assert_return (invoke "rd-badfd") (i32.const 8))
(assert_return (invoke "close") (i32.const 0))
(assert_return (invoke "close-again") (i32.const 8))
(assert_return (invoke "mystery") (i32.const 52))
